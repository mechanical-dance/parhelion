//! The three panels that are a program in a terminal: lazygit (F2), shells (F3) and the chat
//! (F5). Git and Chat hold one program; the Terminal holds as many as are opened. A program
//! starts when it is first drawn, runs on while hidden and ends with ph. When it exits, it goes,
//! and the panel closes with the last one. A command that left something to read stays until it
//! is dismissed.

mod agent;
mod input;
mod names;
mod screen;
mod session;

use std::{
    path::{Path, PathBuf},
    thread::JoinHandle,
};

use alacritty_terminal::{term::TermMode, vte::ansi::CursorShape};
use helix_core::Position;
use helix_view::{
    graphics::{CursorKind, Rect},
    input::{KeyEvent, MouseEvent, MouseEventKind},
    Editor,
};
use portable_pty::CommandBuilder;

use self::{
    screen::Colors,
    session::{Launch, Session},
};
use super::{
    look::Look,
    paint::{ink, mix, text, width, Paint},
    panel::{Open, Panel, Reply, Request, Side},
};
use crate::{compositor::Context, key};

/// The omp extension that gives the chat its tools.
const OMP_TOOLS: &str = include_str!("helix-tools.ts");
/// Lines the wheel moves.
const WHEEL: i32 = 3;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Git,
    Terminal,
    Chat,
}

/// One program and what is on its screen.
#[derive(Default)]
struct Program {
    /// What the title row calls it, in the Terminal.
    name: String,
    /// What `:term` was asked to run. Without it, the panel's own program.
    command: Option<String>,
    /// Where it starts, if not in the project's folder.
    dir: Option<PathBuf>,
    session: Option<Session>,
    /// Why it could not run.
    failed: Option<String>,
    /// A command that ended and left something to read.
    over: bool,
    /// It was last told that it has focus.
    focused: bool,
}

pub struct Terminal {
    kind: Kind,
    programs: Vec<Program>,
    /// The one showing: the one used last.
    current: usize,
    /// The last one is gone, and the panel has yet to hear of it.
    emptied: bool,
    /// Programs on their way out.
    closing: Vec<JoinHandle<()>>,
    /// Run this instead. Tests must not start the real programs.
    stand_in: Option<Vec<String>>,
    /// The colours lazygit was given, and the file they are in.
    theme: Option<(String, PathBuf)>,
    /// What the chat's tools talk to.
    socket: Option<agent::Socket>,
    /// A mouse button went down on the program and is still down.
    held: bool,
}

impl Terminal {
    pub fn new(kind: Kind) -> Self {
        Self {
            kind,
            programs: Vec::new(),
            current: 0,
            emptied: false,
            closing: Vec::new(),
            stand_in: cfg!(feature = "integration").then(|| vec!["/bin/cat".into()]),
            theme: None,
            socket: None,
            held: false,
        }
    }

    /// The panel with another program in it.
    #[cfg(feature = "integration")]
    pub fn running(kind: Kind, argv: &[&str]) -> Self {
        let mut panel = Self::new(kind);
        panel.stand_in = Some(argv.iter().map(|a| a.to_string()).collect());
        panel
    }

    fn program(&self) -> Option<&Program> {
        self.programs.get(self.current)
    }

    fn session(&self) -> Option<&Session> {
        self.program()?.session.as_ref()
    }

    fn over(&self) -> bool {
        self.program().is_some_and(|p| p.over)
    }

    /// One more, shown from now on.
    fn add(&mut self, command: Option<String>, dir: Option<PathBuf>) {
        let name = match self.kind {
            Kind::Terminal => {
                let dir = dir
                    .clone()
                    .unwrap_or_else(|| helix_loader::find_workspace().0);
                let name = names::of(command.as_deref(), &dir);
                names::free(name, |name| self.programs.iter().any(|p| p.name == name))
            }
            _ => String::new(),
        };
        self.programs.push(Program {
            name,
            command,
            dir,
            ..Program::default()
        });
        self.select(self.programs.len() - 1);
        self.emptied = false;
    }

