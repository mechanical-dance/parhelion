//! The text of the commit and pull request buffers: writing it and reading it back.

use std::collections::HashSet;

/// Above this line is the commit message.
pub const SCISSORS: &str = "# ------------------------ >8 ------------------------";
/// Above this line are a pull request's title and body.
const PR_SCISSORS: &str = "<!-- >8";

/// A changed file, as `git status --porcelain=v1` names it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct File {
    /// Git's two letters.
    pub state: String,
    pub path: String,
    /// Where a renamed or copied file came from.
    pub from: Option<String>,
}

impl File {
    /// Not yet in the index: it has to be added first.
    pub fn unstaged(&self) -> bool {
        !self.state.ends_with(' ')
    }

    /// Not known to git at all.
    pub fn untracked(&self) -> bool {
        self.state == "??"
    }

    /// In the index, and different there from the last commit.
    pub fn staged(&self) -> bool {
        !self.untracked() && !self.state.starts_with(' ')
    }

    /// Another repository inside this one. Git would only take a link to it.
    fn repository(&self) -> bool {
        self.untracked() && self.path.ends_with('/')
    }

    pub fn conflicted(&self) -> bool {
        matches!(
            self.state.as_str(),
            "DD" | "AU" | "UD" | "UA" | "DU" | "AA" | "UU"
        )
    }
}

/// The files of `git status --porcelain=v1 -z`.
pub fn status(out: &str) -> Vec<File> {
    let mut words = out.split('\0');
    let mut files = Vec::new();
    while let Some(word) = words.next() {
        let (Some(state), Some(path)) = (word.get(..2), word.get(3..)) else {
            continue;
        };
        let moved = state.contains(['R', 'C']);
        files.push(File {
            state: state.into(),
            path: path.into(),
            from: moved.then(|| words.next().unwrap_or_default().into()),
        });
    }
    files
}

/// A name that would not fit on one line, or could be misread there, is written with escapes, in
/// quotes.
fn written(path: &str) -> String {
    let plain = !path.chars().any(char::is_control)
        && !path.starts_with('"')
        && !path.contains(" -> ")
        && path.trim() == path;
    if plain {
        return path.into();
    }
    let escaped = path
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t");
    format!("\"{escaped}\"")
}

/// A name in quotes at the start of `text`, and what follows it.
fn quoted(text: &str) -> Option<(String, &str)> {
    let inside = text.strip_prefix('"')?;
    let mut chars = inside.chars();
    let mut out = String::new();
    loop {
        match chars.next()? {
            '"' => return Some((out, chars.as_str())),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
}

fn read(path: &str) -> String {
    match quoted(path) {
        Some((name, rest)) if rest.trim().is_empty() => name,
        _ => path.into(),
    }
}

/// The two names of `from -> to`, or the one there is.
fn read_moved(names: &str) -> (Option<String>, String) {
    let (from, to) = match quoted(names) {
        Some((from, rest)) => (from, rest.strip_prefix(" -> ")),
        None => match names.split_once(" -> ") {
            Some((from, to)) => (from.into(), Some(to)),
            None => (names.into(), None),
        },
    };
    match to {
        Some(to) => (Some(from), read(to)),
        None => (None, read(names)),
    }
}

fn split<'a>(text: &'a str, marker: &str) -> (&'a str, &'a str) {
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with(marker) {
            return (&text[..at], &text[at + line.len()..]);
        }
        at += line.len();
    }
    (text, "")
}

/// `yes` after `Key:` on a line below the marker.
fn option<'a>(below: &'a str, key: &str) -> Option<&'a str> {
    below.lines().find_map(|line| {
        let line = line.trim_start_matches(['#', ' ']);
        let value = line.strip_prefix(key)?.strip_prefix(':')?;
        Some(value.trim())
    })
}

fn yes(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        ["yes", "y", "true", "on", "x"]
            .iter()
            .any(|y| v.eq_ignore_ascii_case(y))
    })
}

