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
async fn the_git_panel_is_tall_enough_for_lazygit() -> anyhow::Result<()> {
    let mut ph = Ph::new(AppBuilder::new(), 120, 40).await;
    ph.keys("<F3>").await;
    let shell = ph.side(Side::Bottom).height;
    ph.keys("<F2>").await;
    assert_eq!(ph.side(Side::Bottom).height, 15, "38 percent");
    ph.keys(&"<C-S-down>".repeat(12)).await;
    assert_eq!(ph.side(Side::Bottom).height, 10, "no lower");
    ph.keys("<F3>").await;
    assert_eq!(
        ph.side(Side::Bottom).height,
        shell,
        "the others keep their size"
    );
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
        "echo \"$HELIX_IDE_SOCKET\" > '{}'; exec cat",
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
