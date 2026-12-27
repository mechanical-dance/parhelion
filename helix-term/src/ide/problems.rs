//! The Problems panel: what the language servers say about the open files, or about the whole
//! project once asked, grouped by file and then by type.

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

use helix_core::{
    diagnostic::{DiagnosticProvider, Severity},
    Selection, Uri,
};
use helix_lsp::{lsp, util::lsp_pos_to_pos, OffsetEncoding};
use helix_view::{
    editor::Action,
    graphics::Rect,
    input::{KeyEvent, MouseButton, MouseEvent, MouseEventKind},
    keyboard::{KeyCode, KeyModifiers},
    Align, DocumentId, Editor, Theme,
};

use super::{
    menu::Item,
    paint::*,
    panel::{Panel, Reply, Side},
    scan::{self, Scan},
};
use crate::{commands, compositor::Context, key};

/// Worst first, as they are listed.
const TYPES: [(Severity, &str, &str); 4] = [
    (Severity::Error, "Errors", "error"),
    (Severity::Warning, "Warnings", "warning"),
    (Severity::Info, "Info", "info"),
    (Severity::Hint, "Hints", "hint"),
];

fn rank(severity: Option<Severity>) -> usize {
    let severity = severity.unwrap_or_default();
    TYPES.iter().position(|t| t.0 == severity).unwrap_or(3)
}

/// Where a problem starts. A file that isn't open has only what the server said.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Place {
    /// In characters.
    Open(usize),
    Unopened(lsp::Position, OffsetEncoding),
}

#[derive(Clone, PartialEq, Debug)]
struct Problem {
    place: Place,
    line: usize,
    column: usize,
    /// Which of [`TYPES`].
    rank: usize,
    message: String,
    source: String,
}

#[derive(Clone)]
struct File {
    /// None when it isn't open.
    doc: Option<DocumentId>,
    name: String,
    path: Option<PathBuf>,
    /// By type, then line.
    problems: Vec<Problem>,
    /// How wide its widest `line:column` is.
    wide: u16,
}

impl File {
    fn new(
        doc: Option<DocumentId>,
        name: String,
        path: Option<PathBuf>,
        mut problems: Vec<Problem>,
    ) -> Self {
        problems.sort_by_key(|p| (p.rank, p.line, p.column));
        let wide = problems.iter().map(|p| width(&place(p))).max().unwrap_or(0);
        Self {
            doc,
            name,
            path,
            problems,
            wide,
        }
    }
}

fn one_line(message: &str) -> String {
    message.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn said(severity: Option<lsp::DiagnosticSeverity>) -> Option<Severity> {
    match severity? {
        lsp::DiagnosticSeverity::ERROR => Some(Severity::Error),
        lsp::DiagnosticSeverity::WARNING => Some(Severity::Warning),
        lsp::DiagnosticSeverity::INFORMATION => Some(Severity::Info),
        lsp::DiagnosticSeverity::HINT => Some(Severity::Hint),
        _ => None,
    }
}

/// What has been said about files of the project that aren't open: what servers reported by
/// themselves, and what the scan was told.
fn unopened(editor: &Editor, scan: &Scan) -> Vec<File> {
    let open: HashSet<&Path> = editor.documents().filter_map(|d| d.path()).collect();
    let ours = |path: &Path| path.starts_with(&scan.root) && !open.contains(path);
    let state = scan.state();
    // Each with its encoding, and its column in characters where the scan counted it.
    type Said<'a> = (&'a lsp::Diagnostic, OffsetEncoding, Option<usize>);
    let mut all: BTreeMap<&Path, Vec<Said>> = BTreeMap::new();
    for (uri, diagnostics) in &editor.diagnostics {
        let Some(path) = uri.as_path().filter(|p| ours(p) && p.exists()) else {
            continue;
        };
        for (diagnostic, provider) in diagnostics {
            let server = provider.language_server_id();
            let server = server.and_then(|id| editor.language_servers.get_by_id(id));
            let encoding = server.map_or(OffsetEncoding::Utf16, |s| s.offset_encoding());
            all.entry(path)
                .or_default()
                .push((diagnostic, encoding, None));
        }
    }
    for (path, found) in state.files.iter().filter(|(path, _)| ours(path)) {
        let found = found.iter().map(|f| (&f.diagnostic, f.encoding, f.column));
        all.entry(path).or_default().extend(found);
    }
    all.into_iter()
        .map(|(path, mut diagnostics)| {
            diagnostics.sort_by_key(|(.., column)| column.is_none());
            // Both may have said the same thing.
            let mut seen = HashSet::new();
            let problems = diagnostics
                .into_iter()
                .filter_map(|(d, encoding, column)| {
                    let at = d.range.start;
                    let message = one_line(&d.message);
                    let source = d.source.clone().unwrap_or_default();
                    seen.insert((at.line, at.character, message.clone(), source.clone()))
                        .then(|| Problem {
                            place: Place::Unopened(at, encoding),
                            line: at.line as usize,
                            column: column.unwrap_or(at.character as usize),
                            rank: rank(said(d.severity)),
                            message,
                            source,
                        })
                })
                .collect();
            let name = helix_stdx::path::get_relative_path(path)
                .display()
                .to_string();
            File::new(None, name, Some(path.into()), problems)
        })
        .collect()
}

