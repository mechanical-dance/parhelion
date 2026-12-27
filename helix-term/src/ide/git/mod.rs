//! Git in the editor: the commit and pull request buffers, push, pull and blame. Git and gh run
//! on threads of their own, and what they did comes back as a job.
//!
//! The buffers are files in the repository's git directory, under `hx/`. Saving one with a
//! command (Cmd+S, `:w`) sends it; a save ph does by itself does not. What was written is also
//! kept in a draft beside it until it has been sent.

mod explain;
pub mod message;
mod notice;
pub(crate) mod run;

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use helix_core::{command_line::Args, Selection, Transaction};
use helix_loader::workspace_trust::TrustQuery;
use helix_view::{document::Mode, editor::Action, DocumentId, Editor, ViewId};

use self::{
    explain::{plain, Doing},
    message::File,
    notice::Notice,
    run::{git, git_on, line, run, Out},
};
pub use run::Repo;

use super::Frame;
use crate::{
    compositor::{self, Compositor},
    job::{Callback, Job, Jobs},
    ui::{EditorView, PromptEvent},
};

const COMMIT: &str = "COMMIT_EDITMSG";
const PR: &str = "PR_EDITMSG.md";
/// The branch the pull request buffer is for, and below it the text it was opened with.
const PR_START: &str = "PR_START";

// ---------------------------------------------------------------- the message buffers

/// The git directory of a commit or pull request buffer.
fn home(path: &Path) -> Option<&Path> {
    let name = path.file_name()?;
    let dir = path.parent()?;
    let git = dir.parent()?;
    let ours = (name == COMMIT || name == PR) && dir.ends_with("hx") && git.join("HEAD").is_file();
    ours.then_some(git)
}

/// Whether this is a commit or pull request buffer.
pub fn is_message(path: &Path) -> bool {
    home(path).is_some()
}

fn draft(path: &Path) -> PathBuf {
    let name = if path.ends_with(PR) {
        "PR_DRAFT"
    } else {
        "COMMIT_DRAFT"
    };
    path.with_file_name(name)
}

/// Keep what a message buffer says.
fn stash(editor: &Editor, id: DocumentId) -> bool {
    let Some(doc) = editor.document(id) else {
        return false;
    };
    let Some(path) = doc.path().filter(|p| is_message(p)) else {
        return false;
    };
    if let Err(err) = fs::write(draft(path), doc.text().to_string()) {
        log::warn!("could not keep the message: {err}");
        return false;
    }
    true
}

/// Keep what every message buffer says, in case ph ends.
pub fn keep(editor: &Editor) {
    for doc in editor.documents() {
        stash(editor, doc.id());
    }
}

/// A buffer is about to be closed. True for a message buffer whose text is safe, which may
/// then close without being saved.
pub fn closing(editor: &Editor, id: DocumentId) -> bool {
    stash(editor, id)
}

/// Where the repository in use is looked for: around the current file, or else in the working
/// directory.
pub fn folder(editor: &Editor, fallback: Option<&Path>) -> PathBuf {
    let path = editor
        .tree
        .try_get(editor.tree.focus)
        .and_then(|view| editor.document(view.doc))
        .and_then(|doc| doc.path());
    let Some(path) = path else {
        return fallback.map_or_else(helix_stdx::env::current_working_dir, Into::into);
    };
    if let Some(git) = home(path) {
        return worktree(git);
    }
    let parent = path.parent().map_or_else(PathBuf::new, Into::into);
    // Another file inside a git directory, such as git's own commit message.
    match parent.ancestors().find(|a| a.ends_with(".git")) {
        Some(git) => worktree(git),
        None => parent,
    }
}

/// The files that belong to this git directory.
fn worktree(git: &Path) -> PathBuf {
    // A linked worktree names its own, and so does a submodule.
    let linked = fs::read_to_string(git.join("gitdir")).ok();
    let linked = linked.and_then(|file| Path::new(file.trim()).parent().map(PathBuf::from));
    let named = || {
        let config = fs::read_to_string(git.join("config")).ok()?;
        let value = config.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == "worktree").then(|| value.trim().trim_matches('"').to_string())
        })?;
        Some(helix_stdx::path::normalize(git.join(value)))
    };
    linked
        .or_else(named)
        .or_else(|| git.parent().map(PathBuf::from))
        .unwrap_or_else(|| git.into())
}

// ---------------------------------------------------------------- threads

/// Do `work` on a thread of its own, then `then` back in ph. With `last`, ph doesn't end before
/// it is done: git would be cut off in the middle.
fn background<T: Send + 'static>(
    jobs: &mut Jobs,
    last: bool,
    work: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(&mut Editor, &mut Compositor, T) + Send + 'static,
) {
    let (send, done) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = send.send(work());
    });
    let job = Job::with_callback(async move {
        let done = done.await?;
        Ok(Callback::EditorCompositor(Box::new(
            move |editor, compositor| then(editor, compositor, done),
        )))
    });
    if last {
        jobs.last_futures.push(job.future);
    } else {
        jobs.add(job);
    }
}

