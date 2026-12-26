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

/// A name that would not fit on one line is written with escapes, in quotes.
fn written(path: &str) -> String {
    if !path.chars().any(char::is_control) && !path.starts_with('"') && !path.contains(" -> ") {
        return path.into();
    }
    let escaped = path
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t");
    format!("\"{escaped}\"")
}

fn read(path: &str) -> String {
    let Some(inside) = path.strip_prefix('"').and_then(|p| p.strip_suffix('"')) else {
        return path.into();
    };
    let mut chars = inside.chars();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            other => out.extend(other),
        }
    }
    out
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
}

/// The name in `# [x] XY name`, and whether it is ticked.
fn entry(line: &str) -> Option<(bool, String)> {
    let line = line.trim_start_matches(['#', ' ']);
    let ticked = match line.get(..4)? {
        "[x] " | "[X] " => true,
        "[ ] " | "[] " => false,
        _ => return None,
    };
    let rest = &line[4..];
    let (state, name) = (rest.get(..2)?, rest.get(3..)?);
    let name = match name.split_once(" -> ") {
        Some((_, to)) if state.contains(['R', 'C']) => to,
        _ => name,
    };
    Some((ticked, read(name)))
}

pub fn commit(text: &str) -> Commit {
    let (above, below) = split(text, SCISSORS);
    let files = below.lines().filter_map(entry);
    Commit {
        message: above.trim().into(),
        amend: yes(option(below, "Amend")),
        push: yes(option(below, "Push")),
        files: files.filter_map(|(on, path)| on.then_some(path)).collect(),
    }
}

/// The commit buffer for these files. What was written and chosen in `before` is kept.
pub fn commit_text(before: Option<&str>, files: &[File]) -> String {
    let (above, below) = before.map_or(("", ""), |text| split(text, SCISSORS));
    let off: HashSet<String> = below
        .lines()
        .filter_map(entry)
        .filter_map(|(on, path)| (!on).then_some(path))
        .collect();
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
        let tick = if off.contains(&file.path) { ' ' } else { 'x' };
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