/// The open files that have something to say.
fn open(editor: &Editor) -> impl Iterator<Item = File> + '_ {
    editor
        .documents()
        .filter(|doc| !doc.diagnostics().is_empty())
        .map(|doc| {
            let text = doc.text().slice(..);
            let problems = doc
                .diagnostics()
                .iter()
                .map(|d| {
                    let at = d.range.start.min(text.len_chars());
                    let line = text.char_to_line(at);
                    Problem {
                        place: Place::Open(at),
                        line,
                        column: at - text.line_to_char(line),
                        rank: rank(d.severity),
                        message: one_line(&d.message),
                        source: d.source.clone().unwrap_or_default(),
                    }
                })
                .collect();
            let name = doc.relative_path().map_or_else(
                || helix_view::document::SCRATCH_BUFFER_NAME.into(),
                |p| p.display().to_string(),
            );
            File::new(Some(doc.id()), name, doc.path().map(Into::into), problems)
        })
}

/// Every file that has something to say, by name.
struct List {
    files: Vec<Rc<File>>,
    total: usize,
    /// How wide the widest `line:column` is.
    wide: u16,
}

/// The project's files that aren't open, as last put together, and from what. There may be
/// thousands, so this isn't done again for every key that is typed.
struct Others {
    files: Vec<Rc<File>>,
    from: From,
    at: Instant,
    took: Duration,
}

#[derive(PartialEq)]
struct From {
    diagnostics: u64,
    scan: u64,
    open: Vec<PathBuf>,
}

fn place(problem: &Problem) -> String {
    format!("{}:{}", problem.line + 1, problem.column + 1)
}

/// Something that can be folded: a file, or one type of problem in it.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Group {
    File(String),
    Type(String, usize),
}

fn group_file(file: &File) -> Group {
    // A path stays when the file is opened or closed, and a scratch file has none.
    let path = file.path.as_ref().map(|p| p.display().to_string());
    Group::File(path.unwrap_or_else(|| format!("{:?}", file.doc)))
}

fn group_type(file: &File, rank: usize) -> Group {
    match group_file(file) {
        Group::File(name) | Group::Type(name, _) => Group::Type(name, rank),
    }
}

