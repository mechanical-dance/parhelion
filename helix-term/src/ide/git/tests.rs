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

/// Make git run this before a commit.
fn hook(repo: &Repo, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    let hook = repo.git.join("hooks/pre-commit");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
}

/// Everything there is to lose: the index, and every file with its contents.
fn everything(root: &Path) -> String {
    let index = sh(root, &["ls-files", "--stage"]);
    let staged = sh(root, &["diff", "--cached"]);
    let status = sh(root, &["status", "--porcelain", "-uall"]);
    let diff = sh(root, &["diff"]);
    [index, staged, status, diff].join("\n--\n")
}

#[test]
fn a_commit_that_fails_changes_nothing() {
    let w = world();
    let root = &w.repo.root;
    for name in ["b", "gone", "old"] {
        write(root, name, &format!("{name}\n"));
    }
    make_commit(&w.repo, &tick(&w.repo, "more", |t| t)).unwrap();
    // Partly staged, new, staged and new, deleted, renamed.
    write(root, "a", "one\nstaged\n");
    sh(root, &["add", "a"]);
    write(root, "a", "one\nstaged\nnot staged\n");
    write(root, "new", "n\n");
    write(root, "added", "1\n");
    sh(root, &["add", "added"]);
    write(root, "added", "1\n2\n");
    fs::remove_file(root.join("gone")).unwrap();
    sh(root, &["mv", "old", "moved"]);
    let before = everything(root);
    hook(&w.repo, "exit 1");
    make_commit(&w.repo, &tick(&w.repo, "no", |t| t)).unwrap_err();
    assert_eq!(everything(root), before);
    assert!(!w.repo.git.join("index.lock").exists());

    // Someone else's change to the index in the meantime is left alone.
    let staged = Staged::add(&w.repo, &["new"]).unwrap_or_else(|(why, _)| panic!("{why}"));
    write(root, "b", "b2\n");
    sh(root, &["add", "b"]);
    staged.put_back().unwrap();
    assert_eq!(sh(root, &["show", ":b"]), "b2");
    assert!(!w.repo.git.join("index.lock").exists());
}

#[test]
fn a_partly_staged_file_that_is_left_out_stays_so() {
    let w = world();
    let root = &w.repo.root;
    write(root, "a", "one\nstaged\n");
    sh(root, &["add", "a"]);
    write(root, "a", "one\nstaged\nnot staged\n");
    write(root, "b", "b\n");
    let before = (sh(root, &["diff", "--cached"]), sh(root, &["diff"]));
    let commit = tick(&w.repo, "b", |t| t.replace("[x] MM a", "[ ] MM a"));
    make_commit(&w.repo, &commit).unwrap();
    assert_eq!(committed(&w.repo), "b\n\nA\tb");
    assert_eq!(
        (sh(root, &["diff", "--cached"]), sh(root, &["diff"])),
        before
    );
}

#[test]
fn a_file_git_was_told_to_forget_is_forgotten() {
    let w = world();
    let root = &w.repo.root;
    write(root, "secret", "s\n");
    make_commit(&w.repo, &tick(&w.repo, "oops", |t| t)).unwrap();
    sh(root, &["rm", "-q", "--cached", "secret"]);
    // Still on disk and new to git: leaving that out is what makes it gone.
    write(root, "b", "b\n");
    sh(root, &["add", "b"]);
    let forget = |t: String| t.replace("[x] ?? secret", "[ ] ?? secret");
    let some = tick(&w.repo, "x", |t| forget(t).replace("[x] A  b", "[ ] A  b"));
    let before = everything(root);
    let (why, _) = make_commit(&w.repo, &some).unwrap_err();
    assert!(why.contains("Tick b as well"), "{why}");
    assert_eq!(everything(root), before);
    make_commit(&w.repo, &tick(&w.repo, "forget", forget)).unwrap();
    assert_eq!(committed(&w.repo), "forget\n\nA\tb\nD\tsecret");
    assert!(root.join("secret").is_file());
    assert_eq!(sh(root, &["ls-files", "secret"]), "");
}

