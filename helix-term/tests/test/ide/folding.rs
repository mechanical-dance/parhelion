//! Folding: what is hidden, how the cursor gets past it, and that nothing hidden is ever changed
//! or lost unseen.

use helix_core::{
    diagnostic::{Diagnostic, DiagnosticProvider, Range as DiagnosticRange, Severity},
    text_annotations::InlineAnnotation,
};
use helix_view::document::{DocumentInlayHints, DocumentInlayHintsId};

use super::*;

/// No language, so blocks come from the indentation.
const CODE: &str = "#[t|]#op\nfn a() {\n  x1\n  y1\n}\nzed\nfn b() {\n  w1\n}\nend\n";

async fn open(text: &str) -> Ph {
    Ph::new(AppBuilder::new().with_input_text(text), 60, 20).await
}

async fn open_file(name: &str, text: &str) -> (Ph, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, text).unwrap();
    let ph = Ph::new(AppBuilder::new().with_file(path, None), 60, 20).await;
    (ph, dir)
}

/// The primary cursor, counted from one.
fn place(ph: &Ph) -> (usize, usize) {
    let (view, doc) = helix_view::current_ref!(ph.app.editor);
    let text = doc.text().slice(..);
    let at = doc.selection(view.id).primary().cursor(text);
    let line = text.char_to_line(at);
    (line + 1, at - text.line_to_char(line) + 1)
}

fn line(ph: &Ph) -> usize {
    place(ph).0
}

fn selected(ph: &Ph) -> String {
    let (view, doc) = helix_view::current_ref!(ph.app.editor);
    let text = doc.text().slice(..);
    doc.selection(view.id).primary().fragment(text).into()
}

/// What the focused split shows, without the gutters and the empty rows.
fn shown(ph: &mut Ph) -> Vec<String> {
    let area = {
        let (view, doc) = helix_view::current_ref!(ph.app.editor);
        view.inner_area(doc)
    };
    let rows = ph.screen();
    rows[area.y as usize..area.bottom() as usize]
        .iter()
        .map(|row| {
            let row: String = row
                .chars()
                .skip(area.x as usize)
                .take(area.width as usize)
                .collect();
            row.trim_end().to_owned()
        })
        .filter(|row| !row.is_empty())
        .collect()
}

fn plain(text: &str) -> String {
    text.replace("#[", "").replace("|]#", "")
}

const A_FOLDED: [&str; 7] = ["top", "fn a() { ⋯", "zed", "fn b() {", "  w1", "}", "end"];
const ALL_FOLDED: [&str; 5] = ["top", "fn a() { ⋯", "zed", "fn b() { ⋯", "end"];

