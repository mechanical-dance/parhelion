//! One program in a pseudo terminal. It is started, read, written and waited for on threads of
//! its own, and everything it started is told to end when the session is dropped.

use std::{
    io::{Read, Write},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{channel, Receiver, Sender},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};

use super::screen::{Answers, Colors, Screen};

/// How long a program gets to end by itself before it is made to.
const GRACE: Duration = Duration::from_millis(800);
/// How long what it printed last gets to arrive, when something else still holds the pty.
const DRAIN: Duration = Duration::from_millis(300);

/// What to run. Building it may touch the disk, so that happens on the session's own thread.
pub type Launch = Box<dyn FnOnce() -> CommandBuilder + Send>;

#[derive(Default)]
struct Process {
    /// The program, which leads its own process group.
    pid: Option<i32>,
    master: Option<Box<dyn MasterPty + Send>>,
    /// The session was dropped before the program could start.
    dropped: bool,
}

struct Shared {
    screen: Mutex<Screen>,
    process: Mutex<Process>,
    /// New output that has not been drawn.
    fresh: AtomicBool,
    /// Its exit code, or why it never ran, and since when.
    end: Mutex<Option<(Result<u32, String>, Instant)>>,
    ended: AtomicBool,
    /// Everything it wrote has been read.
    drained: AtomicBool,
}

impl Shared {
    fn end(&self, how: Result<u32, String>) {
        *self.end.lock().unwrap() = Some((how, Instant::now()));
        self.ended.store(true, Ordering::SeqCst);
    }
}

pub struct Session {
    shared: Arc<Shared>,
    input: Sender<Vec<u8>>,
    colors: Arc<Mutex<Colors>>,
}

impl Session {
    /// `redraw` is called from other threads when there is something new to show.
    pub fn start(
        launch: Launch,
        cwd: PathBuf,
        (rows, columns): (u16, u16),
        colors: Colors,
        redraw: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let (input, outgoing) = channel();
        let colors = Arc::new(Mutex::new(colors));
        let answers = Answers {
            input: input.clone(),
            colors: colors.clone(),
        };
        let shared = Arc::new(Shared {
            screen: Mutex::new(Screen::new(rows, columns, answers)),
            process: Mutex::default(),
            fresh: AtomicBool::new(false),
            end: Mutex::new(None),
            ended: AtomicBool::new(false),
            drained: AtomicBool::new(false),
        });
        let thread = shared.clone();
        let redraw = Arc::new(redraw);
        std::thread::spawn(move || {
            let failed = Arc::downgrade(&thread);
            if let Err(err) = run(thread, launch, cwd, outgoing, redraw.clone()) {
                if let Some(shared) = failed.upgrade() {
                    shared.end(Err(format!("{err:#}")));
                    redraw();
                }
            }
        });
        Self {
            shared,
            input,
            colors,
        }
    }

    pub fn send(&self, bytes: impl Into<Vec<u8>>) {
        let _ = self.input.send(bytes.into());
    }

    /// For writing to the program from another thread.
    pub fn input(&self) -> Sender<Vec<u8>> {
        self.input.clone()
    }

    pub fn set_colors(&self, colors: Colors) {
        *self.colors.lock().unwrap() = colors;
    }

    pub fn with_screen<T>(&self, f: impl FnOnce(&mut Screen) -> T) -> T {
        f(&mut self.shared.screen.lock().unwrap())
    }

    /// Note that what there is now is about to be shown.
    pub fn showing(&self) {
        self.shared.fresh.store(false, Ordering::SeqCst);
    }

    pub fn resize(&self, rows: u16, columns: u16) {
        let (rows, columns) = (rows.max(1), columns.max(2));
        let changed = self.with_screen(|s| {
            let changed = s.size() != (rows, columns);
            if changed {
                s.resize(rows, columns);
            }
            changed
        });
        if changed {
            if let Some(master) = &self.shared.process.lock().unwrap().master {
                let _ = master.resize(pty_size(rows, columns));
            }
        }
    }

    /// The exit code, or why it never ran. `None` while it runs, and until what it wrote last is
    /// on its screen.
    pub fn ended(&self) -> Option<Result<u32, String>> {
        let end = self.shared.end.lock().unwrap();
        let (how, since) = end.as_ref()?;
        let read =
            how.is_err() || self.shared.drained.load(Ordering::SeqCst) || since.elapsed() >= DRAIN;
        read.then(|| how.clone())
    }

