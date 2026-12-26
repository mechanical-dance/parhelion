//! ph's frame, driven by keys and the mouse like a user would.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use helix_term::{
    application::Application,
    ide::{Frame, Side},
    ui::EditorView,
};
use helix_view::{doc, document::Mode, graphics::Rect, input::parse_macro, view, Editor};
use termina::event::{Event, KeyEvent, Modifiers, MouseButton, MouseEvent, MouseEventKind as Kind};
use tokio::sync::mpsc::UnboundedSender;
use tokio_stream::wrappers::UnboundedReceiverStream;

use super::*;

mod editing;
mod folding;
mod git;
mod problems;
mod terminal;

const LEFT: MouseButton = MouseButton::Left;
const RIGHT: MouseButton = MouseButton::Right;

struct Ph {
    app: Application,
    send: UnboundedSender<std::io::Result<Event>>,
    events: UnboundedReceiverStream<std::io::Result<Event>>,
    /// The project the panels see: empty, so no test depends on where it runs.
    project: tempfile::TempDir,
}

impl Ph {
    async fn new(app: AppBuilder, w: u16, h: u16) -> Self {
        let mut config = test_config();
        config.editor.idle_timeout = Duration::from_millis(30);
        Self::with_config(app, config, w, h).await
    }

    async fn with_config(app: AppBuilder, config: Config, w: u16, h: u16) -> Self {
        let (send, events) = tokio::sync::mpsc::unbounded_channel();
        let mut ph = Self {
            app: app.with_config(config).build().unwrap(),
            send,
            events: UnboundedReceiverStream::new(events),
            project: tempfile::tempdir().unwrap(),
        };
        let root = ph.project.path().canonicalize().unwrap();
        ph.frame().set_root(&root);
        ph.size(w, h).await;
        ph
    }

