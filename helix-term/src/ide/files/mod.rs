//! F1: the project's files as a tree, everything that is on disk. A folder is read when it is
//! opened; Git's state and later changes on disk are read in the background.

mod read;

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{mpsc, Arc, Mutex, OnceLock},
    thread,
    time::{Duration, Instant},
};

use helix_loader::workspace_trust::TrustQuery;
use helix_lsp::lsp::DiagnosticSeverity;
use helix_view::{
    editor::Action,
    graphics::Rect,
    input::{KeyEvent, MouseButton, MouseEvent, MouseEventKind},
    DocumentId, Editor,
};

use self::read::{Entry, Marks, VCS};
use super::{
    menu::Item,
    paint::{text, width, Paint},
    panel::{Panel, Reply, Side},
};
use crate::{
    compositor::Context,
    ctrl, key,
    ui::{self, Prompt, PromptEvent},
};

/// How long a key waits for the disk before its answer is left to come on its own.
const PATIENCE: Duration = Duration::from_millis(30);
/// Reading the open folders may take this long and still be done at every pause.
const QUICK: Duration = Duration::from_millis(50);
/// While something else keeps the screen busy, the tree looks again this often.
const STALE: Duration = Duration::from_secs(2);

const HINTS: &str = "enter open  ←→ fold  O actions  esc back";
const NEW_HINTS: &str = "f new file  d new folder  esc never mind";

static TRASH: OnceLock<PathBuf> = OnceLock::new();

/// Delete with this program instead of `trash`, so tests leave the user's Trash alone.
pub fn use_trash(program: PathBuf) {
    let _ = TRASH.set(program);
}

/// What threads and prompts leave for the panel to pick up.
#[derive(Default)]
struct Inbox {
    folders: Vec<(PathBuf, Arc<Vec<Entry>>)>,
    marks: Option<Arc<Marks>>,
    reading_marks: bool,
    marks_again: bool,
    /// When Git's state was last read, and how long that took.
    marks_read: Option<(Instant, Duration)>,
    /// The open folders are being read again, all of them.
    rereading: bool,
    /// When that last finished, and how long it took.
    folders_read: Option<(Instant, Duration)>,
    /// Go to this row.
    reveal: Option<PathBuf>,
    /// A file or folder got another name.
    moved: Option<(PathBuf, PathBuf)>,
    /// Something on disk changed.
    changed: bool,
    said: Option<Result<String, String>>,
}

type Shared = Arc<Mutex<Inbox>>;

/// Whether something that took a while has rested for a good while longer.
fn rested(read: Option<(Instant, Duration)>) -> bool {
    read.is_none_or(|(at, took)| at.elapsed() >= took * 50)
}

/// A thread of our own, so quitting never waits for it, that can still ask for a redraw.
fn spawn(work: impl FnOnce() + Send + 'static) {
    let runtime = tokio::runtime::Handle::current();
    thread::spawn(move || {
        let _inside = runtime.enter();
        work()
    });
}

/// Run `work` on its own thread and give it `wait` to finish. `work` says whether it left
/// anything; what arrives later asks for a redraw.
fn background(wait: Duration, work: impl FnOnce() -> bool + Send + 'static) {
    let (done, waiting) = mpsc::sync_channel(0);
    spawn(move || {
        if work() && done.send(()).is_err() {
            helix_event::request_redraw();
        }
    });
    let _ = waiting.recv_timeout(wait);
}

struct Row {
    entry: Entry,
    depth: u16,
}

#[derive(Default)]
pub struct Files {
    /// Set instead of finding the project from the working directory.
    fixed: Option<PathBuf>,
    cwd: PathBuf,
    root: PathBuf,
    folders: HashMap<PathBuf, Arc<Vec<Entry>>>,
    open: HashSet<PathBuf>,
    rows: Vec<Row>,
    changed: bool,
    selected: usize,
    /// The first row on screen.
    top: usize,
    /// Scroll to the selected row at the next drawing.
    follow: bool,
    /// The file in the editor.
    current: Option<PathBuf>,
    /// The row to select once its folders are read.
    seek: Option<PathBuf>,
    /// The last row sought, shown even if it is one of the ignored that are hidden.
    sought: Option<PathBuf>,
    marks: Arc<Marks>,
    /// Leave out what Git ignores.
    hide_ignored: bool,
    trusted: bool,
    read_at: Option<Instant>,
    /// `n` was typed.
    new: bool,
    /// What the context menu is about; `None` is the project itself.
    menu_on: Option<PathBuf>,
    area: Rect,
    inbox: Shared,
}