fn frame_of(compositor: &mut Compositor) -> Option<&mut Frame> {
    compositor.find::<EditorView>().map(|view| &mut view.frame)
}

/// The repositories something is being done to, one thing at a time.
static BUSY: Mutex<Vec<(PathBuf, Doing)>> = Mutex::new(Vec::new());

/// Held while something changes a repository.
struct Busy(PathBuf);

impl Drop for Busy {
    fn drop(&mut self) {
        if let Ok(mut all) = BUSY.lock() {
            all.retain(|(at, _)| *at != self.0);
        }
    }
}

/// Start something that changes the repository around `dir`, or say what is still going on.
fn busy(editor: &mut Editor, dir: &Path, doing: Doing) -> Option<Busy> {
    let top = dir.ancestors().find(|a| a.join(".git").exists());
    let top = top.unwrap_or(dir);
    let top = top.canonicalize().unwrap_or_else(|_| top.into());
    let mut all = BUSY.lock().ok()?;
    if let Some((_, now)) = all.iter().find(|(at, _)| *at == top) {
        let now = match now {
            Doing::Commit => "committing",
            Doing::Push => "pushing",
            Doing::Pull => "pulling",
            Doing::PullRequest => "creating the pull request",
        };
        editor.set_status(format!("Git is still {now}"));
        return None;
    }
    all.push((top.clone(), doing));
    editor.set_status(match doing {
        Doing::Commit => "Committing…",
        Doing::Push => "Pushing…",
        Doing::Pull => "Pulling…",
        Doing::PullRequest => "Creating the pull request…",
    });
    Some(Busy(top))
}

/// Say that something failed, in the status line and in a box that stays.
fn fail(editor: &mut Editor, compositor: &mut Compositor, what: String, words: &str) {
    editor.set_error(what.clone());
    compositor.replace_or_push(notice::ID, Notice::new(what, words));
}

/// Git was at work: everything may be different now.
fn changed(editor: &mut Editor, compositor: &mut Compositor) -> Vec<String> {
    let left = reload(editor);
    look_again(compositor);
    left
}

/// Tell the status bar and the panels that the repository may have changed.
fn look_again(compositor: &mut Compositor) {
    if let Some(frame) = frame_of(compositor) {
        frame.files_changed(false);
    }
}

/// Read the open files again, except those with unsaved changes, which are named.
fn reload(editor: &mut Editor) -> Vec<String> {
    let mut left = Vec::new();
    // ph may be ending, with no view left.
    if editor.tree.views().next().is_none() {
        return left;
    }
    let scrolloff = editor.config().scrolloff;
    let focus = editor.tree.focus;
    let docs: Vec<(DocumentId, Vec<ViewId>)> = editor
        .documents_mut()
        .filter(|doc| doc.path().is_some_and(|p| !is_message(p) && p.is_file()))
        .map(|doc| {
            let mut views: Vec<_> = doc.selections().keys().copied().collect();
            if views.is_empty() {
                doc.ensure_view_init(focus);
                views.push(focus);
            }
            (doc.id(), views)
        })
        .collect();
    for (id, views) in docs {
        let doc = doc_mut!(editor, &id);
        let trust = editor
            .workspace_trust
            .query(doc.workspace_root(), TrustQuery::Git);
        let trust = trust.is_trusted();
        let Some(path) = doc.path().map(PathBuf::from) else {
            continue;
        };
        if doc.is_modified() {
            // The gutter's marks are against what is committed now.
            if let Some(base) = editor.diff_providers.get_diff_base(&path, trust) {
                doc.set_diff_base(base);
            }
            let on_disk = fs::read_to_string(&path).ok();
            if on_disk.is_some_and(|disk| *doc.text() != disk.as_str()) {
                left.push(doc.display_name().into_owned());
            }
            continue;
        }
        let view = view_mut!(editor, views[0]);
        if let Err(err) = doc.reload(view, &editor.diff_providers, trust) {
            log::warn!("could not reload {}: {err}", path.display());
            continue;
        }
        editor
            .language_servers
            .file_event_handler
            .file_changed(path);
        for view_id in views {
            let view = view_mut!(editor, view_id);
            if view.doc == id {
                view.ensure_cursor_in_view(doc, scrolloff);
            }
        }
    }
    left
}

/// What typed commands are given. They do nothing while still being typed.
macro_rules! when_run {
    ($event:expr) => {
        if $event != PromptEvent::Validate {
            return Ok(());
        }
    };
}

