//! The branch, how far it is ahead and behind, and what has changed. `git` runs on a thread of
//! its own: after a save, when the terminal gets focus back, when something in the git directory
//! changes (a commit or push made elsewhere) and every so often for files changed elsewhere.
//! Where git is slow it is asked less often.

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        mpsc::{self, RecvTimeoutError},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

/// How often to look whether the git directory changed.
const LOOK: Duration = Duration::from_secs(1);
/// How often to ask git anyway.
const ASK: Duration = Duration::from_secs(10);

/// Whether to read again, `since` the last reading, which `took` this long. In a repository of
/// 100,000 files git takes from a quarter of a second to several, on more than one core.
fn due(asked: bool, changed: bool, since: Duration, took: Duration) -> bool {
    asked || (changed && since >= took * 2) || since >= ASK.max(took * 50)
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Status {
    /// The branch, or the short commit when no branch is checked out.
    pub branch: String,
    pub ahead: u32,
    pub behind: u32,
    /// Files that differ from the last commit. None are counted when the repository isn't
    /// trusted and names programs for git to run on its files.
    pub changed: u32,
    pub added: u32,
    pub deleted: u32,
    pub conflicted: u32,
}

impl Status {
    /// `↑2 ↓1 ~3 +1 -1 !1`, leaving out what there is none of.
    pub fn changes(&self) -> String {
        [
            ('↑', self.ahead),
            ('↓', self.behind),
            ('~', self.changed),
            ('+', self.added),
            ('-', self.deleted),
            ('!', self.conflicted),
        ]
        .iter()
        .filter(|(_, n)| *n > 0)
        .map(|(sign, n)| format!("{sign}{n}"))
        .collect::<Vec<_>>()
        .join(" ")
    }
}

/// The number in `+2` or `-1`.
fn count(word: &str) -> u32 {
    word.trim_start_matches(['+', '-']).parse().unwrap_or(0)
}

/// What `git status --porcelain=v2 --branch` said.
fn parse(out: &str) -> Status {
    let mut s = Status::default();
    let (mut head, mut oid) = ("", "");
    for line in out.lines() {
        let mut words = line.split(' ');
        match words.next() {
            Some("#") => match (words.next(), words.next()) {
                (Some("branch.head"), Some(name)) => head = name,
                (Some("branch.oid"), Some(id)) => oid = id,
                (Some("branch.ab"), Some(ahead)) => {
                    s.ahead = count(ahead);
                    s.behind = words.next().map_or(0, count);
                }
                _ => {}
            },
            Some("1" | "2") => match words.next() {
                Some(xy) if xy.contains('D') => s.deleted += 1,
                Some(xy) if xy.starts_with('A') => s.added += 1,
                Some(_) => s.changed += 1,
                None => {}
            },
            Some("u") => s.conflicted += 1,
            Some("?") => s.added += 1,
            _ => {}
        }
    }
    s.branch = if head == "(detached)" {
        oid.chars().take(8).collect()
    } else {
        head.into()
    };
    s
}

/// Git in `dir`, to look and no more.
pub(super) fn git_command(dir: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(dir)
        // Never write the index or run anything the repository asks for while only looking.
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
        .args(["-c", "core.hooksPath=/dev/null"])
        .stderr(Stdio::null());
    command
}

pub(super) fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = git_command(dir)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Where a repository keeps what changes when someone commits, stages, fetches or pushes.
fn watched(dir: &Path) -> Vec<PathBuf> {
    let dirs = git(
        dir,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
        ],
    );
    let Some(dirs) = dirs else {
        return Vec::new();
    };
    let mut lines = dirs.lines();
    let (Some(own), Some(common)) = (lines.next(), lines.next()) else {
        return Vec::new();
    };
    let (own, common) = (PathBuf::from(own), PathBuf::from(common));
    let mut all: Vec<PathBuf> = ["HEAD", "index", "FETCH_HEAD", "logs/HEAD"]
        .iter()
        .map(|f| own.join(f))
        .collect();
    all.push(common.join("packed-refs"));
    // It names the upstream.
    all.push(common.join("config"));
    // The branch is named even before its first commit. There may be no upstream.
    let branch = git(dir, &["symbolic-ref", "-q", "HEAD"]);
    let upstream = git(dir, &["rev-parse", "--symbolic-full-name", "@{upstream}"]);
    for name in [branch, upstream].into_iter().flatten() {
        all.push(common.join(name.trim()));
    }
    all
}