fn rows_of(dir: &Path, depth: u16, tree: &Files, forced: &[&PathBuf], out: &mut Vec<Row>) {
    let Some(listed) = tree.folders.get(dir) else {
        return;
    };
    let mut entries = Cow::Borrowed(listed.as_slice());
    for path in forced {
        let child = path
            .strip_prefix(dir)
            .ok()
            .and_then(|rest| rest.components().next())
            .map(|first| dir.join(first));
        if let Some(child) = child {
            if !entries.iter().any(|e| e.path == child) && child.exists() {
                entries.to_mut().push(Entry::new(child));
                read::order(entries.to_mut());
            }
        }
    }
    for entry in entries.iter().cloned() {
        if tree.hide_ignored && entry.ignored && !forced.iter().any(|p| p.starts_with(&entry.path))
        {
            continue;
        }
        let inside = entry.dir && tree.open.contains(&entry.path);
        let path = inside.then(|| entry.path.clone());
        out.push(Row { entry, depth });
        if let Some(path) = path {
            rows_of(&path, depth + 1, tree, forced, out);
        }
    }
}

impl Files {
    // ------------------------------------------------------------ keeping up

    /// Take up what changed: the project, the settings, what threads brought, the open file.
    fn sync(&mut self, editor: &mut Editor) {
        let cwd = helix_stdx::env::current_working_dir();
        let hide_ignored = editor.config().file_tree.hide_git_ignored;
        if self.hide_ignored != hide_ignored {
            self.hide_ignored = hide_ignored;
            (self.changed, self.follow) = (true, true);
        }
        if self.cwd != cwd || self.root.as_os_str().is_empty() {
            let root = self.fixed.clone();
            self.root = root.unwrap_or_else(|| helix_loader::find_workspace().0);
            self.cwd = cwd;
            self.open.clear();
            self.marks = Arc::default();
            (self.current, self.seek, self.sought) = (None, None, None);
            (self.selected, self.top) = (0, 0);
            self.inbox = Shared::default();
            self.folders.clear();
            self.changed = true;
            let trust = editor.workspace_trust.query(&self.root, TrustQuery::Git);
            self.trusted = trust.is_trusted();
            self.reread(PATIENCE, true);
        }
        self.receive(editor);

        let current = helix_view::view!(editor).doc;
        let current = editor.document(current).and_then(|doc| doc.path());
        // A commit or PR message lives inside the git directory: the tree stays where it is.
        let current = current.filter(|path| !super::git::is_message(path));
        if current != self.current.as_deref() {
            self.current = current.map(Path::to_path_buf);
            match &self.current {
                Some(path) if path.starts_with(&self.root) => self.reveal(path.clone()),
                _ => self.changed = true,
            }
            self.receive(editor);
        }
        self.build();
    }

    fn receive(&mut self, editor: &mut Editor) {
        let inbox = self.inbox.clone();
        let mut inbox = inbox.lock().unwrap();
        for (dir, entries) in inbox.folders.drain(..) {
            self.folders.insert(dir, entries);
            self.changed = true;
        }
        if let Some(marks) = inbox.marks.take() {
            self.marks = marks;
        }
        match inbox.said.take() {
            Some(Ok(said)) => editor.set_status(said),
            Some(Err(said)) => editor.set_error(said),
            None => {}
        }
        let moved = inbox.moved.take();
        let reveal = inbox.reveal.take();
        let changed = std::mem::take(&mut inbox.changed);
        drop(inbox);

        if let Some((old, new)) = moved {
            let renamed = |path: &PathBuf| match path.strip_prefix(&old) {
                Ok(rest) if rest.as_os_str().is_empty() => new.clone(),
                Ok(rest) => new.join(rest),
                Err(_) => path.clone(),
            };
            self.open = self.open.iter().map(renamed).collect();
            // It is the same file in the editor, under its new name.
            self.current = self.current.as_ref().map(renamed);
        }
        if changed {
            self.reread(PATIENCE, true);
        }
        if let Some(path) = reveal {
            self.reveal(path);
        }
        // Whatever was just read.
        let fresh: Vec<_> = self.inbox.lock().unwrap().folders.drain(..).collect();
        self.changed |= !fresh.is_empty();
        self.folders.extend(fresh);
    }