    fn select(&mut self, at: usize) {
        if at < self.programs.len() && at != self.current {
            self.current = at;
            self.held = false;
        }
    }

    /// End one and forget it. If it was showing, the one after it shows.
    fn remove(&mut self, at: usize) {
        let program = self.programs.remove(at);
        // Ending it can take a moment, which the editor must not wait for.
        self.closing.retain(|thread| !thread.is_finished());
        self.closing
            .push(std::thread::spawn(move || drop(program.session)));
        if at == self.current {
            self.held = false;
        }
        if at < self.current || self.current == self.programs.len() {
            self.current = self.current.saturating_sub(1);
        }
        self.emptied = self.programs.is_empty();
        if self.emptied {
            self.socket = None;
        }
    }

    fn start(&mut self, size: (u16, u16), look: &Look, cx: &Context) {
        let program = &self.programs[self.current];
        let command = program.command.clone();
        let mut cwd = program
            .dir
            .clone()
            .unwrap_or_else(|| helix_loader::find_workspace().0);
        let redraw = helix_event::redraw_requester();
        if self.kind == Kind::Chat {
            cwd = chat_dir(cx.editor).unwrap_or(cwd);
            self.socket = agent::Socket::listen(
                &helix_loader::cache_dir().join("ipc"),
                helix_event::redraw_requester(),
            );
        }
        let socket = self.socket.as_ref().map(|s| s.path().to_owned());
        let launch: Launch = if let Some(line) = command {
            Box::new(move || run_line(&line))
        } else if let Some(argv) = self.stand_in.clone() {
            Box::new(move || {
                let mut command = CommandBuilder::new(&argv[0]);
                command.args(&argv[1..]);
                if let Some(socket) = socket {
                    command.env("HELIX_IDE_SOCKET", socket);
                }
                command
            })
        } else {
            match self.kind {
                Kind::Terminal => Box::new(CommandBuilder::new_default_prog),
                Kind::Git => {
                    let yaml = lazygit_theme(look);
                    let file = helix_loader::cache_dir()
                        .join(format!("lazygit-{}.yml", std::process::id()));
                    self.theme = Some((yaml.clone(), file.clone()));
                    Box::new(move || lazygit(&file, &yaml))
                }
                Kind::Chat => {
                    let cache = helix_loader::cache_dir();
                    Box::new(move || chat(&cache, socket.as_deref()))
                }
            }
        };
        let session = Session::start(launch, cwd, size, colors(look), redraw);
        self.programs[self.current].session = Some(session);
    }

    /// Keep lazygit in the theme's colours. It reads its config again when it gets focus.
    fn retheme(&mut self, look: &Look) {
        let session = self.programs.get(self.current);
        let session = session.and_then(|p| p.session.as_ref());
        let (Some((given, file)), Some(session)) = (&mut self.theme, session) else {
            return;
        };
        let yaml = lazygit_theme(look);
        if *given == yaml {
            return;
        }
        given.clone_from(&yaml);
        let file = file.clone();
        let tell = session
            .with_screen(|s| s.mode())
            .contains(TermMode::FOCUS_IN_OUT)
            .then(|| session.input());
        std::thread::spawn(move || {
            if std::fs::write(file, yaml).is_ok() {
                if let Some(input) = tell {
                    let _ = input.send(b"\x1b[O\x1b[I".to_vec());
                }
            }
        });
    }

    /// Tell the programs that ask which of them has focus.
    fn tell_focus(&mut self, focused: bool) {
        for (i, program) in self.programs.iter_mut().enumerate() {
            let now = focused && i == self.current;
            let Some(session) = &program.session else {
                continue;
            };
            if std::mem::replace(&mut program.focused, now) == now || program.over {
                continue;
            }
            if session
                .with_screen(|s| s.mode())
                .contains(TermMode::FOCUS_IN_OUT)
            {
                session.send(if now { *b"\x1b[I" } else { *b"\x1b[O" });
            }
        }
    }

