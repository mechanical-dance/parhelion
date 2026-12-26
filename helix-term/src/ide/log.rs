//! The Log panel (Shift+F2): branches on the left, the commit graph in the middle, the chosen
//! commit on the right. Git is read on threads of its own.

use std::{
    path::{Path, PathBuf},
    sync::mpsc::{channel, Receiver, Sender},
};

use helix_view::{
    editor::Action,
    graphics::{Rect, Style},
    input::{KeyEvent, MouseButton, MouseEvent, MouseEventKind},
    keyboard::{KeyCode, KeyModifiers},
    Editor, Theme,
};

use super::{
    git::{self, Repo},
    git_state::git as read,
    paint::*,
    panel::{Panel, Reply, Request, Side},
};
use crate::{compositor::Context, key};

/// The most commits that are listed.
const MOST: &str = "500";
const WHEEL: isize = 3;

const BRANCHES: usize = 0;
const COMMITS: usize = 1;
const DETAILS: usize = 2;

#[derive(PartialEq, Debug)]
struct Branch {
    name: String,
    /// Its whole name, which can't be taken for a tag or an option.
    full: String,
    /// The one checked out.
    current: bool,
}

/// A line of `git log --graph`: a commit, or only the graph going on.
#[derive(PartialEq, Debug, Default)]
struct Commit {
    graph: String,
    hash: Option<String>,
    refs: String,
    subject: String,
    when: String,
}

fn commit(line: &str) -> Commit {
    let mut parts = line.split('\u{1f}');
    let graph = parts.next().unwrap_or_default().to_string();
    let Some(hash) = parts.next() else {
        return Commit {
            graph,
            ..Commit::default()
        };
    };
    let mut next = || plain(parts.next().unwrap_or_default());
    let refs = next().trim().to_string();
    let subject = next();
    let author = next();
    let when = next();
    Commit {
        graph,
        hash: Some(hash.into()),
        refs,
        subject,
        when: format!("{author}, {when}"),
    }
}

/// A branch as people call it.
fn short(full: &str) -> &str {
    let name = full.strip_prefix("refs/heads/");
    name.or_else(|| full.strip_prefix("refs/remotes/"))
        .unwrap_or(full)
}

/// Text that can't disturb the screen.
fn plain(s: &str) -> String {
    let s = s.replace('\t', "    ");
    s.chars().filter(|c| !c.is_control()).collect()
}

/// A line of the details, and the file it is about.
#[derive(PartialEq, Debug)]
struct Detail {
    text: String,
    file: Option<String>,
}

struct Loaded {
    repo: Repo,
    /// What is listed: what was asked for, unless that branch is gone.
    of: Option<String>,
    branches: Vec<Branch>,
    commits: Vec<Commit>,
}

enum News {
    /// The list, or why there is none.
    List(u64, Result<Loaded, String>),
    Details(String, Vec<Detail>),
}

fn load(dir: &Path, of: Option<&str>) -> Result<Loaded, String> {
    let repo = Repo::around(dir)?;
    let out = read(
        &repo.root,
        &[
            "for-each-ref",
            "--format=%(HEAD)%(refname)",
            "refs/heads",
            "refs/remotes",
        ],
    )
    .unwrap_or_default();
    let mut branches = vec![Branch {
        name: "All".into(),
        full: "--all".into(),
        current: false,
    }];
    branches.extend(out.lines().filter_map(|line| {
        let (head, name) = (line.get(..1)?, line.get(1..)?);
        // A remote's own HEAD only says which of its branches is first.
        let theirs = name.starts_with("refs/remotes/") && name.ends_with("/HEAD");
        (!theirs).then(|| Branch {
            name: short(name).into(),
            full: name.into(),
            current: head == "*",
        })
    }));
    let of = of.filter(|of| branches.iter().any(|b| b.full == *of));
    let format = "--format=%x1f%h%x1f%d%x1f%s%x1f%an%x1f%ar";
    let mut args = vec![
        "log",
        "--graph",
        "--color=never",
        "--date-order",
        "--no-show-signature",
        "-n",
        MOST,
        format,
    ];
    args.extend(of);
    args.push("--");
    let commits = match read(&repo.root, &args) {
        Some(out) => out.lines().map(commit).collect(),
        // Before the first commit there is no log.
        None if read(&repo.root, &["rev-parse", "-q", "--verify", "HEAD"]).is_none() => Vec::new(),
        None => return Err("git log failed".into()),
    };
    Ok(Loaded {
        repo,
        of: of.map(Into::into),
        branches,
        commits,
    })
}