// ---------------------------------------------------------------- opening a buffer

/// Show `text` in the buffer at `path`, which may already be open.
fn show(editor: &mut Editor, path: &Path, text: String) -> anyhow::Result<()> {
    if editor.mode() != Mode::Normal {
        editor.enter_normal_mode();
    }
    let open = editor.document_id_by_path(path);
    let id = match open {
        Some(id) => id,
        None => {
            fs::write(path, &text)?;
            editor.open(path, Action::Load)?
        }
    };
    editor.switch(id, Action::Replace);
    let scrolloff = editor.config().scrolloff;
    let (view, doc) = current!(editor);
    if doc.text() != text.as_str() {
        let all = [(0, doc.text().len_chars(), Some(text.as_str().into()))];
        let change = Transaction::change(doc.text(), all.into_iter());
        doc.apply(&change, view.id);
        doc.append_changes_to_history(view);
    }
    doc.set_selection(view.id, Selection::point(0));
    view.ensure_cursor_in_view(doc, scrolloff);
    Ok(())
}

/// What a message buffer says now: in the open buffer, or in its draft.
fn before(editor: &Editor, path: &Path) -> Option<String> {
    let open = editor.document_by_path(path);
    open.map(|doc| doc.text().to_string())
        .or_else(|| fs::read_to_string(draft(path)).ok())
}

fn scratch(repo: &Repo, name: &str) -> Result<PathBuf, String> {
    let dir = repo.git.join("hx");
    fs::create_dir_all(&dir).map_err(|err| format!("Can't write in {}: {err}", dir.display()))?;
    Ok(dir.join(name))
}

/// Every changed file, one by one.
fn changes(root: &Path) -> Result<Vec<File>, String> {
    status(root, &[])
}

fn status(root: &Path, more: &[&str]) -> Result<Vec<File>, String> {
    let mut args = vec!["status", "--porcelain=v1", "-z", "-uall"];
    args.extend(more);
    let out = git(root, &args).map_err(|err| format!("Git could not be run: {err}"))?;
    if !out.ok {
        return Err(out.all.trim().into());
    }
    Ok(message::status(&out.out))
}

/// `:git-commit`: open the commit buffer, listing the changed files.
pub fn commit(cx: &mut compositor::Context, _: Args, event: PromptEvent) -> anyhow::Result<()> {
    when_run!(event);
    let dir = folder(cx.editor, None);
    let read = move || -> Result<(PathBuf, Vec<File>), String> {
        let repo = Repo::around(&dir)?;
        let files = changes(&repo.root)?;
        let merging = repo.git.join("MERGE_HEAD").is_file();
        if files.is_empty() && !merging {
            return Err("Nothing to commit".into());
        }
        Ok((scratch(&repo, COMMIT)?, files))
    };
    background(cx.jobs, false, read, |editor, compositor, read| {
        let (path, files) = match read {
            Ok(read) => read,
            Err(err) => return editor.set_status(err),
        };
        let text = message::commit_text(before(editor, &path).as_deref(), &files);
        match show(editor, &path, text) {
            Ok(()) => {
                if let Some(frame) = frame_of(compositor) {
                    frame.set_focus(None);
                }
            }
            Err(err) => editor.set_error(format!("Can't open the commit buffer: {err}")),
        }
    });
    Ok(())
}

/// The branch pull requests go to, as `origin` has it.
fn base(root: &Path) -> String {
    let head = line(
        root,
        &[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ],
    );
    if let Some(head) = head {
        return head.trim_start_matches("origin/").into();
    }
    let has = |name: &str| line(root, &["rev-parse", "-q", "--verify", name]).is_some();
    let master = !has("origin/main") && has("origin/master");
    if master { "master" } else { "main" }.into()
}

const NO_GH: &str = "gh is not installed, so there can be no pull request. brew install gh";

/// Where a text for another branch waits until that branch is back.
fn aside(path: &Path, branch: &str) -> PathBuf {
    let branch = branch.replace('%', "%25").replace('/', "%2F");
    path.with_file_name(format!("PR_DRAFT.{branch}"))
}

/// What to show for a pull request from `branch`: what was already written for it, or `new`.
/// A text written for another branch is put aside, not lost.
fn pr_text(
    before: Option<String>,
    path: &Path,
    branch: &str,
    new: String,
) -> std::io::Result<String> {
    let start = path.with_file_name(PR_START);
    let began = fs::read_to_string(&start).unwrap_or_default();
    let (of, untouched) = began.split_once('\n').unwrap_or_default();
    let mut text = before.filter(|text| of.is_empty() || text != untouched);
    if let Some(other) = text.take_if(|_| !of.is_empty() && of != branch) {
        fs::write(aside(path, of), other)?;
    }
    if text.is_none() {
        let waiting = aside(path, branch);
        text = fs::read_to_string(&waiting).ok();
        if let Some(text) = &text {
            fs::write(draft(path), text)?;
            fs::remove_file(waiting)?;
        }
    }
    fs::write(start, format!("{branch}\n{new}"))?;
    Ok(text.unwrap_or(new))
}

