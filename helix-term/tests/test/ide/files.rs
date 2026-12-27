//! The file tree, on a project on disk.

use super::*;

impl Ph {
    /// Move the tree to a row by its name.
    async fn choose(&mut self, name: &str) {
        self.keys("g").await;
        for _ in 0..30 {
            if self.chosen() == name {
                return;
            }
            self.keys("j").await;
        }
        panic!("no {name}:\n{}", self.screen().join("\n"));
    }

    /// The name on the chosen row: the one with its own background, focused or not.
    fn chosen(&mut self) -> String {
        let r = self.side(Side::Left);
        let buffer = self.app.parts().1.buffer();
        // The line beside the panel is on the common background.
        let plain = buffer[(r.right(), r.y + 1)].bg;
        let mut rows = r.y + 1..r.bottom();
        let y = rows.find(|&y| buffer[(r.x + 1, y)].bg != plain);
        let y = y.expect("a row is chosen");
        let row: String = (r.x..r.right())
            .map(|x| buffer[(x, y)].symbol.as_str())
            .collect();
        // After the icon, which is from the private use area.
        let name = row.rsplit(|c| ('\u{e000}'..='\u{f8ff}').contains(&c));
        let name = name.into_iter().next().unwrap_or_default();
        name.split_whitespace().next().unwrap_or_default().into()
    }

    /// The Git letter after a name in the tree.
    fn letter(&mut self, name: &str) -> Option<String> {
        let width = self.side(Side::Left).width as usize;
        let rows = self.screen().into_iter().skip(1);
        let mut rows = rows.map(|row| row.chars().take(width).collect::<String>());
        let row = rows.find(|row| row.contains(name))?;
        Some(row.split(name).nth(1)?.trim().to_string())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_is_browsed_and_changed() -> anyhow::Result<()> {
    // A stand-in for `trash` that moves things into the folder it is in.
    let bin = tempfile::tempdir()?;
    let trash = bin.path().join("trash");
    script(
        &trash,
        "mv \"$1\" \"$(dirname \"$0\")/$(basename \"$1\").gone\"",
    );
    helix_term::ide::files::use_trash(trash);
    let mut ph = Ph::new(AppBuilder::new(), 120, 30).await;
    let root = ph.project.path().canonicalize()?;
    git(&root, &["init", "-q"]);
    git_settings(&root);
    fs::create_dir_all(root.join("old"))?;
    for file in ["old/a.rs", "old/b.rs", "top.rs"] {
        fs::write(root.join(file), format!("{file}\n"))?;
    }
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "one"]);

    // Open a folder, and a file in it.
    ph.keys("<F1>").await;
    ph.see("top.rs").await;
    ph.choose("old").await;
    ph.keys("<ret>").await;
    ph.see("a.rs").await;
    ph.choose("a.rs").await;
    ph.keys("<ret>").await;
    assert_eq!((ph.focused(), ph.path()), (None, root.join("old/a.rs")));

    // Rename the folder it is in: the buffer goes along, with what isn't saved.
    ph.keys("iunsaved <esc><F1>").await;
    ph.choose("old").await;
    ph.keys("rnew/place<ret>").await;
    assert_eq!(ph.path(), root.join("new/place/a.rs"), "{}", ph.status());
    assert!(ph.text().starts_with("unsaved "));
    assert!(root.join("new/place/b.rs").is_file() && !root.join("old").exists());

    // Make a file. Not over one that is there, and not outside the project.
    ph.choose("top.rs").await;
    ph.keys("nfsrc/made.rs<ret>").await;
    assert_eq!(ph.path(), root.join("src/made.rs"), "{}", ph.status());
    assert_eq!(ph.chosen(), "made.rs", "the tree follows");
    ph.keys("<F1>").await;
    ph.choose("top.rs").await;
    ph.keys("nfsrc/made.rs<ret>").await;
    assert!(ph.status().contains("Already exists"), "{}", ph.status());
    for keys in ["nf../slip<ret>", "r../slip<ret>"] {
        ph.keys(keys).await;
        assert!(ph.status().contains("Outside the project"), "{keys}");
    }
    assert!(root.join("top.rs").is_file() && !root.with_file_name("slip").exists());

    // Delete asks first, and only moves it to the Trash. An open file keeps its text.
    ph.keys("<ret>imine <esc><F1>").await;
    ph.choose("top.rs").await;
    ph.keys("dn<ret>").await;
    assert!(root.join("top.rs").is_file());
    ph.keys("dy<ret>").await;
    ph.until("it to go", |_| !root.join("top.rs").exists())
        .await;
    let gone = bin.path().join("top.rs.gone");
    assert_eq!(fs::read_to_string(gone)?, "top.rs\n");
    assert!(ph.text().starts_with("mine "));

    // What others do shows up, with Git's letters.
    fs::write(root.join("late.rs"), "")?;
    ph.until("the new file", |ph| {
        ph.letter("late.rs").is_some_and(|l| !l.is_empty())
    })
    .await;
    git(&root, &["add", "late.rs"]);
    git(&root, &["commit", "-qm", "late", "late.rs"]);
    ph.until("the commit", |ph| {
        ph.letter("late.rs").is_some_and(|l| l.is_empty())
    })
    .await;

    // The menu of a row by the mouse.
    ph.click_on(RIGHT, "late.rs").await;
    assert_eq!(ph.chosen(), "late.rs");
    ph.click_on(LEFT, "Open in a split").await;
    assert_eq!(ph.path(), root.join("late.rs"));
    assert_eq!(ph.editor().tree.views().count(), 2);
    Ok(())
}
