//! The terminal panel library: a pty plus a vt100 screen, built into ph and
//! loaded by the Steel IDE layer as `(require-builtin parhelion/term)`.
//!
//! A `Term` runs one program in a pseudo terminal. A reader thread feeds its
//! output to a vt100 parser and bumps a generation counter; the Steel side
//! polls the counter and redraws the panel when it changes. Steel reads the
//! screen back as runs of equally styled text.

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use abi_stable::std_types::{RBoxError, RResult, RString, RVec};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use steel::{
    rvals::Custom,
    steel_vm::ffi::{FFIModule, FFIValue, IntoFFIVal, RegisterFFIFn},
};

mod ipc;

const SCROLLBACK: usize = 5000;

struct Inner {
    parser: Mutex<vt100::Parser>,
    writer: Mutex<Box<dyn Write + Send>>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    child: Mutex<Box<dyn Child + Send + Sync>>,
    generation: AtomicIsize,
    changed: (Mutex<()>, Condvar),
    exited: AtomicBool,
    exit_code: AtomicIsize,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Ok(mut c) = self.child.lock() {
            let _ = c.kill();
        }
    }
}

#[derive(Clone)]
struct Term(Arc<Inner>);

impl Custom for Term {}

#[derive(Debug)]
struct TermError(String);
impl Custom for TermError {}
impl std::error::Error for TermError {}
impl std::fmt::Display for TermError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn err<T: std::fmt::Display>(e: T) -> RResult<FFIValue, RBoxError> {
    RResult::RErr(RBoxError::new(TermError(e.to_string())))
}

/// Queries a program may send that a real terminal answers. vt100 only
/// parses, so answer the ones that programs wait on.
const QUERIES: [&[u8]; 4] = [b"\x1b[6n", b"\x1b[c", b"\x1b[0c", b"\x1b[>c"];

fn find_query(buf: &[u8]) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    for (qi, q) in QUERIES.iter().enumerate() {
        if let Some(pos) = buf.windows(q.len()).position(|w| w == *q) {
            if best.map_or(true, |(p, _)| pos < p) {
                best = Some((pos, qi));
            }
        }
    }
    best
}

fn reader_loop(inner: Arc<Inner>, mut reader: Box<dyn Read + Send>) {
    let mut buf = [0u8; 16384];
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let mut chunk = &buf[..n];
        while !chunk.is_empty() {
            match find_query(chunk) {
                Some((pos, qi)) => {
                    let qlen = QUERIES[qi].len();
                    let reply = {
                        let mut p = inner.parser.lock().unwrap();
                        p.process(&chunk[..pos + qlen]);
                        match qi {
                            0 => {
                                let (r, c) = p.screen().cursor_position();
                                format!("\x1b[{};{}R", r + 1, c + 1)
                            }
                            3 => "\x1b[>0;0;0c".to_string(),
                            _ => "\x1b[?62;22c".to_string(),
                        }
                    };
                    if let Ok(mut w) = inner.writer.lock() {
                        let _ = w.write_all(reply.as_bytes());
                        let _ = w.flush();
                    }
                    chunk = &chunk[pos + qlen..];
                }
                None => {
                    inner.parser.lock().unwrap().process(chunk);
                    chunk = &[];
                }
            }
        }
        bump(&inner);
    }
    let code = inner
        .child
        .lock()
        .ok()
        .and_then(|mut c| c.wait().ok())
        .map(|s| s.exit_code() as isize)
        .unwrap_or(-1);
    inner.exit_code.store(code, Ordering::SeqCst);
    inner.exited.store(true, Ordering::SeqCst);
    bump(&inner);
}

fn bump(inner: &Inner) {
    inner.generation.fetch_add(1, Ordering::SeqCst);
    let _guard = inner.changed.0.lock().unwrap();
    inner.changed.1.notify_all();
}

fn color(c: vt100::Color) -> isize {
    match c {
        vt100::Color::Default => -1,
        vt100::Color::Idx(i) => i as isize,
        vt100::Color::Rgb(r, g, b) => 256 + ((r as isize) << 16 | (g as isize) << 8 | b as isize),
    }
}

fn flags(cell: &vt100::Cell) -> isize {
    (cell.bold() as isize)
        | (cell.italic() as isize) << 1
        | (cell.underline() as isize) << 2
        | (cell.inverse() as isize) << 3
}