    /// Read the open folders and Git's state again. Git may be slow and a folder huge, so unless
    /// something was `asked` or done they rest in between for a good while longer than they took.
    fn reread(&mut self, wait: Duration, asked: bool) {
        self.read_at = Some(Instant::now());
        let mut inbox = self.inbox.lock().unwrap();
        let quick = inbox.folders_read.is_none_or(|(_, took)| took <= QUICK);
        let folders = asked || !inbox.rereading && (quick || rested(inbox.folders_read));
        inbox.rereading |= folders;
        let marks = asked || rested(inbox.marks_read);
        drop(inbox);
        if folders {
            let mut dirs: Vec<PathBuf> = self.open.iter().cloned().collect();
            dirs.push(self.root.clone());
            self.read_folders(dirs, wait, true);
        }
        if marks {
            self.read_marks();
        }
    }

    fn read(&mut self, dirs: Vec<PathBuf>, wait: Duration) {
        self.read_folders(dirs, wait, false);
    }

    fn read_folders(&mut self, dirs: Vec<PathBuf>, wait: Duration, all: bool) {
        let had: Vec<_> = dirs
            .into_iter()
            .map(|dir| (self.folders.get(&dir).cloned(), dir))
            .collect();
        let inbox = self.inbox.clone();
        background(wait, move || {
            let start = Instant::now();
            let (had, mut listed): (Vec<_>, Vec<_>) = had
                .into_iter()
                .map(|(had, dir)| {
                    let entries = read::folder(&dir);
                    (had, (dir, entries))
                })
                .unzip();
            read::mark_ignored(&mut listed);
            let new: Vec<_> = had
                .into_iter()
                .zip(listed)
                .filter_map(|(had, (dir, entries))| {
                    let entries = Arc::new(entries);
                    (had.as_ref() != Some(&entries)).then_some((dir, entries))
                })
                .collect();
            let any = !new.is_empty();
            let mut inbox = inbox.lock().unwrap();
            inbox.folders.extend(new);
            if all {
                inbox.rereading = false;
                inbox.folders_read = Some((Instant::now(), start.elapsed()));
            }
            any
        });
    }

    /// One `git status` at a time; asking during one asks for another after it.
    fn read_marks(&self) {
        let mut inbox = self.inbox.lock().unwrap();
        if inbox.reading_marks {
            inbox.marks_again = true;
            return;
        }
        inbox.reading_marks = true;
        drop(inbox);
        let (shared, root, trusted) = (self.inbox.clone(), self.root.clone(), self.trusted);
        let mut had = self.marks.clone();
        spawn(move || loop {
            let start = Instant::now();
            let marks = read::marks(&root, trusted);
            let mut inbox = shared.lock().unwrap();
            inbox.marks_read = Some((Instant::now(), start.elapsed()));
            if marks != *had {
                had = Arc::new(marks);
                inbox.marks = Some(had.clone());
                helix_event::request_redraw();
            }
            if !std::mem::take(&mut inbox.marks_again) {
                inbox.reading_marks = false;
                break;
            }
        });
    }

    /// Open the folders above `path` and go to it.
    fn reveal(&mut self, path: PathBuf) {
        let above: Vec<PathBuf> = path
            .ancestors()
            .skip(1)
            .take_while(|dir| dir.starts_with(&self.root) && *dir != self.root)
            .map(Path::to_path_buf)
            .collect();
        let unread: Vec<_> = above
            .iter()
            .filter(|dir| !self.folders.contains_key(*dir))
            .cloned()
            .collect();
        self.open.extend(above);
        if !unread.is_empty() {
            self.read(unread, PATIENCE);
        }
        self.seek = Some(path.clone());
        self.sought = Some(path);
        self.changed = true;
    }

    /// Lay the rows out again, keeping the selection on its file.
    fn build(&mut self) {
        if std::mem::take(&mut self.changed) {
            let was = self.selected_path();
            let forced: Vec<_> = [&self.current, &self.sought]
                .into_iter()
                .flatten()
                .filter(|path| path.starts_with(&self.root))
                .collect();
            let mut rows = Vec::new();
            rows_of(&self.root, 0, self, &forced, &mut rows);
            self.rows = rows;
            let found = was.and_then(|path| self.position(&path));
            self.selected = found
                .unwrap_or(self.selected)
                .min(self.rows.len().saturating_sub(1));
        }
        if let Some(at) = self.seek.as_deref().and_then(|path| self.position(path)) {
            self.selected = at;
            self.follow = true;
            self.seek = None;
        }
    }

