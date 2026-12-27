//! Folding: how the cursor gets past what is hidden, and that none of it is changed or lost unseen.

use super::*;

/// No language, so blocks come from the indentation.
const CODE: &str = "top\nfn a() {\n  x1\n  y1\n}\nzed\nfn b() {\n  w1\n}\nend\n";
const A: &str = "fn a() {\n  x1\n  y1\n}\n";
const ALL_FOLDED: [&str; 5] = ["top", "fn a() { ⋯", "zed", "fn b() { ⋯", "end"];

fn selected(ph: &Ph) -> String {
    let (view, doc) = helix_view::current_ref!(ph.app.editor);
    let text = doc.text().slice(..);
    doc.selection(view.id).primary().fragment(text).into()
}

/// Where the text of the focused split is.
fn area(ph: &Ph) -> Rect {
    let (view, doc) = helix_view::current_ref!(ph.app.editor);
    view.inner_area(doc)
}

/// What the focused split shows, without the gutters and the empty rows.
fn shown(ph: &mut Ph) -> Vec<String> {
    let area = area(ph);
    let rows = ph.screen();
    let rows = rows[area.y as usize..area.bottom() as usize].iter();
    let rows = rows.map(|row| {
        let row = row.chars().skip(area.x as usize).take(area.width as usize);
        row.collect::<String>().trim_end().to_owned()
    });
    rows.filter(|row| !row.is_empty()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn folds_survive_moving_editing_and_undo() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("a.txt");
    fs::write(&path, CODE)?;
    let mut ph = Ph::new(AppBuilder::new().with_file(&path, None), 80, 30).await;
    let all: Vec<&str> = CODE.lines().collect();

    // By key, by the mark beside the line number, and by the placeholder.
    ph.keys("3gg<Cmd-minus>").await;
    assert_eq!(ph.place().0, 2, "the cursor stays in sight");
    let (mark, top) = (area(&ph).x - 2, area(&ph).y);
    ph.click(LEFT, mark, top + 3).await;
    assert_eq!(shown(&mut ph), ALL_FOLDED);
    ph.click_on(LEFT, "⋯").await;
    ph.click(LEFT, mark, top + 6).await;
    assert_eq!(shown(&mut ph), all);

    // Moving steps over them; landing inside one opens that one.
    ph.keys("zMgg").await;
    let mut lines = vec![];
    for _ in 0..5 {
        lines.push(ph.place().0);
        ph.keys("j").await;
    }
    assert_eq!(lines, [1, 2, 6, 7, 10]);
    ph.keys("6ggb").await;
    assert_eq!(ph.place().0, 2);
    assert_eq!(shown(&mut ph), ALL_FOLDED);
    for keys in [":4<ret>", "/y1<ret>", "2ggfx"] {
        ph.keys("zMgg").await;
        ph.keys(keys).await;
        assert!(ph.shows("  x1") && !ph.shows("  w1"), "{keys}");
    }
    // A search given up closes what it opened on the way.
    ph.keys("zMgg/y1").await;
    assert!(ph.shows("  y1"));
    ph.keys("<esc>").await;
    assert_eq!(shown(&mut ph), ALL_FOLDED);

    // A whole block is selected, deleted and brought back.
    ph.keys("2ggx").await;
    assert_eq!(selected(&ph), A);
    ph.keys("d").await;
    assert_eq!(shown(&mut ph), ["top", "zed", "fn b() { ⋯", "end"]);
    ph.keys("u").await;
    assert_eq!(ph.text(), CODE);
    assert!(ph.shows("  x1") && !ph.shows("  w1"), "back, and in sight");
    // Anything less shows it first.
    for keys in ["2ggglld", "2ggJ", "6ggi<C-w>", "2ggA<A-d>", "ggvjj<gt>"] {
        ph.keys("zM").await;
        ph.keys(keys).await;
        ph.keys("<esc>").await;
        for hidden in ["x1", "y1"] {
            assert!(ph.shows(hidden), "{keys} shows {hidden}");
        }
        assert!(!ph.shows("  w1"), "{keys}: the other stays folded");
        ph.keys(":reload<ret>").await;
        assert_eq!(ph.text(), CODE);
    }

    // They move with the text, in each split by itself.
    ph.keys("zMggOnew<esc>").await;
    assert_eq!(shown(&mut ph)[1..], ALL_FOLDED);
    ph.keys("u<C-w>vzR3ggA!<esc><C-w>w").await;
    assert!(ph.shows("  x1!"));
    let here = shown(&mut ph);
    assert!(here.contains(&"  x1!".into()), "changed there: {here:?}");
    assert!(here.contains(&"fn b() { ⋯".into()), "{here:?}");

    // Read again, only what changed on disk opens.
    ph.keys("<C-w>ou:w<ret>zMgg").await;
    fs::write(&path, CODE.replace("w1", "w2"))?;
    ph.keys(":reload<ret>").await;
    assert_eq!(shown(&mut ph)[..3], ALL_FOLDED[..3]);
    assert!(ph.shows("  w2"));
    Ok(())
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
        let mut ph = Ph::new(AppBuilder::new().with_input_text(text), 60, 20).await;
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
