//! What the title row calls a terminal: the folder of a shell, the start of a command.

use std::path::Path;

use crate::ide::paint::{cut, width};

/// The most columns a name takes.
const LONGEST: u16 = 16;

pub fn of(command: Option<&str>, dir: &Path) -> String {
    let name = match command {
        Some(line) => command_name(line),
        None if helix_stdx::path::home_dir().is_ok_and(|home| home == dir) => "~".into(),
        None => dir
            .file_name()
            .map_or_else(|| "/".into(), |n| n.to_string_lossy().into_owned()),
    };
    cut(&name, LONGEST).into_owned()
}

/// The program, without its path, and its first word if that is short: `cargo test`, `htop`.
fn command_name(line: &str) -> String {
    // `FOO=1 program` is about the program.
    let mut words = line.split_whitespace().skip_while(|w| w.contains('='));
    let Some(program) = words.next() else {
        return line.trim().into();
    };
    let program = program
        .rsplit('/')
        .find(|p| !p.is_empty())
        .unwrap_or(program);
    // `make;` and `ls|wc` are over after the first word.
    let ends = [';', '|', '&'];
    let first = program.split(ends).next().unwrap_or(program);
    match words.next() {
        Some(word)
            if first == program
                && word.starts_with(char::is_alphanumeric)
                && word
                    .chars()
                    .all(|c| c.is_alphanumeric() || "-_.:".contains(c))
                && width(program) + 1 + width(word) <= LONGEST =>
        {
            format!("{program} {word}")
        }
        _ => first.into(),
    }
}

/// `name`, or with a number if there is one like it already.
pub fn free(name: String, taken: impl Fn(&str) -> bool) -> String {
    if !taken(&name) {
        return name;
    }
    (2..)
        .map(|n| format!("{name} {n}"))
        .find(|numbered| !taken(numbered))
        .expect("there is always another number")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_short_and_say_what_runs() {
        let command = |line| of(Some(line), Path::new("/"));
        assert_eq!(command("htop"), "htop");
        assert_eq!(command("cargo test --workspace"), "cargo test");
        assert_eq!(command("RUST_LOG=1 /usr/bin/env ls"), "env ls");
        assert_eq!(command("tail -f x.log"), "tail");
        assert_eq!(command("echo one; exec cat"), "echo");
        assert_eq!(command("make; ls"), "make");
        assert_eq!(command("python3 ./scripts/run.py"), "python3");
        assert_eq!(command("a-very-long-program-name x"), "a-very-long-pro…");
        assert_eq!(of(None, Path::new("/tmp/project")), "project");
        assert_eq!(of(None, Path::new("/")), "/");
    }

    #[test]
    fn like_names_are_numbered() {
        let taken = ["ph", "ph 2"];
        let free = |name: &str| free(name.into(), |n| taken.contains(&n));
        assert_eq!(free("ph"), "ph 3");
        assert_eq!(free("src"), "src");
    }
}