fn fingerprint(files: &[PathBuf]) -> Vec<Option<(SystemTime, u64)>> {
    files
        .iter()
        .map(|f| {
            let meta = std::fs::metadata(f).ok()?;
            Some((meta.modified().ok()?, meta.len()))
        })
        .collect()
}

/// A repository that isn't trusted may not make git run its filter programs.
pub(super) fn has_own_filters(dir: &Path) -> bool {
    let all = git(
        dir,
        &["config", "--show-scope", "--get-regexp", r"^filter\."],
    );
    all.is_some_and(|all| {
        all.lines()
            .any(|l| l.starts_with("local\t") || l.starts_with("worktree\t"))
    })
}

fn read(dir: &Path, trusted: bool) -> Option<Status> {
    if !trusted && has_own_filters(dir) {
        let head = git(dir, &["symbolic-ref", "--short", "-q", "HEAD"])
            .or_else(|| git(dir, &["rev-parse", "--short=8", "HEAD"]))?;
        return Some(Status {
            branch: head.trim().into(),
            ..Status::default()
        });
    }
    let out = git(
        dir,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "--ignore-submodules=dirty",
        ],
    )?;
    Some(parse(&out))
}

enum Message {
    Watch(PathBuf, bool),
    Refresh,
}

type Shared = Arc<Mutex<Option<Arc<Status>>>>;

/// The reading of one repository at a time, the one the current file is in.
#[derive(Default)]
pub struct Git {
    send: Option<mpsc::Sender<Message>>,
    shared: Shared,
    watching: Option<PathBuf>,
}

impl Git {
    /// Read the repository around `dir`. `trusted` is asked only when `dir` is new.
    pub fn watch(&mut self, dir: &Path, trusted: impl FnOnce() -> bool) {
        if self.watching.as_deref() == Some(dir) {
            return;
        }
        self.watching = Some(dir.into());
        let shared = &self.shared;
        let send = self.send.get_or_insert_with(|| start(shared.clone()));
        let _ = send.send(Message::Watch(dir.into(), trusted()));
    }

    /// Something may have changed: read again.
    pub fn refresh(&self) {
        if let Some(send) = &self.send {
            let _ = send.send(Message::Refresh);
        }
    }

    /// What was last read. `None` outside a repository.
    pub fn status(&self) -> Option<Arc<Status>> {
        self.shared.lock().ok()?.clone()
    }
}