#[derive(PartialEq, Debug)]
pub struct Commit {
    pub message: String,
    pub amend: bool,
    pub push: bool,
    /// The ticked files: their names now.
    pub files: Vec<String>,
    /// Where the ticked files that were renamed came from: that these are gone is part of it.
    pub gone: Vec<String>,
    /// New files that are not ticked. One may have the name of a ticked file: git was told to
    /// forget it, and it is still there.
    pub left: Vec<String>,
}

/// A line of the list of files.
struct Entry {
    ticked: bool,
    state: String,
    path: String,
    from: Option<String>,
}

/// Read `# [x] XY name`.
fn entry(line: &str) -> Option<Entry> {
    let line = line.trim_start_matches(['#', ' ']);
    let ticked = match line.get(..4)? {
        "[x] " | "[X] " => true,
        "[ ] " | "[] " => false,
        _ => return None,
    };
    let rest = &line[4..];
    let (state, names) = (rest.get(..2)?, rest.get(3..)?);
    let (from, path) = match state.contains(['R', 'C']) {
        true => read_moved(names),
        false => (None, read(names)),
    };
    Some(Entry {
        ticked,
        state: state.into(),
        path,
        // A copy leaves the other file as it was.
        from: from.filter(|_| state.contains('R')),
    })
}

pub fn commit(text: &str) -> Commit {
    let (above, below) = split(text, SCISSORS);
    let mut commit = Commit {
        message: above.trim().into(),
        amend: yes(option(below, "Amend")),
        push: yes(option(below, "Push")),
        files: Vec::new(),
        gone: Vec::new(),
        left: Vec::new(),
    };
    for file in below.lines().filter_map(entry) {
        if file.ticked {
            commit.gone.extend(file.from);
            commit.files.push(file.path);
        } else if file.state == "??" {
            commit.left.push(file.path);
        }
    }
    commit
}

/// The commit buffer for these files. What was written and chosen in `before` is kept.
pub fn commit_text(before: Option<&str>, files: &[File]) -> String {
    let (above, below) = before.map_or(("", ""), |text| split(text, SCISSORS));
    let (on, off): (Vec<Entry>, Vec<Entry>) =
        below.lines().filter_map(entry).partition(|e| e.ticked);
    let names = |all: Vec<Entry>| -> HashSet<(bool, String)> {
        let name = |e: Entry| (e.state == "??", e.path);
        all.into_iter().map(name).collect()
    };
    let (on, off) = (names(on), names(off));
    let flag = |key| if yes(option(below, key)) { "yes" } else { "no" };
    let mut text = format!(
        "{}\n\n{SCISSORS}\n\
         # Write the message above. Everything below this line is ignored.\n\
         # Cmd+S commits, Cmd+W cancels.\n\
         #\n\
         # Amend: {}\n\
         # Push: {}\n\
         #\n\
         # Files: [x] is committed, [ ] is left out.\n",
        above.trim_end(),
        flag("Amend"),
        flag("Push"),
    );
    for file in files {
        let name = (file.untracked(), file.path.clone());
        let left = off.contains(&name) || file.repository() && !on.contains(&name);
        let tick = if left { ' ' } else { 'x' };
        let from = file.from.as_deref().map(|from| written(from) + " -> ");
        text.push_str(&format!(
            "# [{tick}] {} {}{}\n",
            file.state,
            from.unwrap_or_default(),
            written(&file.path)
        ));
    }
    text
}

#[derive(PartialEq, Debug)]
pub struct Pr {
    pub title: String,
    pub body: String,
    pub draft: bool,
    pub base: String,
}

pub fn pr(text: &str) -> Pr {
    let (above, below) = split(text, PR_SCISSORS);
    let above = above.trim();
    let (title, body) = above.split_once('\n').unwrap_or((above, ""));
    Pr {
        title: title.trim().trim_start_matches('#').trim().into(),
        body: body.trim().into(),
        draft: yes(option(below, "Draft")),
        base: option(below, "Base").unwrap_or_default().into(),
    }
}

