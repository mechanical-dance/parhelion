//! The Terminal panel, with small shell scripts in place of the user's shell.

use super::*;

impl Ph {
    /// Type a command in the editor.
    async fn command(&mut self, line: &str) {
        while self.focused().is_some() {
            self.keys("<Cmd-{>").await;
        }
        self.keys(&format!(":{line}<ret>")).await;
    }

    /// The title row of the bottom panel.
    fn title(&mut self) -> String {
        let y = self.side(Side::Bottom).y;
        self.screen()[y as usize].clone()
    }
}

#[test]
fn a_program_gets_keys_mouse_pastes_and_its_size() {
    alone(one_that_asks_for_everything());
    alone(one_that_asks_for_nothing());
}

/// It asks for the kitty keyboard, marked pastes and the mouse, and shows the bytes it is sent.
async fn one_that_asks_for_everything() {
    let mut ph = Ph::new(AppBuilder::new(), 120, 40).await;
    ph.run(
        Which::Terminal,
        "printf '\\033[>1u\\033[?2004h\\033[?1000h\\033[?1006h'; stty raw -echo; printf ready; \
         dd bs=1 count=39 2>/dev/null | od -An -c | tr -s ' '; sleep 30",
    );
    ph.keys("<F3>").await;
    ph.see("ready").await;
    ph.keys("<S-ret>").await;
    ph.send.send(Ok(Event::Paste("hi".into()))).unwrap();
    ph.settle("a paste").await;
    let r = ph.side(Side::Bottom);
    ph.click(LEFT, r.x + 3, r.y + 2).await;
    // Sixteen bytes to a line: Shift+Enter, the paste, the press and the release.
    ph.see("033 [ 1 3 ; 2 u 033 [ 2 0 0 ~ h i 033").await;
    ph.see("[ 2 0 1 ~ 033 [ < 0 ; 3 ; 2 M 033 [").await;
    ph.see("< 0 ; 3 ; 2 m").await;
}