fn details(root: &Path, hash: &str) -> Vec<Detail> {
    let show = |args: &[&str]| {
        // Names as they are, not as escapes.
        let mut all = vec!["-c", "core.quotePath=false"];
        all.extend(["show", "--no-show-signature", "--no-ext-diff"]);
        all.extend_from_slice(args);
        all.extend([hash, "--"]);
        read(root, &all).unwrap_or_default()
    };
    let head = show(&["--no-patch", "--format=%H%n%an <%ae>%n%ad%n%n%B"]);
    let mut lines: Vec<Detail> = head
        .trim_end()
        .lines()
        .map(|l| Detail {
            text: plain(l),
            file: None,
        })
        .collect();
    let stat = show(&["--format=", "--stat=200", "--stat-name-width=160"]);
    if stat.trim().is_empty() {
        return lines;
    }
    lines.push(Detail {
        text: String::new(),
        file: None,
    });
    // The names whole, in the same order as the lines of the summary.
    let names = show(&["--format=", "--name-only", "-z"]);
    let mut names = names.split('\0').map(|n| n.trim_start_matches('\n'));
    lines.extend(stat.lines().filter(|l| !l.is_empty()).map(|l| {
        let file = l.contains(" | ").then(|| names.next()).flatten();
        Detail {
            text: plain(l),
            file: file.filter(|f| !f.is_empty()).map(Into::into),
        }
    }));
    lines
}

/// Do something off the main thread, and show the answer when it comes.
fn thread(send: Sender<News>, work: impl FnOnce() -> News + Send + 'static) {
    // Asking for a redraw needs the runtime ph runs on.
    let runtime = tokio::runtime::Handle::try_current().ok();
    std::thread::spawn(move || {
        let _runtime = runtime.as_ref().map(|r| r.enter());
        if send.send(work()).is_ok() {
            helix_event::request_redraw();
        }
    });
}

pub struct Log {
    send: Sender<News>,
    news: Receiver<News>,
    /// The project's folder, when it isn't to be found from the working directory.
    root: Option<PathBuf>,
    repo: Option<Repo>,
    /// Why nothing is listed.
    trouble: Option<String>,
    branches: Vec<Branch>,
    commits: Vec<Commit>,
    details: Vec<Detail>,
    /// Which branch is listed: the one checked out, every one (`--all`) or one by its whole name.
    of: Option<String>,
    /// Counts the readings, so that only the newest answer is taken.
    reading: u64,
    loading: bool,
    /// The commit the details are of, and the one being read.
    shown: Option<String>,
    asked: Option<String>,
    column: usize,
    selected: [usize; 3],
    top: [usize; 3],
    /// What was drawn last: whether the panel was, and how many rows fit.
    drawn: bool,
    hidden: bool,
    stale: bool,
    height: usize,
}

impl Default for Log {
    fn default() -> Self {
        let (send, news) = channel();
        Self {
            send,
            news,
            root: None,
            repo: None,
            trouble: None,
            branches: Vec::new(),
            commits: Vec::new(),
            details: Vec::new(),
            of: None,
            reading: 0,
            loading: false,
            shown: None,
            asked: None,
            column: COMMITS,
            selected: [0; 3],
            top: [0; 3],
            drawn: false,
            hidden: true,
            stale: false,
            height: 1,
        }
    }
}

impl Log {
    fn reload(&mut self, editor: &Editor) {
        let dir = git::folder(editor, self.root.as_deref());
        self.reading += 1;
        (self.loading, self.stale) = (true, false);
        // What is shown of a commit may name other branches now.
        self.asked = None;
        let (reading, of) = (self.reading, self.of.clone());
        thread(self.send.clone(), move || {
            News::List(reading, load(&dir, of.as_deref()))
        });
    }

    fn hash(&self) -> Option<&str> {
        self.commits.get(self.selected[COMMITS])?.hash.as_deref()
    }

