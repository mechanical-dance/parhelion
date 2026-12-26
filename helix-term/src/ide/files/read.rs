//! What the tree reads from outside: a folder's entries as they are on disk, which of them Git
//! ignores, and Git's state. Everything here may be slow, so it runs on a thread of its own.

use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
    thread,
};

use crate::ide::git_state::{git, git_command, has_own_filters};

#[derive(Clone, PartialEq, Debug)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub dir: bool,
    /// Git ignores it.
    pub ignored: bool,
}

/// Git's letter for every changed file.
pub type Marks = HashMap<PathBuf, char>;

/// Where version control keeps its own files.
pub const VCS: [&str; 5] = [".git", ".pijul", ".jj", ".hg", ".svn"];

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
            ignored: false,
        }
    }
}

/// Folders first, then by name whatever its case.
pub fn order(entries: &mut [Entry]) {
    entries.sort_by_cached_key(|e| (!e.dir, e.name.to_lowercase(), e.name.clone()));
}

/// Everything in one folder.
pub fn folder(dir: &Path) -> Vec<Entry> {
    let Ok(all) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<_> = all
        .filter_map(Result::ok)
        .map(|e| match e.file_type() {
            // The listing already knows, except where a link leads.
            Ok(kind) if !kind.is_symlink() => Entry::known(e.path(), kind.is_dir()),
            _ => Entry::new(e.path()),
        })
        .collect();
    order(&mut entries);
    entries
}

/// The repository whose rules apply in `dir`. None inside a `.git`, and beyond a link, which Git
/// doesn't follow.
fn repository(dir: &Path) -> Option<&Path> {
    if dir.components().any(|c| c.as_os_str() == ".git") {
        return None;
    }
    let top = dir
        .ancestors()
        .find(|a| a.join(".git").symlink_metadata().is_ok())?;
    let below = dir.ancestors().take_while(|a| *a != top);
    (!below.into_iter().any(Path::is_symlink)).then_some(top)
}

/// Mark what Git ignores in these listings. A folder that is ignored as a whole is not asked
/// about file by file, so a big one stays cheap.
pub fn mark_ignored(listings: &mut [(PathBuf, Vec<Entry>)]) {
    let mut repositories: HashMap<PathBuf, Vec<usize>> = HashMap::new();
    for (i, (dir, _)) in listings.iter().enumerate() {
        if let Some(top) = repository(dir) {
            repositories.entry(top.to_path_buf()).or_default().push(i);
        }
    }
    for (top, at) in repositories {
        let dirs = at.iter().map(|&i| listings[i].0.as_path());
        let whole = ignored(&top, dirs.filter(|dir| *dir != top));
        let asked = at
            .iter()
            .filter(|&&i| !whole.contains(&listings[i].0))
            .flat_map(|&i| &listings[i].1)
            .filter(|e| e.name != ".git")
            .map(|e| e.path.as_path());
        let one_by_one = ignored(&top, asked);
        for i in at {
            let (dir, entries) = &mut listings[i];
            let all = whole.contains(dir);
            for e in entries {
                e.ignored = all || one_by_one.contains(&e.path);
            }
        }
    }
}

/// Which of these paths, all inside the repository at `top`, Git ignores. A file that is tracked
/// is not ignored, whatever the rules say.
fn ignored<'a>(top: &Path, paths: impl Iterator<Item = &'a Path>) -> HashSet<PathBuf> {
    let mut asked = Vec::new();
    for path in paths {
        let Ok(rest) = path.strip_prefix(top) else {
            continue;
        };
        // `./` keeps a name that starts with `:` from meaning something.
        asked.extend_from_slice(b"./");
        asked.extend_from_slice(rest.as_os_str().as_encoded_bytes());
        asked.push(0);
    }
    if asked.is_empty() {
        return HashSet::new();
    }
    let child = git_command(top)
        .args(["check-ignore", "-z", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn();
    let Ok(mut child) = child else {
        return HashSet::new();
    };
    let mut input = child.stdin.take().expect("stdin is piped");
    // Written from the side, as Git answers while it is still being asked.
    let writer = thread::spawn(move || input.write_all(&asked));
    let out = child.wait_with_output();
    let _ = writer.join();
    let Ok(out) = out else {
        return HashSet::new();
    };
    out.stdout
        .split(|&b| b == 0)
        .filter_map(|path| path.strip_prefix(b"./"))
        // SAFETY: these are bytes we passed in from an `OsStr`.
        .map(|path| top.join(unsafe { OsStr::from_encoded_bytes_unchecked(path) }))
        .collect()
}

/// The changed files under `root`. Empty outside a repository. A repository that isn't trusted
/// and brings filters of its own gets no letters, as `git status` would run them.
pub fn marks(root: &Path, trusted: bool) -> Marks {
    if !trusted && has_own_filters(root) {
        return Marks::new();
    }
    let Some(top) = git(root, &["rev-parse", "--show-cdup"]) else {
        return Marks::new();
    };
    // Up from `root`, so paths keep the spelling the tree uses.
    let top: PathBuf = top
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
    git(root, &args).map_or_else(Marks::new, |out| parse(out.as_bytes(), &top))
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
    use std::{fs, process::Command};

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
    fn a_folder_is_read_as_it_is_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        for folder in [".git", "src", "Zed", "target"] {
            fs::create_dir(at(folder)).unwrap();
        }
        for file in ["b.rs", "A.md", ".env", ".gitignore"] {
            fs::write(at(file), "").unwrap();
        }
        std::os::unix::fs::symlink("nowhere", at("broken")).unwrap();
        std::os::unix::fs::symlink("src", at("linked")).unwrap();
        let listed = folder(dir.path());
        let names: Vec<_> = listed.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            [
                ".git",
                "linked",
                "src",
                "target",
                "Zed",
                ".env",
                ".gitignore",
                "A.md",
                "b.rs",
                "broken"
            ]
        );
    }

    #[test]
    fn what_git_ignores_is_marked() {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path().canonicalize().unwrap();
        run(&top, &["init", "-q"]);
        for folder in ["target/deep", "src", "kept"] {
            fs::create_dir_all(top.join(folder)).unwrap();
        }
        for file in [
            "target/deep/x",
            "src/a.log",
            "src/a.rs",
            "kept/forced.log",
            ":(odd).log",
        ] {
            fs::write(top.join(file), "").unwrap();
        }
        fs::write(top.join(".gitignore"), "target/\n*.log\nkept/\n").unwrap();
        run(&top, &["add", "-f", "kept/forced.log"]);
        std::os::unix::fs::symlink("src", top.join("linked")).unwrap();

        let dirs = ["", "src", "target", "target/deep", "kept", "linked", ".git"];
        let mut listings: Vec<_> = dirs
            .iter()
            .map(|d| top.join(d))
            .map(|d| (d.clone(), folder(&d)))
            .collect();
        mark_ignored(&mut listings);
        let mut got: Vec<_> = listings
            .iter()
            .flat_map(|(_, all)| all)
            .filter(|e| e.ignored)
            .map(|e| e.path.strip_prefix(&top).unwrap().to_str().unwrap())
            .collect();
        got.sort();
        assert_eq!(
            got,
            [
                ":(odd).log",
                "src/a.log",
                "target",
                "target/deep",
                "target/deep/x"
            ],
            "a tracked file and its folder are not ignored"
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