impl Term {
    /// Spawn `argv` (a vector of strings; empty means the login shell) in
    /// `cwd` with a `rows` x `cols` screen.
    fn spawn(
        argv: Vec<String>,
        cwd: String,
        rows: usize,
        cols: usize,
    ) -> RResult<FFIValue, RBoxError> {
        let rows = rows.max(2) as u16;
        let cols = cols.max(2) as u16;
        let pty = native_pty_system();
        let pair = match pty.openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        }) {
            Ok(p) => p,
            Err(e) => return err(e),
        };
        let mut cmd = if argv.is_empty() {
            CommandBuilder::new_default_prog()
        } else {
            let mut c = CommandBuilder::new(&argv[0]);
            c.args(&argv[1..]);
            c
        };
        if !cwd.is_empty() {
            cmd.cwd(cwd);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("HELIX_TERM", "1");
        let child = match pair.slave.spawn_command(cmd) {
            Ok(c) => c,
            Err(e) => return err(e),
        };
        drop(pair.slave);
        let reader = match pair.master.try_clone_reader() {
            Ok(r) => r,
            Err(e) => return err(e),
        };
        let writer = match pair.master.take_writer() {
            Ok(w) => w,
            Err(e) => return err(e),
        };
        let inner = Arc::new(Inner {
            parser: Mutex::new(vt100::Parser::new(rows, cols, SCROLLBACK)),
            writer: Mutex::new(writer),
            master: Mutex::new(pair.master),
            child: Mutex::new(child),
            generation: AtomicIsize::new(0),
            changed: (Mutex::new(()), Condvar::new()),
            exited: AtomicBool::new(false),
            exit_code: AtomicIsize::new(-1),
        });
        let thread_inner = Arc::clone(&inner);
        std::thread::spawn(move || reader_loop(thread_inner, reader));
        Term(inner).into_ffi_val()
    }

    fn write(&self, s: &str) -> bool {
        if self.0.exited.load(Ordering::SeqCst) {
            return false;
        }
        // Typing scrolls back to the live screen, like a real terminal.
        {
            let mut p = self.0.parser.lock().unwrap();
            if p.screen().scrollback() != 0 {
                p.set_scrollback(0);
                bump(&self.0);
            }
        }
        match self.0.writer.lock() {
            Ok(mut w) => w.write_all(s.as_bytes()).and_then(|_| w.flush()).is_ok(),
            Err(_) => false,
        }
    }

    fn resize(&self, rows: usize, cols: usize) -> bool {
        let rows = rows.max(2) as u16;
        let cols = cols.max(2) as u16;
        {
            let mut p = self.0.parser.lock().unwrap();
            if p.screen().size() == (rows, cols) {
                return false;
            }
            p.set_size(rows, cols);
        }
        let _ = self.0.master.lock().unwrap().resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
        bump(&self.0);
        true
    }

    fn generation(&self) -> isize {
        self.0.generation.load(Ordering::SeqCst)
    }

    /// Block until the generation differs from `last` or `timeout_ms`
    /// passes, then return the generation. After a change it waits a few
    /// more milliseconds so a burst of output costs one redraw.
    fn wait_change(&self, last: isize, timeout_ms: usize) -> isize {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
        let mut guard = self.0.changed.0.lock().unwrap();
        while self.generation() == last {
            let now = Instant::now();
            if now >= deadline {
                return last;
            }
            guard = self
                .0
                .changed
                .1
                .wait_timeout(guard, deadline - now)
                .unwrap()
                .0;
        }
        drop(guard);
        std::thread::sleep(Duration::from_millis(6));
        self.generation()
    }

    fn is_alive(&self) -> bool {
        !self.0.exited.load(Ordering::SeqCst)
    }

    fn exit_code(&self) -> isize {
        self.0.exit_code.load(Ordering::SeqCst)
    }

    fn kill(&self) -> bool {
        self.0
            .child
            .lock()
            .map(|mut c| c.kill().is_ok())
            .unwrap_or(false)
    }

    /// The screen as a vector of rows; each row a vector of runs
    /// #(col text fg bg flags). Colours: -1 default, 0-255 indexed,
    /// 256 + 0xRRGGBB for true colour. Flags: 1 bold, 2 italic,
    /// 4 underline, 8 inverse.
    fn rows(&self) -> FFIValue {
        let p = self.0.parser.lock().unwrap();
        let screen = p.screen();
        let (nrows, ncols) = screen.size();
        let mut out = RVec::with_capacity(nrows as usize);
        for r in 0..nrows {
            let mut runs = RVec::new();
            let mut cur: Option<(usize, String, isize, isize, isize)> = None;
            for c in 0..ncols {
                let Some(cell) = screen.cell(r, c) else {
                    continue;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                let text = if cell.has_contents() {
                    cell.contents()
                } else {
                    " ".to_string()
                };
                let key = (color(cell.fgcolor()), color(cell.bgcolor()), flags(cell));
                match cur.as_mut() {
                    Some(run) if (run.2, run.3, run.4) == key => run.1.push_str(&text),
                    _ => {
                        if let Some(run) = cur.take() {
                            runs.push(run_value(run));
                        }
                        cur = Some((c as usize, text, key.0, key.1, key.2));
                    }
                }
            }
            if let Some(run) = cur.take() {
                runs.push(run_value(run));
            }
            out.push(FFIValue::Vector(runs));
        }
        FFIValue::Vector(out)
    }

    /// #(row col visible?)
    fn cursor(&self) -> FFIValue {
        let p = self.0.parser.lock().unwrap();
        let s = p.screen();
        let (r, c) = s.cursor_position();
        let visible = !s.hide_cursor() && s.scrollback() == 0;
        FFIValue::Vector(RVec::from(vec![
            FFIValue::IntV(r as isize),
            FFIValue::IntV(c as isize),
            FFIValue::BoolV(visible),
        ]))
    }

    fn text(&self) -> String {
        self.0.parser.lock().unwrap().screen().contents()
    }

    fn title(&self) -> String {
        self.0.parser.lock().unwrap().screen().title().to_string()
    }

    fn app_cursor(&self) -> bool {
        self.0.parser.lock().unwrap().screen().application_cursor()
    }

    fn bracketed_paste(&self) -> bool {
        self.0.parser.lock().unwrap().screen().bracketed_paste()
    }

    fn alternate_screen(&self) -> bool {
        self.0.parser.lock().unwrap().screen().alternate_screen()
    }

    /// 0 none, 1 press, 2 press+release, 3 button drag, 4 any motion.
    fn mouse_mode(&self) -> isize {
        use vt100::MouseProtocolMode::*;
        match self.0.parser.lock().unwrap().screen().mouse_protocol_mode() {
            None => 0,
            Press => 1,
            PressRelease => 2,
            ButtonMotion => 3,
            AnyMotion => 4,
        }
    }

    /// 0 default (X10), 1 utf8, 2 sgr.
    fn mouse_encoding(&self) -> isize {
        use vt100::MouseProtocolEncoding::*;
        match self
            .0
            .parser
            .lock()
            .unwrap()
            .screen()
            .mouse_protocol_encoding()
        {
            Default => 0,
            Utf8 => 1,
            Sgr => 2,
        }
    }

    /// Scroll the view back by `delta` lines (negative scrolls forward).
    /// Returns the new offset.
    fn scroll(&self, delta: isize) -> isize {
        let mut p = self.0.parser.lock().unwrap();
        let cur = p.screen().scrollback() as isize;
        let next = (cur + delta).max(0) as usize;
        p.set_scrollback(next);
        let now = p.screen().scrollback() as isize;
        if now != cur {
            bump(&self.0);
        }
        now
    }

    fn scrollback(&self) -> isize {
        self.0.parser.lock().unwrap().screen().scrollback() as isize
    }
}

