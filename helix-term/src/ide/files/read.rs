//! What the tree reads from outside: a folder's entries, under the file picker's ignore rules, and
//! Git's state. Everything here may be slow, so it runs on a thread of its own.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use helix_view::editor::FilePickerConfig;

#[derive(Clone, PartialEq, Debug)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub dir: bool,
}

/// Git's letter for every changed file.
pub type Marks = HashMap<PathBuf, char>;

const VCS: [&str; 5] = [".git", ".pijul", ".jj", ".hg", ".svn"];

impl Entry {
    pub fn new(path: PathBuf) -> Self {
        let dir = path.is_dir();
        Self::known(path, dir)
    }

    fn known(path: PathBuf, dir: bool) -> Self {
        let name = path.file_name().unwrap_or_default();
        Self {
            name: name.to_string_lossy().into_owned(),
            dir,
            path,
        }
    }
}

/// Folders first, then by name whatever its case.
pub fn order(entries: &mut [Entry]) {
    entries.sort_by_cached_key(|e| (!e.dir, e.name.to_lowercase(), e.name.clone()));
}

/// The entries of one folder that the file picker would not leave out.
pub fn folder(dir: &Path, config: &FilePickerConfig) -> Vec<Entry> {
    let walk = ignore::WalkBuilder::new(dir)
        .hidden(config.hidden)
        .parents(config.parents)
        .ignore(config.ignore)
        .follow_links(config.follow_symlinks)
        .git_ignore(config.git_ignore)
        .git_global(config.git_global)
        .git_exclude(config.git_exclude)
        .add_custom_ignore_filename(helix_loader::config_dir().join("ignore"))
        .add_custom_ignore_filename(".helix/ignore")
        .max_depth(Some(1))
        .filter_entry(|e| !VCS.iter().any(|name| e.file_name() == *name))
        .build();
    let mut entries: Vec<_> = walk
        .filter_map(Result::ok)
        .filter(|e| e.depth() > 0)
        .map(|e| match e.file_type() {
            // The walk already knows, except where a link leads.
            Some(kind) if !kind.is_symlink() => {
                let dir = kind.is_dir();
                Entry::known(e.into_path(), dir)
            }
            _ => Entry::new(e.into_path()),
        })
        .collect();
    order(&mut entries);
    entries
}

/// `git`, unable to run what a repository's own config names, and without taking its locks.
fn git(dir: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let output = Command::new("git")
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output.status.success().then_some(output.stdout)
}

/// The changed files under `root`. Empty outside a repository. A repository that isn't trusted
/// and brings filters of its own gets no letters, as `git status` would run them.
pub fn marks(root: &Path, trusted: bool) -> Marks {
    let filters = [
        "config",
        "--local",
        "--includes",
        "--get-regexp",
        "^filter\\.",
    ];
    if !trusted && git(root, &filters).is_some() {
        return Marks::new();
    }
    let Some(top) = git(root, &["rev-parse", "--show-cdup"]) else {
        return Marks::new();
    };
    // Up from `root`, so paths keep the spelling the tree uses.
    let up = String::from_utf8_lossy(&top);
    let top: PathBuf = up
        .trim()
        .split('/')
        .filter(|part| !part.is_empty())
        .fold(root.to_path_buf(), |dir, _| {
            dir.parent().unwrap_or(&dir).to_path_buf()
        });
    let args = [
        "status",
        "--porcelain=v1",
        "-z",
        "--untracked-files=all",
        "--ignore-submodules=all",
        "--",
        ".",
    ];
    git(root, &args).map_or_else(Marks::new, |out| parse(&out, &top))
}

/// Read `git status --porcelain=v1 -z`.
fn parse(out: &[u8], top: &Path) -> Marks {
    let mut marks = Marks::new();
    let mut fields = out.split(|&b| b == 0);
    while let Some(field) = fields.next() {
        let [x, y, b' ', path @ ..] = field else {
            continue;
        };
        let mark = match (x, y) {
            (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D') => 'U',
            (b'?', _) | (b'A', _) | (_, b'A') => 'A',
            (b'R', _) | (_, b'R') => 'R',
            (b'C', _) => 'A',
            _ => 'M',
        };
        // A rename or copy is followed by where it came from.
        if matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C') {
            fields.next();
        }
        marks.insert(top.join(String::from_utf8_lossy(path).as_ref()), mark);
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn status_letters() {
        let out = b" M a\0?? new dir/b\0R  to\0from\0A  c\0UU d\0 D e\0MM f\0";
        let got = parse(out, Path::new("/r"));
        for (path, mark) in [
            ("a", 'M'),
            ("new dir/b", 'A'),
            ("to", 'R'),
            ("c", 'A'),
            ("d", 'U'),
            ("e", 'M'),
            ("f", 'M'),
        ] {
            assert_eq!(got.get(&Path::new("/r").join(path)), Some(&mark), "{path}");
        }
        assert_eq!(got.len(), 7);
    }

    #[test]
    fn a_folder_is_read_like_the_file_picker_reads_it() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        for folder in [".git", "src", "Zed", "target"] {
            fs::create_dir(at(folder)).unwrap();
        }
        for file in ["b.rs", "A.md", ".env", "pack.zip", "target/x", "debug.log"] {
            fs::write(at(file), "").unwrap();
        }
        fs::write(at(".gitignore"), "target/\n*.log\n").unwrap();
        let names = |config: &FilePickerConfig| -> Vec<String> {
            folder(dir.path(), config)
                .into_iter()
                .map(|e| e.name)
                .collect()
        };
        let mut config = FilePickerConfig::default();
        assert_eq!(names(&config), ["src", "Zed", "A.md", "b.rs", "pack.zip"]);
        config.hidden = false;
        config.git_ignore = false;
        assert_eq!(
            names(&config),
            [
                "src",
                "target",
                "Zed",
                ".env",
                ".gitignore",
                "A.md",
                "b.rs",
                "debug.log",
                "pack.zip"
            ]
        );
    }

    fn run(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    }

    #[test]
    fn a_repositorys_changes_from_its_root_or_below() {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path().canonicalize().unwrap();
        run(&top, &["init", "-q"]);
        fs::create_dir(top.join("sub")).unwrap();
        fs::write(top.join("sub/kept"), "1").unwrap();
        fs::write(top.join("outside"), "1").unwrap();
        run(&top, &["add", "."]);
        run(&top, &["commit", "-qm", "one"]);
        fs::write(top.join("sub/kept"), "2").unwrap();
        fs::write(top.join("sub/new"), "").unwrap();
        fs::write(top.join("outside"), "2").unwrap();
        run(&top, &["add", "outside"]);

        let all = marks(&top, true);
        assert_eq!(all.get(&top.join("outside")), Some(&'M'), "staged counts");
        assert_eq!(all.len(), 3);
        let below = marks(&top.join("sub"), true);
        assert_eq!(below.get(&top.join("sub/kept")), Some(&'M'));
        assert_eq!(below.get(&top.join("sub/new")), Some(&'A'));
        assert_eq!(below.len(), 2);

        // A filter from the repository's own config would be run by `git status`.
        run(&top, &["config", "filter.x.clean", "false"]);
        assert!(marks(&top, false).is_empty());
        assert!(!marks(&top, true).is_empty());

        let none = tempfile::tempdir().unwrap();
        assert!(marks(none.path(), true).is_empty());
    }
}