    fn position(&self, path: &Path) -> Option<usize> {
        self.rows.iter().position(|row| row.entry.path == path)
    }

    fn selected_path(&self) -> Option<PathBuf> {
        Some(self.rows.get(self.selected)?.entry.path.clone())
    }

    // ------------------------------------------------------------ moving about

    fn select(&mut self, at: usize) {
        self.selected = at.min(self.rows.len().saturating_sub(1));
        self.follow = true;
        self.seek = None;
    }

    fn step(&mut self, by: isize) {
        self.select(self.selected.saturating_add_signed(by));
    }

    fn parent_row(&mut self) {
        let Some(row) = self.rows.get(self.selected) else {
            return;
        };
        let depth = row.depth;
        if let Some(at) = self.rows[..self.selected]
            .iter()
            .rposition(|r| r.depth < depth)
        {
            self.select(at);
        }
    }

    fn set_open(&mut self, dir: PathBuf, open: bool) {
        if open {
            self.open.insert(dir.clone());
            self.read(vec![dir], PATIENCE);
        } else {
            self.open.remove(&dir);
        }
        self.follow = true;
        self.seek = None;
        self.changed = true;
    }

    fn expand_level(&mut self) {
        let dirs: Vec<PathBuf> = self
            .rows
            .iter()
            .filter(|r| r.entry.dir && !self.open.contains(&r.entry.path))
            // These can be huge and are rarely what was meant: they open one by one.
            .filter(|r| !r.entry.ignored && !self.of_version_control(&r.entry.path))
            .map(|r| r.entry.path.clone())
            .collect();
        self.open.extend(dirs.iter().cloned());
        self.read(dirs, PATIENCE);
        self.follow = true;
        self.changed = true;
    }

    fn of_version_control(&self, path: &Path) -> bool {
        let rest = path.strip_prefix(&self.root).unwrap_or(path);
        rest.components()
            .any(|part| VCS.iter().any(|name| part.as_os_str() == *name))
    }

    fn fold_all(&mut self) {
        let was = self.selected_path();
        self.open.clear();
        self.sought = None;
        self.changed = true;
        // Stay on the top folder the selection was in.
        let top = was.and_then(|path| {
            let first = path.strip_prefix(&self.root).ok()?.components().next()?;
            Some(self.root.join(first))
        });
        self.seek = top;
    }

    /// Open a folder or fold it; put a file in the editor.
    fn activate(&mut self, action: Action, editor: &mut Editor) -> Reply {
        let Some(row) = self.rows.get(self.selected) else {
            return Reply::Done;
        };
        let path = row.entry.path.clone();
        if row.entry.dir {
            let open = !self.open.contains(&path);
            self.set_open(path, open);
            return Reply::Done;
        }
        if let Err(err) = editor.open(&path, action) {
            editor.set_error(format!("Can't open {}: {err}", self.shown(&path)));
            return Reply::Done;
        }
        Reply::Editor
    }

    // ------------------------------------------------------------ changing things

    /// As people read it: from the project's folder.
    fn shown(&self, path: &Path) -> String {
        let rest = path.strip_prefix(&self.root).unwrap_or(path);
        rest.to_string_lossy().into_owned()
    }

    /// Said in a question about something that a link in the tree leads out of the project to.
    fn outside(&self, path: &Path) -> String {
        match real(path).filter(|at| !at.starts_with(real(&self.root).unwrap_or_default())) {
            Some(at) => format!(" (outside the project: {})", at.display()),
            None => String::new(),
        }
    }

    /// Where something new goes when `on` is selected.
    fn folder_for(&self, on: Option<&Path>) -> PathBuf {
        match on {
            Some(path) if path.is_dir() => path.to_path_buf(),
            Some(path) => path.parent().unwrap_or(&self.root).to_path_buf(),
            None => self.root.clone(),
        }
    }

    fn ask(
        &self,
        question: String,
        answer: impl Fn(&mut Context, &str, &Shared) + 'static,
    ) -> Reply {
        let inbox = self.inbox.clone();
        let prompt = Prompt::new(
            question.into(),
            None,
            ui::completers::none,
            move |cx, input, event| {
                if event == PromptEvent::Validate {
                    answer(cx, input.trim(), &inbox);
                }
            },
        );
        Reply::Open(Box::new(prompt))
    }

