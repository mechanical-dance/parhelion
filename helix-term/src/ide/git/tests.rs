use std::process::{Command, Stdio};

use super::*;

pub fn sh(dir: &Path, args: &[&str]) -> String {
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

/// A repository with its own settings, so the user's don't matter.
fn init(dir: &Path) {
    sh(dir, &["init", "-q", "-b", "main"]);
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

fn write(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

struct World {
    _dir: tempfile::TempDir,
    remote: PathBuf,
    repo: Repo,
}

/// A repository with one commit and a bare remote it was not pushed to yet.
fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path().canonicalize().unwrap();
    let remote = top.join("remote.git");
    let here = top.join("here");
    fs::create_dir_all(&here).unwrap();
    sh(&top, &["init", "-q", "--bare", "-b", "main", "remote.git"]);
    init(&here);
    write(&here, "a", "one\n");
    sh(&here, &["add", "a"]);
    sh(&here, &["commit", "-q", "-m", "first"]);
    sh(
        &here,
        &["remote", "add", "origin", &remote.to_string_lossy()],
    );
    let repo = Repo::around(&here).unwrap();
    World {
        _dir: dir,
        remote,
        repo,
    }
}

fn tick(repo: &Repo, message: &str, change: impl Fn(String) -> String) -> message::Commit {
    let text = message::commit_text(None, &changes(&repo.root).unwrap());
    message::commit(&change(format!("{message}{text}")))
}

fn committed(repo: &Repo) -> String {
    sh(
        &repo.root,
        &["show", "--name-status", "--format=%s", "HEAD"],
    )
}

#[test]
fn only_ticked_files_are_committed() {
    let w = world();
    let root = &w.repo.root;
    write(root, "a", "two\n");
    write(root, "dir/new file", "n\n");
    write(root, "left", "l\n");
    write(root, "staged", "s\n");
    sh(root, &["add", "staged"]);
    let commit = tick(&w.repo, "some", |t| {
        t.replace("[x] ?? left", "[ ] ?? left")
            .replace("[x] A  staged", "[ ] A  staged")
    });
    make_commit(&w.repo, &commit).unwrap();
    assert_eq!(committed(&w.repo), "some\n\nM\ta\nA\tdir/new file");
    assert_eq!(sh(root, &["status", "--porcelain"]), "A  staged\n?? left");
}

#[test]
fn renames_and_deletions_are_whole() {
    let w = world();
    let root = &w.repo.root;
    write(root, "b", "bee\n");
    make_commit(&w.repo, &tick(&w.repo, "b", |t| t)).unwrap();
    sh(root, &["mv", "a", "moved"]);
    sh(root, &["rm", "-q", "b"]);
    make_commit(&w.repo, &tick(&w.repo, "go", |t| t)).unwrap();
    assert_eq!(committed(&w.repo), "go\n\nD\tb\nR100\ta\tmoved");
    assert_eq!(sh(root, &["status", "--porcelain"]), "");
    // Deleted without telling git.
    fs::remove_file(root.join("moved")).unwrap();
    make_commit(&w.repo, &tick(&w.repo, "gone", |t| t)).unwrap();
    assert_eq!(committed(&w.repo), "gone\n\nD\tmoved");
}

#[test]
fn amending_without_files_leaves_the_index_alone() {
    let w = world();
    let root = &w.repo.root;
    write(root, "staged", "s\n");
    sh(root, &["add", "staged"]);
    let commit = tick(&w.repo, "renamed", |t| {
        t.replace("Amend: no", "Amend: yes")
            .replace("[x] A  staged", "[ ] A  staged")
    });
    make_commit(&w.repo, &commit).unwrap();
    assert_eq!(committed(&w.repo), "renamed\n\nA\ta");
    assert_eq!(sh(root, &["rev-list", "--count", "HEAD"]), "1");
    assert_eq!(sh(root, &["status", "--porcelain"]), "A  staged");
}

#[test]
fn a_hook_stops_the_commit_and_says_why() {
    use std::os::unix::fs::PermissionsExt;
    let w = world();
    let hook = w.repo.root.join(".git/hooks/pre-commit");
    write(
        &w.repo.root,
        ".git/hooks/pre-commit",
        "#!/bin/sh\necho 'a is not tidy'\nexit 1\n",
    );
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    write(&w.repo.root, "a", "two\n");
    let (why, words) = make_commit(&w.repo, &tick(&w.repo, "x", |t| t)).unwrap_err();
    assert_eq!(why, "Commit failed: a hook stopped it");
    assert!(words.contains("a is not tidy"));
}

#[test]
fn push_and_pull_say_what_happened() {
    let w = world();
    let root = &w.repo.root;
    assert_eq!(push_now(&w.repo).unwrap(), "* [new branch] HEAD -> main");
    assert_eq!(
        sh(root, &["rev-parse", "--abbrev-ref", "@{u}"]),
        "origin/main"
    );
    assert_eq!(push_now(&w.repo).unwrap(), "already up to date");
    assert_eq!(pull_now(&w.repo).unwrap(), "Already up to date");

    // Someone else pushes.
    let top = root.parent().unwrap();
    sh(top, &["clone", "-q", &w.remote.to_string_lossy(), "other"]);
    let other = top.join("other");
    for (key, value) in [("user.name", "o"), ("user.email", "o@example.invalid")] {
        sh(&other, &["config", key, value]);
    }
    write(&other, "a", "theirs\n");
    sh(&other, &["commit", "-q", "-am", "theirs"]);
    sh(&other, &["push", "-q"]);

    write(root, "a", "mine\n");
    sh(root, &["commit", "-q", "-am", "mine"]);
    let (why, _) = push_now(&w.repo).unwrap_err();
    assert!(why.ends_with("Pull first (Cmd+T)"), "{why}");

    let (why, _) = pull_now(&w.repo).unwrap_err();
    assert!(why.starts_with("Pulled, with conflicts in a."), "{why}");
    // The conflict is not committed with its markers, nor with a file left out.
    let commit = tick(&w.repo, "merge", |t| t);
    let (why, _) = make_commit(&w.repo, &commit).unwrap_err();
    assert!(why.contains("conflict markers"), "{why}");
    write(root, "a", "both\n");
    make_commit(&w.repo, &tick(&w.repo, "merge", |t| t)).unwrap();
    push_now(&w.repo).unwrap();
    assert_eq!(sh(&w.remote, &["log", "-1", "--format=%s"]), "merge");
}

#[test]
fn without_a_remote_or_a_branch_nothing_is_pushed() {
    let w = world();
    sh(&w.repo.root, &["remote", "remove", "origin"]);
    let (why, _) = push_now(&w.repo).unwrap_err();
    assert!(why.contains("there is no remote"), "{why}");
    let (why, _) = pull_now(&w.repo).unwrap_err();
    assert!(why.ends_with("Push it first (Cmd+Shift+K)"), "{why}");
    sh(&w.repo.root, &["checkout", "-q", "--detach"]);
    let (why, _) = push_now(&w.repo).unwrap_err();
    assert!(why.ends_with("no branch is checked out"), "{why}");
}

#[test]
fn a_pull_request_pushes_first_and_needs_gh() {
    use std::os::unix::fs::PermissionsExt;
    let w = world();
    let pr = message::pr("# Title\n\nBody\n<!-- >8\nDraft: yes\nBase: main\n-->\n");
    let missing = make_pr(&w.repo, "ph-no-such-gh", &pr).unwrap_err();
    assert_eq!(missing.0, NO_GH);
    assert_eq!(sh(&w.remote, &["log", "-1", "--format=%s"]), "first");

    let top = w.repo.root.parent().unwrap();
    let gh = top.join("gh");
    fs::write(
        &gh,
        "#!/bin/sh\necho \"$@\" > ../asked\necho https://example.invalid/pr/1\n",
    )
    .unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
    let url = make_pr(&w.repo, &gh.to_string_lossy(), &pr).unwrap();
    assert_eq!(url, "https://example.invalid/pr/1");
    let asked = fs::read_to_string(top.join("asked")).unwrap();
    assert!(
        asked.starts_with("pr create --title Title --body-file "),
        "{asked}"
    );
    assert!(asked.trim().ends_with("--base main --draft"), "{asked}");
}

#[test]
fn a_linked_worktree_and_its_buffers_are_found() {
    let w = world();
    let top = w.repo.root.parent().unwrap().to_path_buf();
    sh(&w.repo.root, &["worktree", "add", "-q", "../linked"]);
    let linked = Repo::around(&top.join("linked")).unwrap();
    let path = scratch(&linked, COMMIT).unwrap();
    assert!(is_message(&path));
    assert_eq!(worktree(home(&path).unwrap()), top.join("linked"));
    assert!(!is_message(&w.repo.git.join(COMMIT)), "git's own message");
}

#[test]
fn blame_names_who_and_when() {
    let out = "0123456789abcdef 1 1 1\nauthor Ann\nauthor-time 0\nsummary Do it\n\tline\n";
    assert!(summary(out).starts_with("01234567  Ann, "));
    assert!(summary(out).ends_with(" days ago: Do it"));
    assert_eq!(
        summary("0000000000000000 1 1 1\nauthor x\n"),
        "Not committed yet"
    );
}
