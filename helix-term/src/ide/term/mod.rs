//! The three panels that are a program in a terminal: lazygit (F2), shells (F3) and the chat
//! (F5). Git and Chat hold one program; the Terminal holds as many as are opened, in tabs that can
//! be split. A program starts when it is first drawn, runs on while hidden and ends with ph. When it exits, it goes,
//! and the panel closes with the last one. A command that left something to read stays until it
//! is dismissed.

pub(crate) mod agent;
mod input;
mod names;
mod screen;
mod session;
mod split;

use std::{
    path::{Path, PathBuf},
    thread::JoinHandle,
};

use alacritty_terminal::{term::TermMode, vte::ansi::CursorShape};
use helix_core::Position;
use helix_view::{
    graphics::{CursorKind, Rect},
    input::{KeyEvent, MouseButton, MouseEvent, MouseEventKind},
    keyboard::{KeyCode, KeyModifiers},
    Editor,
};
use portable_pty::CommandBuilder;

use self::{
    screen::Colors,
    session::{Launch, Session},
    split::{Between, Layout, Places},
};
use super::{
    look::Look,
    paint::{has, ink, mix, text, width, Paint},
    panel::{Open, Panel, Reply, Request, Side},
};
use crate::{compositor::Context, key};

/// The omp extension that gives the chat its tools.
const OMP_TOOLS: &str = include_str!("ph-tools.ts");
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
    id: u32,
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

/// Programs that show together.
struct Tab {
    /// What the title row calls it, in the Terminal.
    name: String,
    /// The program it is named after.
    named: u32,
    layout: Layout,
    /// The one used last, which gets the keys.
    current: u32,
}

pub struct Terminal {
    kind: Kind,
    programs: Vec<Program>,
    tabs: Vec<Tab>,
    /// The tab showing.
    tab: usize,
    /// For the next program.
    next_id: u32,
    /// Where the panel was last drawn.
    area: Rect,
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
    /// The chat had to start without its tools.
    toolless: bool,
    /// Text typed before the program was there; sent once it is.
    pending: Vec<u8>,
    /// What omp is doing, read from the status file.
    status: Option<String>,
    /// The raw state word of the last frame, for detecting working -> idle.
    last_state: Option<String>,
    /// A mouse button went down on the program and is still down.
    held: bool,
    /// The line between two programs that the mouse has hold of.
    dragged: Option<Between>,
}

impl Terminal {
    pub fn new(kind: Kind) -> Self {
        Self {
            kind,
            programs: Vec::new(),
            tabs: Vec::new(),
            tab: 0,
            next_id: 0,
            area: Rect::default(),
            emptied: false,
            closing: Vec::new(),
            stand_in: cfg!(feature = "integration").then(|| vec!["/bin/cat".into()]),
            theme: None,
            socket: None,
            toolless: false,
            pending: Vec::new(),
            status: None,
            last_state: None,
            held: false,
            dragged: None,
        }
    }

    /// The panel with another program in it.
    #[cfg(feature = "integration")]
    pub fn running(kind: Kind, argv: &[&str]) -> Self {
        let mut panel = Self::new(kind);
        panel.stand_in = Some(argv.iter().map(|a| a.to_string()).collect());
        panel
    }

    fn index(&self, id: u32) -> Option<usize> {
        self.programs.iter().position(|p| p.id == id)
    }

    /// The program that gets the keys.
    fn current(&self) -> Option<usize> {
        self.index(self.tabs.get(self.tab)?.current)
    }

    fn program(&self) -> Option<&Program> {
        self.programs.get(self.current()?)
    }

    /// Where the programs of this tab are, and the lines between them.
    fn places(&self, area: Rect) -> Places {
        self.tabs
            .get(self.tab)
            .map(|tab| tab.layout.places(area, tab.current))
            .unwrap_or_default()
    }

    /// The part of the panel that belongs to the current program.
    fn place(&self, area: Rect) -> Rect {
        let current = self.tabs.get(self.tab).map(|tab| tab.current);
        let places = self.places(area).terminals;
        let place = places.iter().find(|(id, _)| Some(*id) == current);
        place.map_or(area, |(_, place)| *place)
    }

    fn session(&self) -> Option<&Session> {
        self.program()?.session.as_ref()
    }

    fn over(&self) -> bool {
        self.program().is_some_and(|p| p.over)
    }

