//! The chat's way into the editor: the socket that `ph-tools.ts` talks to.

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
};

use serde_json::{json, Value};

use super::*;

/// Ask ph something as the chat's tools do.
fn send(socket: &str, request: &Value) -> UnixStream {
    let mut stream = UnixStream::connect(socket).unwrap();
    let wait = Some(Duration::from_millis(20));
    stream.set_read_timeout(wait).unwrap();
    writeln!(stream, "{request}").unwrap();
    stream
}

async fn answer(ph: &mut Ph, stream: UnixStream) -> (bool, String) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let start = Instant::now();
    while !line.ends_with('\n') {
        assert!(start.elapsed() < Duration::from_secs(20), "no answer");
        ph.keys("<F12>").await;
        let _ = reader.read_line(&mut line);
    }
    let reply: Value = serde_json::from_str(&line).unwrap();
    let text = reply["result"].as_str().unwrap().to_string();
    (reply["ok"].as_bool().unwrap(), text)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_chat_reads_edits_and_asks_first() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let (one, two) = (dir.path().join("one.txt"), dir.path().join("two.txt"));
    fs::write(&one, "alpha\nbeta\nbeta\n")?;
    fs::write(&two, "gamma\n")?;
    let told = dir.path().join("socket");
    let mut ph = Ph::new(AppBuilder::new().with_file(&one, None), 120, 40).await;
    let program = format!("echo \"$PH_SOCKET\" > '{}'; exec cat", told.display());
    ph.run(Which::Chat, &program);
    ph.keys("<F5>").await;
    ph.until("the socket", |_| {
        fs::read_to_string(&told).is_ok_and(|s| s.ends_with('\n'))
    })
    .await;
    let socket = fs::read_to_string(&told)?.trim().to_string();
    let path = two.display().to_string();

    // It sees the editor, changes what is open, and changes and saves what isn't. The keys and
    // the view stay where they are.
    for (request, ok, says) in [
        (json!({"op": "state"}), true, "cursor: line 1, column 1"),
        (
            json!({"op": "edit", "args": ["", "beta", "BETA"]}),
            false,
            "occurs 2 times",
        ),
        (
            json!({"op": "edit", "args": ["", "alpha", "ALPHA"]}),
            true,
            "not saved yet",
        ),
        (
            json!({"op": "edit", "args": [path, "gamma", "delta", "true"]}),
            true,
            "",
        ),
        (json!({"op": "read", "args": [path]}), true, "1| delta"),
        (json!({"op": "diagnostics"}), true, "no problems"),
        (
            json!({"op": "panel", "args": ["bottom", "show"]}),
            true,
            "bottom panel shown",
        ),
        (json!({"op": "nonsense"}), false, "unknown op"),
    ] {
        let reply = answer(&mut ph, send(&socket, &request)).await;
        assert!(
            reply.0 == ok && reply.1.contains(says),
            "{request}: {reply:?}"
        );
    }
    ph.until("the save", |_| {
        fs::read_to_string(&two).unwrap() == "delta\n"
    })
    .await;
    assert!(ph.text().starts_with("ALPHA"), "{}", ph.text());
    assert!(fs::read_to_string(&one)?.starts_with("alpha"));
    assert_eq!(ph.focused(), Some("chat"));

    // An edit to be looked at takes every key until it is answered, in this ph and no other.
    let review = json!({"op": "review", "args": ["main.rs", "- alpha\n+ BETA", "0"]});
    let overlay = "omp wants to edit main.rs";
    // A second one in this runtime, which is fine for typing.
    let mut other = Ph::new(AppBuilder::new(), 80, 20).await;
    for (key, reply) in [("y", "approved"), ("n", "rejected")] {
        let stream = send(&socket, &review);
        ph.see(overlay).await;
        ph.keys("x").await;
        assert!(ph.shows(overlay), "still waiting");
        let second = answer(&mut ph, send(&socket, &review)).await;
        assert!(!second.0 && second.1.contains("already waiting"));
        other.keys("iy<esc>").await;
        assert!(other.text().starts_with('y') && !other.shows(overlay));
        ph.keys(key).await;
        assert!(!ph.shows(overlay));
        assert_eq!(answer(&mut ph, stream).await, (true, reply.into()));
    }

    // u undoes what the chat did.
    while ph.focused().is_some() {
        ph.keys("<Cmd-{>").await;
    }
    ph.keys("u").await;
    assert!(ph.text().starts_with("alpha"), "{}", ph.text());
    Ok(())
}