    /// The modes of the program that is there to read what is typed.
    fn mode(&self) -> Option<TermMode> {
        if self.over() {
            return None;
        }
        Some(self.session()?.with_screen(|s| s.mode()))
    }

    /// Input goes to the newest lines, so the view goes there too.
    fn type_in(&self, bytes: Vec<u8>) {
        if let Some(session) = self.session() {
            session.with_screen(|s| s.scroll(0));
            session.send(bytes);
        }
    }

    fn scroll(&self, lines: i32) {
        if let Some(session) = self.session() {
            session.with_screen(|s| s.scroll(lines));
            helix_event::request_redraw();
        }
    }

    /// Keys on what an ended command left.
    fn read_key(&mut self, key: KeyEvent) -> Reply {
        let page = self
            .session()
            .map_or(1, |s| s.with_screen(|s| s.size().0.max(2) as i32 - 1));
        match key {
            key!(Esc) => return Reply::Editor,
            key!(Enter) => self.remove(self.current),
            key!(Up) | key!('k') => self.scroll(1),
            key!(Down) | key!('j') => self.scroll(-1),
            key!(PageUp) => self.scroll(page),
            key!(PageDown) => self.scroll(-page),
            _ => return Reply::Pass,
        }
        Reply::Done
    }
}

/// The program's screen inside the panel: a column of air on each side.
fn inset(area: Rect) -> Rect {
    if area.width > 8 {
        Rect::new(area.x + 1, area.y, area.width - 2, area.height)
    } else {
        area
    }
}

fn colors(look: &Look) -> Colors {
    Colors {
        text: look.text,
        background: look.base,
    }
}

