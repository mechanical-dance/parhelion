//! The Problems panel: what the language servers say about the open files, grouped by file and
//! then by type.

use std::{collections::HashSet, path::PathBuf};

use helix_core::{diagnostic::Severity, Selection};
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

#[derive(Clone, PartialEq, Debug)]
struct Problem {
    doc: DocumentId,
    /// Where it starts, in characters.
    at: usize,
    line: usize,
    column: usize,
    /// Which of [`TYPES`].
    rank: usize,
    message: String,
    source: String,
}

#[derive(Clone)]
struct File {
    doc: DocumentId,
    name: String,
    path: Option<PathBuf>,
    /// By type, then line.
    problems: Vec<Problem>,
}

/// Every open file that has something to say, by name.
fn collect(editor: &Editor) -> Vec<File> {
    let mut files: Vec<File> = editor
        .documents()
        .filter(|doc| !doc.diagnostics().is_empty())
        .map(|doc| {
            let text = doc.text().slice(..);
            let mut problems: Vec<Problem> = doc
                .diagnostics()
                .iter()
                .map(|d| {
                    let at = d.range.start.min(text.len_chars());
                    let line = text.char_to_line(at);
                    Problem {
                        doc: doc.id(),
                        at,
                        line,
                        column: at - text.line_to_char(line),
                        rank: rank(d.severity),
                        message: d.message.split_whitespace().collect::<Vec<_>>().join(" "),
                        source: d.source.clone().unwrap_or_default(),
                    }
                })
                .collect();
            problems.sort_by_key(|p| (p.rank, p.at));
            let name = doc.relative_path().map_or_else(
                || helix_view::document::SCRATCH_BUFFER_NAME.into(),
                |p| p.display().to_string(),
            );
            File {
                doc: doc.id(),
                name,
                path: doc.path().map(Into::into),
                problems,
            }
        })
        .collect();
    files.sort_by(|a, b| (&a.name, a.doc).cmp(&(&b.name, b.doc)));
    files
}

/// Something that can be folded: a file, or one type of problem in it.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Group {
    File(String),
    Type(String, usize),
}

fn group_file(file: &File) -> Group {
    // A path doesn't change when the panel is drawn somewhere else, and a scratch file has none.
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
            Row::Problem(file, p) => {
                Selected::Problem(group_type(file, p.rank), p.at, p.message.clone())
            }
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
    Problem(Group, usize, String),
}

fn rows<'a>(files: &'a [File], folded: &HashSet<Group>) -> Vec<Row<'a>> {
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
    total: usize,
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

    fn select(&mut self, editor: &Editor, at: impl FnOnce(usize, usize) -> usize) {
        let files = collect(editor);
        let rows = rows(&files, &self.folded);
        let now = self.find(&rows);
        self.at = at(now, rows.len()).min(rows.len().saturating_sub(1));
        self.selected = rows.get(self.at).map(Row::key);
    }

    /// Fold or unfold the group the selected row is, or is in, and select its title.
    fn fold(&mut self, editor: &Editor) {
        let files = collect(editor);
        let rows = rows(&files, &self.folded);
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
        let files = collect(editor);
        let rows = rows(&files, &self.folded);
        let at = self.find(&rows);
        let here = rows.get(at).map(|row| group_file(row.file()));
        let all: Vec<Group> = files.iter().map(group_file).collect();
        if all.iter().all(|g| self.folded.contains(g)) {
            self.folded.clear();
        } else {
            self.folded.extend(all);
        }
        self.selected = here.map(Selected::Group);
    }

    /// Enter and the keys that act on a problem.
    fn run(&mut self, what: Do, cx: &mut Context) -> Reply {
        let files = collect(cx.editor);
        let rows = rows(&files, &self.folded);
        let at = self.find(&rows);
        let Some(row) = rows.get(at) else {
            return Reply::Done;
        };
        let target = match (what, row) {
            (Do::FixFile, row) => (row.file().doc, None),
            (_, Row::Problem(_, p)) => (p.doc, Some(p.at)),
            (Do::Jump, _) => {
                self.fold(cx.editor);
                return Reply::Done;
            }
            _ => return Reply::Done,
        };
        go(cx.editor, target.0, target.1);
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

    fn items(&self, files: &[File]) -> Vec<Item> {
        let rows = rows(files, &self.folded);
        let fold = |open: bool| Item::panel(if open { "Fold" } else { "Unfold" }, "tab", "fold");
        let fix_file = Item::panel("Fix all in this file", "f", "fix_file");
        let fold_all = Item::panel("Fold or unfold all", "shift+tab", "fold_all");
        match rows.get(self.at) {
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
        }
    }

    /// The row on this line of the screen, selected.
    fn click(&mut self, y: u16, area: Rect, editor: &Editor) -> bool {
        let files = collect(editor);
        let rows = rows(&files, &self.folded);
        let i = self.top + y.saturating_sub(area.y) as usize;
        let Some(row) = rows.get(i) else { return false };
        (self.at, self.selected) = (i, Some(row.key()));
        true
    }
}

/// Show a file, with the cursor on `at`.
fn go(editor: &mut Editor, doc: DocumentId, at: Option<usize>) {
    if editor.document(doc).is_none() {
        return;
    }
    let (view, current) = current!(editor);
    view.push_jump(current);
    editor.switch(doc, Action::Replace);
    let Some(at) = at else { return };
    let (view, doc) = current!(editor);
    let at = at.min(doc.text().len_chars());
    doc.set_selection(view.id, Selection::point(at));
    helix_view::align_view(doc, view, Align::Center);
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
        (self.total > 0).then(|| self.total.to_string())
    }
    fn update(&mut self, editor: &Editor) {
        self.total = editor.documents().map(|d| d.diagnostics().len()).sum();
    }
    fn hints(&self) -> &'static str {
        "enter go there  a fix  f fix file  i ignore  O actions  esc back"
    }

    fn draw(&mut self, area: Rect, focused: bool, p: &mut Paint, cx: &mut Context) {
        self.height = area.height as usize;
        let files = collect(cx.editor);
        let rows = rows(&files, &self.folded);
        let (look, theme) = (p.look, &cx.editor.theme);
        let faint = text(look.faint, false);
        let end = area.right().saturating_sub(1);
        if rows.is_empty() {
            (self.at, self.top, self.selected) = (0, 0, None);
            if area.height > 0 {
                p.put(area.x + 1, area.y, end, "No problems in open files", faint);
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
        let place = |problem: &Problem| format!("{}:{}", problem.line + 1, problem.column + 1);
        let wide = files.iter().flat_map(|f| &f.problems);
        let wide = wide
            .map(|problem| width(&place(problem)))
            .max()
            .unwrap_or(0);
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
            key!('O') => {
                let items = self.items(&collect(cx.editor));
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
            return Vec::new();
        }
        self.items(&collect(cx.editor))
    }

    fn act(&mut self, name: &'static str, cx: &mut Context) -> Reply {
        match name {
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