/// `:git-pr`: open the pull request buffer, filled from the branch's commits.
pub fn pull_request(
    cx: &mut compositor::Context,
    _: Args,
    event: PromptEvent,
) -> anyhow::Result<()> {
    when_run!(event);
    let dir = folder(cx.editor, None);
    /// The buffer's path, the branch, its commits and where it goes.
    type Read = (PathBuf, String, Vec<(String, String)>, String);
    let read = move || -> Result<Read, String> {
        let repo = Repo::around(&dir)?;
        if helix_stdx::env::which("gh").is_err() {
            return Err(NO_GH.into());
        }
        let branch = repo.branch().ok_or("No branch is checked out")?;
        let base = base(&repo.root);
        if branch == base {
            return Err(format!(
                "You are on {base}, which pull requests go to. Make a branch first"
            ));
        }
        let range = format!("origin/{base}..HEAD");
        let format = "--format=%s%x1f%b%x1e";
        let log = |args: &[&str]| git(&repo.root, args).ok().filter(|o| o.ok);
        let out = log(&["log", "--reverse", format, &range, "--"])
            .or_else(|| log(&["log", "-1", format]));
        let commits = out.map_or_else(Vec::new, |o| {
            let each = o.out.split('\u{1e}').filter(|c| !c.trim().is_empty());
            each.map(|c| {
                let (subject, body) = c.split_once('\u{1f}').unwrap_or((c, ""));
                (subject.trim().into(), body.trim().into())
            })
            .collect()
        });
        Ok((scratch(&repo, PR)?, branch, commits, base))
    };
    background(cx.jobs, false, read, |editor, compositor, read| {
        let (path, branch, commits, base) = match read {
            Ok(read) => read,
            Err(err) => return editor.set_error(err),
        };
        let new = message::pr_text(&commits, &base);
        let text = pr_text(before(editor, &path), &path, &branch, new);
        let text = text.map_err(anyhow::Error::from);
        match text.and_then(|text| show(editor, &path, text)) {
            Ok(()) => {
                if let Some(frame) = frame_of(compositor) {
                    frame.set_focus(None);
                }
            }
            Err(err) => editor.set_error(format!("Can't open the pull request buffer: {err}")),
        }
    });
    Ok(())
}

// ---------------------------------------------------------------- sending

/// The buffer was saved by a command: send it, if it is a message.
pub fn saved(cx: &mut compositor::Context, id: DocumentId) {
    let Some(path) = cx.editor.document(id).and_then(|d| d.path()) else {
        return;
    };
    let Some(git_dir) = home(path) else { return };
    let (path, git_dir) = (path.to_path_buf(), git_dir.to_path_buf());
    let text = cx.editor.document(id).map(|d| d.text().to_string());
    let text = text.unwrap_or_default();
    stash(cx.editor, id);
    let sent = Sent { id, path, text };
    if sent.path.ends_with(PR) {
        send_pr(cx, git_dir, sent);
    } else {
        send_commit(cx, git_dir, sent);
    }
}

/// A message on its way.
struct Sent {
    id: DocumentId,
    path: PathBuf,
    text: String,
}

impl Sent {
    /// It arrived: the buffer and its draft can go, unless more was written meanwhile.
    fn done(&self, editor: &mut Editor) {
        let open = editor.document(self.id);
        if open.is_some_and(|doc| doc.text() != self.text.as_str()) {
            return;
        }
        if editor.tree.views().next().is_some() && editor.document(self.id).is_some() {
            if editor.mode() == Mode::Insert && view!(editor).doc == self.id {
                editor.enter_normal_mode();
            }
            let _ = editor.close_document(self.id, true);
        }
        let _ = fs::remove_file(draft(&self.path));
        let _ = fs::remove_file(&self.path);
        if self.path.ends_with(PR) {
            let _ = fs::remove_file(self.path.with_file_name(PR_START));
        }
    }
}

/// Why a commit did not happen, and the program's words about it.
type Failed = (String, String);

fn said(doing: Doing, out: std::io::Result<Out>) -> Result<Out, Failed> {
    match out {
        Ok(out) if out.ok => Ok(out),
        Ok(out) => Err((plain(doing, &out.all), out.all)),
        Err(err) => Err((
            format!("{}: it could not be run", doing.failed()),
            err.to_string(),
        )),
    }
}