#[test]
fn names_that_look_like_options_are_names() {
    let w = world();
    let root = &w.repo.root;
    for name in ["-f", "--amend", ":(top)x", "*", " lead", "trail ", "x -> y"] {
        write(root, name, "x\n");
    }
    write(root, "left", "l\n");
    sh(root, &["checkout", "-q", "-b", "odd=name;x"]);
    let commit = tick(&w.repo, "odd", |t| t.replace("[x] ?? left", "[ ] ?? left"));
    make_commit(&w.repo, &commit).unwrap();
    assert_eq!(sh(root, &["status", "--porcelain"]), "?? left");
    push_now(&w.repo).unwrap();
    assert_eq!(sh(&w.remote, &["branch", "--list"]), "odd=name;x");
    sh(root, &["mv", "x -> y", "y -> z"]);
    make_commit(
        &w.repo,
        &tick(&w.repo, "moved", |t| {
            t.replace("[x] ?? left", "[ ] ?? left")
        }),
    )
    .unwrap();
    assert_eq!(sh(root, &["status", "--porcelain"]), "?? left");
}

#[test]
fn more_files_than_fit_on_a_command_line() {
    let w = world();
    let long = "n".repeat(200);
    for i in 0..6000 {
        fs::write(w.repo.root.join(format!("{long}{i}")), "").unwrap();
    }
    make_commit(&w.repo, &tick(&w.repo, "many", |t| t)).unwrap();
    assert_eq!(sh(&w.repo.root, &["status", "--porcelain"]), "");
}

#[test]
fn a_pushed_commit_is_not_amended() {
    let w = world();
    let root = &w.repo.root;
    push_now(&w.repo).unwrap();
    write(root, "a", "two\n");
    let amend = |t: String| t.replace("Amend: no", "Amend: yes");
    let before = (everything(root), sh(root, &["rev-parse", "HEAD"]));
    let (why, _) = make_commit(&w.repo, &tick(&w.repo, "x", amend)).unwrap_err();
    assert!(why.contains("already pushed"), "{why}");
    assert_eq!((everything(root), sh(root, &["rev-parse", "HEAD"])), before);
    // One of our own on top may still change, and is pushed without force.
    make_commit(&w.repo, &tick(&w.repo, "two", |t| t)).unwrap();
    write(root, "a", "three\n");
    make_commit(&w.repo, &tick(&w.repo, "three", amend)).unwrap();
    push_now(&w.repo).unwrap();
    assert_eq!(sh(&w.remote, &["rev-list", "--count", "main"]), "2");
}

#[test]
fn submodules_commit_and_are_committed() {
    let w = world();
    let top = w.repo.root.parent().unwrap();
    init(&top.join("here"));
    let inner = top.join("inner");
    fs::create_dir(&inner).unwrap();
    init(&inner);
    write(&inner, "i", "i\n");
    sh(&inner, &["add", "i"]);
    sh(&inner, &["commit", "-q", "-m", "inner"]);
    let root = &w.repo.root;
    let add = ["-c", "protocol.file.allow=always", "submodule", "--quiet"];
    sh(root, &[&add[..], &["add", "../inner", "sub"]].concat());
    make_commit(&w.repo, &tick(&w.repo, "sub", |t| t)).unwrap();

    // Its message buffer lives in the outer repository's git directory.
    let sub = Repo::around(&root.join("sub")).unwrap();
    for (key, value) in [("user.name", "t"), ("user.email", "t@example.invalid")] {
        sh(&sub.root, &["config", key, value]);
    }
    let path = scratch(&sub, COMMIT).unwrap();
    assert_eq!(worktree(home(&path).unwrap()), root.join("sub"));
    repository_of(&worktree(&sub.git), &sub.git).unwrap();
    assert!(repository_of(root, &sub.git).is_err());
    write(&sub.root, "i", "changed\n");
    let outer = sh(root, &["rev-parse", "HEAD"]);
    make_commit(&sub, &tick(&sub, "within", |t| t)).unwrap();
    assert_eq!(sh(root, &["rev-parse", "HEAD"]), outer);
    make_commit(&w.repo, &tick(&w.repo, "newer sub", |t| t)).unwrap();
    assert_eq!(committed(&w.repo), "newer sub\n\nM\tsub");
    assert_eq!(sh(root, &["status", "--porcelain"]), "");
}