    fn create(&self, on: Option<&Path>, folder: bool) -> Reply {
        let base = self.folder_for(on);
        let kind = if folder { "folder" } else { "file" };
        let question = if base == self.root {
            format!("New {kind}: ")
        } else {
            let outside = self.outside(&base.join("new"));
            format!("New {kind} in {}/{outside}: ", self.shown(&base))
        };
        let root = self.root.clone();
        self.ask(question, move |cx, name, inbox| {
            if name.is_empty() {
                return;
            }
            let folder = folder || name.ends_with('/');
            let Some(path) = within(&root, &base, name) else {
                cx.editor.set_error(format!("Outside the project: {name}"));
                return;
            };
            if path.symlink_metadata().is_ok() {
                cx.editor.set_error(format!("Already exists: {name}"));
                return;
            }
            if let Err(err) = cx.editor.create_path(&path, folder) {
                cx.editor.set_error(format!("Can't create {name}: {err}"));
                return;
            }
            if !folder {
                if let Err(err) = cx.editor.open(&path, Action::Replace) {
                    cx.editor.set_error(format!("Can't open {name}: {err}"));
                }
            }
            let mut inbox = inbox.lock().unwrap();
            inbox.changed = true;
            inbox.reveal = Some(path);
        })
    }

    fn rename(&self, on: Option<PathBuf>) -> Reply {
        let Some(old) = on else { return Reply::Done };
        let name = Entry::new(old.clone()).name;
        let question = format!("Rename {name}{} to: ", self.outside(&old));
        let root = self.root.clone();
        self.ask(question, move |cx, name, inbox| {
            let Some(parent) = old.parent() else { return };
            if name.is_empty() {
                return;
            }
            let Some(new) = within(&root, parent, name) else {
                cx.editor.set_error(format!("Outside the project: {name}"));
                return;
            };
            if new == old {
                return;
            }
            if let Err(err) = rename(cx.editor, &old, &new) {
                cx.editor.set_error(format!("Rename failed: {err}"));
                return;
            }
            cx.editor.set_status(format!("Renamed to {name}"));
            let mut inbox = inbox.lock().unwrap();
            inbox.changed = true;
            inbox.moved = Some((old.clone(), new.clone()));
            inbox.reveal = Some(new);
        })
    }

    fn delete(&self, on: Option<PathBuf>) -> Reply {
        let Some(path) = on else { return Reply::Done };
        let shown = self.shown(&path);
        let link = path.is_symlink();
        let more = if path.is_dir() && !link {
            "/ and everything in it"
        } else {
            ""
        };
        self.ask(
            format!(
                "Move {shown}{more} to the Trash?{} y/n: ",
                self.outside(&path)
            ),
            move |_, answer, inbox| {
                if !answer.starts_with(['y', 'Y']) {
                    return;
                }
                let (path, shown, inbox) = (path.clone(), shown.clone(), inbox.clone());
                background(PATIENCE, move || {
                    let said = trash(&path)
                        .map(|()| format!("Moved to the Trash: {shown}"))
                        .map_err(|err| format!("Delete failed: {err}"));
                    let mut inbox = inbox.lock().unwrap();
                    inbox.changed = true;
                    inbox.said = Some(said);
                    true
                });
            },
        )
    }

    fn copy(&self, text: String, editor: &mut Editor) {
        match editor.registers.write('+', vec![text.clone()]) {
            Ok(()) => editor.set_status(format!("Copied {text}")),
            Err(err) => editor.set_error(err.to_string()),
        }
    }

    // ------------------------------------------------------------ the menu

    fn items(&self, on: Option<&Path>) -> Vec<Item> {
        let item = Item::panel;
        let mut items = Vec::new();
        if let Some(path) = on {
            if path.is_dir() {
                let label = if self.open.contains(path) {
                    "Fold"
                } else {
                    "Open"
                };
                items.push(item(label, "enter", "open"));
            } else {
                items.push(item("Open", "enter", "open"));
                items.push(item("Open in a split", "", "split"));
            }
            items.push(Item::rule());
        }
        items.push(item("New file", "n f", "new-file"));
        items.push(item("New folder", "n d", "new-folder"));
        if on.is_some() {
            items.extend([
                item("Rename", "r", "rename"),
                item("Delete", "d", "delete"),
                Item::rule(),
                item("Copy path", "y", "copy"),
                item("Copy full path", "", "copy-full"),
                item("Copy name", "", "copy-name"),
                item("Reveal in Finder", "", "finder"),
                item("Open in Terminal", "", "terminal"),
            ]);
        }
        items.extend([
            Item::rule(),
            item("Expand one level", "E", "expand"),
            item("Fold all", "F", "fold-all"),
            item("Refresh", "R", "refresh"),
        ]);
        items
    }