/// A line that only a conflict leaves behind.
fn has_markers(path: &Path) -> bool {
    fs::read(path).is_ok_and(|bytes| {
        bytes
            .split(|&b| b == b'\n')
            .any(|l| l.starts_with(b"<<<<<<< ") || l.starts_with(b">>>>>>> "))
    })
}

/// The index as it was before files were added for a commit, to put back when there is none:
/// what was staged by hand, perhaps only parts of a file, is work too.
struct Staged<'a> {
    repo: &'a Repo,
    was: Option<Vec<u8>>,
    /// What our adding made of it.
    then: Option<String>,
}

impl<'a> Staged<'a> {
    fn add(repo: &'a Repo, files: &[&str]) -> Result<Self, Failed> {
        let was = fs::read(repo.git.join("index")).ok();
        said(Doing::Commit, git_on(&repo.root, &["add", "-A"], files))?;
        let then = Self::entries(repo);
        Ok(Self { repo, was, then })
    }

    fn entries(repo: &Repo) -> Option<String> {
        let out = git(&repo.root, &["ls-files", "--stage", "-z"]);
        out.ok().filter(|o| o.ok).map(|o| o.out)
    }

    /// Under git's own lock, and only if nobody else has changed the index since.
    fn put_back(self) -> std::io::Result<()> {
        let index = self.repo.git.join("index");
        let lock = self.repo.git.join("index.lock");
        let mut file = fs::File::options()
            .write(true)
            .create_new(true)
            .open(&lock)?;
        let same = self.then.is_some() && Self::entries(self.repo) == self.then;
        let done = match &self.was {
            _ if !same => Ok(()),
            Some(was) => file.write_all(was).and_then(|()| fs::rename(&lock, &index)),
            None => fs::remove_file(&index),
        };
        drop(file);
        // Gone already when it became the index.
        let _ = fs::remove_file(&lock);
        done
    }
}

/// Commit the ticked files and nothing else. Git's output when it worked. When it didn't, the
/// index is as it was.
fn make_commit(repo: &Repo, commit: &message::Commit) -> Result<String, Failed> {
    let stop = |why: String| (format!("Commit failed: {why}"), String::new());
    // A rename is a file that is gone and one that is new.
    let now = status(&repo.root, &["--no-renames"]).map_err(stop)?;
    let (ticked, left): (Vec<&File>, Vec<&File>) = now.iter().partition(|f| {
        (commit.files.contains(&f.path) || commit.gone.contains(&f.path))
            && !(f.untracked() && commit.left.contains(&f.path))
    });
    let merging = ["MERGE_HEAD", "CHERRY_PICK_HEAD"]
        .iter()
        .any(|f| repo.git.join(f).is_file());
    if let Some(file) = left.iter().find(|f| merging && f.staged()) {
        return Err(stop(format!(
            "during a merge everything that is staged goes in. {} has to be ticked",
            file.path
        )));
    }
    if let Some(file) = ticked
        .iter()
        .find(|f| f.conflicted() && has_markers(&repo.root.join(&f.path)))
    {
        return Err(stop(format!("{} still has conflict markers", file.path)));
    }
    if ticked.is_empty() && !commit.amend && !merging {
        return Err(stop("no changed files are ticked".into()));
    }
    if commit.amend && line(&repo.root, &["branch", "-r", "--contains", "HEAD"]).is_some() {
        return Err(stop(
            "the last commit is already pushed. Changing it would need a force push, which ph \
             never does. Set Amend to no, or do it in lazygit (F2)"
                .into(),
        ));
    }

    // Git takes the files as they are on disk. One that git was only told to forget is still
    // there, and would come right back; without `--only` the index says what goes in.
    let forgotten = ticked.iter().find(|f| {
        let on_disk = repo.root.join(&f.path).symlink_metadata().is_ok();
        f.state == "D " && on_disk && !ticked.iter().any(|o| o.untracked() && o.path == f.path)
    });
    let whole = merging || forgotten.is_some();
    if let (Some(file), Some(other)) = (forgotten, left.iter().find(|f| f.staged())) {
        return Err(stop(format!(
            "{} leaves git but stays on disk, and git can do that only together with everything \
             that is staged. Tick {} as well, or commit in lazygit (F2)",
            file.path, other.path
        )));
    }

    let file = scratch(repo, "COMMIT_MSG").map_err(stop)?;
    fs::write(&file, format!("{}\n", commit.message)).map_err(|err| stop(err.to_string()))?;
    let file = file.to_string_lossy();
    let mut args = vec!["commit"];
    if commit.amend {
        args.push("--amend");
    }
    if commit.message.is_empty() {
        // A merge has a message of its own, with the conflicts in comments.
        let clean = if merging { "strip" } else { "whitespace" };
        args.extend(["--no-edit", "--cleanup", clean]);
    } else {
        args.extend(["--cleanup=whitespace", "-F", &file]);
    }

    let head = || line(&repo.root, &["rev-parse", "HEAD"]);
    let was = head();
    let add: Vec<&str> = ticked
        .iter()
        .filter(|f| f.unstaged())
        .map(|f| f.path.as_str())
        .collect();
    let staged = match add.is_empty() {
        true => None,
        false => Some(Staged::add(repo, &add)?),
    };
    let files: Vec<&str> = ticked.iter().map(|f| f.path.as_str()).collect();
    let out = if whole {
        git(&repo.root, &args)
    } else {
        // Only the ticked files, whatever else is staged.
        args.push("--only");
        match files.is_empty() {
            true => git(&repo.root, &args),
            false => git_on(&repo.root, &args, &files),
        }
    };
    let done = said(Doing::Commit, out).map(|out| out.all);
    if let (Err(_), Some(staged)) = (&done, staged) {
        if was == head() {
            if let Err(err) = staged.put_back() {
                log::warn!("could not put the index back: {err}");
            }
        }
    }
    done
}

