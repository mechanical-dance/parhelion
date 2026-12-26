//! Git in the editor, on repositories made for each test. The remote is a bare one next to it.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use super::*;

fn sh(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn settings(dir: &Path) {
    for (key, value) in [
        ("user.name", "t"),
        ("user.email", "t@example.invalid"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", ".git/hooks"),
        ("pull.rebase", "false"),
        ("push.default", "simple"),
    ] {
        sh(dir, &["config", key, value]);
    }
}

/// A ph on `a.txt` of a repository with one commit, pushed to a bare remote.
async fn repository() -> (Ph, PathBuf, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path().canonicalize().unwrap();
    let here = top.join("here");
    fs::create_dir_all(&here).unwrap();
    sh(&top, &["init", "-q", "--bare", "-b", "main", "remote.git"]);
    sh(&here, &["init", "-q", "-b", "main"]);
    settings(&here);
    fs::write(here.join("a.txt"), "one\ntwo\n").unwrap();
    sh(&here, &["add", "a.txt"]);
    sh(&here, &["commit", "-q", "-m", "first"]);
    sh(&here, &["remote", "add", "origin", "../remote.git"]);
    sh(&here, &["push", "-q", "-u", "origin", "main"]);
    let app = AppBuilder::new().with_file(here.join("a.txt"), None);
    let mut ph = Ph::new(app, 120, 40).await;
    ph.frame().set_root(&here);
    (ph, here, dir)
}

/// Wait for something that happens in the background.
async fn until(ph: &mut Ph, what: &str, done: impl Fn(&mut Ph) -> bool) {
    let start = Instant::now();
    while !done(ph) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "waited for {what}:\n{}",
            ph.screen().join("\n")
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
        ph.keys("<F12>").await;
    }
}

fn status(ph: &Ph) -> String {
    let status = ph.editor().status_msg.as_ref();
    status.map_or(String::new(), |(s, _)| s.to_string())
}

fn name(ph: &Ph) -> String {
    let path = doc!(ph.app.editor).path();
    let name = path.and_then(|p| p.file_name());
    name.map_or(String::new(), |n| n.to_string_lossy().into_owned())
}

async fn commit_buffer(ph: &mut Ph, keys: &str) {
    ph.keys(keys).await;
    until(ph, "the commit buffer", |ph| name(ph) == "COMMIT_EDITMSG").await;
}

fn head(here: &Path) -> String {
    sh(here, &["log", "-1", "--format=%s"])
}

#[tokio::test(flavor = "multi_thread")]
async fn cmd_k_writes_a_commit_and_saving_makes_it() -> anyhow::Result<()> {
    let (mut ph, here, _dir) = repository().await;
    fs::write(here.join("a.txt"), "one\nchanged\n")?;
    fs::write(here.join("b.txt"), "b\n")?;
    // The tree doesn't open the git directory to show the message.
    ph.keys("<F1>").await;
    ph.frame().set_focus(None);
    // From insert mode.
    commit_buffer(&mut ph, "i<Cmd-k>").await;
    assert_eq!(ph.editor().mode(), Mode::Normal);
    assert!(ph.text().contains("# [x] ?? b.txt"), "{}", ph.text());
    assert!(!ph.shows("COMMIT_DRAFT"));

    // Saving without a message does nothing.
    ph.keys("<Cmd-s>").await;
    until(&mut ph, "a refusal", |ph| status(ph).contains("empty")).await;
    assert_eq!(head(&here), "first");

    ph.keys("iSecond<esc><Cmd-s>").await;
    until(&mut ph, "the commit", |ph| {
        status(ph) == "Committed: Second"
    })
    .await;
    assert_eq!(head(&here), "Second");
    assert_eq!(sh(&here, &["status", "--porcelain"]), "");
    assert_eq!(name(&ph), "a.txt", "back to the file");
    assert!(!here.join(".git/hx/COMMIT_DRAFT").exists());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_is_never_lost() -> anyhow::Result<()> {
    let (mut ph, here, _dir) = repository().await;
    fs::write(here.join("a.txt"), "changed\n")?;
    // Closing the buffer commits nothing and keeps the text, from a panel too.
    commit_buffer(&mut ph, "<F4><Cmd-k>").await;
    assert_eq!(ph.focused(), None);
    ph.keys("iKept<esc><Cmd-w>").await;
    assert_eq!(name(&ph), "a.txt");
    assert_eq!(head(&here), "first");
    commit_buffer(&mut ph, "<Cmd-k>").await;
    assert!(ph.text().starts_with("Kept\n"), "{}", ph.text());

    // Also when a hook says no: the buffer stays, and the box says why.
    let hook = here.join(".git/hooks/pre-commit");
    fs::write(&hook, "#!/bin/sh\necho 'a.txt is untidy'\nexit 1\n")?;
    #[cfg(unix)]
    fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    ph.keys("<Cmd-s>").await;
    until(&mut ph, "the hook", |ph| ph.shows("esc close")).await;
    assert!(ph.shows("Commit failed: a hook stopped it") && ph.shows("a.txt is untidy"));
    assert_eq!(name(&ph), "COMMIT_EDITMSG");
    // The box takes no keys, and Esc closes it.
    ph.keys("A more<esc>").await;
    assert!(ph.text().starts_with("Kept more\n"), "{}", ph.text());
    assert!(!ph.shows("esc close"));

    fs::remove_file(&hook)?;
    ph.keys(":wq<ret>").await;
    until(&mut ph, "the commit", |ph| {
        status(ph).starts_with("Committed")
    })
    .await;
    assert_eq!(head(&here), "Kept more");
    assert_eq!(name(&ph), "a.txt", ":wq closed the buffer, not ph");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_commit_holds_up_nothing_and_is_made_once() -> anyhow::Result<()> {
    let (mut ph, here, _dir) = repository().await;
    let hook = here.join(".git/hooks/pre-commit");
    fs::write(&hook, "#!/bin/sh\necho x >> .git/runs\nsleep 1.5\nexit 1\n")?;
    #[cfg(unix)]
    fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    fs::write(here.join("a.txt"), "changed\n")?;
    fs::write(here.join("b.txt"), "b\n")?;
    commit_buffer(&mut ph, "<Cmd-k>").await;
    ph.keys("iSlow<esc>").await;
    // To another file: nothing is sent.
    ph.keys(&format!(":w {}<ret>", here.join("copy").display()))
        .await;
    assert!(fs::read_to_string(here.join("copy"))?.starts_with("Slow"));
    assert!(!here.join(".git/runs").exists());
    ph.keys(":bc!<ret>").await;
    fs::remove_file(here.join("copy"))?;
    commit_buffer(&mut ph, "<Cmd-k>").await;
    if !ph.text().starts_with("Slow") {
        ph.keys("iSlow<esc>").await;
    }

    let start = Instant::now();
    ph.keys("<Cmd-s><Cmd-s>").await;
    assert_eq!(status(&ph), "Git is still committing");
    // Closing another file meanwhile doesn't wait for git, nor lose its answer.
    ph.keys(&format!(":open {}<ret>", here.join("b.txt").display()))
        .await;
    ph.keys("<Cmd-w>").await;
    assert!(start.elapsed() < Duration::from_millis(1400), "it waited");
    until(&mut ph, "the refusal", |ph| ph.shows("esc close")).await;
    assert_eq!(fs::read_to_string(here.join(".git/runs"))?, "x\n");
    assert_eq!(head(&here), "first");
    commit_buffer(&mut ph, "<esc><Cmd-k>").await;
    assert!(ph.text().starts_with("Slow"), "{}", ph.text());

    // Quitting waits, so git is not cut off.
    fs::write(&hook, "#!/bin/sh\nsleep 0.5\n")?;
    ph.keys("<Cmd-s>").await;
    let errors = ph.app.close().await;
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(head(&here), "Slow");
    assert!(!here.join(".git/hx/COMMIT_DRAFT").exists());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pull_spares_what_is_not_saved() -> anyhow::Result<()> {
    let (mut ph, here, dir) = repository().await;
    let top = dir.path().canonicalize()?;
    sh(&top, &["clone", "-q", "remote.git", "other"]);
    let other = top.join("other");
    settings(&other);
    fs::write(other.join("a.txt"), "theirs\n")?;
    sh(&other, &["commit", "-q", "-am", "theirs"]);
    sh(&other, &["push", "-q"]);
    ph.keys("imine <esc><Cmd-t>").await;
    until(&mut ph, "the pull", |ph| {
        status(ph).starts_with("Pulled 1 commit")
    })
    .await;
    assert!(status(&ph).contains("unsaved: "), "{}", status(&ph));
    assert_eq!(ph.text(), "mine one\ntwo\n");
    // Saving over what was pulled has to be asked for.
    ph.keys("<Cmd-s>").await;
    assert_eq!(fs::read_to_string(here.join("a.txt"))?, "theirs\n");
    assert_eq!(ph.text(), "mine one\ntwo\n");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn cmd_shift_k_and_cmd_t_leave_focus_alone() -> anyhow::Result<()> {
    let (mut ph, here, dir) = repository().await;
    sh(&here, &["commit", "-q", "--allow-empty", "-m", "mine"]);
    ph.keys("<F4><Cmd-K>").await;
    until(&mut ph, "the push", |ph| status(ph).starts_with("Pushed: ")).await;
    assert_eq!(ph.focused(), Some("problems"));
    let top = dir.path().canonicalize()?;
    assert_eq!(
        sh(&top.join("remote.git"), &["log", "-1", "--format=%s"]),
        "mine"
    );

    // Someone else's commit comes in, and the open file is read again.
    sh(&top, &["clone", "-q", "remote.git", "other"]);
    let other = top.join("other");
    settings(&other);
    fs::write(other.join("a.txt"), "theirs\n")?;
    sh(&other, &["commit", "-q", "-am", "theirs"]);
    sh(&other, &["push", "-q"]);
    ph.keys("<Cmd-t>").await;
    until(&mut ph, "the pull", |ph| status(ph) == "Pulled 1 commit").await;
    assert_eq!(ph.text(), "theirs\n");
    assert_eq!(ph.focused(), Some("problems"));

    // While typing, a rejected push says so without taking the keys.
    sh(
        &here,
        &["commit", "-q", "--allow-empty", "-m", "mine again"],
    );
    sh(
        &other,
        &["commit", "-q", "--allow-empty", "-m", "theirs again"],
    );
    sh(&other, &["push", "-q"]);
    ph.keys("<Cmd-{>i<Cmd-K>").await;
    until(&mut ph, "the refusal", |ph| ph.shows("esc close")).await;
    assert!(ph.shows("Pull first (Cmd+T)"));
    ph.keys("x").await;
    assert_eq!(ph.editor().mode(), Mode::Insert);
    assert!(ph.text().starts_with('x'));
    Ok(())
}

/// Under plain names, and with the focus rules of their keys.
#[tokio::test(flavor = "multi_thread")]
async fn find_action_runs_the_git_commands() -> anyhow::Result<()> {
    let (mut ph, here, dir) = repository().await;
    sh(&here, &["commit", "-q", "--allow-empty", "-m", "mine"]);
    ph.keys("<F1><Cmd-A>git push<ret>").await;
    until(&mut ph, "the push", |ph| status(ph).starts_with("Pushed: ")).await;
    assert_eq!(ph.focused(), Some("files"));
    // Someone else's lines above the cursor move it, which is not going anywhere.
    let top = dir.path().canonicalize()?;
    sh(&top, &["clone", "-q", "remote.git", "other"]);
    let other = top.join("other");
    settings(&other);
    ph.keys("<Cmd-{>j<F1>").await;
    for (text, pull) in [
        ("0\none\ntwo\n", "<Cmd-A>git pull<ret>"),
        ("one\n", ":git-pull<ret>"),
    ] {
        fs::write(other.join("a.txt"), text)?;
        sh(&other, &["commit", "-q", "-am", "theirs"]);
        sh(&other, &["push", "-q"]);
        ph.keys(pull).await;
        until(&mut ph, "the pull", |ph| ph.text() == text).await;
        assert_eq!(ph.focused(), Some("files"), "{pull}");
    }
    fs::write(here.join("a.txt"), "changed\n")?;
    commit_buffer(&mut ph, "<Cmd-A>git commit<ret>").await;
    assert_eq!(ph.focused(), None);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn blame_names_the_line() -> anyhow::Result<()> {
    let (mut ph, _here, _dir) = repository().await;
    ph.keys("j:git-blame-line<ret>").await;
    until(&mut ph, "who", |ph| {
        status(ph).ends_with("  t, today: first")
    })
    .await;
    // Lines typed and not saved are counted.
    ph.keys("Onew<esc>:git-blame-line<ret>").await;
    until(&mut ph, "the new line", |ph| {
        status(ph) == "Not committed yet"
    })
    .await;
    ph.keys("j:git-blame-line<ret>").await;
    until(&mut ph, "the moved line", |ph| {
        status(ph).ends_with(": first")
    })
    .await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn shift_f2_lists_the_log() -> anyhow::Result<()> {
    let (mut ph, here, _dir) = repository().await;
    fs::write(here.join("b.txt"), "b\n")?;
    sh(&here, &["add", "b.txt"]);
    sh(&here, &["commit", "-q", "-m", "add b"]);
    sh(&here, &["branch", "side", "HEAD~1"]);
    // The rule of every panel key, from insert mode too.
    ph.keys("i<S-F2>").await;
    assert_eq!(ph.focused(), Some("log"));
    assert_eq!(ph.editor().mode(), Mode::Normal);
    until(&mut ph, "the commit's files", |ph| ph.shows("b.txt |")).await;
    assert!(ph.shows("Log: HEAD") && ph.shows("add b") && ph.shows("first"));
    assert!(ph.shows("side") && ph.shows("origin/main"));

    // j goes down the commits, and the details follow.
    ph.keys("j").await;
    until(&mut ph, "the first commit", |ph| ph.shows("a.txt |")).await;
    ph.keys("gk").await;
    until(&mut ph, "the last commit", |ph| ph.shows("b.txt |")).await;

    // Enter in the branches lists that one.
    ph.keys("hGk<ret>").await;
    until(&mut ph, "a branch", |ph| {
        ph.shows("Log: side") && !ph.shows("add b")
    })
    .await;
    // A branch that is gone gives way to the one checked out.
    sh(&here, &["branch", "-q", "-D", "side"]);
    ph.keys("r").await;
    until(&mut ph, "the branch there is", |ph| {
        ph.shows("Log: HEAD") && ph.shows("add b")
    })
    .await;
    ph.keys("hg<ret>").await;
    until(&mut ph, "every branch", |ph| {
        ph.shows("Log: all branches") && ph.shows("add b")
    })
    .await;

    // Enter on a file of the details opens it.
    ph.keys("g<tab>").await;
    until(&mut ph, "the details", |ph| ph.shows("b.txt |")).await;
    // The hash, the author, the date, a gap, the subject, a gap, the file.
    ph.keys("jjjjjj<ret>").await;
    assert_eq!(name(&ph), "b.txt");
    assert_eq!(ph.focused(), None);

    ph.keys("<S-F2>").await;
    assert_eq!(ph.focused(), Some("log"), "open: takes focus");
    ph.keys("<esc>").await;
    assert_eq!(ph.focused(), None);
    ph.keys("<S-F2><S-F2>").await;
    assert!(!ph.shows("shift+F2 Log"), "focused: closes");

    // A click chooses a commit, and the wheel moves on from it.
    ph.keys("<S-F2>").await;
    until(&mut ph, "the log", |ph| ph.shows("* ") && ph.shows("first")).await;
    let (_, y) = ph.find("add b");
    let x = ph.find("Log: ").0;
    ph.click(LEFT, x, y + 1).await;
    until(&mut ph, "the clicked commit", |ph| ph.shows("a.txt |")).await;
    ph.mouse(Kind::ScrollUp, x, y).await;
    until(&mut ph, "the one above", |ph| ph.shows("b.txt |")).await;
    Ok(())
}

/// The log goes to a file, not to a line, so what is folded in it stays so. A click chooses the
/// file and Enter opens it.
#[tokio::test(flavor = "multi_thread")]
async fn a_click_in_the_log_leaves_folds_alone() -> anyhow::Result<()> {
    let (mut ph, here, _dir) = repository().await;
    fs::write(here.join("a.txt"), "one\n  in\n  in\ntwo\n")?;
    sh(&here, &["commit", "-q", "-am", "more"]);
    ph.keys(":reload<ret>ggzMj").await;
    let shown = |ph: &mut Ph| ph.shows("one ⋯") && !ph.shows("  in");
    assert!(shown(&mut ph));
    ph.keys("<S-F2>").await;
    until(&mut ph, "the commit's files", |ph| ph.shows("a.txt |")).await;
    let (x, y) = ph.find("a.txt |");
    ph.click(LEFT, x, y).await;
    ph.keys("<ret>").await;
    assert_eq!((name(&ph).as_str(), ph.focused()), ("a.txt", None));
    assert!(shown(&mut ph), "{}", ph.screen().join("\n"));
    // From another file too.
    ph.keys(":new<ret><S-F2>").await;
    until(&mut ph, "the commit's files", |ph| ph.shows("a.txt |")).await;
    let (x, y) = ph.find("a.txt |");
    ph.click(LEFT, x, y).await;
    ph.keys("<ret>").await;
    assert_eq!(name(&ph), "a.txt");
    assert!(shown(&mut ph), "{}", ph.screen().join("\n"));
    Ok(())
}