    /// Do a menu item, or the key that stands for it, to `on`.
    fn run(&mut self, name: &str, on: Option<PathBuf>, editor: &mut Editor) -> Reply {
        match name {
            "open" => return self.activate(Action::Replace, editor),
            "split" => return self.activate(Action::VerticalSplit, editor),
            "new-file" => return self.create(on.as_deref(), false),
            "new-folder" => return self.create(on.as_deref(), true),
            "rename" => return self.rename(on),
            "delete" => return self.delete(on),
            "copy" | "copy-full" | "copy-name" => {
                if let Some(path) = on {
                    let text = match name {
                        "copy" => self.shown(&path),
                        "copy-name" => Entry::new(path).name,
                        _ => path.to_string_lossy().into_owned(),
                    };
                    self.copy(text, editor);
                }
            }
            "finder" => {
                if let Some(path) = on {
                    background(Duration::ZERO, move || {
                        let _ = quiet("open".as_ref()).arg("-R").arg(path).status();
                        false
                    });
                }
            }
            "terminal" => {
                let dir = self.folder_for(on.as_deref());
                if dir.is_dir() {
                    return Reply::Terminal(dir);
                }
                editor.set_error(format!("Not there any more: {}", self.shown(&dir)));
            }
            "expand" => self.expand_level(),
            "fold-all" => self.fold_all(),
            "refresh" => {
                self.folders.clear();
                self.changed = true;
                self.reread(PATIENCE, true);
            }
            _ => {}
        }
        self.receive(editor);
        self.build();
        Reply::Done
    }

    // ------------------------------------------------------------ drawing

    fn draw_row(&self, p: &mut Paint, at: usize, y: u16, focused: bool, errors: &HashSet<PathBuf>) {
        let (look, area) = (p.look, self.area);
        let Row { entry, depth } = &self.rows[at];
        let chosen = at == self.selected;
        let row = Rect::new(area.x, y, area.width, 1);
        if chosen && focused {
            p.fill(row, look.chosen());
            p.set(area.x, y, "▎", look.accent);
        } else if chosen {
            p.tint(row, look.accent, 0.08);
        }
        let end = area.right();
        let x = area.x + 1 + depth.saturating_mul(2).min(area.width / 2);
        let open = entry.dir && self.open.contains(&entry.path);
        let mark = match (entry.dir, open) {
            (false, _) => " ",
            (true, true) => "▾",
            (true, false) => "▸",
        };
        let icon = match (entry.dir, open) {
            (true, false) => "\u{e613}",
            (true, true) => "\u{f07c}",
            _ if entry.name.ends_with(".rs") => "\u{e68b}",
            _ => "\u{f15b}",
        };
        p.put(x, y, end, mark, text(look.faint, false));
        // What Git ignores steps back a little, except where it is chosen.
        let quiet = entry.ignored && !chosen;
        let tint = if quiet { look.quiet_row() } else { look.soft };
        p.put(x + 2, y, end, icon, text(tint, false));

        let letter = self.marks.get(&entry.path).filter(|_| !entry.dir);
        let error = !entry.dir && errors.contains(&entry.path);
        let stop = end.saturating_sub(match (letter, error) {
            (_, true) => 5,
            (Some(_), false) => 3,
            (None, false) => 1,
        });
        let here = self.current.as_ref() == Some(&entry.path);
        let style = if chosen && focused {
            text(look.text, true)
        } else if quiet {
            text(look.quiet_row(), here)
        } else {
            text(look.row(), here)
        };
        p.put(x + 4, y, stop, &entry.name, style);
        if let Some(letter) = letter {
            let letter = letter.to_string();
            p.right(end - 1, y, &letter, text(look.faint, false));
        }
        if error {
            p.right(end.saturating_sub(3), y, "●", text(look.error, false));
        }
    }

    /// The row at this screen row.
    fn row_at(&self, y: u16, area: Rect) -> Option<usize> {
        let at = self.top + y.checked_sub(area.y)? as usize;
        (at < self.rows.len()).then_some(at)
    }

    /// Where a menu for the selected row opens.
    fn menu_place(&self) -> (u16, u16) {
        let y = self.selected.saturating_sub(self.top) as u16;
        let last = self.area.height.saturating_sub(1);
        let x = self.area.x + width("    ");
        (x, self.area.y + y.min(last))
    }
}