    fn new_program(&mut self, command: Option<String>, dir: Option<PathBuf>) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        self.programs.push(Program {
            id,
            command,
            dir,
            ..Program::default()
        });
        self.emptied = false;
        id
    }

    /// What to call a tab after one of its programs.
    fn name(&self, program: &Program) -> String {
        if self.kind != Kind::Terminal {
            return String::new();
        }
        let dir = program.dir.clone();
        let dir = dir.unwrap_or_else(|| helix_loader::find_workspace().0);
        let name = names::of(program.command.as_deref(), &dir);
        names::free(name, |name| self.tabs.iter().any(|t| t.name == name))
    }

    /// One more, in a tab of its own, shown from now on.
    fn add(&mut self, command: Option<String>, dir: Option<PathBuf>) {
        let id = self.new_program(command, dir);
        let name = self.programs.last().map(|p| self.name(p));
        self.tabs.push(Tab {
            name: name.unwrap_or_default(),
            named: id,
            layout: Layout::One(id),
            current: id,
        });
        self.select(self.tabs.len() - 1);
    }

    /// Open a shell beside the current program or below it, in the folder that one is in. False
    /// when there is no room.
    fn split(&mut self, down: bool) -> bool {
        let Some(program) = self.program() else {
            return true;
        };
        if !split::has_room(self.place(self.area), down) {
            return false;
        }
        let dir = program.session.as_ref().and_then(Session::dir);
        let dir = dir.or_else(|| program.dir.clone());
        let id = self.new_program(None, dir);
        let tab = &mut self.tabs[self.tab];
        tab.layout.split(tab.current, down, id);
        self.go_to(id);
        true
    }

    fn select(&mut self, at: usize) {
        if at < self.tabs.len() && at != self.tab {
            self.tab = at;
            self.held = false;
        }
    }

    /// Give the keys to another program of this tab.
    fn go_to(&mut self, id: u32) {
        if let Some(tab) = self.tabs.get_mut(self.tab) {
            if tab.current != id {
                tab.current = id;
                self.held = false;
            }
        }
    }

    /// Go to the next or the previous program of this tab. False when it has only one.
    fn step(&mut self, forward: bool) -> bool {
        let Some(tab) = self.tabs.get(self.tab) else {
            return false;
        };
        let ids = tab.layout.ids();
        let n = ids.len();
        if n < 2 {
            return false;
        }
        let at = ids.iter().position(|&id| id == tab.current).unwrap_or(0);
        self.go_to(ids[(at + if forward { 1 } else { n - 1 }) % n]);
        true
    }

    fn move_line(&mut self, line: Between, to: u16, area: Rect) {
        if let Some(tab) = self.tabs.get_mut(self.tab) {
            tab.layout.move_line(line, to, area, tab.current);
        }
    }

    /// Move an edge of the current program, by as much as a key moves the edge of a panel. False
    /// when it has none there but the panel's.
    fn move_edge(&mut self, dx: i32, dy: i32) -> bool {
        let Some(tab) = self.tabs.get(self.tab) else {
            return false;
        };
        let line = tab.layout.line_of(tab.current, dy != 0);
        let lines = self.places(self.area).lines;
        let Some(line) = lines.iter().find(|l| Some(l.between) == line) else {
            return false;
        };
        let to = if line.level {
            i32::from(line.area.y) + dy
        } else {
            i32::from(line.area.x) + dx * 2
        };
        self.move_line(line.between, to.max(0) as u16, self.area);
        true
    }

    /// End one and forget it. What it was split from gets its room; if it was alone in its tab,
    /// the tab after it shows.
    fn remove(&mut self, at: usize) {
        if Some(at) == self.current() {
            self.held = false;
        }
        let program = self.programs.remove(at);
        let id = program.id;
        // Ending it can take a moment, which the editor must not wait for.
        self.closing.retain(|thread| !thread.is_finished());
        self.closing
            .push(std::thread::spawn(move || drop(program.session)));
        let holds = |tab: &Tab| tab.layout.ids().contains(&id);
        if let Some(at) = self.tabs.iter().position(holds) {
            let tab = &mut self.tabs[at];
            if let Some(heir) = tab.layout.remove(id) {
                if tab.current == id {
                    tab.current = heir;
                }
                if tab.named == id {
                    tab.named = heir;
                    tab.name.clear();
                    let heir = self.programs.iter().find(|p| p.id == heir);
                    let name = heir.map(|p| self.name(p));
                    self.tabs[at].name = name.unwrap_or_default();
                }
            } else {
                self.tabs.remove(at);
                if at < self.tab || self.tab == self.tabs.len() {
                    self.tab = self.tab.saturating_sub(1);
                }
            }
        }
        self.emptied = self.programs.is_empty();
        if self.emptied {
            self.socket = None;
        }
    }

    fn start(&mut self, at: usize, size: (u16, u16), look: &Look, cx: &mut Context) {
        let program = &self.programs[at];
        let command = program.command.clone();
        let mut cwd = program
            .dir
            .clone()
            .unwrap_or_else(|| helix_loader::find_workspace().0);
        let redraw = helix_event::redraw_requester();
        if self.kind == Kind::Chat {
            cwd = chat_dir(cx.editor).unwrap_or(cwd);
            let cache = helix_loader::cache_dir();
            // A stand-in has no use for the tools, and tests must leave the user's copy alone.
            let written = match self.stand_in {
                Some(_) => Ok(()),
                None => write_tools(&cache),
            };
            let ready = written.and_then(|()| {
                let dir = cache.join("ipc");
                agent::Socket::listen(&dir, helix_event::redraw_requester())
                    .map_err(|err| cannot("create its socket in", &dir, &err))
            });
            self.toolless = ready.is_err();
            self.socket = ready
                .map_err(|why| {
                    let said = format!("Chat started without editor tools: {why}");
                    log::warn!("{said}");
                    cx.editor.set_error(said);
                    // The title row of this frame is already drawn.
                    helix_event::request_redraw();
                })
                .ok();
        }
        let socket = self.socket.as_ref().map(|s| s.path().to_owned());
        let launch: Launch = if let Some(line) = command {
            Box::new(move || run_line(&line))
        } else if let Some(argv) = self.stand_in.clone() {
            Box::new(move || {
                let mut command = CommandBuilder::new(&argv[0]);
                command.args(&argv[1..]);
                if let Some(socket) = socket {
                    command.env("PH_SOCKET", socket);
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
        self.programs[at].session = Some(session);
    }

    /// Keep lazygit in the theme's colours. It reads its config again when it gets focus.
    fn retheme(&mut self, look: &Look) {
        let session = self.current().map(|at| &self.programs[at]);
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
        let current = self.current();
        for (i, program) in self.programs.iter_mut().enumerate() {
            let now = focused && Some(i) == current;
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

    /// Type text into the program, or keep it until it is there.
    pub fn send_text(&mut self, text: &str) {
        if self.session().is_some() {
            self.type_in(text.as_bytes().to_vec());
        } else {
            self.pending.extend_from_slice(text.as_bytes());
        }
    }

    /// Send what was typed before the program was there.
    fn flush_pending(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        if self.session().is_some() {
            let bytes = std::mem::take(&mut self.pending);
            self.type_in(bytes);
        }
    }

    fn scroll(&self, lines: i32) {
        if let Some(session) = self.session() {
            session.with_screen(|s| s.scroll(lines));
            helix_event::request_redraw();
        }
    }

    /// End the program that gets the keys.
    fn close(&mut self) {
        if let Some(at) = self.current() {
            self.remove(at);
        }
    }

    /// Keys on what an ended command left.
    fn read_key(&mut self, key: KeyEvent) -> Reply {
        let page = self
            .session()
            .map_or(1, |s| s.with_screen(|s| s.size().0.max(2) as i32 - 1));
        match key {
            key!(Esc) => return Reply::Editor,
            key!(Enter) => self.close(),
            key!(Up) | key!('k') => self.scroll(1),
            key!(Down) | key!('j') => self.scroll(-1),
            key!(PageUp) => self.scroll(page),
            key!(PageDown) => self.scroll(-page),
            _ => return Reply::Pass,
        }
        Reply::Done
    }

    /// `inner` is where its screen is.
    fn mouse_on_current(&mut self, event: &MouseEvent, inner: Rect) -> Reply {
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
}

impl Program {
    /// Its screen, or why there is none.
    fn draw(&self, inner: Rect, p: &mut Paint) {
        if let Some(why) = &self.failed {
            let quiet = text(p.look.faint, false);
            p.put(inner.x, inner.y, inner.right(), why, quiet);
            let again = "enter try again";
            p.put(inner.x, inner.y + 1, inner.right(), again, quiet);
        }
        let Some(session) = &self.session else {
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
            p.put(x.max(inner.x), inner.y, inner.right(), &label, style);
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
        let names = self.tabs.iter().map(|tab| tab.name.as_str());
        (self.tabs.len() > 1).then(|| (names.collect(), self.tab))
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
        let n = self.tabs.len();
        match name {
            "close" if n == 0 => editor.set_status("No terminal is open"),
            // Going to the next one has just opened the panel, which starts the first.
            _ if n == 0 => {}
            "next" => self.select((self.tab + 1) % n),
            "previous" => self.select((self.tab + n - 1) % n),
            "close" => self.close(),
            _ => {}
        }
    }

    fn draw(&mut self, area: Rect, focused: bool, p: &mut Paint, cx: &mut Context) {
        self.area = area;
        if inset(area).area() == 0 {
            return;
        }
        if self.programs.is_empty() {
            self.add(None, None);
        }
        let places: Vec<_> = self
            .places(area)
            .terminals
            .into_iter()
            .filter_map(|(id, place)| Some((self.index(id)?, inset(place))))
            .collect();
        for &(at, inner) in &places {
            let program = &self.programs[at];
            if program.session.is_none() && program.failed.is_none() {
                self.start(at, (inner.height, inner.width), &p.look, cx);
            }
            if let Some(session) = &self.programs[at].session {
                session.resize(inner.height, inner.width);
            }
        }
        self.flush_pending();
        self.retheme(&p.look);
        self.tell_focus(focused);
        for (at, inner) in places {
            self.programs[at].draw(inner, p);
        }
    }

    fn part(&self, area: Rect) -> Rect {
        self.place(area)
    }

    fn lines(&self, area: Rect) -> Vec<(u16, u16, &'static str)> {
        split::cells(&self.places(area).lines)
    }

    /// Zellij's keys, for the terminals in here.
    fn own_key(&mut self, key: KeyEvent, cx: &mut Context) -> bool {
        if self.kind != Kind::Terminal {
            return false;
        }
        if key.modifiers == KeyModifiers::CONTROL | KeyModifiers::SHIFT {
            return match key.code {
                KeyCode::Left => self.move_edge(-1, 0),
                KeyCode::Right => self.move_edge(1, 0),
                KeyCode::Up => self.move_edge(0, -1),
                KeyCode::Down => self.move_edge(0, 1),
                _ => false,
            };
        }
        if key.modifiers != KeyModifiers::SUPER {
            return false;
        }
        match key.code {
            KeyCode::Char(split @ ('d' | 'D')) => {
                if !self.split(split == 'D') {
                    cx.editor.set_status("A little more room, please");
                }
                true
            }
            KeyCode::Char('w') => {
                self.close();
                true
            }
            // With nothing to go to in here, they go to another file as ever.
            KeyCode::Char(']') => self.step(true),
            KeyCode::Char('[') => self.step(false),
            _ => false,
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
                    if let Some(at) = self.current() {
                        self.programs[at].failed = None;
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
        if inset(area).area() == 0 {
            return Reply::Done;
        }
        if let Some(line) = self.dragged {
            match event.kind {
                MouseEventKind::Drag(_) => {
                    let lines = self.places(area).lines;
                    if let Some(found) = lines.iter().find(|l| l.between == line) {
                        let to = if found.level { event.row } else { event.column };
                        self.move_line(line, to, area);
                    }
                    return Reply::Done;
                }
                MouseEventKind::Up(_) => {
                    self.dragged = None;
                    return Reply::Done;
                }
                MouseEventKind::Down(_) => self.dragged = None,
                _ => {}
            }
        }
        let was = self.tabs.get(self.tab).map(|tab| tab.current);
        // A press goes to the program it is on, and so do the keys from then on. The wheel turns
        // what is under it, and nothing else changes.
        if !matches!(event.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_)) {
            let places = self.places(area);
            let (x, y) = (event.column, event.row);
            let under = places.terminals.iter().find(|(_, r)| has(*r, x, y));
            match under {
                Some((id, _)) if Some(*id) == was => {}
                Some((id, _)) if !matches!(event.kind, MouseEventKind::Moved) => self.go_to(*id),
                Some(_) => return Reply::Pass,
                None => {
                    if event.kind == MouseEventKind::Down(MouseButton::Left) {
                        let line = places.lines.iter().find(|l| has(l.area, x, y));
                        self.dragged = line.map(|l| l.between);
                    }
                    return Reply::Done;
                }
            }
        }
        let reply = self.mouse_on_current(event, inset(self.place(area)));
        if let (false, Some(was)) = (matches!(event.kind, MouseEventKind::Down(_)), was) {
            self.go_to(was);
        }
        reply
    }

    fn cursor(&self, area: Rect) -> (Option<Position>, CursorKind) {
        let inner = inset(self.place(area));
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

    fn update(&mut self, _editor: &Editor) {
        if self.kind == Kind::Chat {
            let state = super::chat::omp_state();
            if self.last_state.as_deref() != state.as_deref() {
                super::chat::set_title(state.as_deref());
                if let Some(prev) = self.last_state.as_deref() {
                    if prev == "working" && state.as_deref() != Some("working") {
                        super::chat::notify_finished();
                    }
                }
            }
            self.last_state = state.clone();
            self.status = state.map(|s| format!("omp: {s}"));
        }
    }

    fn note(&self) -> Option<String> {
        if self.toolless {
            Some("[editor tools unavailable]".into())
        } else if self.kind == Kind::Chat {
            self.status.clone()
        } else {
            None
        }
    }

    fn send_text(&mut self, text: &str) -> bool {
        self.send_text(text);
        true
    }

    fn screen_text(&self) -> Option<String> {
        let session = self.session()?;
        session.with_screen(|screen| screen.text()).into()
    }

    fn hints(&self) -> &'static str {
        match self.kind {
            Kind::Git => "every key goes to lazygit  ⌘⇧[ ] move on",
            Kind::Terminal if self.over() => "enter close  ↑↓ scroll  ⌘⇧[ ] move on",
            Kind::Terminal if self.lines(self.area).is_empty() => {
                "every key goes to the shell  ⌘D split  ⌘⇧[ ] move on"
            }
            Kind::Terminal => "every key goes to the shell  ⌘[ ] next split  ⌘W close it",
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

fn cannot(what: &str, path: &Path, err: &std::io::Error) -> String {
    let path = helix_stdx::path::fold_home_dir(path);
    format!("can't {what} {}: {err}", path.display())
}

fn tools_file(cache: &Path) -> PathBuf {
    cache.join("ph-tools.ts")
}

/// Put the chat's tools where omp can load them.
fn write_tools(cache: &Path) -> Result<(), String> {
    let tools = tools_file(cache);
    // Every ph shares this file, and a chat elsewhere may be reading it.
    if std::fs::read(&tools).is_ok_and(|now| now == OMP_TOOLS.as_bytes()) {
        return Ok(());
    }
    std::fs::create_dir_all(cache)
        .and_then(|()| std::fs::write(&tools, OMP_TOOLS))
        .map_err(|err| cannot("write", &tools, &err))
}

/// What `PH_OMP_ARGS` held when ph started: more for the chat's omp, such as which session to open.
static OMP_ARGS: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Keep `PH_OMP_ARGS` for the chat, and take it out of the environment so no ph started from
/// this one opens the same session. True when there was one, which asks for the chat to be open.
pub fn take_omp_args() -> bool {
    let Ok(args) = std::env::var("PH_OMP_ARGS") else {
        return false;
    };
    std::env::remove_var("PH_OMP_ARGS");
    !args.trim().is_empty() && OMP_ARGS.set(args).is_ok()
}

/// omp, through a login shell so it finds what the user's PATH finds, with the editor tools if
/// there is a socket for them.
fn chat(cache: &Path, socket: Option<&Path>) -> CommandBuilder {
    let mut command = CommandBuilder::new(user_shell());
    let tools = tools_file(cache);
    match socket {
        Some(socket) => {
            command.env("PH_SOCKET", socket);
            command.env("PH_OMP_TOOLS", &tools);
            command.env("PH_CACHE_DIR", cache);
            command.args(["-lc", "exec omp -e \"$PH_OMP_TOOLS\" \"$@\""]);
        }
        None => command.args(["-lc", "exec omp \"$@\""]),
    }
    // What follows the script is its `$0` and then its `$@`.
    command.arg("omp");
    command.args(OMP_ARGS.get().map_or("", String::as_str).split_whitespace());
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