/// The repository around `dir`, if it still is the one the message belongs to.
fn repository_of(dir: &Path, git_dir: &Path) -> Result<Repo, Failed> {
    let repo = Repo::around(dir).map_err(|why| (why, String::new()))?;
    if repo.git.canonicalize().ok() != git_dir.canonicalize().ok() {
        let why = format!("{} belongs to another repository now", dir.display());
        return Err((why, String::new()));
    }
    Ok(repo)
}

fn send_commit(cx: &mut compositor::Context, git_dir: PathBuf, sent: Sent) {
    let commit = message::commit(&sent.text);
    if commit.message.is_empty() && !commit.amend && !git_dir.join("MERGE_HEAD").is_file() {
        cx.editor.set_error("Not committed: the message is empty");
        return;
    }
    let dir = worktree(&git_dir);
    let Some(busy) = busy(cx.editor, &dir, Doing::Commit) else {
        return;
    };
    let work = move || {
        let repo = repository_of(&dir, &git_dir)?;
        make_commit(&repo, &commit)?;
        let subject = line(&repo.root, &["log", "-1", "--format=%s"]).unwrap_or_default();
        let pushed = commit.push.then(|| push_now(&repo));
        Ok::<_, Failed>((subject, pushed))
    };
    background(cx.jobs, true, work, move |editor, compositor, done| {
        drop(busy);
        if done.is_ok() {
            sent.done(editor);
        }
        let unsaved = changed(editor, compositor);
        match done {
            Err((why, words)) => fail(editor, compositor, why, &words),
            Ok((subject, Some(Err((why, words))))) => {
                fail(
                    editor,
                    compositor,
                    format!("Committed “{subject}”. {why}"),
                    &words,
                );
            }
            Ok((subject, pushed)) => {
                let mut status = format!("Committed: {subject}");
                if pushed.is_some() {
                    status.push_str(" (pushed)");
                }
                if !unsaved.is_empty() {
                    status.push_str(&format!(
                        ". Unsaved changes in {} are not in it",
                        unsaved.join(", ")
                    ));
                }
                editor.set_status(status);
            }
        }
    });
}

// ---------------------------------------------------------------- push and pull

/// Push the branch, giving it an upstream the first time. Never with force.
fn push_now(repo: &Repo) -> Result<String, Failed> {
    let stop = |why: &str| (format!("Push failed: {why}"), String::new());
    let branch = repo
        .branch()
        .ok_or_else(|| stop("no branch is checked out"))?;
    let upstream = line(&repo.root, &["config", &format!("branch.{branch}.remote")]);
    let out = if upstream.is_some() {
        git(&repo.root, &["push"])
    } else {
        let remotes = git(&repo.root, &["remote"]).map_or_else(|_| String::new(), |o| o.out);
        let mut remotes: Vec<&str> = remotes.lines().collect();
        remotes.sort_by_key(|&r| r != "origin");
        match remotes.first() {
            Some(&remote) if remote == "origin" || remotes.len() == 1 => {
                git(&repo.root, &["push", "-u", "--", remote, "HEAD"])
            }
            Some(_) => return Err(stop(
                "there are several remotes and none is called origin. Push once in the terminal",
            )),
            None => {
                return Err(stop(
                    "there is no remote. Add one with git remote add origin <address>",
                ))
            }
        }
    };
    let out = said(Doing::Push, out)?;
    Ok(if out.all.contains("Everything up-to-date") {
        "already up to date".into()
    } else {
        let sent = out.all.lines().find(|l| l.contains(" -> "));
        let words = sent.unwrap_or(&branch).split_whitespace();
        words.collect::<Vec<_>>().join(" ")
    })
}