impl Panel for Files {
    fn id(&self) -> &'static str {
        "files"
    }
    fn name(&self) -> &'static str {
        "Files"
    }
    fn key(&self) -> &'static str {
        "F1"
    }
    fn side(&self) -> Side {
        Side::Left
    }

    fn set_root(&mut self, root: &Path) {
        self.fixed = Some(root.to_path_buf());
        self.root = PathBuf::new();
    }

    fn draw(&mut self, area: Rect, focused: bool, p: &mut Paint, cx: &mut Context) {
        self.sync(cx.editor);
        if self.read_at.is_some_and(|at| at.elapsed() > STALE) {
            self.reread(Duration::ZERO, false);
            self.build();
        }
        if !focused {
            self.new = false;
        }
        let resized = self.area != area;
        self.area = area;
        let tall = area.height as usize;
        if std::mem::take(&mut self.follow) || resized {
            let lowest = (self.selected + 1).saturating_sub(tall);
            self.top = self.top.clamp(lowest, self.selected.max(lowest));
        }
        self.top = self.top.min(self.rows.len().saturating_sub(tall));

        let errors: HashSet<PathBuf> = cx
            .editor
            .diagnostics
            .iter()
            .filter(|(_, all)| {
                all.iter()
                    .any(|(d, _)| d.severity == Some(DiagnosticSeverity::ERROR))
            })
            .filter_map(|(uri, _)| uri.as_path().map(Path::to_path_buf))
            .collect();
        let rows = self.rows.len().saturating_sub(self.top).min(tall);
        for i in 0..rows {
            self.draw_row(p, self.top + i, area.y + i as u16, focused, &errors);
        }
    }

    fn key_event(&mut self, key: KeyEvent, cx: &mut Context) -> Reply {
        self.sync(cx.editor);
        let on = self.selected_path();
        if std::mem::take(&mut self.new) {
            return match key {
                key!('f') => self.run("new-file", on, cx.editor),
                key!('d') => self.run("new-folder", on, cx.editor),
                _ => Reply::Done,
            };
        }
        let page = self.area.height.max(2) as isize - 1;
        let folder = self
            .rows
            .get(self.selected)
            .filter(|r| r.entry.dir)
            .map(|r| (r.entry.path.clone(), self.open.contains(&r.entry.path)));
        match key {
            key!(Esc) => return Reply::Editor,
            key!(Enter) | key!('o') => return self.run("open", on, cx.editor),
            key!('j') | key!(Down) => self.step(1),
            key!('k') | key!(Up) => self.step(-1),
            key!(PageDown) => self.step(page),
            key!(PageUp) => self.step(-page),
            ctrl!('d') => self.step(page / 2),
            ctrl!('u') => self.step(-page / 2),
            key!('g') | key!(Home) => self.select(0),
            key!('G') | key!(End) => self.select(usize::MAX),
            key!('l') | key!(Right) => match folder {
                Some((dir, false)) => self.set_open(dir, true),
                Some(_) => self.step(1),
                None => return self.run("open", on, cx.editor),
            },
            key!('h') | key!(Left) => match folder {
                Some((dir, true)) => self.set_open(dir, false),
                _ => self.parent_row(),
            },
            key!(Tab) => {
                if let Some((dir, open)) = folder {
                    self.set_open(dir, !open);
                }
            }
            key!('E') => return self.run("expand", on, cx.editor),
            key!('F') => return self.run("fold-all", on, cx.editor),
            key!('R') => return self.run("refresh", on, cx.editor),
            key!('r') => return self.run("rename", on, cx.editor),
            key!('d') => return self.run("delete", on, cx.editor),
            key!('y') => return self.run("copy", on, cx.editor),
            key!('n') => self.new = true,
            key!('O') => {
                self.menu_on = on;
                let (x, y) = self.menu_place();
                return Reply::Menu(x, y, self.items(self.menu_on.as_deref()));
            }
            _ => return Reply::Pass,
        }
        self.receive(cx.editor);
        self.build();
        Reply::Done
    }

    fn mouse_event(&mut self, event: &MouseEvent, area: Rect, cx: &mut Context) -> Reply {
        match event.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.sync(cx.editor);
                self.new = false;
                let Some(at) = self.row_at(event.row, area) else {
                    return Reply::Done;
                };
                self.select(at);
                self.run("open", self.selected_path(), cx.editor)
            }
            MouseEventKind::ScrollDown => {
                self.top = self.top.saturating_add(3);
                self.follow = false;
                helix_event::request_redraw();
                Reply::Done
            }
            MouseEventKind::ScrollUp => {
                self.top = self.top.saturating_sub(3);
                self.follow = false;
                helix_event::request_redraw();
                Reply::Done
            }
            _ => Reply::Pass,
        }
    }

    fn menu(&mut self, _x: u16, y: u16, area: Rect, cx: &mut Context) -> Vec<Item> {
        self.sync(cx.editor);
        self.menu_on = self.row_at(y, area).and_then(|at| {
            self.select(at);
            self.selected_path()
        });
        self.items(self.menu_on.as_deref())
    }

    fn act(&mut self, name: &'static str, cx: &mut Context) -> Reply {
        self.sync(cx.editor);
        let on = self.menu_on.clone();
        self.run(name, on, cx.editor)
    }

    fn idle(&mut self, cx: &mut Context) {
        self.sync(cx.editor);
        self.reread(Duration::ZERO, false);
    }

    fn files_changed(&mut self, _saved: bool) {
        // Nothing is read before the tree has been shown.
        if !self.root.as_os_str().is_empty() {
            self.reread(Duration::ZERO, true);
        }
    }

    fn hints(&self) -> &'static str {
        if self.new {
            NEW_HINTS
        } else {
            HINTS
        }
    }
}