    /// Read the chosen commit, one at a time, so that holding a key down doesn't start a crowd.
    fn read_details(&mut self) {
        let (Some(repo), Some(hash)) = (&self.repo, self.hash()) else {
            return;
        };
        if self.asked.is_some() || self.shown.as_deref() == Some(hash) {
            return;
        }
        let (root, hash) = (repo.root.clone(), hash.to_string());
        self.asked = Some(hash.clone());
        thread(self.send.clone(), move || {
            let lines = details(&root, &hash);
            News::Details(hash, lines)
        });
    }

    fn take(&mut self, news: News) {
        match news {
            News::List(reading, _) if reading != self.reading => {}
            News::List(_, Err(why)) => {
                self.loading = false;
                self.trouble = Some(why);
                (self.repo, self.shown) = (None, None);
                self.branches.clear();
                self.commits.clear();
                self.details.clear();
            }
            News::List(_, Ok(loaded)) => {
                self.loading = false;
                self.trouble = None;
                // Stay on the same commit and branch.
                let was = self.hash().map(str::to_string);
                let branch = self.branches.get(self.selected[BRANCHES]);
                let branch = branch.map(|b| b.full.clone());
                (self.repo, self.branches, self.commits) =
                    (Some(loaded.repo), loaded.branches, loaded.commits);
                self.of = loaded.of;
                let same = |c: &Commit| c.hash.is_some() && c.hash == was;
                let at = self.commits.iter().position(same);
                self.selected[COMMITS] = at.unwrap_or(0);
                let same = |b: &Branch| Some(&b.full) == branch.as_ref();
                let at = self.branches.iter().position(same);
                self.selected[BRANCHES] = at.unwrap_or(0);
                self.shown = None;
                if self.commits.is_empty() {
                    self.details.clear();
                }
            }
            News::Details(hash, lines) => {
                if self.asked.as_ref() == Some(&hash) {
                    self.asked = None;
                }
                // An answer for a commit no longer chosen is dropped.
                if self.hash() == Some(&hash) {
                    if self.shown.as_ref() != Some(&hash) {
                        (self.selected[DETAILS], self.top[DETAILS]) = (0, 0);
                    }
                    self.details = lines;
                    self.shown = Some(hash);
                }
            }
        }
    }

    fn count(&self, column: usize) -> usize {
        match column {
            BRANCHES => self.branches.len(),
            COMMITS => self.commits.len(),
            _ => self.details.len(),
        }
    }

    /// Choose a row. Among the commits, the lines that are only graph are passed over.
    fn choose(&mut self, at: usize, up: bool) {
        let count = self.count(self.column);
        if count == 0 {
            return;
        }
        let mut at = at.min(count - 1);
        if self.column == COMMITS {
            let commit = |i: &usize| self.commits[*i].hash.is_some();
            let on = if up {
                (0..=at)
                    .rev()
                    .find(commit)
                    .or_else(|| (at..count).find(commit))
            } else {
                (at..count)
                    .find(commit)
                    .or_else(|| (0..=at).rev().find(commit))
            };
            at = on.unwrap_or(at);
        }
        self.selected[self.column] = at;
        self.read_details();
    }

    fn step(&mut self, by: isize) {
        let at = self.selected[self.column].saturating_add_signed(by);
        self.choose(at, by < 0);
    }

    fn turn(&mut self, back: bool) {
        self.column = (self.column + if back { 2 } else { 1 }) % 3;
    }

    fn enter(&mut self, cx: &mut Context) -> Reply {
        match self.column {
            BRANCHES => {
                let Some(branch) = self.branches.get(self.selected[BRANCHES]) else {
                    return Reply::Done;
                };
                self.of = Some(branch.full.clone());
                self.column = COMMITS;
                self.commits.clear();
                self.details.clear();
                (self.selected[COMMITS], self.top[COMMITS]) = (0, 0);
                self.reload(cx.editor);
            }
            COMMITS => self.turn(false),
            _ => return self.open(cx),
        }
        Reply::Done
    }