/// The thread ends when its `Git` is dropped.
fn start(shared: Shared) -> mpsc::Sender<Message> {
    let (send, messages) = mpsc::channel();
    // Asking for a redraw needs the runtime ph runs on.
    let runtime = tokio::runtime::Handle::try_current().ok();
    let work = move || {
        let _runtime = runtime.as_ref().map(|r| r.enter());
        let mut target: Option<(PathBuf, bool)> = None;
        let mut files = Vec::new();
        let mut seen = Vec::new();
        let mut asked = Instant::now();
        let mut took = Duration::ZERO;
        loop {
            let mut ask = false;
            let mut moved = false;
            match messages.recv_timeout(LOOK) {
                Ok(first) => {
                    // Take all that is waiting, so that a burst is read once.
                    for message in std::iter::once(first).chain(messages.try_iter()) {
                        match message {
                            Message::Watch(dir, trusted) => {
                                target = Some((dir, trusted));
                                moved = true;
                            }
                            Message::Refresh => ask = true,
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            let Some((dir, trusted)) = &target else {
                continue;
            };
            let now = fingerprint(&files);
            if !due(ask || moved, now != seen, asked.elapsed(), took) {
                continue;
            }
            let from = Instant::now();
            // The branch, and with it what to watch, may be another one now. This comes before
            // reading, so that a change made meanwhile is seen the next time round.
            files = watched(dir);
            seen = fingerprint(&files);
            let status = read(dir, *trusted).map(Arc::new);
            asked = Instant::now();
            took = from.elapsed();
            let Ok(mut current) = shared.lock() else {
                return;
            };
            if *current != status {
                *current = status;
                helix_event::request_redraw();
            }
        }
    };
    if let Err(err) = thread::Builder::new().name("ph-git".into()).spawn(work) {
        log::warn!("could not start reading git: {err}");
    }
    send
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porcelain_is_counted() {
        let out = "# branch.oid 0123456789abcdef\n\
                   # branch.head main\n\
                   # branch.upstream origin/main\n\
                   # branch.ab +2 -1\n\
                   1 .M N... 100644 100644 100644 a b one file\n\
                   1 M. N... 100644 100644 100644 a b two\n\
                   1 A. N... 000000 100644 100644 a b new\n\
                   1 .D N... 100644 100644 000000 a b gone\n\
                   2 R. N... 100644 100644 100644 a b R100 to\tfrom\n\
                   u UU N... 100644 100644 100644 100644 a b c clash\n\
                   ? untracked\n";
        let s = parse(out);
        assert_eq!(s.branch, "main");
        assert_eq!(s.changes(), "↑2 ↓1 ~3 +2 -1 !1");
        let detached = parse("# branch.oid 0123456789abcdef\n# branch.head (detached)\n");
        assert_eq!(detached.branch, "01234567");
        assert_eq!(detached.changes(), "");
    }

    #[test]
    fn a_slow_repository_is_read_less_often() {
        let s = Duration::from_secs;
        let (quick, slow) = (Duration::from_millis(20), s(6));
        assert!(due(false, true, s(1), quick) && !due(false, false, s(9), quick));
        assert!(due(false, false, s(10), quick));
        assert!(!due(false, true, s(10), slow) && due(false, true, s(12), slow));
        assert!(!due(false, false, s(299), slow) && due(false, false, s(300), slow));
        // After a save, always.
        assert!(due(true, false, s(0), slow));
    }

    fn run(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    }

    fn wait(git: &Git, what: impl Fn(&Status) -> bool) -> bool {
        let from = Instant::now();
        while from.elapsed() < Duration::from_secs(8) {
            if git.status().is_some_and(|s| what(&s)) {
                return true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[test]
    fn a_commit_made_elsewhere_shows_soon() {
        let dir = tempfile::tempdir().unwrap();
        let here = dir.path();
        run(here, &["init", "-b", "trunk"]);
        std::fs::write(here.join("a"), "a\n").unwrap();
        let mut git = Git::default();
        git.watch(here, || false);
        assert!(wait(&git, |s| s.branch == "trunk" && s.added == 1));
        // Well under the time between two plain readings.
        let from = Instant::now();
        run(here, &["add", "a"]);
        run(here, &["commit", "-m", "a"]);
        assert!(wait(&git, |s| s.added == 0 && s.changed == 0));
        assert!(from.elapsed() < ASK / 2);
        std::fs::write(here.join("a"), "b\n").unwrap();
        git.refresh();
        assert!(wait(&git, |s| s.changed == 1));
    }

    #[test]
    fn a_strangers_filters_are_not_run() {
        let dir = tempfile::tempdir().unwrap();
        let here = dir.path();
        run(here, &["init", "-b", "trunk"]);
        std::fs::write(here.join("a"), "a\n").unwrap();
        run(here, &["add", "a"]);
        run(here, &["commit", "-m", "a"]);
        let ran = here.join(".git/ran");
        let clean = format!("touch '{}'; cat", ran.display());
        run(here, &["config", "filter.x.clean", &clean]);
        std::fs::write(here.join(".gitattributes"), "a filter=x\n").unwrap();
        std::fs::write(here.join("a"), "changed\n").unwrap();
        let status = read(here, false).unwrap();
        assert_eq!((status.branch.as_str(), status.changed), ("trunk", 0));
        assert!(!ran.exists());
        assert_eq!(read(here, true).unwrap().changed, 1);
    }

    #[test]
    fn there_is_nothing_outside_a_repository() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(dir.path(), true), None);
    }
}