fn quiet(program: &std::ffi::OsStr) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null()).stdout(Stdio::null());
    command
}

fn trash(path: &Path) -> Result<(), String> {
    let program = TRASH.get().map_or("trash".as_ref(), |p| p.as_os_str());
    let out = quiet(program)
        .arg(path)
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| format!("can't run trash: {err}"))?;
    if out.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&out.stderr);
    Err(why.lines().next().unwrap_or("trash failed").to_string())
}

/// What `name` stands for in the folder `base`. None when that is outside the project, or the
/// project itself: `/tmp/x` and `../../x` are more likely slips than meant.
fn within(root: &Path, base: &Path, name: &str) -> Option<PathBuf> {
    let path = helix_stdx::path::normalize(base.join(name));
    (path.starts_with(root) && path != root).then_some(path)
}

/// Where something really is. A link itself is where its folder is.
fn real(path: &Path) -> Option<PathBuf> {
    let folder = path.parent()?.canonicalize().ok();
    match folder {
        Some(folder) => Some(folder.join(path.file_name()?)),
        None => path.canonicalize().ok(),
    }
}

/// Two names for one thing, as when only the case differs on a Mac.
fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let id = |p: &Path| p.symlink_metadata().map(|m| (m.dev(), m.ino())).ok();
        id(a) == id(b)
    }
    #[cfg(not(unix))]
    {
        a == b
    }
}

/// Rename on disk. Open files, also those inside a renamed folder, keep their buffers.
fn rename(editor: &mut Editor, old: &Path, new: &Path) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    if new.symlink_metadata().is_ok() && !same_file(old, new) {
        return Err(Error::new(ErrorKind::AlreadyExists, "that name is taken"));
    }
    if new.starts_with(old) {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "a folder can't go into itself",
        ));
    }
    if let Some(dir) = new.parent() {
        fs::create_dir_all(dir)?;
    }
    let inside: Vec<(DocumentId, PathBuf)> = editor
        .documents()
        .filter_map(|doc| {
            let rest = doc.path()?.strip_prefix(old).ok()?;
            (!rest.as_os_str().is_empty()).then(|| (doc.id(), rest.to_path_buf()))
        })
        .collect();
    editor.move_path(old, new)?;
    for (id, rest) in inside {
        editor.set_doc_path(id, &new.join(rest));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_in_the_project() {
        let (root, base) = (Path::new("/a/project"), Path::new("/a/project/src"));
        let name = |name| within(root, base, name);
        for (typed, path) in [
            ("x.rs", "/a/project/src/x.rs"),
            ("new/x.rs", "/a/project/src/new/x.rs"),
            ("../x.rs", "/a/project/x.rs"),
            ("/a/project/x.rs", "/a/project/x.rs"),
        ] {
            assert_eq!(name(typed).as_deref(), Some(Path::new(path)), "{typed}");
        }
        for typed in ["..", "../../x", "/tmp/x", "/a/project", "/a/project-2/x"] {
            assert_eq!(name(typed), None, "{typed}");
        }
    }
}
