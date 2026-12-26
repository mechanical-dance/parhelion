//! Keys from outside the terminal. Many terminals keep Cmd keys for themselves, so Hammerspoon
//! (`contrib/hammerspoon`) catches them and hands them to ph: in Zellij by writing into ph's pane,
//! anywhere else through a socket. A flag file says which ph has focus, and in which app.

use std::{
    fs,
    path::{Path, PathBuf},
};

use helix_view::input::KeyEvent;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

use super::state::Flag;

/// The flag that is up while ph's window has focus.
const FOCUS: &str = "focus";
/// The folder of the sockets.
const KEYS: &str = "keys";

#[derive(Default)]
pub struct Inbox {
    keys: Option<UnboundedReceiver<KeyEvent>>,
    socket: Option<PathBuf>,
    focus: Option<Flag>,
}

impl Inbox {
    /// Start listening. Does nothing in Zellij, and where macOS didn't say which app this is.
    pub fn open() -> Self {
        #[cfg(unix)]
        if let Some(name) = outside_zellij() {
            let dir = super::state::shared_dir();
            sweep(&dir);
            let socket = dir.join(KEYS).join(format!("{name}.sock"));
            match listen(&socket) {
                Ok(keys) => {
                    let mut inbox = Self {
                        keys: Some(keys),
                        socket: Some(socket),
                        focus: None,
                    };
                    // tmux tells about focus only when it is set up to, so wait to hear from it.
                    inbox.focus(std::env::var_os("TMUX").is_none());
                    return inbox;
                }
                Err(err) => log::warn!("no keys from Hammerspoon: {err}"),
            }
        }
        Self::default()
    }

    /// The window got focus or lost it.
    pub fn focus(&mut self, focused: bool) {
        if self.socket.is_some() && focused != self.focus.is_some() {
            self.focus = focused.then(|| Flag::raise(FOCUS)).flatten();
        }
    }

    /// The next key; waits forever when there is no socket.
    pub async fn next(&mut self) -> Option<KeyEvent> {
        match &mut self.keys {
            Some(keys) => keys.recv().await,
            None => std::future::pending().await,
        }
    }
}

impl Drop for Inbox {
    fn drop(&mut self) {
        if let Some(socket) = &self.socket {
            let _ = fs::remove_file(socket);
        }
    }
}

#[cfg(unix)]
fn outside_zellij() -> Option<String> {
    if std::env::var_os("ZELLIJ_PANE_ID").is_some() {
        return None;
    }
    super::state::place()
}

/// Only this user can reach the folder, since what comes in is typed into the editor.
#[cfg(unix)]
fn listen(socket: &Path) -> std::io::Result<UnboundedReceiver<KeyEvent>> {
    use std::os::unix::{fs::PermissionsExt, net::UnixListener};

    let dir = socket.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    let _ = fs::remove_file(socket);
    let listener = UnixListener::bind(socket)?;
    let (send, keys) = unbounded_channel();
    std::thread::Builder::new()
        .name("ph-keys".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                if !receive(stream, &send) {
                    break;
                }
            }
        })?;
    Ok(keys)
}

/// One key per line, written as in the config: `Cmd-S`. False when ph no longer listens.
#[cfg(unix)]
fn receive(stream: std::os::unix::net::UnixStream, send: &UnboundedSender<KeyEvent>) -> bool {
    use std::io::{BufRead, BufReader, Read};

    let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(500)));
    for line in BufReader::new(stream.take(256)).lines() {
        let Ok(line) = line else { break };
        match line.trim().parse() {
            Ok(key) => {
                if send.send(key).is_err() {
                    return false;
                }
            }
            Err(err) => log::warn!("not a key from Hammerspoon: {line:?}: {err}"),
        }
    }
    true
}

/// Remove what a ph that crashed left behind, or its terminal would go on losing keys.
#[cfg(unix)]
fn sweep(dir: &Path) {
    let Ok(sockets) = fs::read_dir(dir.join(KEYS)) else {
        return;
    };
    for socket in sockets.flatten().map(|entry| entry.path()) {
        if std::os::unix::net::UnixStream::connect(&socket).is_ok() {
            continue;
        }
        let _ = fs::remove_file(&socket);
        if let Some(name) = socket.file_stem() {
            for flag in super::state::FLAGS.iter().chain([&FOCUS]) {
                let _ = fs::remove_file(dir.join(flag).join(name));
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{io::Write, os::unix::net::UnixStream};

    #[tokio::test]
    async fn keys_arrive_in_order_and_nonsense_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("keys/app.1.sock");
        let mut keys = listen(&socket).unwrap();
        let mut stream = UnixStream::connect(&socket).unwrap();
        stream.write_all(b"Cmd-S\nnot a key\nCmd-K\n").unwrap();
        drop(stream);
        assert_eq!(keys.recv().await, Some("Cmd-S".parse().unwrap()));
        assert_eq!(keys.recv().await, Some("Cmd-K".parse().unwrap()));
    }

    #[test]
    fn what_a_crash_left_is_swept() {
        let dir = tempfile::tempdir().unwrap();
        let _keys = listen(&dir.path().join("keys/app.1.sock")).unwrap();
        fs::write(dir.path().join("keys/app.2.sock"), "").unwrap();
        fs::create_dir(dir.path().join(FOCUS)).unwrap();
        for name in ["app.1", "app.2"] {
            fs::write(dir.path().join(FOCUS).join(name), "").unwrap();
        }
        sweep(dir.path());
        assert!(dir.path().join("keys/app.1.sock").exists());
        assert!(dir.path().join(FOCUS).join("app.1").exists());
        assert!(!dir.path().join("keys/app.2.sock").exists());
        assert!(!dir.path().join(FOCUS).join("app.2").exists());
    }
}