pub fn push(cx: &mut compositor::Context, _: Args, event: PromptEvent) -> anyhow::Result<()> {
    when_run!(event);
    let dir = folder(cx.editor, None);
    let Some(busy) = busy(cx.editor, &dir, Doing::Push) else {
        return Ok(());
    };
    let work = move || {
        let repo = Repo::around(&dir).map_err(|why| (why, String::new()))?;
        push_now(&repo)
    };
    background(cx.jobs, true, work, move |editor, compositor, done| {
        drop(busy);
        look_again(compositor);
        match done {
            Ok(what) => editor.set_status(format!("Pushed: {what}")),
            Err((why, words)) => fail(editor, compositor, why, &words),
        }
    });
    Ok(())
}

/// How to pull. When both sides have new commits they are merged, unless the user's own settings
/// say what to do. Git's settings are only read.
fn how_to_pull(repo: &Repo) -> &'static [&'static str] {
    let mut keys = vec!["pull.rebase".to_string(), "pull.ff".to_string()];
    keys.extend(repo.branch().map(|b| format!("branch.{b}.rebase")));
    let set = |key: &String| git(&repo.root, &["config", "--get", key]).is_ok_and(|o| o.ok);
    match keys.iter().any(set) {
        true => &["pull"],
        false => &["pull", "--no-rebase", "--no-edit"],
    }
}

/// The names of these files, or of the first ones when there are many.
fn names(files: &str) -> String {
    const MOST: usize = 10;
    let all: Vec<&str> = files.lines().collect();
    let first = all[..all.len().min(MOST)].join(", ");
    match all.len().saturating_sub(MOST) {
        0 => first,
        n => format!("{first} and {n} more"),
    }
}

fn pull_now(repo: &Repo) -> Result<String, Failed> {
    if repo.branch().is_none() {
        return Err((
            "Pull failed: no branch is checked out".into(),
            String::new(),
        ));
    }
    let conflicts = || {
        let out = git(&repo.root, &["diff", "--name-only", "--diff-filter=U"]);
        out.map_or_else(|_| String::new(), |o| o.out)
    };
    if let Some(file) = conflicts().lines().next() {
        let why =
            format!("Pull failed: {file} still has conflicts from before. Resolve them first");
        return Err((why, String::new()));
    }
    let head = || line(&repo.root, &["rev-parse", "HEAD"]);
    let was = head();
    let out = git(&repo.root, how_to_pull(repo));
    let conflicts = conflicts();
    if !conflicts.is_empty() {
        // Set up by the user, a pull can also put the own commits on top, one by one.
        let rebasing = ["rebase-merge", "rebase-apply"]
            .iter()
            .any(|dir| repo.git.join(dir).is_dir());
        let next = match rebasing {
            true => "Resolve them and continue the rebase in lazygit (F2)",
            false => "Resolve them and commit (Cmd+K)",
        };
        return Err((
            format!(
                "Pulled, but your changes and the remote's conflict in {}. {next}",
                names(&conflicts)
            ),
            out.map_or_else(|_| String::new(), |o| o.all),
        ));
    }
    said(Doing::Pull, out)?;
    let now = head();
    if was == now {
        return Ok("Already up to date".into());
    }
    // What came in, without a merge made here or the own commits that were put on top.
    let range = format!("{}..FETCH_HEAD", was.unwrap_or_default());
    let count = line(&repo.root, &["rev-list", "--count", &range]);
    Ok(match count.as_deref() {
        Some("1") => "Pulled 1 commit".into(),
        Some(n) => format!("Pulled {n} commits"),
        None => "Pulled".into(),
    })
}

pub fn pull(cx: &mut compositor::Context, _: Args, event: PromptEvent) -> anyhow::Result<()> {
    when_run!(event);
    let dir = folder(cx.editor, None);
    let Some(busy) = busy(cx.editor, &dir, Doing::Pull) else {
        return Ok(());
    };
    let work = move || {
        let repo = Repo::around(&dir).map_err(|why| (why, String::new()))?;
        pull_now(&repo)
    };
    background(cx.jobs, true, work, move |editor, compositor, done| {
        drop(busy);
        let unsaved = changed(editor, compositor);
        let mut note = String::new();
        if !unsaved.is_empty() {
            note = format!(". Not reloaded, unsaved: {}", unsaved.join(", "));
        }
        match done {
            Ok(what) => editor.set_status(what + note.as_str()),
            Err((why, words)) => fail(editor, compositor, why + note.as_str(), &words),
        }
    });
    Ok(())
}

// ---------------------------------------------------------------- pull request