#[test]
fn a_merge_takes_gits_message_and_leaves_new_files_out() {
    let w = world();
    let root = &w.repo.root;
    sh(root, &["checkout", "-q", "-b", "side"]);
    write(root, "a", "side\n");
    sh(root, &["commit", "-q", "-am", "side"]);
    sh(root, &["checkout", "-q", "main"]);
    write(root, "a", "main\n");
    sh(root, &["commit", "-q", "-am", "main"]);
    let _ = git(root, &["merge", "side"]).unwrap();
    let (why, _) = pull_now(&w.repo).unwrap_err();
    assert!(why.contains("a still has conflicts from before"), "{why}");
    write(root, "a", "both\n");
    write(root, "new", "n\n");
    let left = |t: String| t.replace("[x] ?? new", "[ ] ?? new");
    let none = tick(&w.repo, "", |t| left(t).replace("[x] UU a", "[ ] UU a"));
    let (why, _) = make_commit(&w.repo, &none).unwrap_err();
    assert!(why.contains("a has to be ticked"), "{why}");
    make_commit(&w.repo, &tick(&w.repo, "", left)).unwrap();
    assert_eq!(
        sh(root, &["log", "-1", "--format=%B"]),
        "Merge branch 'side'"
    );
    assert_eq!(sh(root, &["status", "--porcelain"]), "?? new");
}

#[test]
fn a_pull_that_rebases_says_how_to_go_on() {
    let w = world();
    let root = &w.repo.root;
    push_now(&w.repo).unwrap();
    let top = root.parent().unwrap();
    sh(top, &["clone", "-q", &w.remote.to_string_lossy(), "other"]);
    init(&top.join("other"));
    write(&top.join("other"), "a", "theirs\n");
    sh(&top.join("other"), &["commit", "-q", "-am", "theirs"]);
    sh(&top.join("other"), &["push", "-q"]);
    write(root, "a", "mine\n");
    sh(root, &["commit", "-q", "-am", "mine"]);
    sh(root, &["config", "pull.rebase", "true"]);
    let (why, _) = pull_now(&w.repo).unwrap_err();
    assert!(
        why.ends_with("continue the rebase in lazygit (F2)"),
        "{why}"
    );
}

/// Both sides have a new commit, and git isn't told what to do about that. Theirs changes `a`.
fn both_moved(mine: &str) -> World {
    let w = world();
    let root = &w.repo.root;
    write(root, "b", "one\n");
    sh(root, &["add", "b"]);
    sh(root, &["commit", "-q", "-m", "b"]);
    push_now(&w.repo).unwrap();
    let top = root.parent().unwrap();
    sh(top, &["clone", "-q", &w.remote.to_string_lossy(), "other"]);
    let other = top.join("other");
    init(&other);
    for name in ["a", "b"] {
        write(&other, name, "theirs\n");
    }
    sh(&other, &["commit", "-q", "-am", "theirs"]);
    sh(&other, &["push", "-q"]);
    write(root, mine, "mine\n");
    sh(root, &["add", mine]);
    sh(root, &["commit", "-q", "-m", "mine"]);
    sh(root, &["config", "--unset", "pull.rebase"]);
    w
}

#[test]
fn a_pull_merges_what_both_sides_have() {
    let w = both_moved("new");
    let root = &w.repo.root;
    let config = fs::read(w.repo.git.join("config")).unwrap();
    let mine = sh(root, &["rev-parse", "HEAD"]);
    assert_eq!(pull_now(&w.repo).unwrap(), "Pulled 1 commit");
    assert_eq!(sh(root, &["rev-parse", "HEAD^1"]), mine);
    assert_eq!(sh(root, &["log", "-1", "--format=%s", "HEAD^2"]), "theirs");
    let message = sh(root, &["log", "-1", "--format=%B"]);
    assert!(message.starts_with("Merge branch 'main' of "), "{message}");
    assert_eq!(sh(root, &["status", "--porcelain"]), "");
    assert_eq!(fs::read(w.repo.git.join("config")).unwrap(), config);
    assert_eq!(pull_now(&w.repo).unwrap(), "Already up to date");
}