/// A new pull request buffer, filled from the branch's commits: their subjects and bodies.
pub fn pr_text(commits: &[(String, String)], base: &str) -> String {
    let title = commits.first().map_or("", |c| c.0.as_str());
    let body = match commits {
        [] => String::new(),
        [(_, body)] => body.trim().to_string(),
        all => {
            let lines: Vec<_> = all.iter().map(|c| format!("- {}", c.0)).collect();
            lines.join("\n")
        }
    };
    let body = if body.is_empty() { body } else { body + "\n\n" };
    format!(
        "# {title}\n\n{body}{PR_SCISSORS} Everything from this line down is ignored.\n\
         The first line is the title (its # is dropped), the rest is the body.\n\
         Cmd+S pushes the branch if needed and runs gh pr create. Cmd+W cancels.\n\
         \n\
         Draft: no\n\
         Base: {base}\n\
         -->\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(state: &str, path: &str, from: Option<&str>) -> File {
        File {
            state: state.into(),
            path: path.into(),
            from: from.map(Into::into),
        }
    }

    #[test]
    fn status_is_read_with_renames() {
        let files = status(" M a b\0R  new\0old\0?? dir/x\0");
        assert_eq!(
            files,
            [
                file(" M", "a b", None),
                file("R ", "new", Some("old")),
                file("??", "dir/x", None),
            ]
        );
    }

    #[test]
    fn a_commit_buffer_reads_back() {
        let files = [
            file(" M", "a b", None),
            file("R ", "new", Some("old")),
            file("??", "odd\nname", None),
            file("??", "x -> y", None),
        ];
        let text = commit_text(None, &files);
        assert!(text.starts_with("\n\n# ---"), "{text}");
        let read = commit(&text);
        assert_eq!(read.message, "");
        assert_eq!(read.files, ["a b", "new", "odd\nname", "x -> y"]);
        assert!(!read.amend && !read.push);

        let text = format!("Subject\n\n# not a comment to us\n{}", text.trim_start())
            .replace("# [x]  M a b", "# [ ]  M a b")
            .replace("Push: no", "Push: yes");
        let read = commit(&text);
        assert_eq!(read.message, "Subject\n\n# not a comment to us");
        assert_eq!(read.files, ["new", "odd\nname", "x -> y"]);
        assert!(read.push && !read.amend);

        // Written again with other files, the message and what was chosen stay.
        let again = commit_text(Some(&text), &[files[0].clone(), file(" D", "gone", None)]);
        let read = commit(&again);
        assert_eq!(read.message, "Subject\n\n# not a comment to us");
        assert_eq!(read.files, ["gone"]);
        assert!(read.push);
    }

    #[test]
    fn odd_names_read_back() {
        for name in [
            "x -> y", " lead", "trail ", "\"q\"", "a\\b\n", "-f", "[x] a", "#",
        ] {
            for from in ["old", "b -> c", "\" -> "] {
                let files = [file("R ", name, Some(from)), file("??", name, None)];
                let read = commit(&commit_text(None, &files));
                assert_eq!(read.files, [name, name], "from {from:?}");
                assert_eq!(read.gone, [from], "to {name:?}");
            }
        }
        let copy = commit(&commit_text(None, &[file("C ", "new", Some("old"))]));
        assert_eq!((copy.files.len(), copy.gone.len()), (1, 0));
    }

    #[test]
    fn another_repository_is_left_out_unless_ticked() {
        let files = [file("??", "inner/", None), file("??", "new", None)];
        let text = commit_text(None, &files);
        assert_eq!(commit(&text).files, ["new"]);
        let text = text.replace("[ ] ?? inner/", "[x] ?? inner/");
        assert_eq!(
            commit(&commit_text(Some(&text), &files)).files,
            ["inner/", "new"]
        );
    }

    #[test]
    fn a_pull_request_reads_back() {
        let one = [("Fix it".to_string(), "Because.\n".to_string())];
        let read = pr(&pr_text(&one, "main"));
        assert_eq!(
            read,
            Pr {
                title: "Fix it".into(),
                body: "Because.".into(),
                draft: false,
                base: "main".into()
            }
        );
        let two = [one[0].clone(), ("More".into(), String::new())];
        let text = pr_text(&two, "dev").replace("Draft: no", "Draft: yes");
        let read = pr(&text);
        assert_eq!(read.body, "- Fix it\n- More");
        assert!(read.draft);
        assert_eq!(pr(&pr_text(&[], "main")).title, "");
    }
}