/// It repeats what is typed, and says when its size changes.
async fn one_that_asks_for_nothing() {
    let mut ph = Ph::new(AppBuilder::new(), 120, 40).await;
    ph.run(
        Which::Terminal,
        "trap 'echo is $(stty size).' WINCH; i=0; while [ $i -lt 100 ]; do echo line$i.; \
         i=$((i+1)); done; echo started $$; while :; do sleep 0.05; done",
    );
    ph.keys("<F3>").await;
    ph.see("started").await;
    let started = ph.row("started");
    ph.keys("hello <C-b>v:q").await;
    ph.see("hello ^Bv:q").await;
    assert_eq!(ph.focused(), Some("terminal"));
    assert_eq!(ph.editor().tree.views().count(), 1);
    assert_eq!(ph.text().trim_end(), "");
    // It runs on while it is hidden.
    ph.keys("<F3>").await;
    assert!(!ph.shows("started"));
    ph.keys("<F3>").await;
    assert_eq!(ph.row("started"), started);
    // The wheel goes back, and typing returns.
    let r = ph.side(Side::Bottom);
    ph.mouse(Kind::ScrollUp, r.x + 4, r.y + 2).await;
    assert!(ph.shows("↑3") && !ph.shows("started"));
    ph.keys("z").await;
    ph.see("started").await;
    assert!(!ph.shows("↑3"));
    for size in [None, Some((90, 30))] {
        match size {
            None => ph.keys("<C-S-up><C-S-up>").await,
            Some((w, h)) => ph.size(w, h).await,
        }
        let r = ph.side(Side::Bottom);
        ph.see(&format!("is {} {}.", r.height - 1, r.width - 2))
            .await;
    }
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 sends nothing; it only asks whether the process is there.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// The numbers after `job=` and `pid=` on the screen.
fn processes(ph: &mut Ph) -> Vec<i32> {
    let screen = ph.screen().join("\n");
    let mut found = vec![];
    for what in ["job=", "pid="] {
        for (at, _) in screen.match_indices(what) {
            let digits = screen[at + 4..].split('.').next().unwrap();
            found.push(digits.parse().unwrap());
        }
    }
    found
}

#[test]
fn terminals_split_take_turns_and_leave_nothing_running() -> anyhow::Result<()> {
    alone(split_and_closed())?;
    // A shell that ends closes its panel.
    alone(async {
        let mut ph = Ph::new(AppBuilder::new(), 120, 40).await;
        ph.run(Which::Terminal, "echo one; read line");
        ph.keys("<F3>").await;
        ph.see("one").await;
        ph.keys("<ret>").await;
        ph.gone("F3 Terminal").await;
        assert_eq!(ph.focused(), None);
    });
    Ok(())
}

async fn split_and_closed() -> anyhow::Result<()> {
    let there = tempfile::tempdir()?;
    let there = there.path().canonicalize()?;
    let name = there.file_name().unwrap().to_str().unwrap().to_owned();
    // Each says where it starts, goes elsewhere, and has a job that ignores the hangup.
    let shell = format!(
        "echo \"at=$(basename \"$PWD\").\"; cd '{}'; trap '' HUP; sleep 60 & echo job=$!.; \
         echo pid=$$.; exec cat",
        there.display()
    );
    let mut ph = Ph::new(AppBuilder::new(), 120, 40).await;
    ph.run(Which::Terminal, &shell);
    ph.keys("<F3>").await;
    ph.see("pid=").await;
    assert!(!ph.shows(&name));

    // To the right, where the first has gone, then below that one. The new one has the keys.
    ph.keys("<Cmd-d>").await;
    ph.until("the second", |ph| ph.count("pid=") == 2).await;
    assert!(ph.shows(&format!("at={name}.")));
    ph.keys("right<ret><Cmd-D>").await;
    ph.until("the third", |ph| ph.count("pid=") == 3).await;
    ph.keys("below<ret>").await;
    ph.see("below").await;
    let (right, below) = (ph.find("right"), ph.find("below"));
    assert!(
        right.0 == below.0 && right.1 < below.1,
        "{right:?} {below:?}"
    );
    // Round to the first one; a click goes to another.
    ph.keys("<Cmd-]>left<ret>").await;
    ph.see("left").await;
    assert_eq!(ph.find("left").0, 1);
    ph.click(LEFT, right.0, right.1).await;
    ph.keys("clicked<ret>").await;
    ph.see("clicked").await;
    assert_eq!(ph.find("clicked").0, right.0);
    // The line between them follows the mouse.
    let r = ph.side(Side::Bottom);
    ph.drag((right.0 - 2, r.bottom() - 2), (30, r.bottom() - 2))
        .await;
    assert_eq!(ph.find("below").0, 32);
    let split = processes(&mut ph);
    assert_eq!(split.len(), 6, "{split:?}");

    // Another one is a tab. What a command said stays until it is dismissed.
    ph.command("term echo out; exit 3").await;
    ph.see("[exit 3 · enter closes]").await;
    assert!(ph.shows("out") && !ph.shows("pid="), "one at a time");
    assert_eq!(ph.focused(), Some("terminal"));
    ph.command("term cat").await;
    ph.keys("in the last<ret>").await;
    ph.see("in the last").await;
    ph.command("term-next").await;
    assert_eq!(ph.count("pid="), 3, "the splits are as they were");
    let title = ph.title();
    let x = title[..title.rfind(" cat ").unwrap()].chars().count() as u16;
    let y = ph.side(Side::Bottom).y;
    ph.click(LEFT, x + 1, y).await;
    assert!(ph.shows("in the last"));

    // Closed one by one, the last of them takes the panel along. No file is closed with it.
    ph.keys("<Cmd-w>").await;
    ph.gone("in the last").await;
    if !ph.shows("pid=") {
        ph.command("term-next").await;
    }
    while ph.focused() != Some("terminal") {
        ph.keys("<Cmd-}>").await;
    }
    ph.keys("<Cmd-w>").await;
    ph.until("two to be left", |ph| ph.count("pid=") == 2).await;
    let left = processes(&mut ph);
    let closed: Vec<i32> = split
        .iter()
        .copied()
        .filter(|pid| !left.contains(pid))
        .collect();
    assert_eq!(closed.len(), 2);
    ph.until("it to end", |_| !closed.iter().any(|&pid| alive(pid)))
        .await;
    assert!(left.iter().all(|&pid| alive(pid)), "{left:?}");

    // The rest go with ph.
    drop(ph);
    let start = Instant::now();
    while left.iter().any(|&pid| alive(pid)) {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "still running: {left:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Ok(())
}


/// A review waiting for a key takes every key, and y answers it.
#[tokio::test(flavor = "multi_thread")]
async fn a_review_waits_for_a_key_and_y_answers_it() -> anyhow::Result<()> {
    use serde_json::json;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;

    let file = temp_file_with_contents("alpha\n")?;
    let told = tempfile::NamedTempFile::new()?;
    let script = format!("echo \"$PH_SOCKET\" > '{}'; exec cat", told.path().display());
    let app = AppBuilder::new().with_file(file.path(), None);
    let mut ph = Ph::new(app, 120, 40).await;
    ph.run(Which::Chat, &script);
    ph.keys("<F5>").await;
    let socket = told.path().to_owned();
    ph.until("the socket", |_| std::fs::read_to_string(&socket).unwrap().ends_with('\n'))
        .await;
    let socket = std::fs::read_to_string(&socket)?.trim().to_string();

    let stream = UnixStream::connect(&socket)?;
    let mut writer = stream.try_clone()?;
    writeln!(writer, "{}", json!({"op": "review", "args": ["main.rs", "- alpha\n+ BETA", "0"]}))?;
    drop(writer);

    ph.until("the overlay", |ph| ph.shows("omp wants to edit main.rs")).await;
    // A key that is not y or n is swallowed.
    ph.keys("x").await;
    assert!(ph.shows("omp wants to edit main.rs"), "still waiting");
    ph.keys("y").await;
    ph.gone("omp wants to edit main.rs").await;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let until = Instant::now() + Duration::from_secs(10);
    while !line.ends_with('\n') {
        assert!(Instant::now() < until, "no answer to the review");
        let _ = reader.read_line(&mut line);
    }
    let reply: serde_json::Value = serde_json::from_str(&line)?;
    assert_eq!(reply["result"], "approved", "{reply}");
    Ok(())
}