enum Row<'a> {
    File(&'a File, bool),
    Type(&'a File, usize, usize, bool),
    Problem(&'a File, &'a Problem),
}

impl Row<'_> {
    /// What keeps the same row selected while the list changes around it.
    fn key(&self) -> Selected {
        match self {
            Row::File(file, _) => Selected::Group(group_file(file)),
            Row::Type(file, rank, ..) => Selected::Group(group_type(file, *rank)),
            Row::Problem(file, p) => Selected::Problem(
                group_type(file, p.rank),
                (p.line, p.column),
                p.message.clone(),
            ),
        }
    }

    fn file(&self) -> &File {
        match self {
            Row::File(file, _) | Row::Type(file, ..) | Row::Problem(file, _) => file,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
enum Selected {
    Group(Group),
    Problem(Group, (usize, usize), String),
}

fn rows<'a>(files: &'a [Rc<File>], folded: &HashSet<Group>) -> Vec<Row<'a>> {
    let mut rows = Vec::new();
    for file in files {
        let open = !folded.contains(&group_file(file));
        rows.push(Row::File(file, open));
        if !open {
            continue;
        }
        for (rank, of_type) in (0..TYPES.len()).filter_map(|rank| {
            let of_type: Vec<_> = file.problems.iter().filter(|p| p.rank == rank).collect();
            (!of_type.is_empty()).then_some((rank, of_type))
        }) {
            let open = !folded.contains(&group_type(file, rank));
            rows.push(Row::Type(file, rank, of_type.len(), open));
            if open {
                rows.extend(of_type.into_iter().map(|p| Row::Problem(file, p)));
            }
        }
    }
    rows
}

/// `2 errors, 1 warning`.
fn counted(file: &File) -> String {
    let of = |rank| file.problems.iter().filter(|p| p.rank == rank).count();
    let (errors, warnings) = (of(0), of(1));
    let other = file.problems.len() - errors - warnings;
    let some = |n: usize, one: &str, many: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    };
    [
        some(errors, "error", "errors"),
        some(warnings, "warning", "warnings"),
        some(other, "other", "other"),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ")
}

/// What to do with the selected row.
#[derive(Clone, Copy, PartialEq)]
enum Do {
    Jump,
    Fix,
    FixFile,
    Ignore,
}

#[derive(Default)]
pub struct Problems {
    /// Set while the whole project is listed.
    scan: Option<Scan>,
    others: Option<Others>,
    /// How many problems are listed, while the project is.
    total: usize,
    /// The words in the title row.
    note: Option<String>,
    /// The row that is selected, by number and by what it is.
    at: usize,
    selected: Option<Selected>,
    folded: HashSet<Group>,
    /// The first row on the screen.
    top: usize,
    /// How many rows fit, and where the selected one was drawn.
    height: usize,
    cell: (u16, u16),
}

impl Problems {
    /// The row that is selected, after the list may have changed.
    fn find(&mut self, rows: &[Row]) -> usize {
        // Look where it was first: a server may say the same thing twice in one place.
        let found = self.selected.as_ref().and_then(|s| {
            let same = |i: &usize| rows.get(*i).is_some_and(|r| r.key() == *s);
            Some(self.at)
                .filter(same)
                .or_else(|| (0..rows.len()).find(same))
        });
        self.at = found.unwrap_or(self.at).min(rows.len().saturating_sub(1));
        self.selected = rows.get(self.at).map(Row::key);
        self.at
    }

    /// What there is to list now.
    fn list(&mut self, editor: &Editor) -> List {
        let mut files: Vec<_> = open(editor).map(Rc::new).collect();
        files.extend(self.others(editor).iter().cloned());
        files.sort_by(|a, b| (&a.name, a.doc).cmp(&(&b.name, b.doc)));
        List {
            total: files.iter().map(|f| f.problems.len()).sum(),
            wide: files.iter().map(|f| f.wide).max().unwrap_or(0),
            files,
        }
    }

    fn others(&mut self, editor: &Editor) -> &[Rc<File>] {
        let Some(scan) = &self.scan else {
            return &[];
        };
        let (change, finished) = {
            let s = scan.state();
            (s.change, s.finished)
        };
        let from = From {
            diagnostics: editor.diagnostics_generation,
            scan: change,
            open: editor
                .documents()
                .filter_map(|d| d.path().map(Into::into))
                .collect(),
        };
        let fresh = self.others.as_ref().is_some_and(|o| {
            // While answers come in, most of the time is for whoever is typing.
            let soon = !finished && o.from.open == from.open && o.at.elapsed() < o.took * 10;
            o.from == from || soon
        });
        if !fresh {
            let start = Instant::now();
            let files = unopened(editor, scan).into_iter().map(Rc::new).collect();
            self.others = Some(Others {
                files,
                from,
                at: Instant::now(),
                took: start.elapsed(),
            });
        }
        self.others.as_ref().map_or(&[], |o| &o.files)
    }

    fn set_scan(&mut self, scan: Option<Scan>) {
        self.scan = scan;
        // A new scan counts from nothing again.
        self.others = None;
    }

    fn select(&mut self, editor: &Editor, at: impl FnOnce(usize, usize) -> usize) {
        let list = self.list(editor);
        let rows = rows(&list.files, &self.folded);
        let now = self.find(&rows);
        self.at = at(now, rows.len()).min(rows.len().saturating_sub(1));
        self.selected = rows.get(self.at).map(Row::key);
    }

    /// Fold or unfold the group the selected row is, or is in, and select its title.
    fn fold(&mut self, editor: &Editor) {
        let list = self.list(editor);
        let rows = rows(&list.files, &self.folded);
        let at = self.find(&rows);
        let group = match rows.get(at) {
            Some(Row::File(file, _)) => group_file(file),
            Some(Row::Type(file, rank, ..)) => group_type(file, *rank),
            Some(Row::Problem(file, p)) => group_type(file, p.rank),
            None => return,
        };
        if !self.folded.remove(&group) {
            self.folded.insert(group.clone());
        }
        self.selected = Some(Selected::Group(group));
    }

    /// Fold every file, or unfold everything when they all are folded.
    fn fold_all(&mut self, editor: &Editor) {
        let list = self.list(editor);
        let files = &list.files;
        let rows = rows(files, &self.folded);
        let at = self.find(&rows);
        let here = rows.get(at).map(|row| group_file(row.file()));
        let all: Vec<Group> = files.iter().map(|f| group_file(f)).collect();
        if all.iter().all(|g| self.folded.contains(g)) {
            self.folded.clear();
        } else {
            self.folded.extend(all);
        }
        self.selected = here.map(Selected::Group);
    }

    /// Enter and the keys that act on a problem.
    fn run(&mut self, what: Do, cx: &mut Context) -> Reply {
        let list = self.list(cx.editor);
        let rows = rows(&list.files, &self.folded);
        let at = self.find(&rows);
        let Some(row) = rows.get(at) else {
            return Reply::Done;
        };
        let target = match (what, row) {
            (Do::FixFile, row) => (row.file(), None),
            (_, Row::Problem(file, p)) => (*file, Some(p.place)),
            (Do::Jump, _) => {
                self.fold(cx.editor);
                return Reply::Done;
            }
            _ => return Reply::Done,
        };
        if !self.go(cx.editor, target.0, target.1) {
            return Reply::Done;
        }
        match what {
            Do::Jump => {}
            Do::Fix => {
                let mut inner = commands::Context {
                    register: None,
                    count: None,
                    editor: cx.editor,
                    callback: Vec::new(),
                    on_next_key_callback: None,
                    jobs: cx.jobs,
                };
                commands::code_action(&mut inner);
            }
            Do::FixFile => commands::fix_all_file(cx.editor, cx.jobs),
            Do::Ignore => commands::ignore_diagnostic_here(cx.editor, cx.jobs),
        }
        Reply::Editor
    }

    /// The selected problem as one line: file:line:col severity message.
    fn problem_text(&mut self, editor: &Editor) -> Option<String> {
        let list = self.list(editor);
        let rows = rows(&list.files, &self.folded);
        let at = self.find(&rows);
        let Some(Row::Problem(file, p)) = rows.get(at) else {
            return None;
        };
        let severity = TYPES[p.rank].2;
        Some(format!(
            "{}:{}:{} {} {}",
            file.name,
            p.line + 1,
            p.column + 1,
            severity,
            p.message
        ))
    }

    /// Send the selected problem to the chat, optionally asking for a fix.
    fn send_to_chat(&mut self, cx: &mut Context, fix: bool) -> Reply {
        let Some(text) = self.problem_text(cx.editor) else {
            return Reply::Done;
        };
        let text = if fix {
            format!("{text}\nplease fix this")
        } else {
            format!("{text}\nplease explain this")
        };
        cx.jobs.callback(async move {
            Ok(crate::job::Callback::EditorCompositor(Box::new(
                move |_editor: &mut Editor, compositor: &mut crate::compositor::Compositor| {
                    if let Some(view) = compositor.find::<crate::ui::EditorView>() {
                        super::chat::send_to_chat(&mut view.frame, &text);
                    }
                },
            )))
        });
        Reply::Done
    }

    /// Show a file, opening it if need be, with the cursor on `place`.
    fn go(&mut self, editor: &mut Editor, file: &File, place: Option<Place>) -> bool {
        let doc = match (file.doc, &file.path) {
            (Some(doc), _) if editor.document(doc).is_some() => doc,
            (None, Some(path)) if path.exists() => match editor.open(path, Action::Load) {
                Ok(doc) => {
                    self.hand_over(editor, path);
                    doc
                }
                Err(err) => {
                    editor.set_error(format!("Can't open {}: {err}", file.name));
                    return false;
                }
            },
            _ => {
                editor.set_error(format!("{} is gone", file.name));
                return false;
            }
        };
        let (view, current) = current!(editor);
        view.push_jump(current);
        editor.switch(doc, Action::Replace);
        let Some(place) = place else { return true };
        let (view, doc) = current!(editor);
        let at = match place {
            Place::Open(at) => Some(at),
            Place::Unopened(position, encoding) => lsp_pos_to_pos(doc.text(), position, encoding),
        };
        let end = doc.text().len_chars();
        doc.set_selection(view.id, Selection::point(at.map_or(end, |at| at.min(end))));
        helix_view::align_view(doc, view, Align::Center);
        true
    }

    /// Give a file that was just opened what the scan was told about it, so that it is marked
    /// and can be acted on before its server has said so again.
    fn hand_over(&self, editor: &mut Editor, path: &Path) {
        let Some(scan) = &self.scan else { return };
        let uri = Uri::from(path.to_path_buf());
        let have: Vec<DiagnosticProvider> = editor
            .diagnostics
            .get(&uri)
            .map(|all| all.iter().map(|(_, provider)| provider.clone()).collect())
            .unwrap_or_default();
        let mut given: Vec<(DiagnosticProvider, Vec<lsp::Diagnostic>)> = Vec::new();
        let found: Vec<scan::Found> = scan.state().files.get(path).cloned().unwrap_or_default();
        // A server that has gone since would never take back what it said.
        let here = |f: &scan::Found| {
            let id = f.provider.language_server_id();
            id.is_some_and(|id| editor.language_servers.get_by_id(id).is_some())
        };
        for f in found
            .into_iter()
            .filter(|f| here(f) && !have.contains(&f.provider))
        {
            match given.iter_mut().find(|(p, _)| *p == f.provider) {
                Some((_, all)) => all.push(f.diagnostic),
                None => given.push((f.provider, vec![f.diagnostic])),
            }
        }
        for (provider, diagnostics) in given {
            editor.handle_lsp_diagnostics(&provider, uri.clone(), None, diagnostics);
        }
    }

    /// The word in the title row: what is listed, and how far the scan is.
    fn title(&self, editor: &Editor) -> Option<String> {
        let Some(scan) = &self.scan else {
            let n: usize = editor.documents().map(|d| d.diagnostics().len()).sum();
            return (n > 0).then(|| n.to_string());
        };
        let s = scan.state();
        if s.refused {
            return Some("project".into());
        }
        if !s.finished {
            return Some(match (s.done * 100).checked_div(s.total) {
                Some(percent) => format!("project, scanning {percent}%"),
                None => "project, scanning".into(),
            });
        }
        let mut note = format!("{} in project", self.total);
        if s.stale {
            note.push_str(", out of date");
        }
        if s.failed > 0 {
            note.push_str(", some unanswered");
        }
        if s.capped {
            note.push_str(&format!(", first {} files", scan::MAX_FILES));
        }
        if !s.unasked.is_empty() {
            note.push_str(&format!(", {} not asked", s.unasked.join(" and ")));
        }
        Some(note)
    }

    fn nothing(&self) -> &'static str {
        let Some(scan) = &self.scan else {
            return "No problems in open files";
        };
        let s = scan.state();
        if s.refused {
            "This folder is not a project"
        } else if !s.finished {
            "Scanning the project…"
        } else if s.servers == 0 {
            "No running language server can be asked about this project"
        } else {
            "No problems found in the project"
        }
    }

    /// Change between open files and the whole project. Going back gives the scan up.
    fn switch_scope(&mut self, editor: &Editor) {
        let scan = self.scan.is_none().then(|| Scan::start(editor));
        self.set_scan(scan);
    }

    fn rescan(&mut self, editor: &Editor) {
        self.set_scan(None);
        self.set_scan(Some(Scan::start(editor)));
    }

    fn scope_items(&self) -> Vec<Item> {
        match self.scan {
            None => vec![Item::panel("Scan the whole project", "p", "scope")],
            Some(_) => vec![
                Item::panel("Open files only", "p", "scope"),
                Item::panel("Scan again", "r", "rescan"),
            ],
        }
    }

    fn items(&self, files: &[Rc<File>]) -> Vec<Item> {
        let rows = rows(files, &self.folded);
        let fold = |open: bool| Item::panel(if open { "Fold" } else { "Unfold" }, "tab", "fold");
        let fix_file = Item::panel("Fix all in this file", "f", "fix_file");
        let fold_all = Item::panel("Fold or unfold all", "shift+tab", "fold_all");
        let mut items = match rows.get(self.at) {
            Some(Row::Problem(..)) => vec![
                Item::panel("Go there", "enter", "jump"),
                Item::panel("Fix", "a", "fix"),
                fix_file,
                Item::panel("Ignore this rule", "i", "ignore"),
                Item::rule(),
                fold(true),
                fold_all,
            ],
            Some(Row::File(_, open) | Row::Type(.., open)) => {
                vec![fix_file, Item::rule(), fold(*open), fold_all]
            }
            None => Vec::new(),
        };
        if !items.is_empty() {
            items.push(Item::rule());
        }
        items.extend(self.scope_items());
        items
    }

    /// The row on this line of the screen, selected.
    fn click(&mut self, y: u16, area: Rect, editor: &Editor) -> bool {
        let list = self.list(editor);
        let rows = rows(&list.files, &self.folded);
        let i = self.top + y.saturating_sub(area.y) as usize;
        let Some(row) = rows.get(i) else { return false };
        (self.at, self.selected) = (i, Some(row.key()));
        true
    }
}