fn all_lines() -> Vec<String> {
    plain(CODE).lines().map(str::to_owned).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_keys_fold_and_expand() {
    let mut ph = open(CODE).await;
    // On the first line of the block, and inside it.
    for (fold, expand) in [("<Cmd-minus>", "<Cmd-=>"), ("zf", "zo"), ("za", "za")] {
        for from in ["2gg", "3gg", "4ggl", "5gg"] {
            ph.keys(from).await;
            ph.keys(fold).await;
            assert_eq!(shown(&mut ph), A_FOLDED, "{from}{fold}");
            assert_eq!(line(&ph), 2, "{from}{fold}: the cursor stays in sight");
            ph.keys(expand).await;
            assert_eq!(shown(&mut ph), all_lines(), "{from}{expand}");
        }
    }
    for (fold, expand) in [("<Cmd-_>", "<Cmd-+>"), ("zM", "zR")] {
        ph.keys(fold).await;
        assert_eq!(shown(&mut ph), ALL_FOLDED, "{fold}");
        ph.keys(expand).await;
        assert_eq!(shown(&mut ph), all_lines(), "{expand}");
    }
    // While typing, and the text stays as it was.
    ph.keys("3ggi<Cmd-minus>").await;
    assert_eq!(ph.editor().mode(), Mode::Insert);
    assert_eq!(shown(&mut ph), A_FOLDED);
    ph.keys("<Cmd-=><Cmd-_><Cmd-+><esc>").await;
    assert_eq!(ph.text(), plain(CODE));
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_to_fold_says_so() {
    let mut ph = open("#[a|]#\nb\n").await;
    ph.keys("zf").await;
    assert!(ph.shows("No block here"));
    ph.keys("zo").await;
    assert!(ph.shows("Nothing is folded here"));
}

#[tokio::test(flavor = "multi_thread")]
async fn blocks_inside_blocks() {
    let text = "#[a|]#\n  b\n    c\n    d\n  e\nf\n";
    let mut ph = open(text).await;
    ph.keys("3ggzf").await;
    assert_eq!(shown(&mut ph), ["a", "  b ⋯", "  e", "f"]);
    // Again takes the block around it, and that one remembers.
    ph.keys("zf").await;
    assert_eq!(shown(&mut ph), ["a ⋯", "f"]);
    ph.keys("zo").await;
    assert_eq!(shown(&mut ph), ["a", "  b ⋯", "  e", "f"]);
    ph.keys("zMzo").await;
    assert_eq!(shown(&mut ph), ["a", "  b ⋯", "  e", "f"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn lines_and_characters_are_stepped_over() {
    let mut ph = open(CODE).await;
    ph.keys("zMgg").await;
    let mut lines = vec![];
    for _ in 0..6 {
        lines.push(line(&ph));
        ph.keys("j").await;
    }
    assert_eq!(lines, [1, 2, 6, 7, 10, 11][..6].to_vec());
    for expected in [10, 7, 6, 2, 1, 1] {
        ph.keys("k").await;
        assert_eq!(line(&ph), expected);
    }
    ph.keys("3j").await;
    assert_eq!(line(&ph), 7);
    ph.keys("2k").await;
    assert_eq!(line(&ph), 2);
    // The line break at the end of the first line, then the next line in sight.
    ph.keys("glll").await;
    assert_eq!(place(&ph), (6, 1));
    ph.keys("h").await;
    assert_eq!(place(&ph), (2, 9));
    ph.keys("i<right><left><down><up><esc>").await;
    assert_eq!(shown(&mut ph), ALL_FOLDED, "nothing opened on the way");
}

#[tokio::test(flavor = "multi_thread")]
async fn words_are_stepped_over() {
    let mut ph = open(CODE).await;
    ph.keys("zM2gggl").await;
    for (keys, expected, words) in [
        ("w", 6, "zed"),
        ("b", 6, "zed"),
        ("b", 2, "{"),
        ("e", 6, "zed"),
        ("glW", 7, "fn "),
        ("3b", 2, "{"),
    ] {
        ph.keys(keys).await;
        assert_eq!(
            (line(&ph), selected(&ph).as_str()),
            (expected, words),
            "{keys}"
        );
    }
    ph.keys("2gggli<A-f>").await;
    assert_eq!(place(&ph), (2, 9));
    ph.keys("<A-f>").await;
    assert_eq!(place(&ph), (6, 4));
    ph.keys("<A-b><A-b>").await;
    assert_eq!(place(&ph), (2, 8));
    ph.keys("<esc>").await;
    assert_eq!(shown(&mut ph), ALL_FOLDED);
    // Selecting goes over it too, and takes all of it or nothing.
    ph.keys("2ggglvw<esc>").await;
    assert_eq!(selected(&ph), "{\n  x1\n  y1\n}\nzed");
    assert_eq!(shown(&mut ph), ALL_FOLDED);
}

#[tokio::test(flavor = "multi_thread")]
async fn landing_inside_opens_it() {
    let mut ph = open(CODE).await;
    // By line number, by search, by the end of the text, by matching bracket, by paragraph.
    for (keys, at) in [
        ("3gg", (3, 1)),
        (":4<ret>", (4, 1)),
        ("gg/y1<ret>", (4, 4)),
        ("ge?x1<ret>", (3, 4)),
        ("2ggglmm", (5, 1)),
        ("2ggfx", (3, 3)),
    ] {
        ph.keys("<esc>;zMgg").await;
        assert_eq!(shown(&mut ph), ALL_FOLDED);
        ph.keys(keys).await;
        assert_eq!(place(&ph), at, "{keys}");
        assert!(ph.shows("  x1") && ph.shows("  y1"), "{keys}");
        assert!(!ph.shows("  w1"), "{keys}: the other stays folded");
    }
    let mut ph = open("#[a|]#\nb\n  c\n").await;
    ph.keys("zMge").await;
    assert_eq!(line(&ph), 3);
    assert_eq!(shown(&mut ph), ["a", "b", "  c"]);
    // Every block around the place opens.
    let mut ph = open("#[a|]#\n  b\n    c\nd\n").await;
    ph.keys("zM/c<ret>").await;
    assert_eq!(shown(&mut ph), ["a", "  b", "    c", "d"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_look_on_the_way_opens_nothing() {
    // The search goes to `co` before the last letter is typed.
    let mut ph = open("#[t|]#op\na {\n  co\n}\nb {\n  cow\n}\nend\n").await;
    let folded = ["top", "a { ⋯", "b { ⋯", "end"];
    ph.keys("zM/co").await;
    assert_eq!(shown(&mut ph), ["top", "a {", "  co", "}", "b { ⋯", "end"]);
    ph.keys("w").await;
    let found = ["top", "a { ⋯", "b {", "  cow", "}", "end"];
    assert_eq!(shown(&mut ph), found);
    ph.keys("<esc>").await;
    assert_eq!(shown(&mut ph), folded, "never mind");
    assert_eq!(line(&ph), 1);
    ph.keys("/cow<ret>").await;
    assert_eq!(shown(&mut ph), found);
    assert_eq!(line(&ph), 6);
    // A line number goes to the one with its first digit.
    let mut ph = open(&format!("#[a|]#\n  b\n  c\n{}", "a\n  b\n  c\n".repeat(9))).await;
    ph.keys("zM").await;
    let folded = shown(&mut ph);
    assert_eq!(folded, ["a ⋯"; 10]);
    ph.keys(":2").await;
    assert_eq!(shown(&mut ph)[..4], ["a", "  b", "  c", "a ⋯"]);
    ph.keys("<esc>").await;
    assert_eq!((shown(&mut ph), line(&ph)), (folded.clone(), 1));
    ph.keys(":23<ret>").await;
    let mut found = folded;
    found.splice(7..8, ["a", "  b", "  c"].map(str::to_owned));
    assert_eq!((shown(&mut ph), line(&ph)), (found, 23));
    // What is folded or expanded after that stays so, also after something that is no number.
    ph.keys("zMgg:1<ret>").await;
    assert_eq!(shown(&mut ph), ["a ⋯"; 10]);
    ph.keys(":2x<ret>").await;
    ph.keys("zR:4<ret>").await;
    assert!(!ph.shows("⋯"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_selection_has_all_of_a_fold() {
    let mut ph = open(CODE).await;
    ph.keys("zMggvjj").await;
    assert_eq!(shown(&mut ph), ALL_FOLDED);
    assert_eq!(selected(&ph), "top\nfn a() {\n  x1\n  y1\n}\nz");
    // The placeholder shows that what it stands for is selected.
    let (x, y) = ph.find("⋯");
    let (x2, y2) = ph.find("fn a");
    let bg = |ph: &mut Ph, x: u16, y: u16| ph.app.parts().1.buffer()[(x, y)].bg;
    let selection = bg(&mut ph, x2, y2);
    assert_eq!(bg(&mut ph, x, y), selection);
    ph.keys("y;").await;
    assert_ne!(bg(&mut ph, x, y), selection);
    // Yanked whole, and what is pasted can be seen.
    ph.keys("gep").await;
    assert!(ph.text().contains("etop\nfn a() {\n  x1\n  y1\n}\nznd\n"));
    ph.keys("uzMggvjjd").await;
    assert_eq!(ph.text(), "ed\nfn b() {\n  w1\n}\nend\n");
    assert_eq!(shown(&mut ph), ["ed", "fn b() { ⋯", "end"]);
    ph.keys("u").await;
    assert_eq!(ph.text(), plain(CODE), "all of it is back");
    assert!(ph.shows("  x1"), "and in sight");
}

#[tokio::test(flavor = "multi_thread")]
async fn hidden_text_does_not_go_with_its_first_line() {
    for keys in [
        "glld",    // its line break
        "J",       // joined with the next
        "o1<esc>", // a line below it
        "glla1",   // typed after the line break
        "<Cmd-d>", // duplicated
        "<A-S-down>",
    ] {
        let mut ph = open(CODE).await;
        ph.keys("zM2gg").await;
        ph.keys(keys).await;
        ph.keys("<esc>").await;
        for hidden in ["x1", "y1"] {
            assert!(ph.text().contains(hidden), "{keys} kept {hidden}");
            assert!(ph.shows(hidden), "{keys} shows {hidden}");
        }
        assert!(!ph.shows("w1"), "{keys}: the other stays folded");
    }
    // The line below pulled up to it.
    let mut ph = open(CODE).await;
    ph.keys("2ggzfji<backspace><esc>").await;
    assert!(ph.shows("}zed"));
}

const A: &str = "fn a() {\n  x1\n  y1\n}\n";
const B: &str = "fn b() {\n  w1\n}\n";

#[tokio::test(flavor = "multi_thread")]
async fn x_takes_the_whole_block() {
    let mut ph = open(CODE).await;
    ph.keys("zM2ggx").await;
    assert_eq!(selected(&ph), A);
    // On by lines in sight, and by whole blocks where they are folded.
    ph.keys("x").await;
    assert_eq!(selected(&ph), format!("{A}zed\n"));
    ph.keys("x").await;
    assert_eq!(selected(&ph), format!("{A}zed\n{B}"));
    ph.keys("xxx").await;
    assert_eq!(selected(&ph), format!("{A}zed\n{B}end\n"));
    for (keys, expected) in [
        ("gg3x", format!("top\n{A}zed\n")),
        ("2ggv2x<esc>", format!("{A}zed\n")),
        ("2ggvx<esc>", A.into()),
        ("2ggX", A.into()),
        ("2ggXX", A.into()),
        ("ggvjX<esc>", format!("top\n{A}")),
        ("6ggvkX<esc>", format!("{A}zed\n")),
        // Shrinking to whole lines leaves a block whole or leaves it out.
        ("2ggX<A-x>", A.into()),
        ("2ggvjgl<A-x><esc>", A.into()),
        ("2gglvjjX<A-x><esc>", format!("{A}zed\n{B}")),
        ("2gglvjx<esc><A-x>", format!("{A}zed\n")),
        ("2gglvjj<A-x><esc>", "zed\n".into()),
    ] {
        ph.keys("<esc>").await;
        ph.keys(keys).await;
        assert_eq!(selected(&ph), expected, "{keys}");
        assert_eq!(shown(&mut ph), ALL_FOLDED, "{keys}");
    }
    // The others, which have no key.
    let mut ph = open_with_line_keys(CODE).await;
    for (keys, expected) in [
        ("6gg<F6>", "zed\n".into()),
        ("6gg<F6><F6>", format!("{A}zed\n")),
        ("6gg3<F6>", format!("top\n{A}zed\n")),
        ("2gg<F7><F7>", format!("{A}zed\n")),
        ("2gg<F7><F7><F8>", A.into()),
        ("2gg<F7><F7><F8><F8>", format!("top\n{A}")),
        ("2gg<F8><F8><F7>", A.into()),
    ] {
        ph.keys("zM").await;
        ph.keys(keys).await;
        assert_eq!(selected(&ph), expected, "{keys}");
        assert_eq!(shown(&mut ph), ALL_FOLDED, "{keys}");
    }
}

/// F6 extends up by lines, F7 and F8 select down and up.
async fn open_with_line_keys(text: &str) -> Ph {
    let mut config = test_config();
    config.editor.idle_timeout = Duration::from_millis(30);
    let keys =
        "[normal]\nF6 = 'extend_line_above'\nF7 = 'select_line_below'\nF8 = 'select_line_above'";
    helix_term::keymap::merge_keys(&mut config.keys, toml::from_str(keys).unwrap());
    Ph::with_config(AppBuilder::new().with_input_text(text), config, 60, 20).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_block_is_deleted_copied_and_changed_whole() {
    let mut ph = open(CODE).await;
    ph.keys("zM2ggxd").await;
    assert_eq!(ph.text(), plain(CODE).replace(A, ""));
    assert_eq!(shown(&mut ph), ["top", "zed", "fn b() { ⋯", "end"]);
    ph.keys("u").await;
    assert_eq!(ph.text(), plain(CODE));
    assert!(ph.shows("  x1") && !ph.shows("  w1"), "back, and in sight");
    ph.keys("zM2ggxyp").await;
    assert_eq!(ph.text(), plain(CODE).replace(A, &A.repeat(2)));
    ph.keys("uzM2ggxc1<esc>").await;
    assert_eq!(ph.text(), plain(CODE).replace(A, "1\n"));
    // Again on the next one, by a macro.
    let mut ph = open(CODE).await;
    ph.keys("zM2ggQxdQ").await;
    ph.keys("jq").await;
    assert_eq!(ph.text(), "top\nzed\nend\n");
    // Two of them at once, with what is typed instead repeated on a third.
    let text = format!("#[t|]#op\n{A}zed\n{B}end\n{B}");
    let mut ph = open(&text).await;
    ph.keys("zM%s^fn<ret>xd").await;
    assert_eq!(ph.text(), "top\nzed\nend\n");
    ph.keys("u").await;
    assert_eq!(ph.text(), plain(&text));
}

/// The selection ends on the last hidden line, but the cursor shows on the first line, and what
/// works on the cursor's line works on that one.
#[tokio::test(flavor = "multi_thread")]
async fn after_x_the_cursor_is_on_the_first_line() {
    let mut ph = open(CODE).await;
    ph.keys("zM2gg").await;
    let (x, y) = ph.find("fn a");
    ph.keys("x").await;
    let at = ph.editor().cursor().0.unwrap();
    assert_eq!((at.col as u16, at.row as u16), (x + 8, y));
    assert!(ph.shows(" 2:9 "), "{}", ph.screen().join("\n"));
    ph.keys(":set line-number relative<ret>").await;
    let rows = ph.screen();
    let number = |row: usize| rows[y as usize + row - 1].trim().chars().next();
    let numbers = [number(0), number(1), number(2), number(3)];
    assert_eq!(numbers, ['1', '2', '1', '2'].map(Some));
    ph.keys(":set line-number absolute<ret>").await;
    for (keys, at) in [
        (";", (2, 9)),
        ("gl", (2, 8)),
        ("gh", (2, 1)),
        ("gs", (2, 1)),
        ("j", (6, 4)),
        ("k", (1, 4)),
        ("h", (2, 8)),
        ("l", (6, 1)),
        ("w", (6, 3)),
        ("b", (2, 8)),
    ] {
        ph.keys("2ggx").await;
        ph.keys(keys).await;
        assert_eq!(
            (place(&ph), shown(&mut ph)),
            (at, ALL_FOLDED.map(Into::into).into()),
            "{keys}"
        );
    }
    ph.keys("2ggxo1<esc>").await;
    assert_eq!(shown(&mut ph)[1..4], ["fn a() { ⋯", "1", "zed"]);
    ph.keys("uzM2ggxO1<esc>").await;
    assert_eq!(shown(&mut ph)[..3], ["top", "1", "fn a() { ⋯"]);
    ph.keys("uzM2ggx<Cmd-d>").await;
    assert_eq!(ph.text().matches("fn a() {\n").count(), 2);
    ph.keys("uzM2ggx<A-S-up>").await;
    assert!(ph.text().starts_with("fn a() {\ntop\n"));
}

/// While typing, a key never takes hidden text away: it shows it, and works when pressed again.
#[tokio::test(flavor = "multi_thread")]
async fn hidden_words_are_shown_before_they_go() {
    for keys in ["6ggi<C-w>", "6ggi<A-backspace>", "2ggA<A-d>", "2ggA<A-del>"] {
        let mut ph = open(CODE).await;
        ph.keys("zM").await;
        ph.keys(keys).await;
        assert_eq!(ph.text(), plain(CODE), "{keys}");
        assert!(ph.shows("  x1") && !ph.shows("  w1"), "{keys}");
    }
    // In sight, it works as ever.
    let mut ph = open(CODE).await;
    ph.keys("zM2ggA<A-d><A-d><esc>").await;
    assert!(!ph.text().contains("x1") && ph.text().contains("y1"));
    // What repeats several keys at once stops there, `.` as well as a macro.
    let mut ph = open(CODE).await;
    ph.keys("ggA<A-d><A-d><esc>u").await;
    assert_eq!(ph.text(), plain(CODE));
    for repeat in [".", "3."] {
        ph.keys("zM2gg").await;
        ph.keys(repeat).await;
        assert_eq!(ph.text(), plain(CODE), "{repeat}");
        assert!(ph.shows("  x1") && !ph.shows("  w1"), "{repeat}");
        assert_eq!(ph.editor().mode(), Mode::Normal, "{repeat}");
    }
    ph.keys("ggQA<A-d><A-d><esc>Qu").await;
    ph.keys("zM2gg3q").await;
    assert_eq!(ph.text(), plain(CODE));
    assert!(ph.shows("  x1") && !ph.shows("  w1"));
    assert_eq!(ph.editor().mode(), Mode::Normal);
    // And once in sight it goes.
    ph.keys("q").await;
    assert!(!ph.text().contains("x1"));
}

#[tokio::test(flavor = "multi_thread")]
async fn no_count_is_too_many() {
    let mut ph = open(CODE).await;
    ph.keys("zMgg99999999l").await;
    assert_eq!(line(&ph), 11);
    ph.keys("99999999h").await;
    assert_eq!(line(&ph), 1);
    ph.keys("99999999w").await;
    ph.keys("99999999b99999999j99999999k99999999x").await;
    assert_eq!(selected(&ph), plain(CODE));
    assert_eq!(shown(&mut ph), ALL_FOLDED);
}

#[tokio::test(flavor = "multi_thread")]
async fn edits_across_a_fold_open_it() {
    for (keys, text) in [
        ("<gt>", "    y1"),
        ("r-", "----"),
        ("~", "  Y1"),
        ("<Cmd-/>", "#   y1"),
    ] {
        let mut ph = open(CODE).await;
        ph.keys("zMggvjj").await;
        ph.keys(keys).await;
        assert!(ph.shows(text), "{keys}: {}", ph.screen().join("\n"));
        assert!(!ph.shows("w1"), "{keys}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn folds_move_with_the_text() {
    let mut ph = open(CODE).await;
    ph.keys("zMggOnew<ret>lines<esc>").await;
    let more = |ph: &mut Ph| shown(ph).join("|");
    assert_eq!(more(&mut ph), "new|lines|top|fn a() { ⋯|zed|fn b() { ⋯|end");
    ph.keys("u").await;
    assert_eq!(shown(&mut ph), ALL_FOLDED);
    ph.keys("U").await;
    assert!(ph.shows("fn a() { ⋯") && ph.shows("fn b() { ⋯"));
    ph.keys("u").await;
    // On the first line itself, also at its end.
    ph.keys("2ggiab<esc>A # c<esc>").await;
    assert!(ph.shows("abfn a() { # c ⋯"));
    // A line opened above what follows a fold is not in the fold.
    ph.keys("6ggO1<esc>").await;
    assert_eq!(more(&mut ph), "top|abfn a() { # c ⋯|1|zed|fn b() { ⋯|end");
    ph.keys("kyyjxd").await;
    ph.keys("xd").await;
    assert_eq!(more(&mut ph), "top|abfn a() { # c ⋯|fn b() { ⋯|end");
    ph.keys("kxd").await;
    assert_eq!(more(&mut ph), "top|fn b() { ⋯|end");
}

#[tokio::test(flavor = "multi_thread")]
async fn undo_and_redo_show_what_they_change() {
    let mut ph = open(CODE).await;
    ph.keys("3ggA!<esc>10ggA?<esc>zM").await;
    assert_eq!(shown(&mut ph)[4], "end?");
    ph.keys("u").await;
    assert_eq!(shown(&mut ph), ALL_FOLDED, "that was the last line");
    ph.keys("ggu").await;
    assert_eq!(ph.text(), plain(CODE));
    assert!(ph.shows("  x1") && !ph.shows("  w1"));
    assert_eq!(line(&ph), 3);
    ph.keys("zMggU").await;
    assert!(ph.shows("  x1!") && !ph.shows("  w1"));
}

#[tokio::test(flavor = "multi_thread")]
async fn several_cursors() {
    let mut ph = open(CODE).await;
    ph.keys("%s[xw]1<ret>zf").await;
    assert_eq!(shown(&mut ph), ALL_FOLDED);
    // Each is on the first line of its block, and they go on from there.
    ph.keys("i_").await;
    assert_eq!(ph.text().matches("\n_fn").count(), 2);
    ph.keys("<esc>").await;
    assert!(ph.shows("_fn a() { ⋯") && ph.shows("_fn b() { ⋯"));
    ph.keys("zo").await;
    assert!(ph.shows("  x1") && ph.shows("  w1"));
    // Two in one block become one.
    ph.keys("<esc>,;3ggCzf").await;
    let (view, doc) = helix_view::current_ref!(ph.app.editor);
    assert_eq!(doc.selection(view.id).len(), 1);
    // One of several lands inside.
    ph.keys("zM%s1<ret>").await;
    assert!(ph.shows("  x1") && ph.shows("  y1") && ph.shows("  w1"));
}

#[tokio::test(flavor = "multi_thread")]
async fn soft_wrapped_lines() {
    let long = "word ".repeat(20);
    let text = format!("#[t|]#op\n{long}{{\n  {long}\n  y1\n}}\nzed {long}\nend\n");
    let mut ph = open(&text).await;
    ph.keys(":set soft-wrap.enable true<ret>").await;
    ph.keys("2ggzf").await;
    assert_eq!(line(&ph), 2);
    let rows = shown(&mut ph);
    let zed = rows.iter().position(|r| r.contains("zed")).unwrap();
    assert!(rows[zed - 1].ends_with('⋯'), "{rows:?}");
    // By rows on the screen: down through the wrapped line, over the fold, and back.
    let mut lines = vec![];
    for _ in 0..zed {
        lines.push(line(&ph));
        ph.keys("j").await;
    }
    lines.dedup();
    assert_eq!(lines, [2, 6]);
    assert!(ph.shows("⋯"));
    ph.keys("ggjjjjjjkkkkkk").await;
    assert_eq!(line(&ph), 1);
    // The placeholder has room even where the line ends at the edge.
    let width = {
        let (view, doc) = helix_view::current_ref!(ph.app.editor);
        view.inner_area(doc).width as usize
    };
    for n in width - 4..width + 3 {
        let head = "a".repeat(n - 1);
        let mut ph = open(&format!("#[{head}|]#:\n  b\nc\n")).await;
        ph.keys(":set soft-wrap.enable true<ret>ggzf").await;
        assert!(ph.shows("⋯"), "{n}: {}", ph.screen().join("\n"));
        assert!(!ph.shows("  b"));
        // Without wrapping too.
        ph.keys(":set soft-wrap.enable false<ret>").await;
        assert!(ph.shows("⋯"), "{n}: {}", ph.screen().join("\n"));
        let (x, y) = ph.find("⋯");
        ph.click(LEFT, x, y).await;
        assert!(ph.shows("  b"), "{n}: a click opens it there too");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn splits_fold_on_their_own() {
    let mut ph = open(CODE).await;
    ph.keys("<C-w>v").await;
    ph.keys("zM").await;
    assert_eq!(shown(&mut ph), ALL_FOLDED);
    ph.keys("<C-w>w").await;
    assert_eq!(shown(&mut ph), all_lines());
    // Moving about here leaves the other alone; an edit there shows.
    ph.keys("3ggj").await;
    ph.keys("<C-w>w").await;
    assert_eq!(shown(&mut ph), ALL_FOLDED);
    ph.keys("<C-w>w").await;
    ph.keys("ggOabove<esc>").await;
    ph.keys("<C-w>w").await;
    assert_eq!(shown(&mut ph)[1..], ALL_FOLDED);
    ph.keys("<C-w>w").await;
    ph.keys("5ggA!<esc>").await;
    ph.keys("<C-w>w").await;
    assert!(ph.shows("  y1!"));
    let rows = shown(&mut ph);
    assert!(rows.contains(&"  y1!".into()) && rows.contains(&"fn b() { ⋯".into()));
    // A fold is still there after a look at another file.
    ph.keys(":new<ret>").await;
    ph.keys(":buffer-close<ret>").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_on_the_placeholder_opens_it() {
    let mut ph = open(CODE).await;
    ph.keys("zMgg").await;
    let (x, y) = ph.find("⋯");
    // Beside it is the end of the line.
    for dx in [-1i32, 1, 4] {
        ph.click(LEFT, (x as i32 + dx) as u16, y).await;
        assert_eq!(shown(&mut ph), ALL_FOLDED, "{dx}");
        assert_eq!(line(&ph), 2);
    }
    // Rows are lines in sight.
    let (zx, zy) = ph.find("zed");
    ph.click(LEFT, zx, zy).await;
    assert_eq!(place(&ph), (6, 1));
    ph.click(LEFT, x, y).await;
    assert_eq!(shown(&mut ph)[1..5], ["fn a() {", "  x1", "  y1", "}"]);
    assert!(ph.shows("fn b() { ⋯"));
    assert_eq!(line(&ph), 6, "the cursor stays where it was");
    // Dragging over one selects it.
    let mut ph = open(CODE).await;
    ph.keys("zMgg").await;
    let (from, to) = (ph.find("top"), ph.find("zed"));
    ph.drag(from, to).await;
    assert_eq!(selected(&ph), "top\nfn a() {\n  x1\n  y1\n}\nz");
    assert_eq!(shown(&mut ph), ALL_FOLDED);
    // Below the text is the last line, and that opens nothing.
    ph.click(LEFT, zx, 15).await;
    assert_eq!(shown(&mut ph), ALL_FOLDED);
    // The split that doesn't have focus.
    ph.keys("<C-w>v").await;
    ph.keys("zM").await;
    let (x, y) = ph.find("⋯");
    ph.keys("<C-w>w").await;
    ph.click(LEFT, x, y).await;
    assert!(ph.shows("  x1"));
}

/// The marks beside the line numbers in the focused split, one for each row down to the last that
/// has any.
fn marks(ph: &mut Ph) -> String {
    let (x, area) = marks_at(ph);
    let rows = ph.screen();
    let rows = &rows[area.y as usize..area.bottom() as usize];
    let marks: String = rows
        .iter()
        .map(|r| r.chars().nth(x as usize).unwrap())
        .collect();
    marks.trim_end().to_owned()
}

/// The column of the marks, and where the text is.
fn marks_at(ph: &Ph) -> (u16, Rect) {
    let (view, doc) = helix_view::current_ref!(ph.app.editor);
    let area = view.inner_area(doc);
    // The space between the line numbers and the changes.
    (area.x - 2, area)
}

#[tokio::test(flavor = "multi_thread")]
async fn marks_show_what_can_be_folded() {
    let mut ph = open(CODE).await;
    let all = " ▾    ▾";
    assert_eq!(marks(&mut ph), all);
    ph.keys("2ggzf").await;
    assert_eq!(marks(&mut ph), " ▸ ▾");
    ph.keys("zM").await;
    assert_eq!(marks(&mut ph), " ▸ ▸");
    ph.keys("zR").await;
    assert_eq!(marks(&mut ph), all);
    // They go along with edits, also while typing.
    ph.keys("ggO").await;
    assert_eq!(marks(&mut ph), format!(" {all}"));
    ph.keys("a<ret>  b<esc>").await;
    assert_eq!(marks(&mut ph), format!("▾ {all}"));
    ph.keys("u").await;
    assert_eq!(marks(&mut ph), all);
    // The marks are quieter than the line numbers, and the text is where it was.
    let (x, area) = marks_at(&ph);
    let buffer = ph.app.parts().1.buffer();
    let color = |x, y| buffer[(x, y)].fg;
    assert_ne!(color(x, area.y + 1), color(x - 1, area.y + 1));
    assert_eq!(ph.find("fn a").0, area.x);
}

#[tokio::test(flavor = "multi_thread")]
async fn marks_follow_scrolling_and_wrapping() {
    let text = format!("#[a|]#\n  b\n{}", "a\n  b\n".repeat(60));
    let mut ph = open(&text).await;
    let (_, area) = marks_at(&ph);
    let even = "▾ ".repeat((area.height as usize).div_ceil(2));
    let even = even.trim_end();
    assert_eq!(marks(&mut ph), even);
    // Wherever it is scrolled to, they are on the lines that a block starts on.
    for keys in ["41ggzt", "42ggzt", "zz", "60ggzb", "gg"] {
        ph.keys(keys).await;
        let row = shown(&mut ph).iter().position(|line| line == "a").unwrap();
        assert_eq!(marks(&mut ph).chars().position(|c| c == '▾'), Some(row));
        assert!(marks(&mut ph).trim_start().starts_with("▾ ▾ ▾"), "{keys}");
    }
    ph.keys("zM").await;
    assert_eq!(marks(&mut ph), "▸".repeat(area.height as usize));

    let long = "word ".repeat(30);
    let mut ph = open(&format!("#[a|]#{long}\n  b\nc\n")).await;
    ph.keys(":set soft-wrap.enable true<ret>").await;
    assert_eq!(marks(&mut ph), "▾", "only on the first row");
    let (x, area) = marks_at(&ph);
    ph.click(LEFT, x, area.y + 1).await;
    assert!(ph.shows("  b"), "nothing to click on the second row");
    ph.click(LEFT, x, area.y).await;
    assert!(!ph.shows("  b"));
    assert_eq!(marks(&mut ph), "▸");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_on_a_mark_folds_and_expands() {
    let mut ph = open(CODE).await;
    let (x, area) = marks_at(&ph);
    ph.keys("6gg").await;
    ph.click(LEFT, x, area.y + 1).await;
    assert_eq!(shown(&mut ph), A_FOLDED);
    assert_eq!(line(&ph), 6, "the cursor stays where it was");
    ph.click(LEFT, x, area.y + 3).await;
    assert_eq!(shown(&mut ph), ALL_FOLDED);
    // No mark there, and below the text.
    for y in [0, 2, 4, 8] {
        ph.click(LEFT, x, area.y + y).await;
        assert_eq!(shown(&mut ph), ALL_FOLDED, "{y}");
    }
    ph.click(LEFT, x, area.y + 1).await;
    assert!(ph.shows("  y1") && !ph.shows("  w1"));
    // From inside a block, the cursor goes to its first line.
    ph.keys("zR3gg").await;
    ph.click(LEFT, x, area.y + 1).await;
    assert_eq!(
        (shown(&mut ph), line(&ph)),
        (A_FOLDED.map(str::to_owned).to_vec(), 2)
    );
    // Folds inside are remembered, and the text scrolled sideways changes nothing.
    let mut ph = open("#[a|]#\n  b\n    c\n  e\nf\n").await;
    ph.click(LEFT, x, area.y + 1).await;
    ph.click(LEFT, x, area.y).await;
    assert_eq!(shown(&mut ph), ["a ⋯", "f"]);
    ph.click(LEFT, x, area.y).await;
    assert_eq!(shown(&mut ph), ["a", "  b ⋯", "  e", "f"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn marks_in_splits_and_other_languages() {
    let mut ph = open(CODE).await;
    ph.keys("<C-w>v").await;
    let right = marks_at(&ph);
    ph.keys("zM").await;
    assert_eq!(marks(&mut ph), " ▸ ▸");
    ph.keys("<C-w>w").await;
    assert_eq!(marks(&mut ph), " ▾    ▾", "each split has its own");
    // A click in the other one goes there.
    ph.click(LEFT, right.0, right.1.y + 1).await;
    assert_eq!(marks_at(&ph).0, right.0);
    assert_eq!(marks(&mut ph), " ▾    ▸");

    // The same text has other blocks once there is a syntax tree.
    let mut ph = open("#[f|]#oo(\na,\nb,\n);\n").await;
    assert_eq!(marks(&mut ph), "");
    ph.keys(":set-language rust<ret>").await;
    assert_eq!(marks(&mut ph), "▾");
    ph.keys(":set-language text<ret>").await;
    assert_eq!(marks(&mut ph), "");
    // Without the space for them there are none, and nothing to click.
    let mut ph = open(CODE).await;
    ph.keys(":set gutters.layout [\"line-numbers\"]<ret>").await;
    assert!(!ph.shows("▾"));
}

/// Whatever is pressed, no word that is hidden goes away unless a selection had all of its fold.
/// And the cursors are always in sight.
#[tokio::test(flavor = "multi_thread")]
async fn no_key_loses_what_is_hidden() {
    const KEYS: &str =
        "j j k k h l w b e x x X <A-x> v ; <A-;> , C <A-C> % d c y p P R J <lt> <gt> ~ r_ \
        o O i a I A <esc> <esc> <esc> <C-w> <C-u> <C-k> <A-d> <backspace> <del> <ret> <tab> q1 \
        u U . zf zf za zo zM zM zM zR gg ge gl gh mm md{ mi{ <Cmd-/> <Cmd-d> <A-S-up> <A-S-down> \
        :sort<ret> :reflow<ret> |cat<ret> s\\w+<ret> <A-s> <C-a> <C-d> <C-u> ) ( <Cmd-minus> \
        <C-w>v <C-w>w <A-b> <A-f> <home> <end> t{ f} ]p [p <space>c = & _";
    let keys: Vec<&str> = KEYS.split_whitespace().collect();
    let text = "#[top|]#\naa0 {\n  ab1 ac1\n  ad2 {\n    ae3\n    af4 ag4\n  }\n}\nah5\nai6 {\n  \
                aj7\n}\n\nak8 {\n\tal9\n\tam10 an10\n}\nao11\n";
    // Any other number presses other keys.
    let seed: u64 = std::env::var("PH_SEED").map_or(1, |n| n.parse().unwrap());
    let mut dice = seed * 7919 + 13;
    // How often there was something to lose.
    let mut could = 0;
    for _ in 0..5 {
        let mut ph = open(text).await;
        ph.keys("zM").await;
        let mut pressed = String::new();
        for _ in 0..40 {
            dice = dice
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let key = keys[(dice >> 33) as usize % keys.len()];
            let before = {
                let (view, doc) = helix_view::current_ref!(ph.app.editor);
                let selection = doc.selection(view.id).clone();
                let whole = |fold: &std::ops::Range<usize>| {
                    let mut ranges = selection.iter();
                    ranges.any(|r| r.from() < fold.start && fold.end <= r.to())
                };
                let folds = doc.hidden(view.id).iter().filter(|fold| !whole(fold));
                let words = folds.map(|fold| doc.text().slice(fold.clone()).to_string());
                words.collect::<String>()
            };
            could += before.contains(char::is_alphanumeric) as usize;
            pressed.push_str(key);
            pressed.push(' ');
            let id = doc!(ph.app.editor).id();
            ph.keys(key).await;
            let (view, doc) = helix_view::current_ref!(ph.app.editor);
            // `<C-w>` and `f` went to another file.
            if doc.id() != id {
                break;
            }
            // A cursor is only on a hidden line when it ends a selection of the whole fold.
            for range in doc.selection(view.id) {
                let at = range.cursor(doc.text().slice(..));
                let mut hidden = doc.hidden(view.id).iter();
                let fold = hidden.find(|fold| fold.contains(&at));
                assert!(
                    fold.is_none_or(|fold| range.from() < fold.start && fold.end <= range.to()),
                    "seed {seed}: {pressed}"
                );
            }
            // Going back in time is meant to take things away, and `.` is many keys: one of them
            // may open a fold for the next.
            if ["u", "U", "."].contains(&key) {
                continue;
            }
            let after = doc.text().to_string();
            for word in before.split(|c: char| !c.is_alphanumeric()) {
                let count = |text: &str| text.matches(word).count();
                assert!(
                    word.is_empty() || count(&before) <= count(&after),
                    "seed {seed}: {word} went with {pressed}\n{after}"
                );
            }
        }
    }
    assert!(could > 50, "{could}");
}

/// Blocks of ten lines: a first line and nine to hide.
fn blocks(n: usize) -> String {
    (0..n)
        .map(|i| {
            let inside: String = (1..10).map(|j| format!("  in {i} {j}\n")).collect();
            format!("block {i}\n{inside}")
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_and_scrolling_go_by_rows() {
    let (mut ph, _dir) = open_file("a.txt", &blocks(100)).await;
    ph.keys("zM").await;
    let height = shown(&mut ph).len();
    assert_eq!(
        shown(&mut ph)[height - 1],
        format!("block {} ⋯", height - 1)
    );
    for keys in [
        "<C-f>",
        "<C-d>",
        "<C-u>",
        "<C-b>",
        "Zjjjj<esc>",
        "zz",
        "zt",
        "zb",
    ] {
        ph.keys("ggzM30jzz").await;
        ph.keys(keys).await;
        let rows = shown(&mut ph);
        assert_eq!(rows.len(), height, "{keys}: {rows:?}");
        let first: usize = rows[0].split(' ').nth(1).unwrap().parse().unwrap();
        for (i, row) in rows.iter().enumerate() {
            assert_eq!(*row, format!("block {} ⋯", first + i), "{keys}");
        }
        assert_eq!(line(&ph) % 10, 1, "{keys}: on a line in sight");
    }
    // The first, middle and last row.
    ph.keys("ggzM").await;
    for (keys, row) in [("gb", height - 6), ("gt", 5), ("gc", (height - 1) / 2)] {
        ph.keys(keys).await;
        assert_eq!(line(&ph), row * 10 + 1, "{keys}");
    }
    ph.keys("gg").await;
    let (x, y) = ph.find("block 3");
    ph.mouse(Kind::ScrollDown, x, y).await;
    assert_eq!(shown(&mut ph)[0], "block 3 ⋯");
    ph.mouse(Kind::ScrollUp, x, y).await;
    assert_eq!(shown(&mut ph)[0], "block 0 ⋯");
    // The last line is in the last block.
    ph.keys("ge").await;
    assert!(ph.shows("block 98 ⋯") && ph.shows("  in 99 9"));
    // Folding while far down.
    ph.keys("zR555ggzz").await;
    ph.keys("zM").await;
    assert_eq!(line(&ph), 551);
    assert!(ph.shows("block 55 ⋯") && ph.shows("block 56 ⋯"));
}

#[tokio::test(flavor = "multi_thread")]
async fn line_numbers_skip_what_is_hidden() {
    let (mut ph, _dir) = open_file("a.txt", &blocks(5)).await;
    ph.keys("zMgg").await;
    let number = |ph: &mut Ph, text: &str| {
        let (_, y) = ph.find(text);
        let row = ph.screen()[y as usize].clone();
        let end = row.find(text).unwrap();
        row[..end].trim_matches([' ', '▸']).to_owned()
    };
    for (i, n) in ["1", "11", "21", "31", "41"].iter().enumerate() {
        assert_eq!(number(&mut ph, &format!("block {i} ⋯")), *n);
    }
    // Relative ones say how often to press j.
    ph.keys(":set line-number relative<ret>jj").await;
    for (i, n) in ["2", "1", "21", "1", "2"].iter().enumerate() {
        assert_eq!(number(&mut ph, &format!("block {i} ⋯")), *n);
    }
    let (_, y) = ph.find("block 4");
    assert!(ph.screen()[y as usize + 1].contains('~'), "the end");
}

fn problem(all: &str, text: &str, message: &str) -> Diagnostic {
    let start = all.find(text).unwrap();
    Diagnostic {
        range: DiagnosticRange {
            start,
            end: start + text.len(),
        },
        ends_at_word: false,
        starts_at_word: false,
        zero_width: false,
        line: all[..start].matches('\n').count(),
        message: message.into(),
        severity: Some(Severity::Error),
        code: None,
        provider: DiagnosticProvider::Lsp {
            server_id: Default::default(),
            identifier: None,
        },
        tags: vec![],
        source: None,
        data: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn problems_and_hints_inside_stay_inside() {
    for inline in [false, true] {
        let mut ph = open(CODE).await;
        if inline {
            ph.keys(":set inline-diagnostics.other-lines hint<ret>")
                .await;
            ph.keys(":set inline-diagnostics.cursor-line hint<ret>")
                .await;
            ph.keys(":set end-of-line-diagnostics hint<ret>").await;
        }
        {
            let (view, doc) = helix_view::current!(ph.app.editor);
            let hint = |at: usize, text: &str| InlineAnnotation::new(at, text);
            let all = doc.text().to_string();
            let problems = [("y1", "bad y"), ("zed", "bad zed"), ("fn b", "bad b")]
                .map(|(a, b)| problem(&all, a, b));
            doc.replace_diagnostics(problems, &[], None);
            let mut hints = DocumentInlayHints::empty_with_id(DocumentInlayHintsId {
                first_line: 0,
                last_line: 10,
            });
            hints.type_inlay_hints = vec![
                hint(all.find("a()").unwrap(), "HEAD"),
                hint(all.find("x1").unwrap(), "HIDDEN"),
                hint(all.find("zed").unwrap(), "AFTER"),
            ];
            let id = view.id;
            doc.set_inlay_hints(id, hints);
        }
        ph.keys("ggzM").await;
        assert!(ph.shows("fn HEADa() { ⋯"), "{}", ph.screen().join("\n"));
        assert!(ph.shows("AFTERzed"));
        assert!(!ph.shows("HIDDEN") && !ph.shows("bad y"));
        if inline {
            assert!(ph.shows("bad zed") && ph.shows("bad b"));
        }
        // Going to the problem opens the block.
        ph.keys("]d").await;
        assert_eq!(line(&ph), 4);
        assert!(ph.shows("HIDDENx1"));
        assert!(ph.shows("fn b() { ⋯"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn reloading_opens_what_changed() {
    let (mut ph, dir) = open_file("a.txt", &plain(CODE)).await;
    ph.keys("zMgg").await;
    let path = dir.path().join("a.txt");
    std::fs::write(&path, format!("new\n{}", plain(CODE))).unwrap();
    ph.keys(":reload<ret>").await;
    assert_eq!(shown(&mut ph)[1..], ALL_FOLDED);
    std::fs::write(&path, plain(CODE).replace("w1", "w2")).unwrap();
    ph.keys(":reload<ret>").await;
    assert_eq!(shown(&mut ph)[..3], ALL_FOLDED[..3]);
    assert!(ph.shows("  w2"));
}

#[tokio::test(flavor = "multi_thread")]
async fn formatting_on_save_opens_what_changed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.phup");
    let text = plain(CODE).replace("w1", "w1   ");
    std::fs::write(&path, &text).unwrap();
    let loader = test_syntax_loader(Some(
        r#"
        [[language]]
        name = "phup"
        scope = "source.phup"
        file-types = ["phup"]
        auto-format = true
        formatter = { command = "sed", args = ["s/ *$//"] }
        "#
        .into(),
    ));
    let app = AppBuilder::new()
        .with_file(&path, None)
        .with_lang_loader(loader);
    let mut ph = Ph::new(app, 60, 20).await;
    ph.keys("zM<Cmd-s>").await;
    assert_eq!(std::fs::read_to_string(&path).unwrap(), plain(CODE));
    assert_eq!(
        shown(&mut ph)[..3],
        ALL_FOLDED[..3],
        "nothing changed there"
    );
    assert!(ph.shows("  w1"), "a space went");
    ph.keys("zM<Cmd-s>").await;
    assert_eq!(shown(&mut ph), ALL_FOLDED);
}

#[tokio::test(flavor = "multi_thread")]
async fn odd_line_ends() {
    // No break at the very end: the last line is not hidden.
    let (mut ph, _dir) = open_file("a.txt", "a\n  b\n  c").await;
    ph.keys("zf").await;
    assert_eq!(shown(&mut ph), ["a ⋯", "  c"]);
    ph.keys("j").await;
    assert_eq!(line(&ph), 3);
    let (mut ph, _dir) = open_file("a.txt", "a\r\n  b\r\n  c\r\nd\r\n").await;
    ph.keys("zf").await;
    assert_eq!(shown(&mut ph), ["a ⋯", "d"]);
    ph.keys("gll").await;
    assert_eq!(place(&ph), (1, 2));
    ph.keys("l").await;
    assert_eq!(line(&ph), 4);
    ph.keys("h").await;
    assert_eq!(place(&ph), (1, 2));
    ph.keys("jO1<esc>").await;
    assert_eq!(shown(&mut ph), ["a ⋯", "1", "d"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn jump_labels_are_only_on_what_is_shown() {
    let mut ph = open(CODE).await;
    ph.keys("zMggzRzMgw").await;
    let rows = shown(&mut ph).join("\n");
    assert!(rows.contains('⋯'));
    // aa and so on, in order from the cursor: `fn`, then `zed`, with none lost on `x1`.
    ph.keys("aa").await;
    assert_eq!(line(&ph), 2);
    ph.keys("gggwab").await;
    assert_eq!(line(&ph), 6);
    assert_eq!(shown(&mut ph), ALL_FOLDED);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_commands_are_listed() {
    let mut ph = open(CODE).await;
    ph.keys("<Cmd-A>fold").await;
    for (name, key) in [
        ("View: Fold Block", "Cmd+-"),
        ("View: Fold All", "Cmd+Shift+-"),
    ] {
        let (_, y) = ph.find(name);
        assert!(ph.screen()[y as usize].contains(key), "{name}");
    }
    ph.keys("<esc><Cmd-A>view expand all<ret>").await;
    ph.keys("z").await;
    for name in ["fold block", "expand block", "fold all", "expand all"] {
        assert!(ph.shows(name), "{name}");
    }
    ph.keys("<esc>").await;
    let (x, y) = ph.find("  x1");
    ph.click(RIGHT, x + 2, y).await;
    assert!(ph.shows("Expand all"), "{}", ph.screen().join("\n"));
    let (x, y) = ph.find("Fold the block");
    ph.click(LEFT, x, y).await;
    assert_eq!(shown(&mut ph), A_FOLDED);
}

#[tokio::test(flavor = "multi_thread")]
async fn blocks_of_a_language() {
    let rust = "fn main() {\n    if a {\n        b();\n    } else {\n        c();\n    }\n}\n\nfn d() {}\n";
    let (mut ph, _dir) = open_file("a.rs", rust).await;
    ph.keys("3ggzf").await;
    assert_eq!(
        shown(&mut ph),
        [
            "fn main() {",
            "    if a { ⋯",
            "    } else {",
            "        c();",
            "    }",
            "}",
            "fn d() {}"
        ]
    );
    ph.keys("zM").await;
    assert_eq!(shown(&mut ph), ["fn main() { ⋯", "fn d() {}"]);
}
