//! The tutorial: `runtime/tutor` with what is installed filled in, and a small project of its own
//! to practise on, so nobody has to make one.

use std::{
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// The files of the practice project, in `runtime/tutor-project`.
const FILES: [&str; 4] = [".gitignore", "README.md", "menu.py", "orders.py"];

fn home() -> PathBuf {
    helix_loader::cache_dir().join("tutor")
}

fn practice_dir() -> PathBuf {
    home().join("cafe")
}

/// The practice project as new: its files, in a Git repository with one commit.
pub fn practice() -> io::Result<PathBuf> {
    let dir = practice_dir();
    match std::fs::remove_dir_all(&dir) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
        _ => {}
    }
    std::fs::create_dir_all(&dir)?;
    for name in FILES {
        let from = helix_loader::runtime_file(Path::new("tutor-project").join(name));
        std::fs::copy(from, dir.join(name))?;
    }
    // Without Git it is still a project to edit.
    if git(&dir, &["init", "-q"]) {
        // The commit lesson has to work for someone who has not set Git up, and the user's own
        // signing and hooks have no business here.
        for (key, value) in [("user.name", "You"), ("user.email", "you@example.com")] {
            if !git(&dir, &["config", key]) {
                git(&dir, &["config", key, value]);
            }
        }
        git(&dir, &["config", "commit.gpgsign", "false"]);
        git(&dir, &["config", "core.hooksPath", ".git/hooks"]);
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-qm", "The first receipts"]);
    }
    Ok(dir)
}

fn git(dir: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .is_ok_and(|out| out.status.success())
}

/// Write the tutorial out, filled in for this machine, and say where.
pub fn write() -> io::Result<PathBuf> {
    let text = std::fs::read_to_string(helix_loader::runtime_file(Path::new("tutor")))?;
    // `:tutor` opens the text alone, over the user's own project.
    let here = std::env::current_dir().and_then(|dir| dir.canonicalize());
    let practising = here.ok() == practice_dir().canonicalize().ok();
    let project = if practising {
        " ph --tutor made a small project for you to work on, a cafe's\n \
         receipts, and you are in it. Break what you like: every start\n \
         makes it new."
    } else {
        " You opened this inside your own project. The lessons change a\n \
         practice project: type :qa and Enter, then run ph --tutor."
    };
    let text = text
        .replace("{{setup}}", &setup())
        .replace("{{project}}", project);
    std::fs::create_dir_all(home())?;
    let path = home().join("tutorial");
    std::fs::write(&path, text)?;
    Ok(path)
}

/// What the lessons need, each ticked or with how to get it.
fn setup() -> String {
    let which = |name| helix_stdx::env::which(name).is_ok();
    // The folder Parhelion was installed from, where `make` runs.
    let source = helix_loader::runtime_file(Path::new("tutor"))
        .canonicalize()
        .ok()
        .and_then(|tutor| Some(tutor.parent()?.parent()?.to_path_buf()))
        .filter(|dir| dir.join("Makefile").is_file());
    let make = |target: &str| match &source {
        Some(dir) => format!(
            "cd {} && make {target}",
            helix_stdx::path::get_relative_path(dir).display()
        ),
        None => format!("make {target}, in Parhelion's folder"),
    };

    let mut checks = vec![
        (
            omp(),
            "omp",
            "the AI Chat (F5)",
            vec![make("panels"), "or see https://omp.sh".into()],
        ),
        (
            which("lazygit"),
            "lazygit",
            "the Git panel (F2)",
            vec![make("panels")],
        ),
        (which("git"), "git", "commits and the log", vec![]),
        (
            which("python3"),
            "python3",
            "running the receipt",
            vec!["see https://www.python.org/downloads/".into()],
        ),
        (
            which("ty") && which("ruff"),
            "ty, ruff",
            "problems in Python",
            vec![make("tools")],
        ),
    ];
    if cfg!(target_os = "macos") {
        checks.push((
            hammerspoon(),
            "Hammerspoon",
            "the Mac keys",
            vec![
                make("keys"),
                "then allow it in System Settings, under".into(),
                "Privacy & Security > Accessibility. Until then,".into(),
                "hold fn for F1 to F5. Your terminal keeps most".into(),
                "of the Cmd keys.".into(),
            ],
        ));
    }

    let mut lines: Vec<String> = Vec::new();
    for (found, name, what, how) in &checks {
        let mark = if *found { "✓" } else { "✗" };
        let missing = if *found { "" } else { "  (missing)" };
        lines.push(format!("   {mark} {name:<13}{what}{missing}"));
        if !found {
            lines.extend(how.iter().map(|line| format!("                  {line}")));
        }
    }
    lines.push(String::new());
    lines.push(if checks.iter().all(|check| check.0) {
        " Everything is here.".into()
    } else {
        " Install what is missing, then start the tutorial again.".into()
    });
    lines.join("\n")
}

/// The chat starts omp from a login shell, so look for it there.
fn omp() -> bool {
    let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into());
    Command::new(shell)
        .args(["-lc", "command -v omp"])
        .stdin(Stdio::null())
        .output()
        .is_ok_and(|out| out.status.success())
}

/// Whether Hammerspoon is there and loads Parhelion's keys, as `contrib/hammerspoon/setup.sh` sees it.
fn hammerspoon() -> bool {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return false;
    };
    let app = "Applications/Hammerspoon.app";
    if !Path::new("/").join(app).is_dir() && !home.join(app).is_dir() {
        return false;
    }
    let moved = Command::new("defaults")
        .args(["read", "org.hammerspoon.Hammerspoon", "MJConfigFile"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| PathBuf::from(String::from_utf8_lossy(&out.stdout).trim_end()));
    let init = match moved {
        Some(path) => match path.strip_prefix("~") {
            Ok(rest) => home.join(rest),
            Err(_) => path,
        },
        None => home.join(".hammerspoon/init.lua"),
    };
    std::fs::read_to_string(init).is_ok_and(|text| text.contains("contrib/hammerspoon/init.lua"))
}
