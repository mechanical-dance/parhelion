//! Whole workflows in ph, driven by keys and the mouse as a user would.
//!
//! One test for each thing that several parts have to do together, not one for each feature. What
//! a single part does by itself belongs in a unit test beside it.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use helix_term::{
    application::Application,
    ide::{Frame, Kind as Which, Side, Terminal},
    ui::EditorView,
};
use helix_view::{
    doc, document::Mode, editor::LspConfig, graphics::Rect, input::parse_macro, Editor,
};
use termina::event::{Event, KeyEvent, Modifiers, MouseButton, MouseEvent, MouseEventKind as Kind};
use tokio::sync::mpsc::UnboundedSender;
use tokio_stream::wrappers::UnboundedReceiverStream;

use super::*;

mod chat;
mod editing;
mod files;
mod folding;
mod frame;
mod git;
mod problems;
mod terminal;

const LEFT: MouseButton = MouseButton::Left;
const RIGHT: MouseButton = MouseButton::Right;

/// Run a part of a test that opens its own ph. Helix hands what happens in the background to the
/// first editor of a tokio runtime, so a second one there would wait for ever.
fn alone<T>(part: impl std::future::Future<Output = T>) -> T {
    let mut runtime = tokio::runtime::Builder::new_multi_thread();
    runtime.enable_all().build().unwrap().block_on(part)
}

/// One for each runtime: see [`alone`].
struct Ph {
    app: Application,
    send: UnboundedSender<std::io::Result<Event>>,
    events: UnboundedReceiverStream<std::io::Result<Event>>,
    /// The project the panels see: empty, so no test depends on where it runs.
    project: tempfile::TempDir,
}

impl Ph {
    async fn new(app: AppBuilder, w: u16, h: u16) -> Self {
        // No language servers: they would be the user's own.
        let lsp = LspConfig {
            enable: false,
            ..Default::default()
        };
        Self::start(app, lsp, w, h).await
    }

    async fn start(app: AppBuilder, lsp: LspConfig, w: u16, h: u16) -> Self {
        let ours: helix_view::editor::Config =
            helix_term::ide::config::settings().try_into().unwrap();
        let mut config = test_config();
        config.editor.statusline = ours.statusline;
        config.editor.lsp = lsp;
        config.editor.idle_timeout = Duration::from_millis(30);
        let (send, events) = tokio::sync::mpsc::unbounded_channel();
        let mut ph = Self {
            app: app.with_config(config).build().unwrap(),
            send,
            events: UnboundedReceiverStream::new(events),
            project: tempfile::tempdir().unwrap(),
        };
        let root = ph.project.path().canonicalize().unwrap();
        ph.frame().set_root(&root);
        // Nor the user's own lazygit, shell and omp.
        for kind in [Which::Git, Which::Terminal, Which::Chat] {
            ph.run(kind, "exec cat");
        }
        ph.size(w, h).await;
        ph
    }

    /// Have `script` as the program of one panel.
    fn run(&mut self, kind: Which, script: &str) {
        let panel = Terminal::running(kind, &["/bin/sh", "-c", script]);
        self.frame().replace(Box::new(panel));
    }

    /// Until nothing is redrawn any more. The limit is only for one that is stuck: a busy
    /// computer gets there too.
    async fn settle(&mut self, after: &str) {
        let limit = Duration::from_secs(20);
        let settled = self.app.event_loop_until_idle(&mut self.events);
        match tokio::time::timeout(limit, settled).await {
            Ok(open) => assert!(open, "ph closed after {after}"),
            Err(_) => panic!(
                "still redrawing {limit:?} after {after}:\n{}",
                self.screen().join("\n")
            ),
        }
    }

