//! The three panels that are a program in a terminal: lazygit (F2), a shell (F3) and the chat
//! (F5). A program starts when its panel is first drawn, runs on while the panel is hidden and
//! ends with ph. When it exits, the panel closes.

mod agent;
mod input;
mod screen;
mod session;

use std::path::{Path, PathBuf};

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
    panel::{Panel, Reply, Request, Side},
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

pub struct Terminal {
    kind: Kind,
    session: Option<Session>,
    /// Why the program could not run.
    failed: Option<String>,
    /// Run this instead. Tests must not start the real programs.
    stand_in: Option<Vec<String>>,
    /// The colours lazygit was given, and the file they are in.
    theme: Option<(String, PathBuf)>,
    /// What the chat's tools talk to.
    socket: Option<agent::Socket>,
    focused: bool,
    /// A mouse button went down on the program and is still down.
    held: bool,
}

impl Terminal {
    pub fn new(kind: Kind) -> Self {
        Self {
            kind,
            session: None,
            failed: None,
            stand_in: cfg!(feature = "integration").then(|| vec!["/bin/cat".into()]),
            theme: None,
            socket: None,
            focused: false,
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

    fn start(&mut self, size: (u16, u16), look: &Look, cx: &Context) {
        let mut cwd = helix_loader::find_workspace().0;
        let redraw = helix_event::redraw_requester();
        if self.kind == Kind::Chat {
            cwd = chat_dir(cx.editor).unwrap_or(cwd);
            self.socket = agent::Socket::listen(
                &helix_loader::cache_dir().join("ipc"),
                helix_event::redraw_requester(),
            );
        }
        let socket = self.socket.as_ref().map(|s| s.path().to_owned());
        let launch: Launch = if let Some(argv) = self.stand_in.clone() {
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
        self.session = Some(Session::start(launch, cwd, size, colors(look), redraw));
    }

    /// Keep lazygit in the theme's colours. It reads its config again when it gets focus.
    fn retheme(&mut self, look: &Look) {
        let (Some((given, file)), Some(session)) = (&mut self.theme, &self.session) else {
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

    fn mode(&self) -> Option<TermMode> {
        Some(self.session.as_ref()?.with_screen(|s| s.mode()))
    }

    /// Input goes to the newest lines, so the view goes there too.
    fn type_in(&self, bytes: Vec<u8>) {
        if let Some(session) = &self.session {
            session.with_screen(|s| s.scroll(0));
            session.send(bytes);
        }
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

    fn first_size(&self, screen: Rect) -> u16 {
        match self.kind {
            // lazygit's lists need the room.
            Kind::Git => (u32::from(screen.height) * 38 / 100) as u16,
            Kind::Terminal => 8,
            Kind::Chat => 44,
        }
    }

    fn least_height(&self) -> u16 {
        match self.kind {
            // lazygit draws nothing but a complaint in less than nine rows.
            Kind::Git => 10,
            _ => 0,
        }
    }

    fn changes_files(&self) -> bool {
        true
    }

    fn request(&mut self) -> Option<Request> {
        if let Some(end) = self.session.as_ref().and_then(Session::ended) {
            self.session = None;
            self.socket = None;
            self.held = false;
            return match end {
                // The login shell's word for "there is no such command".
                Ok(127) if self.kind == Kind::Chat => Some(Request::Run(Box::new(|frame, cx| {
                    cx.editor.set_error("omp was not found");
                    frame.close("chat");
                }))),
                Ok(_) => Some(Request::Close),
                Err(why) => {
                    self.failed = Some(why);
                    None
                }
            };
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

    fn draw(&mut self, area: Rect, focused: bool, p: &mut Paint, cx: &mut Context) {
        let inner = inset(area);
        if inner.area() == 0 {
            return;
        }
        let size = (inner.height, inner.width);
        if self.session.is_none() && self.failed.is_none() {
            self.start(size, &p.look, cx);
        }
        if let Some(why) = &self.failed {
            let quiet = text(p.look.faint, false);
            p.put(inner.x, inner.y, inner.right(), why, quiet);
            let again = "enter try again";
            p.put(inner.x, inner.y + 1, inner.right(), again, quiet);
        }
        self.retheme(&p.look);
        let gained = std::mem::replace(&mut self.focused, focused) != focused;
        let Some(session) = &self.session else { return };
        session.resize(size.0, size.1);
        session.set_colors(colors(&p.look));
        session.showing();
        let look = p.look;
        let scrolled = session.with_screen(|screen| {
            screen.flush_overdue();
            screen.draw(inner, p, look.text);
            screen.scrolled()
        });
        if gained
            && session
                .with_screen(|s| s.mode())
                .contains(TermMode::FOCUS_IN_OUT)
        {
            session.send(if focused { *b"\x1b[I" } else { *b"\x1b[O" });
        }
        if scrolled > 0 {
            let label = format!(" ↑{scrolled} ");
            let style = text(look.dim, false).bg(ink(mix(look.base, look.bar, 0.7)));
            let x = inner.right().saturating_sub(width(&label));
            p.put(x, inner.y, inner.right(), &label, style);
        }
    }

    fn key_event(&mut self, key: KeyEvent, _: &mut Context) -> Reply {
        let Some(mode) = self.mode() else {
            return match key {
                key!(Esc) => Reply::Editor,
                key!(Enter) => {
                    self.failed = None;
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
        let Some(mode) = self.mode() else {
            return Reply::Done;
        };
        let Some(session) = &self.session else {
            return Reply::Done;
        };
        if inner.area() == 0 {
            return Reply::Done;
        }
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
            .session
            .as_ref()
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
            Kind::Terminal => "every key goes to the shell  ⌘⇧[ ] move on",
            Kind::Chat => "enter send  shift+enter new line  ⌘⇧[ ] move on",
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        // End the program before its config file goes.
        self.session = None;
        if let Some((_, file)) = &self.theme {
            let _ = std::fs::remove_file(file);
        }
    }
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
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let mut command = CommandBuilder::new(shell);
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