fn colour(theme: &Theme, rank: usize, faint: C) -> C {
    let style = theme.get(TYPES[rank].2);
    style.fg.and_then(rgb).unwrap_or(faint)
}

impl Panel for Problems {
    fn id(&self) -> &'static str {
        "problems"
    }
    fn name(&self) -> &'static str {
        "Problems"
    }
    fn key(&self) -> &'static str {
        "F4"
    }
    fn side(&self) -> Side {
        Side::Bottom
    }
    fn note(&self) -> Option<String> {
        self.note.clone()
    }
    fn update(&mut self, editor: &Editor) {
        if self.scan.is_some() {
            self.total = self.list(editor).total;
        }
        self.note = self.title(editor);
    }
    fn hints(&self) -> &'static str {
        match self.scan {
            None => "enter go there  a fix  f fix file  e explain  x fix in chat  i ignore  p whole project  O actions  esc back",
            Some(_) => {
                "enter go there  a fix  f fix file  e explain  x fix in chat  i ignore  p open files  r rescan  O actions  esc back"
            }
        }
    }
    fn command(&mut self, name: &str, editor: &mut Editor) {
        if name == "scan" {
            self.rescan(editor);
        }
    }
    fn files_changed(&mut self, saved: bool) {
        match &self.scan {
            Some(scan) if saved => scan.mark_stale(),
            Some(scan) => scan.check(),
            None => {}
        }
    }

    fn draw(&mut self, area: Rect, focused: bool, p: &mut Paint, cx: &mut Context) {
        self.height = area.height as usize;
        let list = self.list(cx.editor);
        let rows = rows(&list.files, &self.folded);
        let (look, theme) = (p.look, &cx.editor.theme);
        let faint = text(look.faint, false);
        let end = area.right().saturating_sub(1);
        if rows.is_empty() {
            (self.at, self.top, self.selected) = (0, 0, None);
            if area.height > 0 {
                p.put(area.x + 1, area.y, end, self.nothing(), faint);
            }
            return;
        }
        let at = self.find(&rows);
        self.top = self
            .top
            .min(at)
            .max((at + 1).saturating_sub(self.height))
            .min(rows.len().saturating_sub(self.height));
        // The places of the problems share a column.
        let wide = list.wide;
        for (i, row) in rows.iter().enumerate().skip(self.top).take(self.height) {
            let y = area.y + (i - self.top) as u16;
            let on = i == at;
            if on {
                p.pick(Rect::new(area.x, y, area.width, 1), focused);
                self.cell = (area.x + 3, y);
            }
            let ink = text(if on { look.text } else { look.row() }, on);
            let mark = |open: bool| if open { "▾" } else { "▸" };
            match row {
                Row::File(file, open) => {
                    p.put(area.x + 1, y, end, mark(*open), faint);
                    let x = p.put(area.x + 3, y, end, &file.name, ink);
                    p.put(x + 2, y, end, &counted(file), faint);
                }
                Row::Type(_, rank, count, open) => {
                    p.put(area.x + 3, y, end, mark(*open), faint);
                    let x = p.put(area.x + 5, y, end, TYPES[*rank].1, ink);
                    p.put(x + 1, y, end, &count.to_string(), faint);
                }
                Row::Problem(_, problem) => {
                    let dot = colour(theme, problem.rank, look.faint);
                    p.put(area.x + 5, y, end, "●", text(dot, false));
                    p.put(area.x + 7, y, end, &place(problem), text(look.soft, false));
                    let x = area.x + 9 + wide;
                    let x = p.put(x, y, end, &problem.message, ink);
                    // Who says so, if the message leaves room.
                    if end.saturating_sub(x) > width(&problem.source) + 1 {
                        p.right(end, y, &problem.source, faint);
                    }
                }
            }
        }
    }

    fn key_event(&mut self, key: KeyEvent, cx: &mut Context) -> Reply {
        let page = self.height.max(1);
        match key {
            key!(Esc) => return Reply::Editor,
            key!('j') | key!(Down) => self.select(cx.editor, |at, _| at + 1),
            key!('k') | key!(Up) => self.select(cx.editor, |at, _| at.saturating_sub(1)),
            key!(PageDown) => self.select(cx.editor, |at, _| at + page),
            key!(PageUp) => self.select(cx.editor, |at, _| at.saturating_sub(page)),
            key!('g') | key!(Home) => self.select(cx.editor, |_, _| 0),
            key!('G') | key!(End) => self.select(cx.editor, |_, n| n.saturating_sub(1)),
            key!(Enter) => return self.run(Do::Jump, cx),
            key!('a') => return self.run(Do::Fix, cx),
            key!('f') => return self.run(Do::FixFile, cx),
            key!('e') => return self.send_to_chat(cx, false),
            key!('x') => return self.send_to_chat(cx, true),
            key!('i') => return self.run(Do::Ignore, cx),
            KeyEvent {
                code: KeyCode::Tab,
                modifiers,
            } => {
                if modifiers.contains(KeyModifiers::SHIFT) {
                    self.fold_all(cx.editor);
                } else {
                    self.fold(cx.editor);
                }
            }
            key!('p') => self.switch_scope(cx.editor),
            key!('r') if self.scan.is_some() => self.rescan(cx.editor),
            key!('O') => {
                let list = self.list(cx.editor);
                let items = self.items(&list.files);
                return Reply::Menu(self.cell.0, self.cell.1, items);
            }
            _ => return Reply::Pass,
        }
        Reply::Done
    }

    fn mouse_event(&mut self, event: &MouseEvent, area: Rect, cx: &mut Context) -> Reply {
        match event.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if self.click(event.row, area, cx.editor) {
                    return self.run(Do::Jump, cx);
                }
            }
            MouseEventKind::ScrollDown => self.select(cx.editor, |at, _| at + 3),
            MouseEventKind::ScrollUp => self.select(cx.editor, |at, _| at.saturating_sub(3)),
            _ => return Reply::Pass,
        }
        Reply::Done
    }

    fn menu(&mut self, _x: u16, y: u16, area: Rect, cx: &mut Context) -> Vec<Item> {
        if !self.click(y, area, cx.editor) {
            return self.scope_items();
        }
        let list = self.list(cx.editor);
        self.items(&list.files)
    }

    fn act(&mut self, name: &'static str, cx: &mut Context) -> Reply {
        match name {
            "scope" => {
                self.switch_scope(cx.editor);
                Reply::Done
            }
            "rescan" => {
                self.rescan(cx.editor);
                Reply::Done
            }
            "jump" => self.run(Do::Jump, cx),
            "fix" => self.run(Do::Fix, cx),
            "fix_file" => self.run(Do::FixFile, cx),
            "ignore" => self.run(Do::Ignore, cx),
            "fold" => {
                self.fold(cx.editor);
                Reply::Done
            }
            "fold_all" => {
                self.fold_all(cx.editor);
                Reply::Done
            }
            _ => Reply::Done,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, problems: &[(usize, usize)]) -> Rc<File> {
        let problem = |&(rank, line): &(usize, usize)| Problem {
            place: Place::Open(0),
            line,
            column: 0,
            rank,
            message: "m".into(),
            source: "s".into(),
        };
        let problems = problems.iter().map(problem).collect();
        Rc::new(File::new(None, name.into(), Some(name.into()), problems))
    }

    fn listed(files: &[Rc<File>], folded: &HashSet<Group>) -> Vec<String> {
        let rows = rows(files, folded).into_iter().map(|row| match row {
            Row::File(file, open) => format!("{} {open}", file.name),
            Row::Type(_, rank, count, open) => format!("{} {count} {open}", TYPES[rank].1),
            Row::Problem(_, p) => p.line.to_string(),
        });
        rows.collect()
    }

    #[test]
    fn problems_are_grouped_and_fold() {
        let files = [file("a", &[(1, 2), (0, 9), (0, 1)]), file("b", &[(3, 5)])];
        let mut folded = HashSet::new();
        let all = [
            "a true",
            "Errors 2 true",
            "1",
            "9",
            "Warnings 1 true",
            "2",
            "b true",
            "Hints 1 true",
            "5",
        ];
        assert_eq!(listed(&files, &folded), all);
        folded.insert(group_type(&files[0], 0));
        let some = ["a true", "Errors 2 false", "Warnings 1 true"];
        assert_eq!(listed(&files, &folded)[..3], some);
        folded.insert(group_file(&files[0]));
        assert_eq!(listed(&files, &folded)[..2], ["a false", "b true"]);
    }

    #[test]
    fn a_title_counts_its_problems() {
        for (ranks, says) in [
            (&[0, 0, 1][..], "2 errors, 1 warning"),
            (&[0, 1, 1], "1 error, 2 warnings"),
            (&[2, 3], "2 other"),
        ] {
            let problems: Vec<_> = ranks.iter().map(|&rank| (rank, 0)).collect();
            assert_eq!(counted(&file("a", &problems)), says);
        }
    }
}