    /// Open the file the chosen line of the details is about.
    fn open(&mut self, cx: &mut Context) -> Reply {
        let file = self.details.get(self.selected[DETAILS]);
        let (Some(repo), Some(name)) = (&self.repo, file.and_then(|d| d.file.as_ref())) else {
            return Reply::Done;
        };
        let path = repo.root.join(name);
        if !path.is_file() {
            cx.editor.set_status(format!("{name} is not there now"));
            return Reply::Done;
        }
        match cx.editor.open(&path, Action::Replace) {
            Ok(_) => Reply::Editor,
            Err(err) => {
                cx.editor.set_error(format!("Can't open {name}: {err}"));
                Reply::Done
            }
        }
    }

    /// Where the three columns are. The lines between them are one wide.
    fn columns(area: Rect) -> [Rect; 3] {
        let branches = (area.width / 6).max(12).min(area.width);
        let details = (area.width / 3).max(20).min(area.width - branches);
        let commits = area.width.saturating_sub(branches + details + 2);
        let at = |x, width| Rect::new(x, area.y, width, area.height).intersection(area);
        [
            at(area.x, branches),
            at(area.x + branches + 1, commits),
            at(area.x + branches + commits + 2, details),
        ]
    }

    fn column_at(area: Rect, x: u16) -> usize {
        let columns = Self::columns(area);
        (0..3).rev().find(|&i| x >= columns[i].x).unwrap_or(0)
    }

    fn draw_row(&self, column: usize, i: usize, r: Rect, p: &mut Paint, theme: &Theme) {
        let look = p.look;
        let style = |scope: &str| {
            let fg = theme.get(scope).fg.and_then(rgb);
            text(fg.unwrap_or(look.text), false)
        };
        let end = r.right().saturating_sub(1);
        let x = r.x + 1;
        match column {
            BRANCHES => {
                let branch = &self.branches[i];
                let listed = match self.of.as_deref() {
                    None => branch.current,
                    Some(full) => branch.full == full,
                };
                if branch.current {
                    p.put(x, r.y, end, "●", text(look.accent, false));
                }
                let ink = if listed { look.text } else { look.row() };
                p.put(x + 2, r.y, end, &branch.name, text(ink, listed));
            }
            COMMITS => {
                let commit = &self.commits[i];
                let x = p.put(x, r.y, end, &commit.graph, text(look.faint, false));
                let Some(hash) = &commit.hash else { return };
                let mut x = p.put(x, r.y, end, hash, style("constant")) + 1;
                if !commit.refs.is_empty() {
                    x = p.put(x, r.y, end, &commit.refs, style("keyword")) + 1;
                }
                let x = p.put(x, r.y, end, &commit.subject, style("ui.text"));
                p.put(x + 2, r.y, end, &commit.when, text(look.faint, false));
            }
            _ => {
                let detail = &self.details[i];
                let ink: Style = if detail.file.is_some() {
                    style("ui.text")
                } else {
                    text(look.row(), false)
                };
                p.put(x, r.y, end, &detail.text, ink);
            }
        }
    }
}