#[test]
fn a_pull_with_conflicts_names_the_files_and_leaves_them() {
    let w = both_moved("a");
    let root = &w.repo.root;
    // Another one, which the remote has changed too.
    write(root, "b", "mine\n");
    sh(root, &["commit", "-q", "-am", "mine too"]);
    let mine = sh(root, &["rev-parse", "HEAD"]);
    let (why, words) = pull_now(&w.repo).unwrap_err();
    assert_eq!(
        why,
        "Pulled, but your changes and the remote's conflict in a, b. \
         Resolve them and commit (Cmd+K)"
    );
    assert!(words.contains("CONFLICT"), "{words}");
    assert!(w.repo.git.join("MERGE_HEAD").is_file());
    assert_eq!(sh(root, &["rev-parse", "HEAD"]), mine);
    assert_eq!(sh(root, &["status", "--porcelain"]), "UU a\nUU b");
    // Once more changes nothing about it.
    let (why, _) = pull_now(&w.repo).unwrap_err();
    assert!(why.contains("a still has conflicts from before"), "{why}");
    assert!(w.repo.git.join("MERGE_HEAD").is_file());

    let many: String = (1..=12).map(|n| format!("{n}\n")).collect();
    assert_eq!(names(&many), "1, 2, 3, 4, 5, 6, 7, 8, 9, 10 and 2 more");
}

#[test]
fn a_pull_never_overwrites_uncommitted_changes() {
    let w = both_moved("new");
    let root = &w.repo.root;
    let mine = sh(root, &["rev-parse", "HEAD"]);
    write(root, "a", "not committed\n");
    let (why, _) = pull_now(&w.repo).unwrap_err();
    assert!(why.ends_with("overwritten. Commit them first"), "{why}");
    assert!(!w.repo.git.join("MERGE_HEAD").exists());
    assert_eq!(sh(root, &["rev-parse", "HEAD"]), mine);
    assert_eq!(
        fs::read_to_string(root.join("a")).unwrap(),
        "not committed\n"
    );
    assert_eq!(sh(root, &["status", "--porcelain"]), "M a");
}

#[test]
fn the_users_own_pull_settings_win() {
    let w = both_moved("new");
    let root = &w.repo.root;
    let mine = sh(root, &["rev-parse", "HEAD"]);
    sh(root, &["config", "pull.ff", "only"]);
    let (why, _) = pull_now(&w.repo).unwrap_err();
    assert!(why.contains("your git settings allow no merge"), "{why}");
    assert_eq!(sh(root, &["rev-parse", "HEAD"]), mine);
    sh(root, &["config", "--unset", "pull.ff"]);
    // A key without a value means yes. This one is for the branch alone.
    let config = w.repo.git.join("config");
    let text = fs::read_to_string(&config).unwrap();
    fs::write(&config, text + "[branch \"main\"]\n\trebase\n").unwrap();
    assert_eq!(pull_now(&w.repo).unwrap(), "Pulled 1 commit");
    assert_eq!(sh(root, &["log", "-2", "--format=%s"]), "mine\ntheirs");
}

#[test]
fn a_pull_requests_text_belongs_to_its_branch() {
    let w = world();
    let path = scratch(&w.repo, PR).unwrap();
    let open = |before: Option<&str>, branch: &str, new: &str| {
        pr_text(before.map(Into::into), &path, branch, new.into()).unwrap()
    };
    assert_eq!(open(None, "one", "new 1"), "new 1");
    // Never touched: the branch may have other commits by now.
    assert_eq!(open(Some("new 1"), "one", "newer 1"), "newer 1");
    assert_eq!(open(Some("mine 1"), "one", "newest 1"), "mine 1");
    // Another branch starts afresh, and the first text waits for its own.
    assert_eq!(open(Some("mine 1"), "a/two", "new 2"), "new 2");
    assert_eq!(open(Some("mine 2"), "one", "new 1"), "mine 1");
    assert_eq!(open(Some("mine 1"), "a/two", "new 2"), "mine 2");
    // It isn't sent from the wrong one.
    let pr = message::pr("# Title\n");
    let (why, _) = make_pr(&w.repo, "ph-no-such-gh", &pr).unwrap_err();
    assert!(why.ends_with("for a/two, and main is checked out"), "{why}");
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
    assert_eq!(
        why,
        "Pulled, but your changes and the remote's conflict in a. Resolve them and commit (Cmd+K)"
    );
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