/// Push if the remote lacks something, then have gh create it. The last line of its answer.
fn make_pr(repo: &Repo, gh: &str, pr: &message::Pr) -> Result<String, Failed> {
    let began = fs::read_to_string(repo.git.join("hx").join(PR_START)).unwrap_or_default();
    let of = began.lines().next().unwrap_or_default();
    let branch = repo.branch().unwrap_or_default();
    if !of.is_empty() && of != branch {
        let why = format!("No pull request: this text is for {of}, and {branch} is checked out");
        return Err((why, String::new()));
    }
    let ahead = line(&repo.root, &["rev-list", "--count", "@{upstream}..HEAD"]);
    if ahead.as_deref() != Some("0") {
        push_now(repo).map_err(|(why, words)| (format!("No pull request. {why}"), words))?;
    }
    let body = scratch(repo, "PR_BODY.md").map_err(|why| (why, String::new()))?;
    fs::write(&body, &pr.body).map_err(|err| (err.to_string(), String::new()))?;
    let body = body.to_string_lossy();
    let mut args = vec!["pr", "create", "--title", &pr.title, "--body-file", &body];
    if !pr.base.is_empty() {
        args.extend(["--base", &pr.base]);
    }
    if pr.draft {
        args.push("--draft");
    }
    let out = match run(gh, &repo.root, &args, None) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err((NO_GH.into(), String::new()))
        }
        out => said(Doing::PullRequest, out)?,
    };
    Ok(out.out.lines().last().unwrap_or_default().trim().into())
}

fn send_pr(cx: &mut compositor::Context, git_dir: PathBuf, sent: Sent) {
    let pr = message::pr(&sent.text);
    if pr.title.is_empty() {
        cx.editor.set_error("No pull request: the title is empty");
        return;
    }
    let dir = worktree(&git_dir);
    let Some(busy) = busy(cx.editor, &dir, Doing::PullRequest) else {
        return;
    };
    let draft = pr.draft;
    let work = move || {
        let repo = repository_of(&dir, &git_dir)?;
        make_pr(&repo, "gh", &pr)
    };
    background(cx.jobs, true, work, move |editor, compositor, done| {
        drop(busy);
        if done.is_ok() {
            sent.done(editor);
        }
        look_again(compositor);
        match done {
            Ok(url) => {
                let what = if draft { "Draft PR" } else { "PR" };
                editor.set_status(format!("{what}: {url}"));
            }
            Err((why, words)) => fail(editor, compositor, why, &words),
        }
    });
}

// ---------------------------------------------------------------- blame

fn ago(then: u64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let days = now.map_or(0, |now| now.as_secs().saturating_sub(then) / 86400);
    match days {
        0 => "today".into(),
        1 => "yesterday".into(),
        n => format!("{n} days ago"),
    }
}

/// What `git blame --porcelain` said about one line.
fn summary(out: &str) -> String {
    let field = |key: &str| {
        let found = out.lines().find_map(|l| l.strip_prefix(key));
        found.unwrap_or_default().to_string()
    };
    let sha: String = out.chars().take(8).collect();
    if sha == "00000000" {
        return "Not committed yet".into();
    }
    format!(
        "{sha}  {}, {}: {}",
        field("author "),
        ago(field("author-time ").parse().unwrap_or(0)),
        field("summary ")
    )
}

/// `:git-blame-line`: who last changed the cursor's line, counting the unsaved changes.
pub fn blame(cx: &mut compositor::Context, _: Args, event: PromptEvent) -> anyhow::Result<()> {
    when_run!(event);
    let (view, doc) = current_ref!(cx.editor);
    let Some(path) = doc.path().map(PathBuf::from) else {
        cx.editor.set_status("This file has no path yet");
        return Ok(());
    };
    let text = doc.text().slice(..);
    let line = doc.selection(view.id).primary().cursor_line(text) + 1;
    let contents = doc.text().to_string();
    let work = move || {
        let dir = path.parent().ok_or("This file has no folder")?;
        let name = path.file_name().ok_or("This file has no name")?;
        let name = name.to_string_lossy();
        let lines = format!("{line},{line}");
        let args = [
            "--literal-pathspecs",
            "blame",
            "--porcelain",
            "-L",
            &lines,
            "--contents",
            "-",
            "--",
            &name,
        ];
        let out = run("git", dir, &args, Some(contents.as_bytes()))
            .map_err(|err| format!("Git could not be run: {err}"))?;
        if out.ok {
            Ok(summary(&out.out))
        } else if out.all.contains("no such path") {
            Ok("Not in git yet".into())
        } else if out.all.contains("not a git repository") {
            Err("Not in a git repository".to_string())
        } else {
            Err(format!("Blame: {}", out.all.trim()))
        }
    };
    background(cx.jobs, false, work, |editor, _, done| match done {
        Ok(what) => editor.set_status(what),
        Err(why) => editor.set_error(why),
    });
    Ok(())
}

#[cfg(test)]
mod tests;
