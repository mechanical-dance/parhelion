//! Writing and saving with ph's own keys, and reading Markdown.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn editing_and_saving_with_our_keys() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let (one, two) = (dir.path().join("one.phup"), dir.path().join("two.txt"));
    fs::write(&one, "one\ntwo\nthree\n")?;
    fs::write(&two, "gamma\n")?;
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
        .with_file(&one, None)
        .with_lang_loader(loader);
    let mut ph = Ph::new(app, 140, 50).await;

    // Copy a line and move it, also while typing. Each is undone by itself.
    ph.keys("jl<Cmd-d><A-S-down>").await;
    assert_eq!(ph.text(), "one\ntwo\nthree\ntwo\n");
    assert_eq!(ph.place(), (4, 2));
    ph.keys("uu").await;
    assert_eq!(ph.text(), "one\ntwo\nthree\n");
    ph.keys("ggiX<Cmd-d>Y<esc>").await;
    assert_eq!(ph.text(), "Xone\nXYone\ntwo\nthree\n");
    ph.keys("u").await;
    assert_eq!(ph.text(), "Xone\nXone\ntwo\nthree\n", "the typing alone");
    ph.keys("uu").await;
    assert_eq!(ph.text(), "one\ntwo\nthree\n");

    // Saving formats, until Find Action is told not to.
    ph.keys("i<Cmd-s>").await;
    assert_eq!(fs::read_to_string(&one)?, "ONE\nTWO\nTHREE\n");
    assert_eq!(ph.editor().mode(), Mode::Insert, "still typing");
    ph.keys("<esc><F4><Cmd-A>toggle format<ret>").await;
    assert!(ph.shows("Format on save: off"));
    ph.keys("<Cmd-A>").await;
    assert!(ph.row("Code: Duplicate Line").contains("Cmd+D"), "its key");
    ph.keys("duplicate<ret>").await;
    assert_eq!(ph.focused(), None, "it is about the editor");
    ph.keys("ggix<esc><Cmd-s>").await;
    assert!(fs::read_to_string(&one)?.starts_with("xONE\n"));

    // Open files are in the title row: go there, and close it from its menu.
    ph.keys(&format!(":open {}<ret>ia<esc>", two.display()))
        .await;
    assert!(ph.shows("two.txt •"), "changed");
    ph.keys("u").await;
    ph.click_on(LEFT, "one.phup").await;
    assert_eq!(ph.name(), "one.phup");
    ph.keys("<Cmd-]>").await;
    assert_eq!(ph.name(), "two.txt");
    ph.click_on(RIGHT, "one.phup").await;
    ph.click_on(LEFT, "Close  ").await;
    assert_eq!(ph.editor().documents().count(), 1);

    // The menu on code, and a theme that is only looked at.
    ph.click_on(RIGHT, "gamma").await;
    ph.click_on(LEFT, "Comment the line").await;
    assert_eq!(ph.text(), "# gamma\n");
    let was = ph.editor().theme.name().to_string();
    ph.keys("<space>t").await;
    ph.keys("dracula").await;
    assert_eq!(ph.editor().theme.name(), "dracula");
    ph.keys("<esc>").await;
    assert_eq!(ph.editor().theme.name(), was);
    Ok(())
}

const PAGE: &str =
    "# Title\n\nintro\n\n## Alpha\n\nalpha body\n\n## Beta\n\n### Deep\n\ntreasure\n";

/// The text of the row the viewer's cursor is on.
fn chosen(ph: &mut Ph) -> String {
    let screen = ph.screen();
    let row = screen.iter().find_map(|r| Some(r.split_once('▎')?.1));
    let row = row.unwrap_or_else(|| panic!("no cursor row:\n{}", screen.join("\n")));
    row.trim().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn markdown_is_read_while_it_is_written() {
    let text = format!("#[{}|]#{}", &PAGE[..1], &PAGE[1..]);
    let mut ph = Ph::new(AppBuilder::new().with_input_text(text), 100, 30).await;
    ph.keys("<C-w>v<space>m").await;
    assert_eq!(chosen(&mut ph), "▾ Title");
    ph.keys("n<tab>").await;
    assert_eq!(chosen(&mut ph), "▸ Alpha");
    assert!(ph.shows("▾ Beta"));
    // A match in what is folded opens it.
    ph.keys("n<tab>").await;
    assert!(ph.shows("▸ Beta") && !ph.shows("▾ Deep"));
    ph.keys("/treasure<ret>").await;
    assert_eq!(chosen(&mut ph), "treasure");
    assert!(ph.shows("▾ Beta") && ph.shows("▸ Alpha"));
    ph.keys("/alpha body<ret>").await;
    assert_eq!(chosen(&mut ph), "alpha body");
    assert_eq!(ph.text(), PAGE, "the file is not touched");

    // Written in the other split: it shows, and the place is kept.
    ph.keys("<C-w>hggO# New<ret>text<ret><esc>").await;
    assert!(ph.shows("▾ New"), "{}", ph.screen().join("\n"));
    ph.keys("<C-w>l").await;
    assert_eq!(chosen(&mut ph), "alpha body");
    // Panels go on working around it, and the mouse leaves the file alone.
    let place = ph.place();
    ph.keys("<F1><F1>").await;
    ph.click_on(LEFT, "▾ New").await;
    assert_eq!(ph.place(), place);
    ph.keys("q").await;
    assert!(!ph.shows("▾ New") && !ph.shows("▸ New"), "the source again");
}
