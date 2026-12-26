//! The file tree, on a project made for each test.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use super::*;

/// A ph on a project with these files, with the tree showing and focused.
async fn project(files: &[&str]) -> (Ph, PathBuf) {
    let mut ph = Ph::new(AppBuilder::new(), 120, 30).await;
    let root = ph.project.path().canonicalize().unwrap();
    for file in files {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        if file.ends_with('/') {
            fs::create_dir_all(path).unwrap();
        } else {
            fs::write(path, format!("{file}\n")).unwrap();
        }
    }
    ph.keys("<F1>").await;
    (ph, root)
}

impl Ph {
    /// The tree's rows, without what is around the names.
    fn rows(&mut self) -> Vec<String> {
        let r = self.side(Side::Left);
        let screen = self.screen();
        let rows = screen.iter().take(r.bottom() as usize).skip(1);
        rows.map(|row| {
            let row: String = row.chars().take(r.width as usize).collect();
            row.trim_end()
                .replace(['\u{e613}', '\u{f07c}', '\u{e68b}', '\u{f15b}'], "·")
        })
        .filter(|row| !row.is_empty())
        .collect()
    }

    /// The name on the chosen row: the one with its own background, focused or not.
    #[track_caller]
    fn chosen(&mut self) -> String {
        let r = self.side(Side::Left);
        let buffer = self.app.parts().1.buffer();
        let back = |y: u16| buffer[(r.x + 1, y)].bg;
        // The line beside the panel is on the common background.
        let plain = buffer[(r.right(), r.y + 1)].bg;
        let y = (r.y + 1..r.bottom()).find(|&y| back(y) != plain);
        let y = y.expect("a row is chosen");
        let row: String = (r.x..r.right())
            .map(|x| buffer[(x, y)].symbol.as_str())
            .collect();
        let name = row
            .split(['\u{e613}', '\u{f07c}', '\u{e68b}', '\u{f15b}'])
            .nth(1);
        let name = name.unwrap_or_default().split_whitespace().next();
        name.unwrap_or_default().to_string()
    }

    /// Wait for something that happens in the background.
    async fn wait_until(&mut self, what: &str, done: impl Fn(&mut Ph) -> bool) {
        let start = Instant::now();
        while !done(self) {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "waited for {what}:\n{}",
                self.screen().join("\n")
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
            self.keys("<F12>").await;
        }
    }

    fn path(&self) -> PathBuf {
        doc!(self.app.editor)
            .path()
            .map(Path::to_path_buf)
            .unwrap_or_default()
    }