fn run_value(run: (usize, String, isize, isize, isize)) -> FFIValue {
    FFIValue::Vector(RVec::from(vec![
        FFIValue::IntV(run.0 as isize),
        FFIValue::StringV(RString::from(run.1)),
        FFIValue::IntV(run.2),
        FFIValue::IntV(run.3),
        FFIValue::IntV(run.4),
    ]))
}

// Built into ph: registered in-process by configure_engine_impl, required as parhelion/term.

pub fn build_module() -> FFIModule {
    let mut module = FFIModule::new("parhelion/term");
    module
        .register_fn("term/spawn", Term::spawn)
        .register_fn("term/write", Term::write)
        .register_fn("term/resize", Term::resize)
        .register_fn("term/generation", Term::generation)
        .register_fn("term/wait-change", Term::wait_change)
        .register_fn("term/alive?", Term::is_alive)
        .register_fn("term/exit-code", Term::exit_code)
        .register_fn("term/kill", Term::kill)
        .register_fn("term/rows", Term::rows)
        .register_fn("term/cursor", Term::cursor)
        .register_fn("term/text", Term::text)
        .register_fn("term/title", Term::title)
        .register_fn("term/app-cursor?", Term::app_cursor)
        .register_fn("term/bracketed-paste?", Term::bracketed_paste)
        .register_fn("term/alternate-screen?", Term::alternate_screen)
        .register_fn("term/mouse-mode", Term::mouse_mode)
        .register_fn("term/mouse-encoding", Term::mouse_encoding)
        .register_fn("term/scroll", Term::scroll)
        .register_fn("term/scrollback", Term::scrollback)
        .register_fn("ipc/listen", ipc::Ipc::listen)
        .register_fn("ipc/path", ipc::Ipc::path)
        .register_fn("ipc/next", ipc::Ipc::next)
        .register_fn("ipc/reply", ipc::Ipc::reply)
        .register_fn("ipc/close", ipc::Ipc::close)
        .register_fn("text/find-unique", ipc::find_unique)
        .register_fn("text/count", ipc::count);
    module
}
