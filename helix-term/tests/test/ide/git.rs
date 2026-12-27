//! Git from the editor. The remote is a bare repository next to this one.

use super::*;

/// A ph on `a.txt` of a repository with one commit, pushed to the remote.
async fn repository() -> (Ph, PathBuf, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path().canonicalize().unwrap();
    let here = top.join("here");
    fs::create_dir_all(&here).unwrap();
    git(&top, &["init", "-q", "--bare", "-b", "main", "remote.git"]);
    git(&here, &["init", "-q", "-b", "main"]);
    git_settings(&here);
    fs::write(here.join("a.txt"), "one\ntwo\n").unwrap();
    git(&here, &["add", "a.txt"]);
    git(&here, &["commit", "-qm", "first"]);
    git(&here, &["remote", "add", "origin", "../remote.git"]);
    git(&here, &["push", "-q", "-u", "origin", "main"]);
    let app = AppBuilder::new().with_file(here.join("a.txt"), None);
    let mut ph = Ph::new(app, 120, 40).await;
    ph.frame().set_root(&here);
    (ph, here, dir)
}

async fn commit_buffer(ph: &mut Ph, keys: &str) {
    ph.keys(keys).await;
    ph.until("the commit buffer", |ph| ph.name() == "COMMIT_EDITMSG")
        .await;
}

fn head(dir: &Path) -> String {
    git(dir, &["log", "-1", "--format=%s"])
}

#[tokio::test(flavor = "multi_thread")]
async fn a_commit_goes_from_the_buffer_to_the_remote() -> anyhow::Result<()> {
    let (mut ph, here, dir) = repository().await;
    let remote = dir.path().join("remote.git");
    let hook = here.join(".git/hooks/pre-commit");
    // A change shows in the status bar once it is saved.
    ph.see("main").await;
    ph.keys("ix<esc><Cmd-s>").await;
    ph.see("main ~1").await;
    fs::write(here.join("b.txt"), "b\n")?;

    // From insert mode. Without a message nothing happens.
    commit_buffer(&mut ph, "i<Cmd-k>").await;
    assert_eq!(ph.editor().mode(), Mode::Normal);
    assert!(ph.text().contains("# [x] ?? b.txt"), "{}", ph.text());
    ph.keys("<Cmd-s>").await;
    ph.until("a refusal", |ph| ph.status().contains("empty"))
        .await;

    // The message is kept when the buffer is closed, and when a hook says no.
    ph.keys("iSecond<esc><Cmd-w>").await;
    assert_eq!(
        (ph.name().as_str(), head(&here).as_str()),
        ("a.txt", "first")
    );
    commit_buffer(&mut ph, "<Cmd-k>").await;
    script(&hook, "echo 'a.txt is untidy'; exit 1");
    ph.keys("<Cmd-s>").await;
    ph.see("esc close").await;
    assert!(ph.shows("Commit failed: a hook stopped it") && ph.shows("a.txt is untidy"));
    ph.keys("A one<esc>").await;
    assert!(ph.text().starts_with("Second one\n"), "{}", ph.text());
    fs::remove_file(&hook)?;
    ph.keys("<Cmd-s>").await;
    ph.until("the commit", |ph| ph.status() == "Committed: Second one")
        .await;
    assert_eq!(head(&here), "Second one");
    assert_eq!(git(&here, &["status", "--porcelain"]), "");
    assert_eq!(ph.name(), "a.txt", "back to the file");

    // Pushed from a panel, which keeps the focus.
    ph.see("main ↑1").await;
    ph.keys("<F4><Cmd-K>").await;
    ph.until("the push", |ph| ph.status().starts_with("Pushed: "))
        .await;
    assert_eq!(ph.focused(), Some("problems"));
    assert_eq!(head(&remote), "Second one");
    ph.gone("↑1").await;

    // Who wrote the line, and the log, where the details follow and Enter opens a file.
    ph.keys("<F4>gg:git-blame-line<ret>").await;
    ph.until("who", |ph| ph.status().ends_with("  t, today: Second one"))
        .await;
    ph.keys("i<S-F2>").await;
    assert_eq!(ph.focused(), Some("log"));
    ph.see("b.txt |").await;
    assert!(ph.shows("Log: HEAD") && ph.shows("origin/main"));
    ph.keys("j").await;
    ph.gone("b.txt |").await;
    ph.keys("k").await;
    ph.see("b.txt |").await;
    ph.click_on(LEFT, "b.txt |").await;
    ph.keys("<ret>").await;
    assert_eq!((ph.name().as_str(), ph.focused()), ("b.txt", None));

    // A slow commit is made once, and quitting waits for it.
    script(&hook, "echo x >> .git/runs; sleep 0.5");
    ph.keys("ix<esc><Cmd-s>").await;
    commit_buffer(&mut ph, "<Cmd-k>").await;
    ph.keys("iSlow<esc><Cmd-s><Cmd-s>").await;
    assert_eq!(ph.status(), "Git is still committing");
    let errors = ph.app.close().await;
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(head(&here), "Slow");
    assert_eq!(fs::read_to_string(here.join(".git/runs"))?, "x\n");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pull_spares_what_is_not_saved() -> anyhow::Result<()> {
    let (mut ph, here, dir) = repository().await;
    let top = dir.path().canonicalize()?;
    git(&top, &["clone", "-q", "remote.git", "other"]);
    let other = top.join("other");
    git_settings(&other);
    let theirs = |text: &str| {
        fs::write(other.join("a.txt"), text).unwrap();
        git(&other, &["commit", "-qam", "theirs"]);
        git(&other, &["push", "-q"]);
    };

    // The open file is read again, and the focus stays where it is.
    theirs("theirs\n");
    ph.keys("<F4><Cmd-t>").await;
    ph.until("the pull", |ph| ph.status() == "Pulled 1 commit")
        .await;
    assert_eq!(ph.text(), "theirs\n");
    assert_eq!(ph.focused(), Some("problems"));

    // Not if it has something unsaved, and that doesn't go over what was pulled unasked.
    theirs("more\n");
    ph.keys("<F4>imine <esc><Cmd-t>").await;
    ph.until("the pull", |ph| ph.status().starts_with("Pulled 1 commit"))
        .await;
    assert!(ph.status().contains("unsaved: "), "{}", ph.status());
    ph.keys("<Cmd-s>").await;
    assert_eq!(fs::read_to_string(here.join("a.txt"))?, "more\n");
    assert_eq!(ph.text(), "mine theirs\n");

    // A push that is refused says so without taking the keys.
    git(&here, &["commit", "-q", "--allow-empty", "-m", "mine"]);
    theirs("again\n");
    ph.keys("ggi<Cmd-K>").await;
    ph.see("Pull first (Cmd+T)").await;
    ph.keys("x").await;
    assert_eq!(ph.editor().mode(), Mode::Insert);
    assert!(ph.text().starts_with('x'));
    Ok(())
}