    fn status(&self) -> String {
        let status = self.app.editor.status_msg.as_ref();
        status.map_or(String::new(), |(s, _)| s.to_string())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn folders_open_and_fold() -> anyhow::Result<()> {
    let (mut ph, root) = project(&["src/ide/a.rs", "src/b.rs", "Cargo.toml", "tools/s.py"]).await;
    assert_eq!(
        ph.rows(),
        ["▎▸ · src", " ▸ · tools", "   · Cargo.toml"],
        "folders first, all shut"
    );
    for open in ["<ret>", "o", "<tab>", "l"] {
        ph.keys(open).await;
        assert_eq!(ph.rows()[1], "   ▸ · ide", "{open} opens");
        ph.keys("<tab>").await;
        assert_eq!(ph.rows().len(), 3, "and folds again");
    }
    // Right goes further in, left goes back out.
    ph.keys("llll").await;
    assert_eq!(ph.chosen(), "a.rs");
    ph.keys("h").await;
    assert_eq!(ph.chosen(), "ide");
    ph.keys("hh").await;
    assert_eq!(ph.chosen(), "src", "left folds, then goes up");
    ph.keys("h").await;
    assert_eq!(ph.rows().len(), 3);

    ph.keys("E").await;
    assert_eq!(ph.rows().len(), 6, "one level");
    ph.keys("E").await;
    assert_eq!(ph.rows().len(), 7, "then the next");
    ph.keys("Gk").await;
    ph.keys("F").await;
    assert_eq!(ph.rows().len(), 3);
    ph.keys("G").await;
    assert_eq!(ph.chosen(), "Cargo.toml");
    ph.keys("g").await;
    assert_eq!(ph.chosen(), "src");
    ph.keys("jjk<down><up><down>").await;
    assert_eq!(ph.chosen(), "Cargo.toml");

    // Opening a file goes to the editor.
    ph.keys("<ret>").await;
    assert_eq!(ph.focused(), None);
    assert_eq!(ph.path(), root.join("Cargo.toml"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn it_follows_the_open_file() -> anyhow::Result<()> {
    let (mut ph, root) = project(&["a/b/deep.rs", "top.rs", ".env"]).await;
    let open = |path: &Path| format!("<esc>:open {}<ret>", path.display());
    ph.keys(&open(&root.join("a/b/deep.rs"))).await;
    assert_eq!(ph.chosen(), "deep.rs");
    assert!(ph.shows("▾ \u{f07c} a"), "the folders above are open");
    ph.keys(&open(&root.join("top.rs"))).await;
    assert_eq!(ph.chosen(), "top.rs");
    ph.keys(&open(&root.join(".env"))).await;
    assert_eq!(ph.chosen(), ".env");
    ph.keys(&open(&root.join("top.rs"))).await;
    // Browsing doesn't move the tree back.
    ph.keys("<F1>g").await;
    assert_eq!(ph.chosen(), "a");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn new_files_and_folders() -> anyhow::Result<()> {
    let (mut ph, root) = project(&["src/a.rs"]).await;
    ph.keys("nfdir/new.rs<ret>").await;
    assert!(root.join("src/dir/new.rs").is_file(), "{}", ph.status());
    assert_eq!(ph.path(), root.join("src/dir/new.rs"));
    assert_eq!(ph.focused(), None, "ready to write");
    assert_eq!(ph.chosen(), "new.rs");

    ph.keys("<F1>g").await;
    ph.keys("nd").await;
    assert!(ph.shows("New folder in src/:"), "{:?}", ph.screen());
    ph.keys("more<ret>").await;
    assert!(root.join("src/more").is_dir());
    assert_eq!((ph.focused(), ph.chosen()), (Some("files"), "more".into()));

    // Never over something that is there; esc leaves it alone.
    ph.keys("g").await;
    ph.keys("nfa.rs<ret>").await;
    assert!(ph.status().contains("Already exists"), "{}", ph.status());
    assert_eq!(fs::read_to_string(root.join("src/a.rs"))?, "src/a.rs\n");
    ph.keys("nfgone<esc>").await;
    ph.keys("nx").await;
    assert!(!root.join("src/gone").exists());
    assert_eq!(ph.focused(), Some("files"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn renaming_keeps_the_buffer() -> anyhow::Result<()> {
    let (mut ph, root) = project(&["old/a.rs", "old/b.rs", "taken.rs"]).await;
    ph.keys("lj<ret>").await;
    assert_eq!(ph.path(), root.join("old/a.rs"));
    ph.keys("iunsaved <esc><F1>").await;
    ph.keys("rmain.rs<ret>").await;
    assert_eq!(ph.path(), root.join("old/main.rs"));
    assert!(ph.text().starts_with("unsaved "), "{}", ph.text());
    assert!(root.join("old/main.rs").is_file() && !root.join("old/a.rs").exists());
    assert_eq!(
        (ph.focused(), ph.chosen()),
        (Some("files"), "main.rs".into())
    );

    // A folder takes its open files with it.
    ph.keys("g").await;
    ph.keys("rnew/place<ret>").await;
    assert_eq!(ph.path(), root.join("new/place/main.rs"));
    assert!(root.join("new/place/b.rs").is_file());
    assert_eq!(ph.chosen(), "place");
    assert!(
        ph.rows().iter().any(|r| r.contains("main.rs")),
        "still open"
    );
    assert_eq!(ph.editor().documents().count(), 1);

    // Not onto another file.
    ph.keys("Gr").await;
    ph.keys("new<ret>").await;
    assert!(ph.status().contains("taken"), "{}", ph.status());
    assert!(root.join("taken.rs").is_file());
    // Only the case.
    ph.keys("rTaken.rs<ret>").await;
    assert_eq!(ph.chosen(), "Taken.rs", "{}", ph.status());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_outside_the_project_is_touched_by_a_slip() -> anyhow::Result<()> {
    let away = tempfile::tempdir()?;
    let away = away.path().canonicalize()?;
    fs::write(away.join("theirs"), "theirs\n")?;
    let (mut ph, root) = project(&["sub/a", "b"]).await;
    for name in [
        format!("{}/new", away.display()),
        "../new".into(),
        "../../new".into(),
    ] {
        // `b` is in the project's folder.
        ph.keys("G").await;
        ph.keys(&format!("nf{name}<ret>")).await;
        assert!(ph.status().contains("Outside the project"), "{name}");
        ph.keys(&format!("r{name}<ret>")).await;
        assert!(ph.status().contains("Outside the project"), "{name}");
    }
    assert!(root.join("b").is_file());
    assert!(!away.join("new").exists() && !root.with_file_name("new").exists());
    // Up and still inside is meant.
    ph.keys("gl").await;
    ph.keys("j").await;
    assert_eq!(ph.chosen(), "a");
    ph.keys("r../a<ret>").await;
    assert!(root.join("a").is_file(), "{}", ph.status());

    // A link: itself it can go, and what is behind it is said to be elsewhere.
    std::os::unix::fs::symlink(&away, root.join("link"))?;
    ph.keys("R").await;
    let (x, y) = ph.find("link");
    ph.click(LEFT, x, y).await;
    ph.keys("d").await;
    assert!(ph.shows("Move link to the Trash? y/n:"));
    ph.keys("<esc>j").await;
    assert_eq!(ph.chosen(), "theirs");
    ph.keys("d").await;
    assert!(ph.shows("Move link/theirs to the Trash? (outside the project: "));
    ph.keys("<esc>").await;
    assert_eq!(fs::read_to_string(away.join("theirs"))?, "theirs\n");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn odd_names_are_only_names() -> anyhow::Result<()> {
    let odd = [
        "-rf",
        "$(touch x)",
        "it's \"q\"",
        "日本 語",
        "new\nline\x1b[31m",
        "%sh{ls}",
    ];
    let bin = fake_trash();
    let (mut ph, root) = project(&odd).await;
    assert_eq!(ph.rows().len(), odd.len(), "{:?}", ph.rows());
    for row in 0..odd.len() {
        ph.keys("g").await;
        ph.keys(&"j".repeat(row)).await;
        ph.keys("rx-<ret>").await;
        assert!(root.join("x-").is_file(), "{}", ph.status());
        let gone: Vec<_> = odd.iter().filter(|n| !root.join(n).exists()).collect();
        assert_eq!(gone.len(), 1, "{gone:?}");
        fs::rename(root.join("x-"), root.join(gone[0]))?;
        ph.keys("R").await;
        // The status line still says "Renamed to x-".
        ph.wait_until("the old name", |ph| {
            ph.rows().len() == odd.len() && ph.rows().iter().all(|row| !row.contains("x-"))
        })
        .await;
    }
    fs::write(root.join("bystander"), "")?;
    ph.keys("R").await;
    let left = |root: &Path| fs::read_dir(root).unwrap().count();
    for n in (0..odd.len() + 1).rev() {
        ph.keys("gdy<ret>").await;
        ph.wait_until("it to go", |ph| left(&root) == n && ph.rows().len() == n)
            .await;
    }
    for name in odd {
        assert!(bin.join(format!("{name}.gone")).is_file(), "{name:?}");
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_an_open_file_keeps_its_unsaved_text() -> anyhow::Result<()> {
    let bin = fake_trash();
    let (mut ph, root) = project(&["kept-text"]).await;
    ph.keys("<ret>iunsaved <esc><F1>").await;
    ph.keys("dy<ret>").await;
    ph.wait_until("it to go", |_| !root.join("kept-text").exists())
        .await;
    assert!(ph.text().starts_with("unsaved "), "{}", ph.text());
    assert_eq!(
        fs::read_to_string(bin.join("kept-text.gone"))?,
        "kept-text\n"
    );
    Ok(())
}

/// A stand-in for `trash` that moves things into the folder beside it.
fn fake_trash() -> &'static Path {
    use std::os::unix::fs::PermissionsExt;
    static BIN: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let dir = BIN.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("trash");
        let script = "#!/bin/sh\nmv \"$1\" \"$(dirname \"$0\")/$(basename \"$1\").gone\"\n";
        fs::write(&program, script).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        helix_term::ide::files::use_trash(program);
        dir
    });
    dir.path()
}

#[tokio::test(flavor = "multi_thread")]
async fn delete_asks_and_uses_the_trash() -> anyhow::Result<()> {
    let bin = fake_trash();
    let (mut ph, root) = project(&["dir-to-go/x", "file-to-go"]).await;
    ph.keys("d").await;
    assert!(
        ph.shows("Move dir-to-go/ and everything in it to the Trash? y/n:"),
        "{:?}",
        ph.screen()
    );
    for no in ["<ret>", "n<ret>", "<esc>"] {
        ph.keys(no).await;
        assert!(root.join("dir-to-go/x").is_file(), "{no}");
        ph.keys("d").await;
    }
    ph.keys("y<ret>").await;
    ph.wait_until("the folder to go", |ph| ph.rows().len() == 1)
        .await;
    assert!(!root.join("dir-to-go").exists());
    assert!(bin.join("dir-to-go.gone/x").is_file(), "not destroyed");
    assert_eq!(ph.status(), "Moved to the Trash: dir-to-go");
    assert_eq!(ph.focused(), Some("files"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_menu_opens_by_key_and_by_right_click() -> anyhow::Result<()> {
    let (mut ph, root) = project(&["sub/in.rs", "one.rs"]).await;
    ph.keys("O").await;
    for item in [
        "New file",
        "New folder",
        "Rename",
        "Delete",
        "Copy path",
        "Reveal in Finder",
    ] {
        assert!(ph.shows(item), "{item}: {:?}", ph.screen());
    }
    ph.keys("<esc>").await;
    assert!(!ph.shows("Reveal in Finder"));
    assert_eq!(ph.focused(), Some("files"));

    // A right click chooses the row it is on.
    let (x, y) = ph.find("one.rs");
    ph.click(RIGHT, x, y).await;
    assert_eq!(ph.chosen(), "one.rs");
    let (x, y) = ph.find("Open in a split");
    ph.click(LEFT, x, y).await;
    assert_eq!(ph.editor().tree.views().count(), 2);
    assert_eq!(ph.path(), root.join("one.rs"));
    assert_eq!(ph.focused(), None);

    // Below the last row is the project itself; an item can ask a question.
    let r = ph.side(Side::Left);
    ph.click(RIGHT, r.x + 2, r.bottom() - 3).await;
    assert!(!ph.shows("Rename"));
    let (x, y) = ph.find("New folder");
    ph.click(LEFT, x, y).await;
    ph.keys("made<ret>").await;
    assert!(root.join("made").is_dir());

    let (x, y) = ph.find("sub");
    ph.click(RIGHT, x, y).await;
    let (x, y) = ph.find("Copy full path");
    ph.click(LEFT, x, y).await;
    assert_eq!(
        ph.status(),
        format!("Copied {}", root.join("sub").display())
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_opens_and_the_wheel_scrolls() -> anyhow::Result<()> {
    let names: Vec<String> = (0..60).map(|i| format!("f{i:02}")).collect();
    let mut files: Vec<&str> = names.iter().map(String::as_str).collect();
    files.push("dir/inside");
    let (mut ph, root) = project(&files).await;

    let (x, y) = ph.find("dir");
    ph.click(LEFT, x, y).await;
    assert!(ph.shows("inside"));
    assert_eq!(ph.focused(), Some("files"));
    ph.click(LEFT, x, y).await;
    assert!(!ph.shows("inside"));

    ph.mouse(Kind::ScrollDown, x, y).await;
    assert!(!ph.shows("dir") && ph.shows("f02"));
    ph.mouse(Kind::ScrollUp, x, y).await;
    assert!(ph.shows("dir"));
    ph.keys("G").await;
    assert_eq!(ph.chosen(), "f59", "the selection stays in sight");
    ph.keys("<pageup>").await;
    assert!(ph.chosen() < "f40".to_string());

    ph.keys("g").await;
    let (x, y) = ph.find("f07");
    ph.click(LEFT, x, y).await;
    assert_eq!((ph.focused(), ph.path()), (None, root.join("f07")));
    Ok(())
}

fn git(root: &Path, args: &[&str]) {
    let ok = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(root)
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "git {args:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn git_letters_and_changes_from_outside() -> anyhow::Result<()> {
    let mut ph = Ph::new(AppBuilder::new(), 120, 30).await;
    let root = ph.project.path().canonicalize()?;
    git(&root, &["init", "-q"]);
    fs::write(root.join("kept.rs"), "1")?;
    fs::write(root.join("same.rs"), "1")?;
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "one"]);
    fs::write(root.join("kept.rs"), "2")?;
    ph.keys("<F1>").await;

    let letter = |ph: &mut Ph, name: &str| {
        let row = ph.rows().into_iter().find(|r| r.contains(name));
        row.and_then(|r| r.split(name).nth(1).map(|s| s.trim().to_string()))
    };
    ph.wait_until("the letter", |ph| letter(ph, "kept.rs") == Some("M".into()))
        .await;
    assert_eq!(letter(&mut ph, "same.rs"), Some(String::new()));

    // Made and committed somewhere else: seen once the keys go quiet.
    fs::write(root.join("fresh.rs"), "")?;
    ph.wait_until("the new file", |ph| {
        letter(ph, "fresh.rs") == Some("A".into())
    })
    .await;
    git(&root, &["commit", "-qam", "two"]);
    ph.wait_until("the commit", |ph| {
        letter(ph, "kept.rs") == Some(String::new())
    })
    .await;
    fs::remove_file(root.join("fresh.rs"))?;
    ph.keys("R").await;
    assert_eq!(letter(&mut ph, "fresh.rs"), None);
    Ok(())
}

/// A repository with ignored folders and files among the rest.
async fn with_ignored() -> anyhow::Result<(Ph, PathBuf)> {
    let mut ph = Ph::new(AppBuilder::new(), 120, 30).await;
    let root = ph.project.path().canonicalize()?;
    git(&root, &["init", "-q"]);
    for folder in ["src/gen", "target/debug"] {
        fs::create_dir_all(root.join(folder))?;
    }
    for file in [
        "src/a.rs",
        "src/gen/out.rs",
        "target/debug/bin",
        "debug.log",
        ".env",
    ] {
        fs::write(root.join(file), "x\n")?;
    }
    fs::write(root.join(".gitignore"), "target/\ngen/\n*.log\n")?;
    ph.keys("<F1>").await;
    ph.wait_until("the tree", |ph| ph.rows().len() > 3).await;
    Ok((ph, root))
}

impl Ph {
    fn names(&mut self) -> Vec<String> {
        let rows = self.rows();
        let name = |row: &String| {
            let name = row.split('·').nth(1).unwrap_or_default();
            name.split_whitespace().next().unwrap_or_default().into()
        };
        rows.iter().map(name).collect()
    }

    async fn wait_for_names(&mut self, names: &[&str]) {
        self.wait_until(&format!("{names:?}"), |ph| ph.names() == names)
            .await;
    }
}

const ALL: [&str; 6] = [".git", "src", "target", ".env", ".gitignore", "debug.log"];

#[tokio::test(flavor = "multi_thread")]
async fn everything_on_disk_shows() -> anyhow::Result<()> {
    let (mut ph, root) = with_ignored().await?;
    // Whatever the file picker is told.
    ph.wait_for_names(&ALL).await;
    // One level opens what is Git's business no more than what it ignores.
    ph.keys("E").await;
    ph.wait_for_names(&[
        ".git",
        "src",
        "gen",
        "a.rs",
        "target",
        ".env",
        ".gitignore",
        "debug.log",
    ])
    .await;
    ph.keys("E").await;
    assert_eq!(ph.names().len(), 8, "not into gen either");
    // By hand they open like any other, and one level doesn't go further in.
    let (x, y) = ph.find("target");
    ph.click(LEFT, x, y).await;
    ph.wait_until("what is in it", |ph| ph.shows("▸ \u{e613} debug"))
        .await;
    ph.keys("E").await;
    assert!(!ph.shows(" bin"));
    let (x, y) = ph.find(" .git ");
    ph.click(LEFT, x + 1, y).await;
    ph.wait_until("git's own", |ph| ph.shows("HEAD")).await;

    // A file made somewhere else turns up, ignored or not.
    fs::write(root.join("late.log"), "")?;
    ph.keys("FR").await;
    ph.wait_until("the new file", |ph| ph.shows("late.log"))
        .await;
    Ok(())
}

/// Reading many open folders over and over must not take the computer's time.
#[tokio::test(flavor = "multi_thread")]
async fn many_files_are_not_read_at_every_pause() -> anyhow::Result<()> {
    let (mut ph, root) = project(&["big/0"]).await;
    for i in 0..20_000 {
        fs::write(root.join(format!("big/{i}")), "")?;
    }
    ph.keys("g<ret>").await;
    ph.wait_until("the files", |ph| ph.rows().len() > 10).await;
    // What was made by someone else still turns up, without a key for the tree.
    fs::write(root.join("big/!first"), "")?;
    ph.wait_until("the new one", |ph| ph.shows("!first")).await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn what_git_ignores_steps_back_a_little() -> anyhow::Result<()> {
    let (mut ph, _) = with_ignored().await?;
    ph.wait_for_names(&ALL).await;
    fn ink(ph: &mut Ph, name: &str) -> helix_view::graphics::Style {
        let (x, y) = ph.find(name);
        ph.app.parts().1.buffer()[(x, y)].style()
    }
    let plain = ink(&mut ph, ".env").fg;
    let quiet = ink(&mut ph, "target").fg;
    assert_ne!(quiet, plain, "a folder");
    assert_eq!(ink(&mut ph, "debug.log").fg, quiet, "a file");
    // Selected, it looks like any other selected row, with focus and without.
    for unfocus in [false, true] {
        let mut looks = Vec::new();
        for name in ["target", ".env"] {
            let (x, y) = ph.find(name);
            ph.keys("<Cmd-{><F1>g").await;
            while ph.chosen() != name {
                ph.keys("j").await;
            }
            if unfocus {
                ph.frame().set_focus(None);
                ph.keys("<F12>").await;
            }
            looks.push(ph.app.parts().1.buffer()[(x, y)].style());
            ph.frame().set_focus(Some(Side::Left));
            ph.keys("<F12>").await;
        }
        assert_eq!(looks[0], looks[1], "without focus: {unfocus}");
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_hides_what_git_ignores() -> anyhow::Result<()> {
    let (mut ph, root) = with_ignored().await?;
    ph.keys("<esc>:toggle-git-ignored<ret>").await;
    ph.wait_for_names(&[".git", "src", ".env", ".gitignore"])
        .await;
    assert_eq!(ph.status(), "The file tree hides what Git ignores");
    ph.keys("<F1>gj<ret>").await;
    ph.wait_for_names(&[".git", "src", "a.rs", ".env", ".gitignore"])
        .await;

    // The file in front of us shows all the same, and only it.
    ph.keys(&format!(
        "<esc>:open {}<ret>",
        root.join("target/debug/bin").display()
    ))
    .await;
    ph.wait_for_names(&[
        ".git",
        "src",
        "a.rs",
        "target",
        "debug",
        "bin",
        ".env",
        ".gitignore",
    ])
    .await;

    // From the tree too, and back.
    ph.keys("<F1>:toggle-git-ignored<ret>").await;
    ph.wait_until("all of it", |ph| ph.shows("debug.log") && ph.shows(" gen "))
        .await;
    assert_eq!(ph.focused(), Some("files"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_config_can_hide_what_git_ignores() -> anyhow::Result<()> {
    let mut config = test_config();
    config.editor.file_tree.hide_git_ignored = true;
    config.editor.idle_timeout = Duration::from_millis(30);
    let mut ph = Ph::new(AppBuilder::new(), 120, 30).await;
    ph.app
        .editor
        .config_events
        .0
        .send(helix_view::editor::ConfigEvent::Update(Box::new(
            config.editor,
        )))?;
    ph.keys("<F12>").await;
    let root = ph.project.path().canonicalize()?;
    git(&root, &["init", "-q"]);
    fs::write(root.join(".gitignore"), "*.log\n")?;
    fs::write(root.join("debug.log"), "")?;
    ph.keys("<F1>").await;
    ph.wait_for_names(&[".git", ".gitignore"]).await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn links_show_and_lead_where_they_lead() -> anyhow::Result<()> {
    let (mut ph, root) = project(&["real/inside"]).await;
    std::os::unix::fs::symlink("real", root.join("linked"))?;
    std::os::unix::fs::symlink("nowhere", root.join("broken"))?;
    ph.keys("R").await;
    ph.wait_for_names(&["linked", "real", "broken"]).await;
    ph.keys("g<ret>").await;
    ph.wait_for_names(&["linked", "inside", "real", "broken"])
        .await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn space_and_the_keys_from_elsewhere_work_from_the_tree() -> anyhow::Result<()> {
    let (mut ph, _) = project(&["a", "b"]).await;
    ph.keys("j ").await;
    assert!(ph.shows("any command"));
    ph.keys("<esc>").await;
    assert_eq!((ph.focused(), ph.chosen()), (Some("files"), "b".into()));
    assert!(ph.shows("enter open  ←→ fold  O actions  esc back  F1 close"));
    ph.keys("<esc>").await;
    assert_eq!(ph.focused(), None);
    assert_eq!(ph.rows().len(), 2, "it stays open");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_with_an_error_has_a_dot() -> anyhow::Result<()> {
    use helix_core::diagnostic::{DiagnosticProvider, LanguageServerId};
    use helix_lsp::lsp;

    let (mut ph, root) = project(&["bad.rs", "fine.rs"]).await;
    let said = |name: &str, severity| {
        let diagnostic = lsp::Diagnostic {
            severity: Some(severity),
            ..Default::default()
        };
        let by = DiagnosticProvider::Lsp {
            server_id: LanguageServerId::default(),
            identifier: None,
        };
        (
            helix_core::Uri::from(root.join(name)),
            vec![(diagnostic, by)],
        )
    };
    let all = &mut ph.app.editor.diagnostics;
    all.extend([
        said("bad.rs", lsp::DiagnosticSeverity::ERROR),
        said("fine.rs", lsp::DiagnosticSeverity::WARNING),
    ]);
    ph.keys("<F12>").await;
    let rows = ph.rows();
    assert!(rows[0].ends_with('●'), "{rows:?}");
    assert!(!rows[1].contains('●'), "{rows:?}");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_while_typing_ends_the_typing() -> anyhow::Result<()> {
    let (mut ph, root) = project(&["one.rs"]).await;
    ph.keys("<esc>ityped ").await;
    let (x, y) = ph.find("one.rs");
    ph.click(LEFT, x, y).await;
    assert_eq!(ph.path(), root.join("one.rs"));
    assert_eq!(ph.editor().mode(), Mode::Normal);
    ph.keys(":bp<ret>").await;
    assert_eq!(ph.text().trim_end(), "typed", "nothing was lost");
    ph.keys("u").await;
    assert_eq!(ph.text().trim_end(), "", "and it can be undone");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_opens_in_a_folder_from_the_menu() -> anyhow::Result<()> {
    let (mut ph, _) = project(&["outer/inner/file.txt", "outer/other.txt"]).await;
    let script = "printf 'at:%s.\\n' \"$(basename \"$PWD\")\"; exec cat";
    let panel = helix_term::ide::Terminal::running(
        helix_term::ide::Kind::Terminal,
        &["/bin/sh", "-c", script],
    );
    ph.frame().replace(Box::new(panel));
    ph.wait_until("the tree", |ph| ph.shows("outer")).await;

    // On a folder: there.
    ph.keys("<ret>").await;
    ph.wait_until("the folder", |ph| ph.shows("inner")).await;
    ph.keys("O").await;
    let (x, y) = ph.find("Open in Terminal");
    ph.click(LEFT, x, y).await;
    assert_eq!(ph.focused(), Some("terminal"));
    ph.wait_until("the shell", |ph| ph.shows("at:outer.")).await;

    // On a file: in its folder, in a terminal of its own.
    ph.keys("<F1>jj").await;
    assert_eq!(ph.chosen(), "other.txt");
    let (x, y) = ph.find("other.txt");
    ph.click(RIGHT, x, y).await;
    ph.keys("<esc>").await;
    ph.keys("kl").await;
    ph.wait_until("the file", |ph| ph.shows("file.txt")).await;
    ph.keys("j").await;
    assert_eq!(ph.chosen(), "file.txt");
    ph.keys("O").await;
    let (x, y) = ph.find("Open in Terminal");
    ph.click(LEFT, x, y).await;
    ph.wait_until("the second shell", |ph| ph.shows("at:inner."))
        .await;
    assert_eq!(ph.focused(), Some("terminal"));
    assert!(ph.shows("outer") && ph.shows("inner"), "both are named");
    Ok(())
}
