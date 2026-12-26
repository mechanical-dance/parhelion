//! Running git and gh. Only ever called from a thread of its own.

use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// What a program said.
pub struct Out {
    pub ok: bool,
    /// What it wrote to standard output.
    pub out: String,
    /// Both, for showing when something went wrong.
    pub all: String,
}

/// Run a program in `dir`. It has no terminal, so nothing can stop to ask for a password on top
/// of the screen: it fails instead, and says so.
pub fn run(program: &str, dir: &Path, args: &[&str], input: Option<&[u8]>) -> io::Result<Out> {
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        // A merge takes git's own message.
        .env("GIT_EDITOR", "true")
        .env("GIT_MERGE_AUTOEDIT", "no")
        .env("GIT_PAGER", "cat")
        // What went wrong is recognized by git's English words.
        .env("LC_MESSAGES", "C")
        .env("GH_PROMPT_DISABLED", "1")
        .env("NO_COLOR", "1")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: setsid is async-signal-safe and touches no memory.
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    let mut child = command.spawn()?;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        // A program that doesn't read it all has its own reason.
        let _ = stdin.write_all(input);
    }
    let done = child.wait_with_output()?;
    let out = String::from_utf8_lossy(&done.stdout).into_owned();
    let mut all = String::from_utf8_lossy(&done.stderr).into_owned();
    all.push_str(&out);
    Ok(Out {
        ok: done.status.success(),
        out,
        all,
    })
}

pub fn git(dir: &Path, args: &[&str]) -> io::Result<Out> {
    git_with(dir, args, None)
}

fn git_with(dir: &Path, args: &[&str], input: Option<&[u8]>) -> io::Result<Out> {
    let mut full = vec!["-c", "core.quotePath=false", "--literal-pathspecs"];
    full.extend_from_slice(args);
    run("git", dir, &full, input)
}

/// Git with these files. There may be more of them than fit on a command line.
pub fn git_on(dir: &Path, args: &[&str], files: &[&str]) -> io::Result<Out> {
    let mut full = args.to_vec();
    full.extend(["--pathspec-from-file=-", "--pathspec-file-nul"]);
    git_with(dir, &full, Some(files.join("\0").as_bytes()))
}

/// One line of git's answer, if it gave one.
pub fn line(dir: &Path, args: &[&str]) -> Option<String> {
    let out = git(dir, args).ok().filter(|o| o.ok)?;
    let line = out.out.lines().next()?.trim();
    (!line.is_empty()).then(|| line.to_string())
}

/// A repository: where its files are, and its git directory.
#[derive(Clone, Debug)]
pub struct Repo {
    pub root: PathBuf,
    pub git: PathBuf,
}

impl Repo {
    pub fn around(dir: &Path) -> Result<Self, String> {
        let out = git(
            dir,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--show-toplevel",
                "--absolute-git-dir",
            ],
        )
        .map_err(|err| format!("Git could not be run: {err}"))?;
        let mut lines = out.out.lines();
        match (out.ok, lines.next(), lines.next()) {
            (true, Some(root), Some(git)) => Ok(Self {
                root: root.into(),
                git: git.into(),
            }),
            _ => Err("Not in a git repository".into()),
        }
    }

    /// The branch that is checked out.
    pub fn branch(&self) -> Option<String> {
        line(&self.root, &["symbolic-ref", "--short", "-q", "HEAD"])
    }
}