impl Panel for Log {
    fn id(&self) -> &'static str {
        "log"
    }
    fn name(&self) -> &'static str {
        "Log"
    }
    fn key(&self) -> &'static str {
        "shift+F2"
    }
    fn side(&self) -> Side {
        Side::Bottom
    }
    fn least_height(&self) -> u16 {
        10
    }
    fn hints(&self) -> &'static str {
        "tab column  enter open  r reload  esc back"
    }

    fn set_root(&mut self, root: &Path) {
        self.root = Some(root.into());
    }

    fn files_changed(&mut self, _saved: bool) {
        self.stale = true;
    }

    fn update(&mut self, _editor: &Editor) {
        // Not drawn since the last frame: what it shows is old when it comes back.
        self.hidden = !std::mem::take(&mut self.drawn);
    }

    fn request(&mut self) -> Option<Request> {
        while let Ok(news) = self.news.try_recv() {
            self.take(news);
        }
        self.read_details();
        None
    }

    fn draw(&mut self, area: Rect, focused: bool, p: &mut Paint, cx: &mut Context) {
        self.drawn = true;
        if self.hidden || self.stale {
            self.hidden = false;
            self.reload(cx.editor);
        }
        self.height = area.height.saturating_sub(1).max(1) as usize;
        let look = p.look;
        if let Some(why) = &self.trouble {
            let faint = text(look.faint, false);
            p.put(area.x + 1, area.y, area.right(), why, faint);
            return;
        }
        let columns = Self::columns(area);
        let of = match self.of.as_deref() {
            None => "HEAD",
            Some("--all") => "all branches",
            Some(full) => short(full),
        };
        let commits = match (self.loading, self.commits.is_empty()) {
            (true, _) => format!("Log: {of}  reading…"),
            (false, true) => format!("Log: {of}  no commits yet"),
            (false, false) => format!("Log: {of}"),
        };
        let titles = ["Branches", &commits, "Details"];
        for (column, r) in columns.iter().enumerate() {
            if column > 0 && r.x > area.x {
                for y in area.y..area.bottom() {
                    p.set(r.x - 1, y, "│", look.line());
                }
            }
            if r.area() == 0 {
                continue;
            }
            let on = column == self.column && focused;
            let ink = if on { look.text } else { look.soft };
            p.put(r.x + 1, r.y, r.right(), titles[column], text(ink, true));

            let at = self.selected[column];
            let count = self.count(column);
            self.top[column] = self.top[column]
                .min(at)
                .max((at + 1).saturating_sub(self.height))
                .min(count.saturating_sub(self.height));
            let top = self.top[column];
            for i in (top..count).take(area.height.saturating_sub(1) as usize) {
                let row = Rect::new(r.x, r.y + 1 + (i - top) as u16, r.width, 1);
                if i == at {
                    p.pick(row, on);
                }
                self.draw_row(column, i, row, p, &cx.editor.theme);
            }
        }
    }

    fn key_event(&mut self, key: KeyEvent, cx: &mut Context) -> Reply {
        let page = self.height as isize;
        match key {
            key!(Esc) => return Reply::Editor,
            key!('j') | key!(Down) => self.step(1),
            key!('k') | key!(Up) => self.step(-1),
            key!(PageDown) => self.step(page),
            key!(PageUp) => self.step(-page),
            key!('g') | key!(Home) => self.choose(0, false),
            key!('G') | key!(End) => self.choose(usize::MAX, true),
            key!('h') | key!(Left) => self.turn(true),
            key!('l') | key!(Right) => self.turn(false),
            KeyEvent {
                code: KeyCode::Tab,
                modifiers,
            } => self.turn(modifiers.contains(KeyModifiers::SHIFT)),
            key!(Enter) => return self.enter(cx),
            key!('r') => self.reload(cx.editor),
            _ => return Reply::Pass,
        }
        Reply::Done
    }

    fn mouse_event(&mut self, event: &MouseEvent, area: Rect, _cx: &mut Context) -> Reply {
        match event.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.column = Self::column_at(area, event.column);
                // The first row holds the columns' names.
                if let Some(row) = event.row.checked_sub(area.y + 1) {
                    let at = self.top[self.column] + row as usize;
                    if at < self.count(self.column) {
                        self.choose(at, false);
                    }
                }
            }
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                let by = if event.kind == MouseEventKind::ScrollUp {
                    -WHEEL
                } else {
                    WHEEL
                };
                let was = self.column;
                self.column = Self::column_at(area, event.column);
                self.step(by);
                self.column = was;
            }
            _ => return Reply::Pass,
        }
        Reply::Done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_lines_are_read() {
        let c = commit("* \u{1f}abc\u{1f} (HEAD)\u{1f}Do\tit\u{1f}Ann\u{1f}now");
        assert_eq!(c.graph, "* ");
        assert_eq!(c.hash.as_deref(), Some("abc"));
        assert_eq!(
            (c.refs.as_str(), c.subject.as_str()),
            ("(HEAD)", "Do    it")
        );
        assert_eq!(c.when, "Ann, now");
        assert_eq!(commit("|\\ ").hash, None);
    }

    #[test]
    fn columns_fit_any_width() {
        for width in (0..60).chain([120, 500]) {
            let area = Rect::new(3, 1, width, 8);
            let columns = Log::columns(area);
            for (i, r) in columns.iter().enumerate() {
                assert_eq!(r.intersection(area).area(), r.area(), "{width}");
                for other in &columns[i + 1..] {
                    assert_eq!(r.intersection(*other).area(), 0, "{width}");
                }
            }
        }
    }
}