    pub fn pid(&self) -> Option<i32> {
        self.shared.process.lock().unwrap().pid
    }

    /// The folder the program is in now.
    pub fn dir(&self) -> Option<PathBuf> {
        if self.shared.ended.load(Ordering::SeqCst) {
            return None;
        }
        dir_of(self.pid()?).filter(|dir| dir.is_dir())
    }
}

#[cfg(target_os = "macos")]
fn dir_of(pid: i32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>();
    // SAFETY: plain numbers and bytes, for which zero is a value like any other.
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    // SAFETY: the system writes at most `size` bytes to `info`, which has that many.
    let written = unsafe {
        let info = (&mut info as *mut libc::proc_vnodepathinfo).cast();
        libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, info, size as i32)
    };
    if written as usize != size {
        return None;
    }
    let path = info.pvi_cdir.vip_path.as_flattened();
    let path: Vec<u8> = path
        .iter()
        .map(|&c| c as u8)
        .take_while(|&c| c != 0)
        .collect();
    (!path.is_empty()).then(|| std::ffi::OsStr::from_bytes(&path).into())
}

#[cfg(not(target_os = "macos"))]
fn dir_of(pid: i32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

impl Drop for Session {
    fn drop(&mut self) {
        let (pid, master) = {
            let mut process = self.shared.process.lock().unwrap();
            process.dropped = true;
            (process.pid, process.master.take())
        };
        let Some(pid) = pid else { return };
        if self.shared.ended.load(Ordering::SeqCst) {
            return;
        }
        // Hang up, as closing a terminal does: on the program, on what runs in front, and on
        // everything that came from it, which may sit in process groups of its own.
        let front = master.as_ref().and_then(|m| m.process_group_leader());
        let mut all = descendants(pid);
        all.push(pid);
        let signal = |signal| {
            for group in [Some(pid), front].into_iter().flatten() {
                // SAFETY: plain system calls; a process that is gone only makes them fail.
                unsafe { libc::killpg(group, signal) };
            }
        };
        signal(libc::SIGHUP);
        for &p in &all {
            unsafe { libc::kill(p, libc::SIGHUP) };
        }
        drop(master);
        let until = Instant::now() + GRACE;
        while !self.shared.ended.load(Ordering::SeqCst) {
            if Instant::now() > until {
                signal(libc::SIGKILL);
                unsafe { libc::kill(pid, libc::SIGKILL) };
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Every process that came from `root`.
fn descendants(root: i32) -> Vec<i32> {
    let Ok(out) = std::process::Command::new("ps")
        .args(["-axo", "pid=,ppid="])
        .output()
    else {
        return Vec::new();
    };
    let pairs: Vec<(i32, i32)> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            Some((words.next()?.parse().ok()?, words.next()?.parse().ok()?))
        })
        .collect();
    let mut found = vec![root];
    let mut next = 0;
    while next < found.len() {
        let parent = found[next];
        found.extend(pairs.iter().filter(|p| p.1 == parent).map(|p| p.0));
        next += 1;
    }
    found.split_off(1)
}

fn pty_size(rows: u16, cols: u16) -> PtySize {
    PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// Start the program, then write to it until the session is dropped.
fn run(
    shared: Arc<Shared>,
    launch: Launch,
    cwd: PathBuf,
    outgoing: Receiver<Vec<u8>>,
    redraw: Arc<impl Fn() + Send + Sync + 'static>,
) -> anyhow::Result<()> {
    let mut command = launch();
    command.cwd(cwd);
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    command.env("HELIX_TERM", "1");

    let (rows, columns) = shared.screen.lock().unwrap().size();
    let pair = native_pty_system().openpty(pty_size(rows, columns))?;
    let mut reader = pair.master.try_clone_reader()?;
    let mut writer = pair.master.take_writer()?;
    let mut child = {
        let mut process = shared.process.lock().unwrap();
        if process.dropped {
            return Ok(());
        }
        let child = pair.slave.spawn_command(command)?;
        process.pid = child.process_id().map(|pid| pid as i32);
        // The panel may have been resized while the program was being prepared.
        let (rows, columns) = shared.screen.lock().unwrap().size();
        let _ = pair.master.resize(pty_size(rows, columns));
        process.master = Some(pair.master);
        child
    };
    drop(pair.slave);

    let read = shared.clone();
    let wake = redraw.clone();
    std::thread::spawn(move || {
        let mut buffer = [0; 16 * 1024];
        while let Ok(n @ 1..) = reader.read(&mut buffer) {
            let holding = {
                let mut screen = read.screen.lock().unwrap();
                screen.process(&buffer[..n]);
                screen.holding_back()
            };
            // Once until it is drawn, so a hidden panel costs nothing.
            if !holding && !read.fresh.swap(true, Ordering::SeqCst) {
                wake();
            }
        }
        read.drained.store(true, Ordering::SeqCst);
        wake();
    });
    // Waited for apart from reading: something left in the background can hold the pty open.
    let wait = shared.clone();
    std::thread::spawn(move || {
        let code = child.wait().map(|status| status.exit_code());
        wait.end(code.map_err(|err| err.to_string()));
        redraw();
        if !wait.drained.load(Ordering::SeqCst) {
            std::thread::sleep(DRAIN);
            redraw();
        }
    });

    // The screen can write to the program as well. Holding on to it here would keep the channel
    // open, and this thread, the scrollback and the pty with it, for as long as ph runs.
    drop(shared);
    // Its own thread too: a program that reads slowly must not hold up the editor.
    while let Ok(bytes) = outgoing.recv() {
        if writer
            .write_all(&bytes)
            .and_then(|()| writer.flush())
            .is_err()
        {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str) -> Session {
        let mut command = CommandBuilder::new("/bin/sh");
        command.args(["-c", script]);
        Session::start(
            Box::new(move || command),
            std::env::temp_dir(),
            (10, 40),
            Colors::default(),
            || {},
        )
    }

    fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
        let until = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < until, "waited for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn shows(s: &Session, text: &str) -> bool {
        s.with_screen(|screen| screen.text().contains(text))
    }

    fn alive(pid: i32) -> bool {
        unsafe { libc::kill(pid, 0) == 0 }
    }

    #[test]
    fn a_program_reads_writes_resizes_and_ends() {
        let s = sh("stty size; read line; echo got $line; read go; stty size; exit 3");
        wait_for("the size", || shows(&s, "10 40"));
        s.send(*b"hello\r");
        wait_for("the answer", || shows(&s, "got hello"));
        s.resize(20, 70);
        s.send(*b"\r");
        wait_for("the new size", || shows(&s, "20 70"));
        wait_for("the end", || s.ended().is_some());
        assert_eq!(s.ended(), Some(Ok(3)));
    }

    #[test]
    fn something_that_cannot_run_says_why() {
        let s = Session::start(
            Box::new(|| CommandBuilder::new("/no/such/program")),
            std::env::temp_dir(),
            (10, 40),
            Colors::default(),
            || {},
        );
        wait_for("the error", || s.ended().is_some());
        assert!(s.ended().unwrap().is_err());
    }

    /// Also what runs in a process group of its own, as a shell's jobs do.
    #[test]
    fn dropping_leaves_nothing_running() {
        let s = sh("set -m; sleep 30 & echo job $!; sleep 30");
        wait_for("the job", || shows(&s, "job "));
        let job: i32 = s.with_screen(|screen| {
            let text = screen.text();
            let line = text.lines().find_map(|l| l.strip_prefix("job "));
            line.unwrap().parse().unwrap()
        });
        let pid = s.pid().unwrap();
        assert!(alive(pid) && alive(job));
        drop(s);
        wait_for("both to end", || !alive(pid) && !alive(job));
    }

    #[test]
    fn an_ended_program_leaves_nothing_behind() {
        let s = sh("echo done");
        wait_for("the end", || s.ended().is_some());
        let shared = Arc::downgrade(&s.shared);
        drop(s);
        wait_for("its screen to go", || shared.upgrade().is_none());
    }

    #[test]
    fn a_program_that_ignores_the_hangup_is_killed() {
        let s = sh("trap '' HUP; echo ready; while :; do sleep 1; done");
        wait_for("the trap", || shows(&s, "ready"));
        let pid = s.pid().unwrap();
        drop(s);
        wait_for("the end", || !alive(pid));
    }
}
