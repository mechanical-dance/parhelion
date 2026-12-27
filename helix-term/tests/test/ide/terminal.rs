//! The Git, Terminal and Chat panels, with small shell scripts in place of the real programs.

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    time::Instant,
};

use helix_term::ide::{Kind as Which, Terminal};

use super::*;

/// Open ph with `script` as the program of one panel.
async fn with_program(kind: Which, script: &str) -> Ph {
    with_app(AppBuilder::new(), kind, script).await
}

async fn with_app(app: AppBuilder, kind: Which, script: &str) -> Ph {
    let mut ph = Ph::new(app, 120, 40).await;
    let panel = Terminal::running(kind, &["/bin/sh", "-c", script]);
    ph.frame().replace(Box::new(panel));
    ph
}

/// A program answers in its own time.
async fn wait_until(ph: &mut Ph, what: &str, mut done: impl FnMut(&mut Ph) -> bool) {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        // A key nothing is bound to: ph comes to rest only after something has happened.
        ph.keys("<F12>").await;
        if done(ph) {
            return;
        }
        assert!(
            Instant::now() < until,
            "waited for {what}:\n{}",
            ph.screen().join("\n")
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn wait_for(ph: &mut Ph, text: &str) {
    wait_until(ph, text, |ph| ph.shows(text)).await;
}

/// Show the next `count` bytes the program is sent, as `od` names them.
fn reads(before: &str, count: usize) -> String {
    format!(
        "printf '{before}'; stty raw -echo; printf ready; \
         dd bs=1 count={count} 2>/dev/null | od -An -c | tr -s ' '; sleep 30"
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn every_key_goes_to_the_program_and_it_runs_on_while_hidden() -> anyhow::Result<()> {
    let mut ph = with_program(Which::Terminal, "echo started $$; exec cat").await;
    ph.keys("<F3>").await;
    wait_for(&mut ph, "started").await;
    let (x, y) = ph.find("started");
    let first = ph.screen()[y as usize].clone();
    assert_eq!(x, 1, "a column of air");
    ph.keys("hello <C-b>v:q<ret>").await;
    wait_for(&mut ph, "hello ^Bv:q").await;
    assert_eq!(ph.focused(), Some("terminal"));
    assert_eq!(ph.editor().tree.views().count(), 1);
    assert_eq!(ph.text().trim_end(), "");

    ph.keys("<F3>").await;
    assert!(!ph.shows("started"), "hidden");
    ph.keys("x<esc><F3>").await;
    assert_eq!(ph.screen()[y as usize], first, "the same program as before");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_panel_closes_when_its_program_ends() -> anyhow::Result<()> {
    let mut ph = with_program(Which::Terminal, "echo one $$; read line").await;
    ph.keys("<F3>").await;
    wait_for(&mut ph, "one ").await;
    let (_, y) = ph.find("one ");
    let first = ph.screen()[y as usize].clone();
    ph.keys("<ret>").await;
    wait_until(&mut ph, "the panel to close", |ph| !ph.shows("F3 Terminal")).await;
    assert_eq!(ph.focused(), None);
    assert!(ph.frame().open_ids().is_empty());
    // Opening it again starts another.
    ph.keys("<F3>").await;
    wait_until(&mut ph, "a new program", |ph| {
        ph.shows("one ") && ph.screen()[y as usize] != first
    })
    .await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_ends_while_hidden_leaves_the_panel_in_front_open() -> anyhow::Result<()> {
    let mut ph = with_program(Which::Terminal, "sleep 0.3").await;
    ph.keys("<F3><F2>").await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    ph.keys("x").await;
    assert_eq!(ph.focused(), Some("git"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn shift_enter_arrives_as_shift_enter() -> anyhow::Result<()> {
    // As omp does, the program asks for the kitty keyboard protocol.
    let mut ph = with_program(Which::Chat, &reads("\\033[>1u", 7)).await;
    ph.keys("<F5>").await;
    wait_for(&mut ph, "ready").await;
    ph.keys("<S-ret>").await;
    wait_for(&mut ph, "033 [ 1 3 ; 2 u").await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn emoji_do_not_shift_the_row() -> anyhow::Result<()> {
    let script = "printf '|👍🏽|🇳🇴|👨‍👩‍👧|x\\n|ab|cd|ef|x\\n'; sleep 30";
    let mut ph = with_program(Which::Terminal, script).await;
    ph.keys("<F3>").await;
    wait_for(&mut ph, "|ab|cd|ef|x").await;
    let (x, y) = ph.find("|ab|");
    let buffer = ph.app.parts().1.buffer();
    let cell = |dx: u16, dy: u16| buffer[(x + dx, y - dy)].symbol.to_string();
    for (at, emoji) in [(1, "👍🏽"), (4, "🇳🇴"), (7, "👨‍👩‍👧")] {
        assert_eq!(cell(at, 1), emoji);
        assert_eq!(cell(at + 2, 1), "|", "{emoji}");
    }
    assert_eq!(cell(10, 1), "x");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_mouse_reaches_a_program_that_asks_for_it() -> anyhow::Result<()> {
    // A press and a release at the third column of the second row are 18 bytes.
    let mut ph = with_program(Which::Terminal, &reads("\\033[?1000h\\033[?1006h", 18)).await;
    ph.keys("<F3>").await;
    wait_for(&mut ph, "ready").await;
    let r = ph.side(Side::Bottom);
    ph.click(LEFT, r.x + 3, r.y + 2).await;
    // od starts a new line after 16 bytes.
    wait_for(&mut ph, "033 [ < 0 ; 3 ; 2 M 033 [ < 0 ; 3 ;").await;
    wait_for(&mut ph, "2 m").await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paste_is_marked_for_a_program_that_asks() -> anyhow::Result<()> {
    let mut ph = with_program(Which::Terminal, &reads("\\033[?2004h", 14)).await;
    ph.keys("<F3>").await;
    wait_for(&mut ph, "ready").await;
    let paste = Event::Paste("hi".into());
    ph.send.send(Ok(paste)).unwrap();
    wait_for(&mut ph, "033 [ 2 0 0 ~ h i 033 [ 2 0 1 ~").await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_wheel_scrolls_back_and_typing_returns() -> anyhow::Result<()> {
    let script = "i=0; while [ $i -lt 100 ]; do echo line$i.; i=$((i+1)); done; exec cat";
    let mut ph = with_program(Which::Terminal, script).await;
    ph.keys("<F3><Cmd-{>").await;
    wait_for(&mut ph, "line99.").await;
    let r = ph.side(Side::Bottom);
    for _ in 0..3 {
        ph.mouse(Kind::ScrollUp, r.x + 4, r.y + 2).await;
    }
    assert!(ph.shows("↑9") && !ph.shows("line99."), "scrolled back");
    assert_eq!(ph.focused(), None, "scrolling leaves focus alone");
    ph.keys("<F3>z").await;
    wait_for(&mut ph, "line99.").await;
    assert!(!ph.shows("↑"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn resizing_the_panel_resizes_the_program() -> anyhow::Result<()> {
    let script = "trap 'stty size' WINCH; stty size; while :; do sleep 0.05; done";
    let mut ph = with_program(Which::Terminal, script).await;
    ph.keys("<F3>").await;
    let size = |ph: &mut Ph| {
        let r = ph.side(Side::Bottom);
        format!("{} {}", r.height - 1, r.width - 2)
    };
    let was = size(&mut ph);
    wait_for(&mut ph, &was).await;
    ph.keys("<C-S-up><C-S-up>").await;
    let now = size(&mut ph);
    assert_ne!(was, now);
    wait_for(&mut ph, &now).await;
    ph.size(90, 30).await;
    let small = size(&mut ph);
    wait_for(&mut ph, &small).await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_bottom_is_tall_enough_for_lazygit_whatever_it_shows() -> anyhow::Result<()> {
    let mut ph = Ph::new(AppBuilder::new(), 120, 40).await;
    ph.keys("<F3>").await;
    assert_eq!(ph.side(Side::Bottom).height, 15, "38 percent");
    ph.keys(&"<C-S-down>".repeat(12)).await;
    assert_eq!(ph.side(Side::Bottom).height, 10, "no lower");
    ph.keys("<F2>").await;
    assert_eq!(ph.side(Side::Bottom).height, 10);
    Ok(())
}

/// Zellij names the key without saying what Shift makes of it.
#[tokio::test(flavor = "multi_thread")]
async fn alt_shift_letters_are_capitals() -> anyhow::Result<()> {
    let app = AppBuilder::new().with_input_text("#[o|]#ne\ntwo\n");
    let mut ph = Ph::new(app, 120, 40).await;
    let modifiers = Modifiers::SHIFT | Modifiers::ALT;
    let key = KeyEvent::new(termina::event::KeyCode::Char('c'), modifiers);
    ph.send.send(Ok(Event::Key(key))).unwrap();
    ph.settle().await;
    // A-C copies the selection to the line above; A-c would change without yanking.
    assert_eq!(ph.text(), "one\ntwo\n");
    assert_eq!(ph.editor().mode(), Mode::Normal);
    Ok(())
}

/// Ask ph something as the chat's tools do.
async fn ask(ph: &mut Ph, socket: &str, request: serde_json::Value) -> (bool, String) {
    let mut stream = UnixStream::connect(socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_millis(20)))
        .unwrap();
    writeln!(stream, "{request}").unwrap();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let until = Instant::now() + Duration::from_secs(10);
    while !line.ends_with('\n') {
        assert!(Instant::now() < until, "no answer to {request}");
        ph.keys("<F12>").await;
        let _ = reader.read_line(&mut line);
    }
    let reply: serde_json::Value = serde_json::from_str(&line).unwrap();
    let text = reply["result"].as_str().unwrap().to_string();
    (reply["ok"].as_bool().unwrap(), text)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_chat_can_see_and_change_the_editor() -> anyhow::Result<()> {
    use serde_json::json;

    let file = temp_file_with_contents("alpha\nbeta\nbeta\n")?;
    let other = temp_file_with_contents("gamma\n")?;
    let path = other.path().display().to_string();
    let told = tempfile::NamedTempFile::new()?;
    let script = format!(
        "echo \"$PH_SOCKET\" > '{}'; exec cat",
        told.path().display()
    );
    let app = AppBuilder::new().with_file(file.path(), None);
    let mut ph = with_app(app, Which::Chat, &script).await;
    ph.keys("<F5>").await;
    let socket = told.path().to_owned();
    wait_until(&mut ph, "the socket", |_| {
        std::fs::read_to_string(&socket).unwrap().ends_with('\n')
    })
    .await;
    let socket = std::fs::read_to_string(&socket)?.trim().to_string();

    let (ok, state) = ask(&mut ph, &socket, json!({"op": "state"})).await;
    assert!(ok && state.contains("cursor: line 1, column 1"), "{state}");
    assert!(
        state.contains("right shown, size 44 columns, has keyboard focus, active tab chat"),
        "{state}"
    );

    let edit = json!({"op": "edit", "args": ["", "beta", "BETA"]});
    let (ok, why) = ask(&mut ph, &socket, edit).await;
    assert!(!ok && why.contains("occurs 2 times"), "{why}");
    let edit = json!({"op": "edit", "args": ["", "alpha", "ALPHA"]});
    let (ok, done) = ask(&mut ph, &socket, edit).await;
    assert!(ok && done.contains("at line 1 (not saved yet)"), "{done}");
    assert!(ph.text().starts_with("ALPHA"));
    assert_eq!(std::fs::read_to_string(file.path())?, "alpha\nbeta\nbeta\n");

    // A file that was not open is changed and saved without taking over the view.
    let edit = json!({"op": "edit", "args": [path, "gamma", "delta", "true"]});
    let (ok, done) = ask(&mut ph, &socket, edit).await;
    assert!(ok, "{done}");
    wait_until(&mut ph, "the save", |_| {
        std::fs::read_to_string(other.path()).unwrap() == "delta\n"
    })
    .await;
    assert!(ph.text().starts_with("ALPHA"), "still on the first file");

    let (ok, read) = ask(&mut ph, &socket, json!({"op": "read", "args": [path]})).await;
    assert!(ok && read.contains("1| delta"), "{read}");
    std::fs::write(other.path(), "epsilon\n")?;
    let reload = json!({"op": "reload", "args": [path]});
    let (ok, done) = ask(&mut ph, &socket, reload).await;
    assert!(ok && done.starts_with("reloaded"), "{done}");
    let open = json!({"op": "open", "args": [path, 1, 3]});
    let (ok, done) = ask(&mut ph, &socket, open).await;
    assert!(ok, "{done}");
    assert_eq!(ph.text(), "epsilon\n");
    assert_eq!(ph.focused(), Some("chat"), "the chat keeps the keys");

    // u undoes what the chat did.
    ph.keys("<Cmd-{><Cmd-[>").await;
    ph.keys("u").await;
    assert!(ph.text().starts_with("alpha"), "{}", ph.text());

    let panel = json!({"op": "panel", "args": ["bottom", "show"]});
    let (ok, done) = ask(&mut ph, &socket, panel).await;
    assert!(ok && done.contains("bottom panel shown"), "{done}");
    let size = json!({"op": "panel", "args": ["bottom", "size", 14]});
    let (ok, done) = ask(&mut ph, &socket, size).await;
    assert!(ok && done.contains("size 14 rows"), "{done}");

    let (ok, why) = ask(&mut ph, &socket, json!({"op": "nonsense"})).await;
    assert!(!ok && why.contains("unknown op"), "{why}");
    let (ok, problems) = ask(&mut ph, &socket, json!({"op": "diagnostics"})).await;
    assert!(ok && problems == "no problems", "{problems}");
    Ok(())
}

// ---------------------------------------------------------------- several terminals

/// Every shell says its process id, then repeats what it is typed.
const SHELLS: &str = "echo pid=$$.; exec cat";

impl Ph {
    /// The title row of the bottom panel.
    fn bottom_title(&mut self) -> String {
        let y = self.side(Side::Bottom).y;
        self.screen()[y as usize].clone()
    }

    /// The names of the terminals in it.
    fn tabs(&mut self) -> String {
        let title = self.bottom_title();
        let tabs = title.split_once('│').map_or("", |(_, tabs)| tabs);
        tabs.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The name of the terminal that is marked: it is bold.
    fn marked(&mut self) -> String {
        let y = self.side(Side::Bottom).y;
        let buffer = self.app.parts().1.buffer();
        let from = (0..buffer.area.width).find(|&x| buffer[(x, y)].symbol.as_str() == "│");
        let bold = helix_view::graphics::Modifier::BOLD;
        let cells = (from.expect("there are tabs")..buffer.area.width).map(|x| &buffer[(x, y)]);
        let name: String = cells
            .filter(|c| c.modifier.contains(bold))
            .map(|c| c.symbol.as_str())
            .collect();
        name.trim().to_string()
    }

    /// Type a command in the editor.
    async fn command(&mut self, line: &str) {
        if self.focused().is_some() {
            self.keys("<Cmd-{>").await;
        }
        while self.focused().is_some() {
            self.keys("<Cmd-{>").await;
        }
        self.keys(&format!(":{line}<ret>")).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn several_terminals_take_turns() -> anyhow::Result<()> {
    let mut ph = with_program(Which::Terminal, SHELLS).await;
    ph.keys("<F3>").await;
    wait_for(&mut ph, "pid=").await;
    let height = ph.side(Side::Bottom).height;
    let alone = ph.bottom_title();
    assert!(!alone.contains('│'), "one terminal has no name: {alone}");

    ph.command("term cat").await;
    assert_eq!(ph.focused(), Some("terminal"), "a new one is focused");
    assert!(ph.tabs().ends_with(" cat"), "{}", ph.bottom_title());
    assert_eq!(ph.marked(), "cat");
    ph.keys("in the second<ret>").await;
    wait_for(&mut ph, "in the second").await;
    assert!(!ph.shows("pid="), "one at a time");

    ph.command("term cat").await;
    assert_eq!(ph.marked(), "cat 2");
    assert_eq!(ph.side(Side::Bottom).height, height, "the same height");

    // Round in both directions.
    ph.command("term-next").await;
    wait_for(&mut ph, "pid=").await;
    let first = ph.marked();
    ph.command("term-next").await;
    assert_eq!(ph.marked(), "cat");
    assert!(ph.shows("in the second"), "it ran on");
    ph.command("term-previous").await;
    assert_eq!(ph.marked(), first);
    ph.command("term-previous").await;
    assert_eq!(ph.marked(), "cat 2");

    // A click on a name switches and focuses.
    ph.keys("<Cmd-{>").await;
    let y = ph.side(Side::Bottom).y;
    let row = ph.bottom_title();
    let x = row[..row.find(" cat ").unwrap()].chars().count() as u16 + 1;
    ph.click(LEFT, x, y).await;
    assert_eq!(ph.marked(), "cat");
    assert_eq!(ph.focused(), Some("terminal"));

    // F3 closes and opens as ever, and shows the one used last.
    ph.keys("<F3>").await;
    assert!(!ph.shows("in the second"));
    ph.keys("<F3>").await;
    assert_eq!(ph.marked(), "cat");
    // Another panel's title row is as it was.
    ph.keys("<F2>").await;
    assert!(!ph.bottom_title().contains('│'), "{}", ph.bottom_title());
    assert_eq!(ph.side(Side::Bottom).height, height);
    ph.keys("<F3>").await;

    // Closing shows the next one, and the focus stays where it was.
    ph.keys("<Cmd-{>").await;
    ph.command("term-close").await;
    assert_eq!(ph.marked(), "cat 2");
    assert_eq!(ph.focused(), None);
    ph.command("term-close").await;
    assert_eq!(ph.bottom_title(), alone, "one again");
    wait_for(&mut ph, "pid=").await;
    ph.command("term-close").await;
    assert!(
        ph.frame().open_ids().is_empty(),
        "and the panel with the last"
    );
    ph.command("term-close").await;
    assert!(ph.shows("No terminal is open"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ended_terminal_gives_way_to_the_next() -> anyhow::Result<()> {
    let mut ph = with_program(Which::Terminal, "echo pid=$$.; read line").await;
    ph.keys("<F3>").await;
    wait_for(&mut ph, "pid=").await;
    ph.command("term-new").await;
    ph.command("term-new").await;
    wait_for(&mut ph, "pid=").await;
    assert!(ph.tabs().split(' ').count() >= 3, "{}", ph.bottom_title());
    let third = ph.marked();

    // Its program ends: the one before it shows, being the last.
    ph.keys("<ret>").await;
    wait_until(&mut ph, "it to go", |ph| {
        !ph.bottom_title().contains(&third)
    })
    .await;
    assert_eq!(ph.focused(), Some("terminal"));
    ph.keys("<ret>").await;
    wait_until(&mut ph, "one to be left", |ph| {
        !ph.bottom_title().contains('│')
    })
    .await;
    ph.keys("<ret>").await;
    wait_until(&mut ph, "the panel to close", |ph| !ph.shows("F3 Terminal")).await;
    assert_eq!(ph.focused(), None);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_command_said_stays_until_it_is_dismissed() -> anyhow::Result<()> {
    let mut ph = Ph::new(AppBuilder::new(), 120, 40).await;
    ph.command("term echo out; echo err <gt>&2").await;
    wait_for(&mut ph, "[exit 0 · enter closes]").await;
    assert!(ph.shows("out") && ph.shows("err"));
    assert!(ph.shows("enter close"), "the bottom line says so");
    ph.keys("x<F3><F3>").await;
    assert!(ph.shows("out"), "typing and hiding leave it");
    // Space and `:` are the editor's here.
    ph.keys(":term-next<ret>").await;
    assert!(ph.shows("out"));
    assert_eq!(ph.focused(), Some("terminal"));
    ph.keys("<ret>").await;
    wait_until(&mut ph, "the panel to close", |ph| !ph.shows("F3 Terminal")).await;

    // The shell gets the line with its quoting. As for `:sh`, `%` starts Helix's expansions.
    ph.command("term echo \"two  spaces\" +%%s $((6*7))").await;
    wait_for(&mut ph, "two  spaces +%s 42").await;
    ph.command("term-close").await;

    ph.command("term exit 3").await;
    wait_for(&mut ph, "[exit 3 · enter closes]").await;
    ph.command("term /no/such/program").await;
    wait_for(&mut ph, "[exit 127 · enter closes]").await;
    assert!(ph.shows("/no/such/program"));
    ph.command("term-close").await;
    ph.command("term-close").await;

    // Nothing to read, and nothing went wrong: it is gone, like a shell that ends.
    ph.command("term true").await;
    wait_until(&mut ph, "it to go", |ph| !ph.shows("F3 Terminal")).await;
    // As after a full-screen program.
    let full = "term printf '\\033[?1049hfull'; sleep 0.2; printf '\\033[?1049l'";
    ph.command(full).await;
    wait_until(&mut ph, "it to go", |ph| !ph.shows("F3 Terminal")).await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_answer_can_be_scrolled() -> anyhow::Result<()> {
    let mut ph = Ph::new(AppBuilder::new(), 120, 40).await;
    ph.command("term i=0; while [ $i -ne 100 ]; do echo line$i.; i=$((i+1)); done")
        .await;
    wait_for(&mut ph, "[exit 0").await;
    assert!(ph.shows("line99."), "all of it arrived");
    ph.keys("<pageup>").await;
    assert!(ph.shows("↑") && !ph.shows("line99."));
    ph.keys("<pagedown>").await;
    assert!(ph.shows("line99."));
    let r = ph.side(Side::Bottom);
    ph.mouse(Kind::ScrollUp, r.x + 4, r.y + 2).await;
    assert!(ph.shows("↑3"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn many_terminals_fit_the_title_row() -> anyhow::Result<()> {
    let mut ph = with_program(Which::Terminal, SHELLS).await;
    for i in 0..15 {
        ph.command(&format!("term cat -u{}", " -u".repeat(i))).await;
    }
    assert_eq!(ph.marked(), "cat 15");
    let title = ph.bottom_title();
    assert!(title.contains('‹') && !title.contains('›'), "{title}");
    assert!(title.contains("F4 Problems"), "{title}");

    // The count at the end goes to the first one left out.
    let y = ph.side(Side::Bottom).y;
    let x = title[..title.find('‹').unwrap()].chars().count() as u16;
    ph.click(LEFT, x, y).await;
    assert!(ph.marked().starts_with("cat"));
    assert_ne!(ph.marked(), "cat 15");
    ph.command("term-next").await;
    ph.command("term-next").await;
    assert!(
        ph.bottom_title().contains('›') || ph.marked() == "cat 15",
        "{}",
        ph.bottom_title()
    );

    // Narrow: which of how many, clickable.
    ph.size(44, 30).await;
    ph.command("term-previous").await;
    ph.command("term-next").await;
    let title = ph.bottom_title();
    let at = title.find("/15 ").expect(&title);
    let x = title[..at].chars().count() as u16;
    let count = |ph: &mut Ph| {
        let title = ph.bottom_title();
        title[..title.find("/15").unwrap()]
            .rsplit(' ')
            .next()
            .unwrap()
            .parse::<u16>()
            .unwrap()
    };
    let was = count(&mut ph);
    let y = ph.side(Side::Bottom).y;
    ph.click(LEFT, x, y).await;
    assert_eq!(count(&mut ph), was % 15 + 1);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn find_action_asks_what_to_run() -> anyhow::Result<()> {
    let mut ph = Ph::new(AppBuilder::new(), 120, 40).await;
    ph.keys("<Cmd-A>").await;
    ph.keys("Run Command in Terminal<ret>").await;
    assert!(ph.shows("Run in a new terminal:"));
    ph.keys("echo asked for<ret>").await;
    wait_for(&mut ph, "[exit 0").await;
    assert_eq!(ph.focused(), Some("terminal"));
    assert!(ph.shows("asked for"));
    // And the others are there under plain names.
    ph.keys("<Cmd-A>").await;
    ph.keys("View: Terminal").await;
    for name in ["New", "Next", "Previous", "Close"] {
        assert!(ph.shows(&format!("View: {name} Terminal")), "{name}");
    }
    Ok(())
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 sends nothing; it only asks whether the process is there.
    unsafe { libc::kill(pid, 0) == 0 }
}

#[tokio::test(flavor = "multi_thread")]
async fn quitting_and_closing_leave_nothing_running() -> anyhow::Result<()> {
    // The second ignores the hangup.
    let script = "test -e \"$0\" && trap '' HUP; touch \"$0\"; sleep 30 & echo job=$!.; \
                  echo pid=$$.; wait";
    let dir = tempfile::tempdir()?;
    let marker = dir.path().join("started");
    let mut ph = Ph::new(AppBuilder::new(), 120, 40).await;
    let marker = marker.to_str().unwrap().to_string();
    let panel = Terminal::running(Which::Terminal, &["/bin/sh", "-c", script, &marker]);
    ph.frame().replace(Box::new(panel));
    let mut all = Vec::new();
    for _ in 0..4 {
        ph.command("term-new").await;
        wait_for(&mut ph, "pid=").await;
        for what in ["job=", "pid="] {
            let (x, y) = ph.find(what);
            let row: String = ph.screen()[y as usize].chars().skip(x as usize).collect();
            let number = &row[what.len()..row.find('.').unwrap()];
            all.push(number.parse::<i32>()?);
        }
    }
    assert!(all.iter().all(|&pid| alive(pid)), "{all:?}");

    // One is closed, the rest go with ph.
    ph.command("term-close").await;
    let closed = all.split_off(6);
    wait_until(&mut ph, "the closed one to end", |_| {
        closed.iter().all(|&pid| !alive(pid))
    })
    .await;
    assert!(all.iter().all(|&pid| alive(pid)), "{all:?}");
    drop(ph);
    let until = Instant::now() + Duration::from_secs(10);
    while all.iter().any(|&pid| alive(pid)) {
        assert!(Instant::now() < until, "still running: {all:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Ok(())
}

/// How often `text` is on the screen.
fn count(ph: &mut Ph, text: &str) -> usize {
    ph.screen()
        .iter()
        .map(|row| row.matches(text).count())
        .sum()
}

#[tokio::test(flavor = "multi_thread")]
async fn zellijs_keys_split_a_terminal() -> anyhow::Result<()> {
    let mut ph = with_program(Which::Terminal, "echo pid=$$.; exec cat").await;
    ph.keys("<F3>").await;
    wait_for(&mut ph, "pid=").await;
    let height = ph.side(Side::Bottom).height;
    let title = ph.bottom_title();

    // To the right, then below that one. The new one has the keys.
    ph.keys("<Cmd-d>").await;
    wait_until(&mut ph, "the second", |ph| count(ph, "pid=") == 2).await;
    ph.keys("right<ret><Cmd-D>").await;
    wait_until(&mut ph, "the third", |ph| count(ph, "pid=") == 3).await;
    assert_eq!(ph.focused(), Some("terminal"));
    assert_eq!(ph.bottom_title(), title, "still one tab");
    assert_eq!(ph.side(Side::Bottom).height, height, "the same height");
    ph.keys("below<ret>").await;
    wait_for(&mut ph, "below").await;
    let (x, y) = ph.find("below");
    let (right_x, right_y) = ph.find("right");
    assert_eq!(x, right_x);
    assert!(y > right_y && x > 50, "{x} {y}");
    let line = ph.screen()[y as usize].chars().nth(x as usize - 2);
    assert_eq!(line, Some('│'));
    assert_eq!(count(&mut ph, "├─"), 1, "{}", ph.screen().join("\n"));

    // Round to the first one; a click goes to another.
    ph.keys("<Cmd-]>left<ret>").await;
    wait_for(&mut ph, "left").await;
    assert_eq!(ph.find("left").0, 1);
    ph.keys("<Cmd-[>again<ret>").await;
    wait_for(&mut ph, "again").await;
    assert_eq!(ph.find("again").0, x);
    ph.click(LEFT, right_x, right_y).await;
    ph.keys("clicked<ret>").await;
    wait_for(&mut ph, "clicked").await;
    let (cx, cy) = ph.find("clicked");
    assert!(cx == right_x && cy < y, "{cx} {cy}");

    // Closing gives the room back.
    ph.keys("<Cmd-w>").await;
    wait_until(&mut ph, "two to be left", |ph| count(ph, "pid=") == 2).await;
    assert!(!ph.shows("├─"));
    ph.keys("<Cmd-w><Cmd-w>").await;
    wait_until(&mut ph, "the panel to close", |ph| !ph.shows("F3 Terminal")).await;
    assert_eq!(ph.focused(), None);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_split_starts_where_the_shell_has_gone() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let there = dir.path().canonicalize()?;
    let name = there.file_name().unwrap().to_str().unwrap().to_string();
    // The first goes there; the second says where it is.
    let script = format!(
        "basename \"$PWD\"; cd '{}'; echo ready; exec cat",
        there.display()
    );
    let mut ph = with_program(Which::Terminal, &script).await;
    ph.keys("<F3>").await;
    wait_for(&mut ph, "ready").await;
    assert!(!ph.shows(&name));
    ph.keys("<Cmd-d>").await;
    wait_for(&mut ph, &name).await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn splits_survive_small_screens_and_other_tabs() -> anyhow::Result<()> {
    let mut ph = with_program(Which::Terminal, "echo pid=$$.; exec cat").await;
    ph.keys("<F3>").await;
    for _ in 0..12 {
        ph.keys("<Cmd-d>").await;
    }
    assert!(ph.shows("A little more room, please"));
    for _ in 0..12 {
        ph.keys("<Cmd-D>").await;
    }
    for (w, h) in [(30, 10), (12, 6), (1, 1), (200, 60), (120, 40)] {
        ph.size(w, h).await;
        ph.keys("<Cmd-]>x").await;
    }
    // A tab of its own, whichever way it is opened, and the splits are there on return.
    assert!(ph.shows("┤") || ph.shows("├") || ph.shows("│"));
    ph.keys("<Cmd-T>").await;
    wait_for(&mut ph, "pid=").await;
    assert_eq!(count(&mut ph, "pid="), 1);
    assert!(ph.tabs().split(' ').count() >= 2);
    ph.keys("<Cmd-w>").await;
    assert!(!ph.bottom_title().contains('│'), "one tab again");
    assert!(count(&mut ph, "pid=") > 1);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lone_terminal_leaves_the_file_keys_alone() -> anyhow::Result<()> {
    let one = temp_file_with_contents("alpha\n")?;
    let two = temp_file_with_contents("gamma\n")?;
    let app = AppBuilder::new().with_file(one.path(), None);
    let mut ph = with_app(app, Which::Terminal, "exec cat").await;
    ph.keys(&format!(":open {}<ret>", two.path().display()))
        .await;
    ph.keys("<F3><Cmd-[>").await;
    assert_eq!(ph.focused(), None);
    assert_eq!(ph.text().trim_end(), "alpha");
    // Closing a terminal closes no file.
    ph.keys("<F3><Cmd-w>").await;
    assert_eq!(ph.editor().documents().count(), 2);
    assert_eq!(ph.focused(), None);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn splits_resize_like_panels() -> anyhow::Result<()> {
    let script = "trap 'echo is $(stty size).' WINCH; echo pid=$$.; while :; do sleep 0.05; done";
    let mut ph = with_program(Which::Terminal, script).await;
    ph.keys("<F3><Cmd-d>").await;
    wait_until(&mut ph, "both", |ph| count(ph, "pid=") == 2).await;
    let r = ph.side(Side::Bottom);
    let line = |ph: &mut Ph| {
        let row = ph.screen()[r.bottom() as usize - 1].clone();
        row.chars().position(|c| c == '│').unwrap() as u16
    };
    let at = line(&mut ph);

    // The line follows the mouse, and the programs hear of it.
    ph.drag((at, r.y + 3), (30, r.y + 5)).await;
    assert_eq!(line(&mut ph), 30);
    wait_for(&mut ph, &format!("is {} 28.", r.height - 1)).await;
    // The keys take the same steps as at the edge of a panel, from either side.
    ph.keys("<C-S-right><C-S-right><C-S-left>").await;
    assert_eq!(line(&mut ph), 32);
    ph.keys("<Cmd-[><C-S-right>").await;
    assert_eq!(line(&mut ph), 34);
    assert_eq!(ph.focused(), Some("terminal"));

    // Up and down move what is above: the panel's edge, or the line to the split above.
    ph.keys("<C-S-up>").await;
    let taller = ph.side(Side::Bottom);
    assert_eq!(taller.height, r.height + 1);
    ph.keys("<Cmd-D>").await;
    wait_until(&mut ph, "the third", |ph| ph.shows("─┤")).await;
    let (_, y) = ph.find("─┤");
    ph.keys("<C-S-up><C-S-up>").await;
    assert_eq!(ph.find("─┤").1, y - 2);
    assert_eq!(ph.side(Side::Bottom), taller, "the panel stays");
    // Pulled out of the panel, it stops while there is something of both.
    ph.drag((5, y - 2), (5, 0)).await;
    assert_eq!(ph.find("─┤").1, taller.y + 1 + 2);
    ph.drag((34, r.bottom() - 1), (0, 0)).await;
    assert_eq!(line(&mut ph), 10);
    Ok(())
}

/// A review waiting for a key takes every key, and y answers it.
#[tokio::test(flavor = "multi_thread")]
async fn a_review_waits_for_a_key_and_y_answers_it() -> anyhow::Result<()> {
    use serde_json::json;

    let file = temp_file_with_contents("alpha\n")?;
    let told = tempfile::NamedTempFile::new()?;
    let script = format!("echo \"$PH_SOCKET\" > '{}'; exec cat", told.path().display());
    let app = AppBuilder::new().with_file(file.path(), None);
    let mut ph = with_app(app, Which::Chat, &script).await;
    ph.keys("<F5>").await;
    let socket = told.path().to_owned();
    wait_until(&mut ph, "the socket", |_| {
        std::fs::read_to_string(&socket).unwrap().ends_with('\n')
    })
    .await;
    let socket = std::fs::read_to_string(&socket)?.trim().to_string();

    let stream = UnixStream::connect(&socket)?;
    let mut writer = stream.try_clone()?;
    writeln!(writer, "{}", json!({"op": "review", "args": ["main.rs", "- alpha\n+ BETA", "0"]}))?;
    drop(writer);

    wait_until(&mut ph, "the overlay", |ph| ph.shows("omp wants to edit main.rs")).await;
    // A key that is not y or n is swallowed.
    ph.keys("x").await;
    assert!(ph.shows("omp wants to edit main.rs"), "still waiting");
    ph.keys("y").await;
    wait_until(&mut ph, "the answer", |ph| !ph.shows("omp wants to edit main.rs")).await;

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

