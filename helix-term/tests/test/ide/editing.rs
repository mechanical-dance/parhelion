//! Line edits, jumps while typing, format on save, the toggles, Find Action and the Markdown
//! viewer.

use helix_view::editor::WhitespaceRender;

use super::*;

/// The primary cursor, counted from one.
fn place(ph: &Ph) -> (usize, usize) {
    let (view, doc) = helix_view::current_ref!(ph.app.editor);
    let text = doc.text().slice(..);
    let at = doc.selection(view.id).primary().cursor(text);
    let line = text.char_to_line(at);
    (line + 1, at - text.line_to_char(line) + 1)
}

async fn with_text(text: &str) -> Ph {
    Ph::new(AppBuilder::new().with_input_text(text), 100, 30).await
}

#[tokio::test(flavor = "multi_thread")]
async fn lines_are_duplicated_and_moved() {
    let mut ph = with_text("one\nt#[w|]#o\nthree\n").await;
    ph.keys("<Cmd-d>").await;
    assert_eq!(ph.text(), "one\ntwo\ntwo\nthree\n");
    assert_eq!(place(&ph), (3, 2));
    ph.keys("<A-S-down>").await;
    assert_eq!(ph.text(), "one\ntwo\nthree\ntwo\n");
    assert_eq!(place(&ph), (4, 2));
    // There is nothing below the last line.
    ph.keys("<A-S-down>").await;
    assert_eq!(ph.text(), "one\ntwo\nthree\ntwo\n");
    ph.keys("<A-S-up><A-S-up><A-S-up>").await;
    assert_eq!(ph.text(), "two\none\ntwo\nthree\n");
    assert_eq!(place(&ph), (1, 2));
    ph.keys("<A-S-up>").await;
    assert_eq!(place(&ph), (1, 2));
    ph.keys("uuuuu").await;
    assert_eq!(ph.text(), "one\ntwo\nthree\n", "each is one step");
    ph.keys("ggJ").await;
    assert_eq!(ph.text(), "one two\nthree\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn line_edits_while_typing_undo_on_their_own() {
    let mut ph = with_text("#[a|]#b\ncd\n").await;
    ph.keys("iX<Cmd-d>Y<A-S-up>").await;
    assert_eq!(ph.editor().mode(), Mode::Insert);
    assert_eq!(ph.text(), "XYab\nXab\ncd\n");
    ph.keys("<esc>u").await;
    assert_eq!(ph.text(), "Xab\nXYab\ncd\n", "the move alone");
    ph.keys("u").await;
    assert_eq!(ph.text(), "Xab\nXab\ncd\n", "then the typing");
    ph.keys("u").await;
    assert_eq!(ph.text(), "Xab\ncd\n", "then the copy");
}

#[tokio::test(flavor = "multi_thread")]
async fn jumps_while_typing() {
    let mut ph = with_text("#[ |]#   let abc = 1\nnext\n").await;
    ph.keys("i<C-e>").await;
    assert_eq!(place(&ph), (1, 16));
    ph.keys("<C-a>").await;
    assert_eq!(place(&ph), (1, 5), "the first letter");
    ph.keys("<C-a>").await;
    assert_eq!(place(&ph), (1, 1), "then the margin");
    ph.keys("<A-f><A-f>").await;
    assert_eq!(place(&ph), (1, 12));
    ph.keys("<A-b>_").await;
    assert_eq!(ph.editor().mode(), Mode::Insert);
    assert_eq!(ph.text(), "    let _abc = 1\nnext\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn saving_formats_until_told_not_to() -> anyhow::Result<()> {
    let file = tempfile::Builder::new().suffix(".phup").tempfile()?;
    std::fs::write(file.path(), "abc\n")?;
    let loader = test_syntax_loader(Some(
        r#"
        [[language]]
        name = "phup"
        scope = "source.phup"
        file-types = ["phup"]
        auto-format = true
        formatter = { command = "tr", args = ["a-z", "A-Z"] }
        "#
        .into(),
    ));
    let app = AppBuilder::new()
        .with_file(file.path(), None)
        .with_lang_loader(loader);
    let mut ph = Ph::new(app, 100, 30).await;
    let read = || std::fs::read_to_string(file.path()).unwrap();
    ph.keys("<Cmd-s>").await;
    assert_eq!(read(), "ABC\n");
    ph.keys("<Cmd-A>toggle format<ret>").await;
    assert!(!ph.editor().config().auto_format);
    assert!(ph.shows("Format on save: off"));
    ph.keys("ix<esc><Cmd-s>").await;
    assert_eq!(read(), "xABC\n");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn find_action_shows_keys_and_runs_what_is_chosen() {
    let mut ph = with_text("#[a|]#b\n").await;
    ph.keys("<Cmd-A>").await;
    assert!(ph.shows("Code: Duplicate Line"));
    let (_, y) = ph.find("Code: Duplicate Line");
    assert!(ph.screen()[y as usize].contains("Cmd+D"));
    ph.keys("duplicate<ret>").await;
    assert_eq!(ph.text(), "ab\nab\n");
    assert!(!ph.shows("Code: Duplicate Line"), "the list is gone");

    // Long descriptions in the list leave the keys whole.
    ph.keys("<Cmd-A>git").await;
    for (name, key) in [("Git: Push", "Cmd+Shift+K"), ("Git: Show Log", "Shift+F2")] {
        let (_, y) = ph.find(name);
        assert!(ph.screen()[y as usize].contains(key), "{name}");
    }
    ph.keys("<esc>").await;

    // While typing.
    ph.keys("i<Cmd-A>move line up<ret>X").await;
    assert_eq!(ph.editor().mode(), Mode::Insert);
    ph.keys("<esc>").await;

    // Something that opens another layer, and a panel.
    ph.keys("<Cmd-A>view theme<ret>").await;
    assert!(ph.shows("dark"), "the theme list");
    ph.keys("<esc><Cmd-A>view files<ret>").await;
    assert_eq!(ph.focused(), Some("files"));

    // From a panel: it stays there unless the action is about the editor.
    ph.keys("<Cmd-A>").await;
    ph.keys("<esc>").await;
    assert_eq!(ph.focused(), Some("files"));
    let before = ph.text();
    ph.keys("<Cmd-A>duplicate<ret>").await;
    assert_eq!(ph.focused(), None);
    assert_eq!(ph.text().lines().count(), before.lines().count() + 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_view_toggles() {
    let mut ph = with_text("#[a|]#\n").await;
    let was = ph.editor().config().clone();
    for (ask, said) in [
        ("toggle soft wrap", "Soft wrap: on"),
        ("toggle inlay hints", "Inlay hints: on"),
        ("toggle whitespace", "Whitespace: shown"),
        ("toggle relative line", "Line numbers: relative"),
    ] {
        ph.keys(&format!("<Cmd-A>{ask}<ret>")).await;
        assert!(ph.shows(said), "{said}:\n{}", ph.screen().join("\n"));
    }
    let now = ph.editor().config().clone();
    assert_ne!(now.soft_wrap.enable, was.soft_wrap.enable);
    assert_ne!(now.lsp.display_inlay_hints, was.lsp.display_inlay_hints);
    assert!(matches!(now.whitespace.render, WhitespaceRender::Basic(_)));
    assert!(now.whitespace.render != was.whitespace.render);
    assert!(now.line_number != was.line_number);
}

const PAGE: &str =
    "# Title\n\nintro words\n\n## Alpha\n\nalpha body\n\n## Beta\n\nbeta body\n\n### Deep\n\nhidden treasure\n";

/// The text of the row the viewer's cursor is on.
fn row(ph: &mut Ph) -> String {
    let screen = ph.screen();
    let row = screen.iter().find_map(|r| Some(r.split_once('▎')?.1));
    let row = row.unwrap_or_else(|| panic!("no cursor row:\n{}", screen.join("\n")));
    row.trim().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_markdown_viewer() {
    let mut ph = with_text(&format!("#[{}|]#{}", &PAGE[..1], &PAGE[1..])).await;
    let before = ph.text();
    ph.keys(" m").await;
    assert_eq!(row(&mut ph), "▾ Title");
    assert!(ph.shows("j k move"), "its own hint");
    ph.keys("jj").await;
    assert_eq!(row(&mut ph), "intro words");
    ph.keys("n").await;
    assert_eq!(row(&mut ph), "▾ Alpha");
    ph.keys("<tab>").await;
    assert_eq!(row(&mut ph), "▸ Alpha");
    assert!(!ph.shows("alpha body"));
    ph.keys("<tab>G").await;
    assert_eq!(row(&mut ph), "hidden treasure");
    ph.keys("g<S-tab>").await;
    assert!(!ph.shows("Alpha") && ph.shows("▸ Title"));
    // A match two folds down is opened up.
    ph.keys("/treasure<ret>").await;
    assert_eq!(row(&mut ph), "hidden treasure");
    assert!(ph.shows("Match 1 of 1"));
    ph.keys("g").await;
    ph.keys("/nowhere<ret>").await;
    assert!(ph.shows("Nothing has \"nowhere\""));
    // Without matches, n and N go from heading to heading.
    ph.keys("ggn").await;
    assert_eq!(row(&mut ph), "▸ Alpha", "still folded");
    ph.keys("N").await;
    assert_eq!(row(&mut ph), "▾ Title");
    for key in ["<C-d>", "<C-u>", "<C-f>", "<C-b>"] {
        ph.keys(key).await;
    }
    assert_eq!(row(&mut ph), "▾ Title");
    assert_eq!(ph.text(), before, "the file is not touched");

    // Panel keys go through, and the viewer waits.
    for (key, id, _) in PANELS {
        ph.keys(key).await;
        assert_eq!(ph.focused(), Some(id));
        assert!(ph.shows("Title"));
        ph.keys(key).await;
    }
    ph.keys("q").await;
    assert!(ph.shows("# Title"), "the source again");
    ph.keys(" m<esc>").await;
    assert!(ph.shows("# Title"));
}

/// The keys of the first viewer, one by one: what each does, or that it goes on to the editor.
#[tokio::test(flavor = "multi_thread")]
async fn the_viewers_keys_are_the_ones_it_always_had() {
    let long = "word ".repeat(60);
    let paras: String = (0..60).map(|i| format!("p{i} {long}\n\n")).collect();
    let mut ph = with_text(&format!("#[#|]# Top\n\n{paras}")).await;
    ph.keys(" m").await;
    // A page is what fits, counted in lines of the text, wrapped or not. Every other is empty.
    let page = ph.frame().areas().splits.height as usize - 1;
    let line = |at: usize| match at {
        0 => "▾ Top".to_string(),
        at if at % 2 == 1 => String::new(),
        at => format!("p{}", at / 2 - 1),
    };
    let last = 120;
    let mut at = 0;
    let half = page / 2;
    for (key, to) in [
        ("j", 1),
        ("<down>", 2),
        ("j", 3),
        ("<up>", 2),
        ("k", 1),
        ("<C-d>", 1 + half),
        ("<C-f>", 1 + half + page),
        ("<pagedown>", 1 + half + 2 * page),
        ("<pageup>", 1 + half + page),
        ("<C-b>", 1 + half),
        ("<C-u>", 1),
        ("G", last),
        ("g", 0),
        ("<end>", last),
        ("<home>", 0),
        ("<Cmd-j>", 1),
        ("<Cmd-k>", 0),
    ] {
        ph.keys(key).await;
        let now = row(&mut ph);
        assert!(now.starts_with(&line(to)), "{key} from {at}: {now}");
        if line(to).is_empty() {
            assert_eq!(now, "", "{key} from {at}");
        }
        at = to;
    }
    // In a search every key is the search's.
    ph.keys("/<F1>x<backspace><Cmd-p>7<C-x><backspace>").await;
    assert_eq!(ph.focused(), None);
    assert!(ph.shows("/p7"));
    ph.keys("<ret>").await;
    assert!(row(&mut ph).starts_with("p7 "));
    ph.keys("/<esc>").await;
    assert!(ph.shows("▾ Top") || !ph.shows("# Top"), "still open");
    // Chords that aren't its own go on.
    ph.keys("<C-w>v").await;
    assert_eq!(ph.editor().tree.views().count(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_viewer_keeps_its_place_while_the_file_changes() {
    let mut ph = with_text(&format!("#[{}|]#{}", &PAGE[..1], &PAGE[1..])).await;
    ph.keys("<C-w>v m").await;
    ph.keys("nn<tab>nn").await;
    ph.keys("g/alpha body<ret>").await;
    assert_eq!(row(&mut ph), "alpha body");
    assert!(ph.shows("▸ Beta"));
    // Typed in the other split: a new section above.
    ph.keys("<C-w>hggO# New<ret>text<ret><esc>").await;
    assert!(ph.shows("▾ New") && ph.shows("▸ Beta"));
    ph.keys("<C-w>l").await;
    assert_eq!(row(&mut ph), "alpha body");
    ph.keys("gn").await;
    assert_eq!(row(&mut ph), "alpha body", "the search goes on");
    // Emptied, and filled again.
    ph.keys("<C-w>h%d").await;
    ph.keys("u").await;
    assert!(ph.shows("▾ Alpha"));
}

#[tokio::test(flavor = "multi_thread")]
async fn other_keys_go_past_the_markdown_viewer() {
    let mut ph = with_text(&format!("#[{}|]#{}", &PAGE[..1], &PAGE[1..])).await;
    ph.keys(" m").await;
    // The space menu, whose own keys are not the viewer's.
    ph.keys(" ").await;
    assert!(ph.shows("Find"), "{}", ph.screen().join("\n"));
    ph.keys("<esc>").await;
    assert!(ph.shows("▾ Title"));

    // An edit shows up.
    ph.keys(":insert-output echo fresh<ret>").await;
    assert!(ph.shows("fresh# Title"), "{}", ph.screen().join("\n"));
    assert!(ph.shows("▾ Alpha"));
    ph.keys(":earlier<ret>").await;

    // A split: the viewer keeps to its own, and the other takes the keys.
    ph.keys("<C-w>v").await;
    assert!(ph.shows("▾ Title"));
    ph.keys("q").await;
    assert!(ph.shows("▾ Title"), "q was for the other split");
    ph.keys("<C-w>h<C-w>q").await;
    assert!(!ph.shows("▾ Title"), "it goes with its split");

    // Another file, or typing, ends it.
    ph.keys(" m:new<ret>").await;
    assert!(!ph.shows("▾"));
    ph.keys(":bc!<ret> mi").await;
    assert_eq!(ph.editor().mode(), Mode::Insert);
    assert!(!ph.shows("▾ Title"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_viewer_by_mouse_and_from_a_panel() {
    let long: String = (0..200).map(|i| format!("para {i}\n\n")).collect();
    let mut ph = with_text(&format!("#[#|]# Long\n\n{long}")).await;
    ph.keys("<F1>").await;
    ph.keys("<Cmd-A>markdown<ret>").await;
    assert_eq!(ph.focused(), None, "the viewer is the editor's");
    assert_eq!(row(&mut ph), "▾ Long");
    // The cursor row never leaves the frame.
    for _ in 0..40 {
        ph.keys("j").await;
        row(&mut ph);
    }
    let (x, y) = ph.find("para");
    let cursor = place(&ph);
    ph.click(LEFT, x, y).await;
    ph.click(RIGHT, x, y).await;
    ph.drag((x, y), (x + 5, y + 3)).await;
    assert_eq!(place(&ph), cursor, "the file behind stays as it was");
    ph.keys("G").await;
    assert_eq!(row(&mut ph), "para 199");
    ph.mouse(Kind::ScrollUp, x, y).await;
    assert!(!ph.shows("para 199"));
    row(&mut ph);
}
