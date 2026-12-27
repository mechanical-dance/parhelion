//! The frame: who gets the keys, and where everything is.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn keys_go_to_whatever_has_focus() -> anyhow::Result<()> {
    let one = temp_file_with_contents("alpha\nbeta\n")?;
    let mut ph = Ph::new(AppBuilder::new().with_file(one.path(), None), 140, 50).await;
    let before = ph.text();
    // Every panel key opens, focuses and closes, also while typing.
    for (key, id, title) in PANELS {
        ph.keys("i").await;
        ph.keys(key).await;
        assert_eq!(ph.focused(), Some(id), "{key} opens");
        assert!(ph.shows(title), "{title}");
        assert_eq!(ph.editor().mode(), Mode::Normal, "typing has ended");
        // Back to the editor, and the panel stays open.
        ph.keys("<Cmd-{>").await;
        assert_eq!(ph.focused(), None, "{key} stays open");
        ph.keys(key).await;
        assert_eq!(ph.focused(), Some(id), "{key} focuses");
        ph.keys(key).await;
        assert_eq!(ph.focused(), None);
        assert!(!ph.shows(title), "{key} closes");
    }
    // What is typed in a panel is not the editor's.
    ph.keys("<F4>xd<C-w>v<F4>").await;
    assert_eq!(ph.editor().tree.views().count(), 1);
    assert_eq!(ph.text(), before);

    // Round the open ones, and by a click.
    ph.keys("<F1><F4><F5>").await;
    let mut round = vec![];
    for _ in 0..4 {
        round.push(ph.focused());
        ph.keys("<Cmd-}>").await;
    }
    assert_eq!(ph.focused(), Some("chat"), "round: {round:?}");
    round.sort();
    let all = [None, Some("chat"), Some("files"), Some("problems")];
    assert_eq!(round, all);
    ph.click_on(LEFT, "F4 Problems").await;
    assert_eq!(ph.focused(), Some("problems"));
    ph.click_on(LEFT, "beta").await;
    assert_eq!((ph.focused(), ph.place().0), (None, 2));

    // From the tree: `:` and the space menu are the editor's. What stays in the file keeps the
    // focus, and what goes somewhere takes it along.
    ph.keys("ggiz<esc><F1>:w<ret>").await;
    assert!(fs::read_to_string(one.path())?.starts_with("zalpha"));
    ph.keys("<space>").await;
    assert!(ph.shows("any command"), "{}", ph.screen().join("\n"));
    ph.keys("<esc>").await;
    assert_eq!(ph.focused(), Some("files"));
    ph.keys(":vsplit<ret>").await;
    assert_eq!(ph.focused(), None);
    assert_eq!(ph.editor().tree.views().count(), 2);
    Ok(())
}

#[test]
fn the_layout_survives_dragging_and_small_screens() -> anyhow::Result<()> {
    alone(dragged_and_made_small());

    // The next ph in this project has the height this one had; another project doesn't.
    let kept = tempfile::tempdir()?;
    let mut heights = vec![];
    for project in ["/one/project", "/one/project", "/another"] {
        heights.push(alone(async {
            let mut ph = Ph::new(AppBuilder::new(), 120, 50).await;
            let dir = kept.path().into();
            ph.frame().remember_in(dir, Some(Path::new(project)), true);
            if ph.focused() != Some("terminal") {
                ph.keys("<F3>").await;
            }
            let height = ph.side(Side::Bottom).height;
            ph.keys("<C-S-up><C-S-up>").await;
            height
        }));
    }
    assert_eq!(heights, [heights[0], heights[0] + 2, heights[0]]);
    Ok(())
}

async fn dragged_and_made_small() {
    let text = "fn main() {\n    some_long_line(\"日本語 and then some more\");\n}\n".repeat(40);
    let text = text.replacen('f', "#[f|]#", 1);
    let mut ph = Ph::new(AppBuilder::new().with_input_text(text), 140, 50).await;
    ph.keys("<F1><F4><F5><Cmd-{>").await;
    while ph.focused().is_some() {
        ph.keys("<Cmd-{>").await;
    }
    ph.keys("<C-w>v<C-w>s").await;

    let was = ph.side(Side::Left);
    ph.drag((was.right(), 9), (was.right() + 7, 12)).await;
    assert_eq!(ph.side(Side::Left).width, was.width + 7);
    let was = ph.side(Side::Bottom);
    ph.drag((70, was.y - 1), (70, was.y - 4)).await;
    assert_eq!(ph.side(Side::Bottom).height, was.height + 3);
    ph.check_splits();
    // As far as it goes, there is still an editor.
    for side in Side::ALL {
        let r = ph.side(side);
        let (from, to) = match side {
            Side::Left => ((r.right(), 3), (500, 3)),
            Side::Right => ((r.x - 1, 3), (0, 3)),
            Side::Bottom => ((r.x + 40, r.y - 1), (r.x + 40, 0)),
        };
        ph.drag(from, to).await;
        ph.check_splits();
        let splits = ph.frame().areas().splits;
        assert!(splits.width > 0 && splits.height > 0, "{splits:?}");
    }

    for (w, h) in [(1, 1), (3, 1), (1, 9), (20, 6), (40, 14), (300, 90)] {
        ph.size(w, h).await;
        ph.check_splits();
        for keys in ["<space>", "<esc>", "<F1><F1><F1>", "<esc>", ":wri", "<esc>"] {
            ph.keys(keys).await;
        }
        ph.click(RIGHT, w / 2, h / 2).await;
        ph.keys("<esc><esc>").await;
        ph.click(LEFT, w - 1, h - 1).await;
    }
    ph.size(140, 50).await;
    ph.check_splits();
    assert_eq!(ph.frame().open_ids().len(), 3, "nothing was forgotten");
}