    async fn settle(&mut self) {
        // Nothing may keep redrawing once the light has settled.
        let settled = self.app.event_loop_until_idle(&mut self.events);
        let settled = tokio::time::timeout(Duration::from_secs(5), settled).await;
        assert!(settled.expect("ph never came to rest"), "ph closed");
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
            self.settle().await;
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
        self.settle().await;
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

#[tokio::test(flavor = "multi_thread")]
async fn f_keys_follow_one_rule_in_every_mode() -> anyhow::Result<()> {
    let mut ph = Ph::new(AppBuilder::new().with_input_text("#[o|]#ne\ntwo"), 120, 40).await;
    let before = ph.text();
    for enter in ["", "i", "v"] {
        for (key, id, title) in PANELS {
            ph.keys(enter).await;
            ph.keys(key).await;
            assert_eq!(ph.focused(), Some(id), "{enter}{key} opens");
            assert!(ph.shows(title), "{title}");
            assert_ne!(ph.editor().mode(), Mode::Insert, "typing has ended");
            ph.keys("<Cmd-{>").await;
            assert_eq!(ph.focused(), None, "{enter}{key} stays open");
            ph.keys(key).await;
            assert_eq!(ph.focused(), Some(id), "{enter}{key} focuses");
            ph.keys(key).await;
            assert_eq!(ph.focused(), None);
            assert!(!ph.shows(title), "{enter}{key} closes");
            ph.keys("<esc>").await;
        }
    }
    assert_eq!(ph.text(), before);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_panel_key_while_typing_is_not_part_of_the_text() -> anyhow::Result<()> {
    let mut ph = Ph::new(AppBuilder::new(), 120, 40).await;
    ph.keys("iab<F1>").await;
    assert_eq!(ph.focused(), Some("files"));
    ph.keys("<F1>.").await;
    assert_eq!(ph.text().trim_end().len(), 4, "typed twice");
    assert_eq!(ph.focused(), None, "and no panel came back");
    ph.keys("uu").await;
    assert_eq!(ph.text().trim_end(), "", "each can be undone");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn panels_keep_keys_from_the_editor() -> anyhow::Result<()> {
    let mut ph = Ph::new(AppBuilder::new().with_input_text("#[o|]#ne\ntwo"), 120, 40).await;
    let before = ph.text();
    for (key, id, _) in PANELS {
        ph.keys(key).await;
        ph.keys("xdiabc<ret><C-w>v:q<ret>").await;
        assert_eq!(ph.focused(), Some(id));
        assert_eq!(ph.text(), before);
        assert_eq!(ph.editor().tree.views().count(), 1);
        // Esc belongs to the program in a terminal panel.
        if ["git", "terminal", "chat"].contains(&id) {
            ph.keys("<esc>").await;
            assert_eq!(ph.focused(), Some(id));
            ph.keys("<Cmd-{>").await;
        } else {
            ph.keys("<esc>").await;
        }
        assert_eq!(ph.focused(), None, "back to the editor");
    }
    ph.keys("x").await;
    assert_ne!(ph.text(), "", "the editor still works");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_colon_from_the_tree_or_the_problems_is_the_command_line() -> anyhow::Result<()> {
    let one = temp_file_with_contents("alpha\n")?;
    for (key, id) in [("<F1>", "files"), ("<F4>", "problems")] {
        let mut ph = Ph::new(AppBuilder::new().with_file(one.path(), None), 120, 40).await;
        ph.keys("i<esc>").await;
        ph.keys(key).await;
        ph.keys(":").await;
        assert!(
            ph.screen().iter().any(|r| r.starts_with(':')) && ph.shows("write-quit"),
            "{id}\n{}",
            ph.screen().join("\n")
        );
        ph.keys("<esc>").await;
        assert_eq!(ph.focused(), Some(id), "never mind keeps the panel");

        // `:w` saves and leaves focus; a command that goes somewhere takes it along.
        ph.keys("<Cmd-{>iz<esc>").await;
        ph.keys(key).await;
        ph.keys(":w<ret>").await;
        assert!(
            std::fs::read_to_string(one.path())?.starts_with('z'),
            "{id}"
        );
        assert_eq!(ph.focused(), Some(id));
        ph.keys(":vsplit<ret>").await;
        assert_eq!(ph.editor().tree.views().count(), 2);
        assert_eq!(ph.focused(), None, "{id}");
        ph.keys(key).await;
        // `:q` closes the split, as from the editor.
        ph.keys(":q<ret>").await;
        assert_eq!(ph.editor().tree.views().count(), 1, "{id}");

        std::fs::write(one.path(), "alpha\n")?;
    }
    // With one view left, `:q` quits.
    let mut ph = Ph::new(AppBuilder::new(), 120, 40).await;
    ph.keys("<F1>:q").await;
    for key in parse_macro("<ret>")? {
        ph.send.send(Ok(Event::Key(KeyEvent::from(key))))?;
    }
    let ran = ph.app.event_loop_until_idle(&mut ph.events);
    let ran = tokio::time::timeout(Duration::from_secs(5), ran).await?;
    assert!(!ran || ph.app.editor.tree.views().count() == 0, "ph closed");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_bottom_keeps_its_height_in_each_project() -> anyhow::Result<()> {
    let kept = tempfile::tempdir()?;
    let height = |ph: &mut Ph| ph.side(Side::Bottom).height;
    let open = |project: &'static str, dir: PathBuf, whole: bool| async move {
        let mut ph = Ph::new(AppBuilder::new(), 120, 50).await;
        ph.frame().remember_in(dir, Some(Path::new(project)), whole);
        ph.keys("<F3>").await;
        ph
    };
    let keys = [
        ("<F2>", "git"),
        ("<S-F2>", "log"),
        ("<F3>", "terminal"),
        ("<F4>", "problems"),
    ];
    let mut ph = open("/one/project", kept.path().into(), true).await;
    assert_eq!(height(&mut ph), 19, "38 percent");
    // At its first height, after the keys, after a drag, and at the least: by key and by click.
    for (rows, how) in [
        (19, ""),
        (21, "<C-S-up><C-S-up>"),
        (24, "drag"),
        (10, "down"),
    ] {
        match how {
            "drag" => {
                let r = ph.side(Side::Bottom);
                ph.drag((100, r.y - 1), (100, r.y - 4)).await;
            }
            "down" => ph.keys(&"<C-S-down>".repeat(20)).await,
            keys => ph.keys(keys).await,
        }
        for (key, id) in keys {
            if ph.focused() != Some(id) {
                ph.keys(key).await;
            }
            assert_eq!((ph.focused(), height(&mut ph)), (Some(id), rows));
        }
        for name in ["Terminal", "Git", "Log", "Problems"] {
            let y = ph.side(Side::Bottom).y;
            let row = ph.screen()[y as usize].clone();
            let x = row[..row.find(name).expect("its name")].chars().count();
            ph.click(LEFT, x as u16, y).await;
            assert_eq!(height(&mut ph), rows, "{name}");
            assert_eq!(ph.focused(), Some(name.to_lowercase().as_str()));
        }
    }
    ph.keys("<C-S-up><C-S-up><C-S-up>").await;
    // A small screen shows less, and forgets nothing.
    ph.size(120, 20).await;
    for (key, id) in keys {
        if ph.focused() != Some(id) {
            ph.keys(key).await;
        }
        assert_eq!(height(&mut ph), 9, "{id}");
    }
    ph.size(120, 50).await;
    assert_eq!(height(&mut ph), 13);
    drop(ph);

    for (project, whole, rows) in [
        ("/one/project", true, 13),
        ("/one/project", false, 13),
        ("/another", true, 19),
    ] {
        let mut ph = open(project, kept.path().into(), whole).await;
        assert_eq!(height(&mut ph), rows, "{project}");
    }
    // Left at another height from a single file.
    let mut ph = open("/one/project", kept.path().into(), false).await;
    ph.keys("<C-S-up><C-S-up>").await;
    drop(ph);
    let mut ph = Ph::new(AppBuilder::new(), 120, 50).await;
    let project = Some(Path::new("/one/project"));
    ph.frame().remember_in(kept.path().into(), project, true);
    if ph.focused() != Some("terminal") {
        ph.keys("<F3>").await;
    }
    assert_eq!(height(&mut ph), 15);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn saving_from_a_panel_keeps_focus_when_the_text_is_formatted() -> anyhow::Result<()> {
    let lang = r#"
        [[language]]
        name = "phslow"
        scope = "source.phslow"
        file-types = ["phslow"]
        auto-format = true
        formatter = { command = "sh", args = ["-c", "sleep 0.1; echo first; cat"] }
    "#;
    let mut file = tempfile::Builder::new().suffix(".phslow").tempfile()?;
    std::io::Write::write_all(&mut file, b"one\ntwo\n")?;
    let app = AppBuilder::new()
        .with_lang_loader(helpers::test_syntax_loader(Some(lang.into())))
        .with_file(file.path(), None);
    let mut ph = Ph::new(app, 120, 40).await;
    ph.keys("j<F1>:w<ret>").await;
    for _ in 0..100 {
        if ph.text() == "first\none\ntwo\n" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        ph.keys("<F12>").await;
    }
    assert_eq!(ph.text(), "first\none\ntwo\n");
    ph.keys("<F12>").await;
    assert_eq!(ph.focused(), Some("files"));
    // Going somewhere still takes focus along.
    ph.keys(":1<ret>").await;
    assert_eq!(ph.focused(), None);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn focus_goes_round_the_open_panels() -> anyhow::Result<()> {
    let mut ph = Ph::new(AppBuilder::new(), 120, 40).await;
    ph.keys("<F1><F3><F5>").await;
    let order = [Some("terminal"), Some("files"), None, Some("chat")];
    for id in order {
        ph.keys("<Cmd-}>").await;
        assert_eq!(ph.focused(), id);
    }
    for id in [None, Some("files"), Some("terminal"), Some("chat")] {
        ph.keys("<Cmd-{>").await;
        assert_eq!(ph.focused(), id);
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn every_line_can_be_dragged() -> anyhow::Result<()> {
    let mut ph = Ph::new(AppBuilder::new(), 140, 50).await;
    ph.keys("<F1><F4><F5><Cmd-{>").await;

    let was = ph.side(Side::Left);
    ph.drag((was.right(), 9), (was.right() + 7, 12)).await;
    assert_eq!(ph.side(Side::Left).width, was.width + 7);

    let was = ph.side(Side::Right);
    ph.drag((was.x - 1, 9), (was.x + 4, 12)).await;
    assert_eq!(ph.side(Side::Right).width, was.width - 5);

    let was = ph.side(Side::Bottom);
    ph.drag((70, was.y - 1), (70, was.y - 4)).await;
    assert_eq!(ph.side(Side::Bottom).height, was.height + 3);
    // By the empty part of its title row too.
    let was = ph.side(Side::Bottom);
    ph.drag((100, was.y), (90, was.y + 2)).await;
    assert_eq!(ph.side(Side::Bottom).height, was.height - 2);

    // Off the screen in every direction.
    for (x, y) in [(0, 0), (139, 49), (500, 500)] {
        for side in Side::ALL {
            let r = ph.side(side);
            let from = match side {
                Side::Left => (r.right(), 3),
                Side::Right => (r.x - 1, 3),
                Side::Bottom => (100, r.y - 1),
            };
            ph.drag(from, (x, y)).await;
            ph.check_splits();
            let splits = ph.frame().areas().splits;
            assert!(splits.width >= 28 && splits.height >= 4, "{splits:?}");
        }
    }
    assert_eq!(ph.focused(), None, "dragging leaves focus alone");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn arrows_resize_the_focused_panel() -> anyhow::Result<()> {
    let mut ph = Ph::new(AppBuilder::new(), 140, 50).await;
    ph.keys("<F1>").await;
    let was = ph.side(Side::Left).width;
    ph.keys("<C-S-right><C-S-right><C-S-left>").await;
    assert_eq!(ph.side(Side::Left).width, was + 2);
    ph.keys("<F2>").await;
    let was = ph.side(Side::Bottom).height;
    ph.keys("<C-S-up>").await;
    assert_eq!(ph.side(Side::Bottom).height, was + 1);
    assert_eq!(ph.focused(), Some("git"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_moves_focus() -> anyhow::Result<()> {
    let app = AppBuilder::new().with_input_text("#[o|]#ne\ntwo\nthree");
    let mut ph = Ph::new(app, 140, 50).await;
    ph.keys("<F1><F4><F5>").await;
    let r = ph.side(Side::Left);
    ph.click(LEFT, r.x + 2, 8).await;
    assert_eq!(ph.focused(), Some("files"));
    let (x, y) = ph.find("F2 Git");
    ph.click(LEFT, x + 4, y).await;
    assert_eq!(ph.focused(), Some("git"), "the names below are tabs");
    let (x, y) = ph.find("three");
    ph.click(LEFT, x + 1, y).await;
    assert_eq!(ph.focused(), None);
    let doc = doc!(ph.editor());
    let at = doc.selection(view!(ph.editor()).id).primary().from();
    assert_eq!(doc.text().char_to_line(at), 2, "the click is Helix's too");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn it_survives_any_screen() -> anyhow::Result<()> {
    let text = "fn main() {\n    some_long_line(\"日本語 and then some more\");\n}\n".repeat(40);
    let text = text.replacen('f', "#[f|]#", 1);
    let mut ph = Ph::new(AppBuilder::new().with_input_text(text), 140, 50).await;
    ph.keys("<F1><F4><F5><Cmd-{><C-w>v<C-w>s").await;
    let sizes = [
        (1, 1),
        (2, 2),
        (3, 1),
        (1, 9),
        (9, 3),
        (20, 6),
        (39, 14),
        (40, 13),
        (40, 14),
        (60, 20),
        (300, 90),
    ];
    for (w, h) in sizes {
        ph.size(w, h).await;
        ph.check_splits();
        for keys in [
            " ",
            "<esc>",
            "<C-w>",
            "<esc>",
            " t",
            "<esc>",
            "<F1><F1><F1>",
            "<Cmd-}>",
            "<esc>",
            "<C-w>rl",
            "<esc>",
            ":wri",
            "<esc>",
        ] {
            ph.keys(keys).await;
        }
        ph.click(RIGHT, w / 2, h / 2).await;
        ph.keys("<esc><esc>").await;
        ph.click(LEFT, w - 1, h - 1).await;
    }
    ph.size(140, 50).await;
    assert_eq!(ph.frame().open_ids().len(), 3, "nothing was forgotten");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn splits_work_inside_the_frame() -> anyhow::Result<()> {
    for (w, h) in [(160, 50), (64, 24)] {
        let mut ph = Ph::new(AppBuilder::new().with_input_text("#[o|]#ne\ntwo"), w, h).await;
        ph.keys("<F1><F4><F5><Cmd-{>").await;
        let count = |ph: &Ph| ph.editor().tree.views().count();
        let focus = |ph: &Ph| ph.editor().tree.focus;

        ph.keys("<C-w>v").await;
        assert_eq!(count(&ph), 2);
        ph.check_splits();
        let right = focus(&ph);
        ph.keys("<C-w>h").await;
        let left = focus(&ph);
        assert_ne!(left, right);
        ph.keys("<C-w>l<C-w>s").await;
        assert_eq!(count(&ph), 3);
        ph.check_splits();
        ph.keys("<C-w>k").await;
        assert_eq!(focus(&ph), right);

        // Resize mode stays until esc.
        ph.keys("<C-w>h").await;
        let wide = |ph: &Ph| ph.editor().tree.get(left).area.width;
        let was = wide(&ph);
        ph.keys("<C-w>r").await;
        ph.keys("l").await;
        ph.keys("l").await;
        let grown = wide(&ph);
        ph.check_splits();
        ph.keys("h").await;
        ph.keys("h").await;
        ph.keys("<esc>").await;
        assert_eq!(wide(&ph), was, "at {w}x{h}");
        if w > 100 {
            assert_ne!(grown, was, "there was room to resize");
        }

        // Going to a panel and back keeps the split that was in use.
        ph.keys("<F2><Cmd-{><Cmd-{>").await;
        assert_eq!(focus(&ph), left);
        // A click on another split goes there.
        let area = ph.editor().tree.get(right).area;
        ph.click(LEFT, area.right() - 1, area.y).await;
        assert_eq!(focus(&ph), right);

        ph.keys("<C-w>q").await;
        assert_eq!(count(&ph), 2);
        ph.keys("<C-w>o").await;
        assert_eq!(count(&ph), 1);
        let splits = ph.frame().areas().splits;
        assert_eq!(view!(ph.editor()).area, splits);
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_global_key_ends_resize_mode() -> anyhow::Result<()> {
    let mut ph = Ph::new(AppBuilder::new(), 140, 50).await;
    ph.keys("<C-w>v").await;
    ph.keys(" wr").await;
    ph.keys("<F1>").await;
    assert_eq!(ph.focused(), Some("files"));
    ph.keys("<esc>il").await;
    assert_eq!(ph.text().trim_end(), "l", "l types again");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn cmd_keys_work_from_anywhere() -> anyhow::Result<()> {
    let one = temp_file_with_contents("alpha\nbeta\n")?;
    let two = temp_file_with_contents("gamma\n")?;
    let mut ph = Ph::new(AppBuilder::new().with_file(one.path(), None), 140, 50).await;
    let path = |ph: &Ph| doc!(ph.editor()).path().unwrap().to_path_buf();
    let first = path(&ph);

    // Save while typing, and from a panel.
    ph.keys("iX<Cmd-s>").await;
    assert!(std::fs::read_to_string(one.path())?.starts_with("Xalpha"));
    assert_eq!(ph.editor().mode(), Mode::Insert, "still typing");
    ph.keys("Y<esc><F2><Cmd-s>").await;
    assert!(std::fs::read_to_string(one.path())?.starts_with("XYalpha"));
    assert_eq!(ph.focused(), None, "it was about the editor");

    // Comment, also while typing.
    ph.keys("gg<Cmd-/>").await;
    assert!(ph.text().starts_with("# XYalpha"), "{}", ph.text());
    ph.keys("i<Cmd-/><esc>").await;
    assert!(ph.text().starts_with("XYalpha"), "{}", ph.text());

    // Find, from a panel and while typing.
    for before in ["<F4>", "gi"] {
        ph.keys(before).await;
        ph.keys("<Cmd-f>beta<ret>").await;
        let doc = doc!(ph.editor());
        let view = view!(ph.editor()).id;
        let found = doc.selection(view).primary().fragment(doc.text().slice(..));
        assert_eq!(found, "beta", "after {before}");
        assert_eq!(ph.editor().mode(), Mode::Normal);
        ph.keys("gg").await;
    }

    // Files.
    ph.keys(&format!(":open {}<ret>", two.path().display()))
        .await;
    let second = path(&ph);
    assert_ne!(first, second);
    ph.keys("<F1><Cmd-]>").await;
    assert_eq!((path(&ph), ph.focused()), (first.clone(), None));
    ph.keys("<Cmd-[>").await;
    assert_eq!(path(&ph), second);
    ph.keys("<F1><Cmd-w>").await;
    assert_eq!(path(&ph), first, "the other one is closed");
    assert_eq!(ph.editor().documents().count(), 1);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn open_files_are_in_the_title_row() -> anyhow::Result<()> {
    let one = temp_file_with_contents("alpha\n")?;
    let two = temp_file_with_contents("gamma\n")?;
    let name =
        |f: &tempfile::NamedTempFile| f.path().file_name().unwrap().to_string_lossy().into_owned();
    let mut ph = Ph::new(AppBuilder::new().with_file(one.path(), None), 140, 50).await;
    ph.keys(&format!(":open {}<ret>", two.path().display()))
        .await;
    ph.keys("ix<esc>").await;
    assert!(ph.shows(&format!("{} •", name(&two))), "changed");

    let (x, y) = ph.find(&name(&one));
    assert_eq!(y, 0);
    ph.click(LEFT, x, y).await;
    assert_eq!(
        doc!(ph.editor()).path().unwrap().file_name(),
        one.path().file_name()
    );

    // Right-click, then close it from the menu.
    ph.click(RIGHT, x, y).await;
    let (x, y) = ph.find("Close  ");
    ph.click(LEFT, x, y).await;
    assert!(!ph.shows(&name(&one)));
    assert_eq!(ph.editor().documents().count(), 1);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_right_click_on_code_opens_a_menu() -> anyhow::Result<()> {
    let mut ph = Ph::new(
        AppBuilder::new().with_input_text("#[o|]#ne\ntwo\nthree"),
        140,
        50,
    )
    .await;
    let (x, y) = ph.find("two");
    ph.click(RIGHT, x, y).await;
    assert!(ph.shows("Go to definition") && ph.shows("space k"));
    let (mx, my) = ph.find("Comment the line");
    ph.click(LEFT, mx, my).await;
    assert!(ph.text().contains("\n# two"), "{}", ph.text());
    assert!(!ph.shows("Go to definition"), "it closed");
    // Any other key closes it and does nothing else.
    ph.click(RIGHT, x, y).await;
    ph.keys("x").await;
    assert!(!ph.shows("Go to definition"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_space_menu_opens_from_a_panel() -> anyhow::Result<()> {
    let one = temp_file_with_contents("alpha\n")?;
    let two = temp_file_with_contents("gamma\n")?;
    let mut ph = Ph::new(AppBuilder::new().with_file(one.path(), None), 140, 50).await;
    ph.keys(&format!(":open {}<ret>", two.path().display()))
        .await;
    ph.keys("<F1>").await;
    ph.keys(" ").await;
    assert!(ph.shows("any command") && ph.shows("Panels"));
    assert!(ph.shows("esc never mind"));
    ph.keys("<esc>").await;
    assert_eq!(ph.focused(), Some("files"), "never mind keeps the panel");
    // Choosing another file goes to the editor.
    ph.keys(" b").await;
    ph.keys("<down>").await;
    ph.keys("<ret>").await;
    assert_eq!(
        doc!(ph.editor()).path().unwrap().file_name(),
        one.path().file_name()
    );
    assert_eq!(ph.focused(), None);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn themes_are_shown_while_choosing() -> anyhow::Result<()> {
    let mut ph = Ph::new(AppBuilder::new(), 140, 50).await;
    let was = ph.editor().theme.name().to_string();
    ph.keys(" t").await;
    ph.keys("dracula").await;
    assert_eq!(ph.editor().theme.name(), "dracula");
    ph.keys("<esc>").await;
    assert_eq!(ph.editor().theme.name(), was, "never mind");
    ph.keys(":theme<ret>").await;
    assert!(ph.shows("Theme"));
    ph.keys("!light dracula<ret>").await;
    assert_eq!(ph.editor().theme.name(), "dracula");
    assert!(!ph.shows("type to narrow"));
    Ok(())
}

mod files;