    /// Wait for a program, a server or git. ph only comes to rest after something has happened,
    /// so this presses a key that nothing is bound to.
    #[track_caller]
    fn until<'a>(
        &'a mut self,
        what: &'a str,
        done: impl Fn(&mut Ph) -> bool + 'a,
    ) -> impl std::future::Future<Output = ()> + 'a {
        let from = std::panic::Location::caller();
        async move {
            let start = Instant::now();
            while !done(self) {
                assert!(
                    start.elapsed() < Duration::from_secs(20),
                    "{from}: waited for {what}:\n{}",
                    self.screen().join("\n")
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
                self.keys("<F12>").await;
            }
        }
    }

    #[track_caller]
    fn see<'a>(&'a mut self, text: &'a str) -> impl std::future::Future<Output = ()> + 'a {
        self.until(text, move |ph| ph.shows(text))
    }

    #[track_caller]
    fn gone<'a>(&'a mut self, text: &'a str) -> impl std::future::Future<Output = ()> + 'a {
        self.until(text, move |ph| !ph.shows(text))
    }

    async fn size(&mut self, w: u16, h: u16) {
        self.app.parts().1.resize(w, h);
        // Something harmless, so it draws.
        self.mouse(Kind::ScrollUp, w / 2, h / 2).await;
        self.keys("<F12>").await;
    }

    async fn keys(&mut self, keys: &str) {
        for key in parse_macro(keys).unwrap() {
            self.send.send(Ok(Event::Key(KeyEvent::from(key)))).unwrap();
        }
        if !keys.is_empty() {
            self.settle(keys).await;
        }
    }

    async fn mouse(&mut self, kind: Kind, column: u16, row: u16) {
        let event = MouseEvent {
            kind,
            column,
            row,
            modifiers: Modifiers::NONE,
        };
        self.send.send(Ok(Event::Mouse(event))).unwrap();
        self.settle("the mouse").await;
    }

    async fn click(&mut self, button: MouseButton, x: u16, y: u16) {
        self.mouse(Kind::Down(button), x, y).await;
        self.mouse(Kind::Up(button), x, y).await;
    }

    async fn drag(&mut self, from: (u16, u16), to: (u16, u16)) {
        self.mouse(Kind::Down(LEFT), from.0, from.1).await;
        self.mouse(Kind::Drag(LEFT), to.0, to.1).await;
        self.mouse(Kind::Up(LEFT), to.0, to.1).await;
    }

    fn frame(&mut self) -> &mut Frame {
        &mut self.app.parts().0.find::<EditorView>().unwrap().frame
    }

    fn focused(&mut self) -> Option<&'static str> {
        self.frame().focused_id()
    }

    fn side(&mut self, side: Side) -> Rect {
        self.frame().areas().side(side).unwrap()
    }

    fn editor(&self) -> &Editor {
        &self.app.editor
    }

    fn text(&self) -> String {
        doc!(self.app.editor).text().to_string()
    }

    fn screen(&mut self) -> Vec<String> {
        let buffer = self.app.parts().1.buffer();
        let rows = buffer.content.chunks(buffer.area.width.max(1) as usize);
        rows.map(|row| row.iter().map(|c| c.symbol.as_str()).collect())
            .collect()
    }

    /// Where a text is on the screen.
    fn find(&mut self, text: &str) -> (u16, u16) {
        let screen = self.screen();
        for (y, row) in screen.iter().enumerate() {
            if let Some(at) = row.find(text) {
                return (row[..at].chars().count() as u16, y as u16);
            }
        }
        panic!("{text:?} is not on the screen:\n{}", screen.join("\n"));
    }

    async fn click_on(&mut self, button: MouseButton, text: &str) {
        let (x, y) = self.find(text);
        self.click(button, x, y).await;
    }

    /// The whole row a text is on.
    fn row(&mut self, text: &str) -> String {
        let y = self.find(text).1 as usize;
        self.screen()[y].clone()
    }

    /// How often a text is on the screen.
    fn count(&mut self, text: &str) -> usize {
        let screen = self.screen();
        screen.iter().map(|row| row.matches(text).count()).sum()
    }

    fn status(&self) -> String {
        let status = self.editor().status_msg.as_ref();
        status.map_or(String::new(), |(s, _)| s.to_string())
    }

    fn path(&self) -> PathBuf {
        let path = doc!(self.app.editor).path();
        path.map(|p| p.to_path_buf()).unwrap_or_default()
    }

    /// The name of the open file.
    fn name(&self) -> String {
        let path = self.path();
        let name = path.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }

    /// The primary cursor's line and column, counted from one.
    fn place(&self) -> (usize, usize) {
        let (view, doc) = helix_view::current_ref!(self.app.editor);
        let text = doc.text().slice(..);
        let at = doc.selection(view.id).primary().cursor(text);
        let line = text.char_to_line(at);
        (line + 1, at - text.line_to_char(line) + 1)
    }

    fn shows(&mut self, text: &str) -> bool {
        self.screen().iter().any(|row| row.contains(text))
    }

    /// The splits fill their area, side by side.
    fn check_splits(&mut self) {
        let all = self.frame().areas().splits;
        for (view, _) in self.app.editor.tree.views() {
            let inside = view.area.intersection(all);
            assert_eq!(inside.area(), view.area.area(), "{:?} {all:?}", view.area);
        }
    }
}

const PANELS: [(&str, &str, &str); 5] = [
    ("<F1>", "files", "F1 Files"),
    ("<F2>", "git", "F2 Git"),
    ("<F3>", "terminal", "F3 Terminal"),
    ("<F4>", "problems", "F4 Problems"),
    ("<F5>", "chat", "F5 Chat"),
];

/// Git with nobody's settings but these, also for what ph runs in the repository later.
fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "git {args:?}: {said}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn git_settings(dir: &Path) {
    for (key, value) in [
        ("user.name", "t"),
        ("user.email", "t@example.invalid"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", ".git/hooks"),
        ("pull.rebase", "false"),
        ("push.default", "simple"),
    ] {
        git(dir, &["config", key, value]);
    }
}

/// A script that can be run.
fn script(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, format!("#!/bin/sh\n{text}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}