impl Panel for Terminal {
    fn id(&self) -> &'static str {
        match self.kind {
            Kind::Git => "git",
            Kind::Terminal => "terminal",
            Kind::Chat => "chat",
        }
    }

    fn name(&self) -> &'static str {
        match self.kind {
            Kind::Git => "Git",
            Kind::Terminal => "Terminal",
            Kind::Chat => "Chat",
        }
    }

    fn key(&self) -> &'static str {
        match self.kind {
            Kind::Git => "F2",
            Kind::Terminal => "F3",
            Kind::Chat => "F5",
        }
    }

    fn side(&self) -> Side {
        match self.kind {
            Kind::Chat => Side::Right,
            _ => Side::Bottom,
        }
    }

    fn changes_files(&self) -> bool {
        true
    }

    fn request(&mut self) -> Option<Request> {
        let mut at = 0;
        while at < self.programs.len() {
            let program = &mut self.programs[at];
            let session = program.session.as_ref().filter(|_| !program.over);
            match session.and_then(Session::ended) {
                None => {}
                Some(Err(why)) => {
                    program.session = None;
                    program.failed = Some(why);
                    self.socket = None;
                    self.held = false;
                }
                // What a command said is worth more than a tidy panel: it stays.
                Some(Ok(code))
                    if program.command.is_some()
                        && session.is_some_and(|s| s.with_screen(|s| s.finish(code))) =>
                {
                    program.over = true;
                }
                Some(Ok(code)) => {
                    self.remove(at);
                    // The login shell's word for "there is no such command".
                    if code == 127 && self.kind == Kind::Chat {
                        self.emptied = false;
                        return Some(Request::Run(Box::new(|frame, cx| {
                            cx.editor.set_error("omp was not found");
                            frame.close("chat");
                        })));
                    }
                    continue;
                }
            }
            at += 1;
        }
        if std::mem::take(&mut self.emptied) {
            return Some(Request::Close);
        }
        let requests = self.socket.as_ref()?.take();
        (!requests.is_empty()).then(|| {
            Request::Run(Box::new(move |frame, cx| {
                for request in requests {
                    request.answer(frame, cx);
                }
            }))
        })
    }

    fn tabs(&self) -> Option<(Vec<&str>, usize)> {
        let names = self.programs.iter().map(|p| p.name.as_str());
        (self.programs.len() > 1).then(|| (names.collect(), self.current))
    }

    fn select_tab(&mut self, at: usize) {
        self.select(at);
    }

    fn open(&mut self, what: Open) {
        match what {
            Open::Shell(dir) => self.add(None, dir),
            Open::Command(line) => self.add(Some(line), None),
        }
    }

    fn command(&mut self, name: &str, editor: &mut Editor) {
        let n = self.programs.len();
        match name {
            "close" if n == 0 => editor.set_status("No terminal is open"),
            // Going to the next one has just opened the panel, which starts the first.
            _ if n == 0 => {}
            "next" => self.select((self.current + 1) % n),
            "previous" => self.select((self.current + n - 1) % n),
            "close" => self.remove(self.current),
            _ => {}
        }
    }

    fn draw(&mut self, area: Rect, focused: bool, p: &mut Paint, cx: &mut Context) {
        let inner = inset(area);
        if inner.area() == 0 {
            return;
        }
        let size = (inner.height, inner.width);
        if self.programs.is_empty() {
            self.add(None, None);
        }
        if self
            .program()
            .is_some_and(|p| p.session.is_none() && p.failed.is_none())
        {
            self.start(size, &p.look, cx);
        }
        if let Some(why) = self.program().and_then(|p| p.failed.as_ref()) {
            let quiet = text(p.look.faint, false);
            p.put(inner.x, inner.y, inner.right(), why, quiet);
            let again = "enter try again";
            p.put(inner.x, inner.y + 1, inner.right(), again, quiet);
        }
        self.retheme(&p.look);
        if let Some(session) = self.session() {
            session.resize(size.0, size.1);
        }
        self.tell_focus(focused);
        let Some(session) = self.session() else {
            return;
        };
        session.set_colors(colors(&p.look));
        session.showing();
        let look = p.look;
        let scrolled = session.with_screen(|screen| {
            screen.flush_overdue();
            screen.draw(inner, p, look.text);
            screen.scrolled()
        });
        if scrolled > 0 {
            let label = format!(" ↑{scrolled} ");
            let style = text(look.dim, false).bg(ink(mix(look.base, look.bar, 0.7)));
            let x = inner.right().saturating_sub(width(&label));
            p.put(x, inner.y, inner.right(), &label, style);
        }
    }

    fn key_event(&mut self, key: KeyEvent, _: &mut Context) -> Reply {
        if self.over() {
            return self.read_key(key);
        }
        let Some(mode) = self.mode() else {
            return match key {
                key!(Esc) => Reply::Editor,
                key!(Enter) => {
                    if let Some(program) = self.programs.get_mut(self.current) {
                        program.failed = None;
                    }
                    Reply::Done
                }
                _ => Reply::Done,
            };
        };
        if let Some(bytes) = input::key(key, mode) {
            self.type_in(bytes);
        }
        Reply::Done
    }

    fn paste(&mut self, pasted: &str, _: &mut Context) {
        if let Some(mode) = self.mode() {
            self.type_in(input::paste(pasted, mode));
        }
    }

    fn mouse_event(&mut self, event: &MouseEvent, area: Rect, _: &mut Context) -> Reply {
        let inner = inset(area);
        if inner.area() == 0 {
            return Reply::Done;
        }
        if self.over() {
            match event.kind {
                MouseEventKind::ScrollUp => self.scroll(WHEEL),
                MouseEventKind::ScrollDown => self.scroll(-WHEEL),
                MouseEventKind::Moved => return Reply::Pass,
                _ => {}
            }
            return Reply::Done;
        }
        let Some(mode) = self.mode() else {
            return Reply::Done;
        };
        // A drag that leaves the panel goes on at its edge.
        let column = event.column.clamp(inner.x, inner.right() - 1) - inner.x;
        let row = event.row.clamp(inner.y, inner.bottom() - 1) - inner.y;
        match event.kind {
            MouseEventKind::Down(_) => self.held = true,
            // A press on the title row never reached the program.
            MouseEventKind::Drag(_) | MouseEventKind::Up(_) if !self.held => return Reply::Done,
            MouseEventKind::Up(_) => self.held = false,
            _ => {}
        }
        let Some(session) = self.session() else {
            return Reply::Done;
        };
        if let Some(bytes) = input::mouse(event, column, row, mode) {
            session.send(bytes);
            return Reply::Done;
        }
        let up = match event.kind {
            MouseEventKind::ScrollUp => true,
            MouseEventKind::ScrollDown => false,
            MouseEventKind::Moved => return Reply::Pass,
            _ => return Reply::Done,
        };
        if mode.intersects(TermMode::MOUSE_MODE) {
            return Reply::Done;
        }
        // A pager has no history of ours to show; it gets arrows, as terminals send them.
        if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            let arrow = match (mode.contains(TermMode::APP_CURSOR), up) {
                (true, true) => "\x1bOA",
                (true, false) => "\x1bOB",
                (false, true) => "\x1b[A",
                (false, false) => "\x1b[B",
            };
            session.send(arrow.repeat(WHEEL as usize));
        } else {
            session.with_screen(|s| s.scroll(if up { WHEEL } else { -WHEEL }));
        }
        Reply::Done
    }

    fn cursor(&self, area: Rect) -> (Option<Position>, CursorKind) {
        let inner = inset(area);
        let cursor = self
            .session()
            .and_then(|s| s.with_screen(|screen| screen.cursor()));
        match cursor {
            Some((row, column, shape)) if row < inner.height && column < inner.width => (
                Some(Position::new(
                    (inner.y + row) as usize,
                    (inner.x + column) as usize,
                )),
                match shape {
                    CursorShape::Beam => CursorKind::Bar,
                    CursorShape::Underline => CursorKind::Underline,
                    _ => CursorKind::Block,
                },
            ),
            _ => (None, CursorKind::Hidden),
        }
    }

    fn hints(&self) -> &'static str {
        match self.kind {
            Kind::Git => "every key goes to lazygit  ⌘⇧[ ] move on",
            Kind::Terminal if self.over() => "enter close  ↑↓ scroll  ⌘⇧[ ] move on",
            Kind::Terminal => "every key goes to the shell  ⌘⇧[ ] move on",
            Kind::Chat => "enter send  shift+enter new line  ⌘⇧[ ] move on",
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        // All at once: one that ignores the hangup takes a moment to be made to end.
        while !self.programs.is_empty() {
            self.remove(0);
        }
        for thread in self.closing.drain(..) {
            let _ = thread.join();
        }
        // The programs have ended, so lazygit's config file can go.
        if let Some((_, file)) = &self.theme {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// What `:term` was given, through a login shell so it finds what the user's PATH finds.
fn run_line(line: &str) -> CommandBuilder {
    // Tests must not read the user's profile.
    let (shell, flags) = if cfg!(feature = "integration") {
        ("/bin/sh".into(), "-c")
    } else {
        (user_shell(), "-lc")
    };
    let mut command = CommandBuilder::new(shell);
    command.args([flags, line]);
    command
}

fn user_shell() -> String {
    std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into())
}

/// The nearest directory at or above the file being edited that holds `.git` or `.helix`.
fn chat_dir(editor: &Editor) -> Option<PathBuf> {
    let view = editor.tree.try_get(editor.tree.focus)?;
    let file = editor.document(view.doc)?.path()?;
    file.ancestors()
        .skip(1)
        .find(|dir| dir.join(".git").exists() || dir.join(".helix").exists())
        .map(Path::to_path_buf)
}

/// omp, through a login shell so it finds what the user's PATH finds, with the editor tools.
fn chat(cache: &Path, socket: Option<&Path>) -> CommandBuilder {
    let mut command = CommandBuilder::new(user_shell());
    let tools = cache.join("helix-tools.ts");
    // Every ph shares this file, and a chat elsewhere may be reading it.
    let written = if std::fs::read(&tools).is_ok_and(|now| now == OMP_TOOLS.as_bytes()) {
        Ok(())
    } else {
        std::fs::create_dir_all(cache).and_then(|()| std::fs::write(&tools, OMP_TOOLS))
    };
    match socket {
        Some(socket) if written.is_ok() => {
            command.env("HELIX_IDE_SOCKET", socket);
            command.env("PH_OMP_TOOLS", &tools);
            command.args(["-lc", "exec omp -e \"$PH_OMP_TOOLS\""]);
        }
        _ => command.args(["-lc", "exec omp"]),
    }
    command
}

/// lazygit with the user's own config, and our colours on top in a file of their own.
fn lazygit(file: &Path, theme: &str) -> CommandBuilder {
    let mut configs: Vec<String> = match std::env::var("LG_CONFIG_FILE") {
        Ok(set) if !set.is_empty() => set.split(',').map(Into::into).collect(),
        _ => std::process::Command::new("lazygit")
            .arg("--print-config-dir")
            .output()
            .ok()
            .map(|out| {
                Path::new(String::from_utf8_lossy(&out.stdout).trim_end()).join("config.yml")
            })
            .filter(|path| path.is_file())
            .map(|path| path.to_string_lossy().into_owned())
            .into_iter()
            .collect(),
    };
    let written = file
        .parent()
        .map_or(Ok(()), |dir| {
            remove_stale(dir);
            std::fs::create_dir_all(dir)
        })
        .and_then(|()| std::fs::write(file, theme));
    let mut command = CommandBuilder::new("lazygit");
    if written.is_ok() {
        configs.push(file.to_string_lossy().into_owned());
        command.env("LG_CONFIG_FILE", configs.join(","));
    }
    command
}

/// Colour files left by a ph that did not leave in good order.
fn remove_stale(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let pid = name
            .to_str()
            .and_then(|n| n.strip_prefix("lazygit-")?.strip_suffix(".yml"))
            .and_then(|pid| pid.parse::<i32>().ok());
        // SAFETY: signal 0 sends nothing; it only asks whether the process is there.
        if pid.is_some_and(|pid| pid > 0 && unsafe { libc::kill(pid, 0) } != 0) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// lazygit's colours, from the theme's.
fn lazygit_theme(look: &Look) -> String {
    let hex = |c| {
        let helix_view::graphics::Color::Rgb(r, g, b) = ink(c) else {
            unreachable!("ink is always RGB");
        };
        format!("'#{r:02x}{g:02x}{b:02x}'")
    };
    let chosen = hex(mix(look.base, look.accent, 0.18));
    let marked = hex(mix(look.base, look.mine, 0.3));
    format!(
        "gui:
  theme:
    activeBorderColor: [{accent}, bold]
    inactiveBorderColor: [{edge}]
    searchingActiveBorderColor: [{warn}, bold]
    optionsTextColor: [{soft}]
    selectedLineBgColor: [{chosen}]
    inactiveViewSelectedLineBgColor: [bold]
    cherryPickedCommitFgColor: [{text}]
    cherryPickedCommitBgColor: [{marked}]
    markedBaseCommitFgColor: [{text}]
    markedBaseCommitBgColor: [{marked}]
    unstagedChangesColor: [{error}]
    defaultFgColor: [{text}]
",
        accent = hex(look.accent),
        edge = hex(look.edge),
        warn = hex(look.warn),
        soft = hex(look.soft),
        error = hex(look.error),
        text = hex(look.text),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_of_a_ph_that_is_gone_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let mut gone = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        gone.wait().unwrap();
        let stale = format!("lazygit-{}.yml", gone.id());
        let ours = format!("lazygit-{}.yml", std::process::id());
        let others = [
            "lazygit-.yml",
            "lazygit-x.yml",
            "lazygit-0.yml",
            "config.yml",
        ];
        for name in others.into_iter().chain([stale.as_str(), ours.as_str()]) {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        remove_stale(dir.path());
        assert!(!dir.path().join(stale).exists());
        assert!(dir.path().join(ours).exists());
        assert!(others.iter().all(|name| dir.path().join(name).exists()));
    }
}
