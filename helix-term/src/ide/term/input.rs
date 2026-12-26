//! Keys, clicks and pasted text, written the way a terminal sends them to its program.

use alacritty_terminal::term::TermMode;
use helix_view::{
    input::{KeyEvent, MouseButton, MouseEvent, MouseEventKind},
    keyboard::{KeyCode, KeyModifiers},
};

/// The modifier number of xterm and the kitty keyboard protocol.
fn modifiers(m: KeyModifiers) -> u8 {
    1 + m.contains(KeyModifiers::SHIFT) as u8
        + 2 * m.contains(KeyModifiers::ALT) as u8
        + 4 * m.contains(KeyModifiers::CONTROL) as u8
}

/// What a control chord sends on a terminal without the kitty protocol.
fn control(c: char) -> Option<u8> {
    Some(match c.to_ascii_lowercase() {
        c @ 'a'..='z' => c as u8 - b'a' + 1,
        ' ' | '@' | '2' => 0,
        '[' | '3' => 0x1b,
        '\\' | '4' => 0x1c,
        ']' | '5' => 0x1d,
        '^' | '6' => 0x1e,
        '_' | '/' | '7' => 0x1f,
        '?' | '8' => 0x7f,
        _ => return None,
    })
}

/// The bytes for a key, in the way the program asked for it. `None` if it has none.
pub fn key(key: KeyEvent, mode: TermMode) -> Option<Vec<u8>> {
    let m = key.modifiers;
    let n = modifiers(m);
    let alt = m.contains(KeyModifiers::ALT);
    let ctrl = m.contains(KeyModifiers::CONTROL);
    let shift = m.contains(KeyModifiers::SHIFT);
    // The kitty keyboard protocol: every key that the old codes cannot tell apart.
    let every = mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC);
    let kitty = every || mode.contains(TermMode::DISAMBIGUATE_ESC_CODES);
    let u = |code: u32, n: u8| {
        Some(match n {
            1 => format!("\x1b[{code}u").into_bytes(),
            _ => format!("\x1b[{code};{n}u").into_bytes(),
        })
    };
    let prefixed = |bytes: &[u8]| {
        let mut out = if alt { vec![0x1b] } else { Vec::new() };
        out.extend_from_slice(bytes);
        Some(out)
    };
    // Arrows, Home, End and F-keys end in a letter; the rest of the block in a tilde.
    let letter = |letter: char| {
        Some(match n {
            1 if mode.contains(TermMode::APP_CURSOR) => format!("\x1bO{letter}").into_bytes(),
            1 => format!("\x1b[{letter}").into_bytes(),
            _ => format!("\x1b[1;{n}{letter}").into_bytes(),
        })
    };
    let tilde = |number: u8| {
        Some(match n {
            1 => format!("\x1b[{number}~").into_bytes(),
            _ => format!("\x1b[{number};{n}~").into_bytes(),
        })
    };
    match key.code {
        KeyCode::Char(c) => {
            // ph has folded Shift into the capital letter.
            let capital = c.is_uppercase() && (ctrl || alt);
            if every || kitty && (ctrl || alt) {
                let n = n + (capital && !shift) as u8;
                return u(c.to_lowercase().next().unwrap_or(c) as u32, n);
            }
            if ctrl {
                if let Some(byte) = control(c) {
                    return prefixed(&[byte]);
                }
            }
            prefixed(c.encode_utf8(&mut [0; 4]).as_bytes())
        }
        KeyCode::Enter if every || kitty && n > 1 => u(13, n),
        KeyCode::Tab if every || kitty && n > 1 => u(9, n),
        KeyCode::Backspace if every || kitty && n > 1 => u(127, n),
        KeyCode::Esc if kitty => u(27, n),
        KeyCode::Enter => prefixed(b"\r"),
        KeyCode::Tab if shift => prefixed(b"\x1b[Z"),
        KeyCode::Tab => prefixed(b"\t"),
        KeyCode::Backspace => prefixed(if ctrl { b"\x08" } else { b"\x7f" }),
        KeyCode::Esc => prefixed(b"\x1b"),
        KeyCode::Up => letter('A'),
        KeyCode::Down => letter('B'),
        KeyCode::Right => letter('C'),
        KeyCode::Left => letter('D'),
        KeyCode::Home => letter('H'),
        KeyCode::End => letter('F'),
        KeyCode::Insert => tilde(2),
        KeyCode::Delete => tilde(3),
        KeyCode::PageUp => tilde(5),
        KeyCode::PageDown => tilde(6),
        _ => None,
    }
}

/// The bytes for a mouse event at this cell of the program's screen, if it asked to hear of it.
pub fn mouse(event: &MouseEvent, column: u16, row: u16, mode: TermMode) -> Option<Vec<u8>> {
    let drags = mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION);
    if !mode.intersects(TermMode::MOUSE_MODE) {
        return None;
    }
    let button = |b: MouseButton| match b {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
    };
    let (code, released) = match event.kind {
        MouseEventKind::Down(b) => (button(b), false),
        MouseEventKind::Up(b) => (button(b), true),
        MouseEventKind::Drag(b) if drags => (32 + button(b), false),
        MouseEventKind::Moved if mode.contains(TermMode::MOUSE_MOTION) => (35, false),
        MouseEventKind::ScrollUp => (64, false),
        MouseEventKind::ScrollDown => (65, false),
        MouseEventKind::ScrollLeft => (66, false),
        MouseEventKind::ScrollRight => (67, false),
        _ => return None,
    };
    let m = event.modifiers;
    let code = code
        + 4 * m.contains(KeyModifiers::SHIFT) as u32
        + 8 * m.contains(KeyModifiers::ALT) as u32
        + 16 * m.contains(KeyModifiers::CONTROL) as u32;
    if mode.contains(TermMode::SGR_MOUSE) {
        let end = if released { 'm' } else { 'M' };
        return Some(format!("\x1b[<{code};{};{}{end}", column + 1, row + 1).into_bytes());
    }
    // The old form has one byte for each number, and no say in which button was let go.
    let code = if released { code & !3 | 3 } else { code };
    let byte = |n: u32| (32 + n).min(255) as u8;
    let mut out = b"\x1b[M".to_vec();
    out.extend([byte(code), byte(column as u32 + 1), byte(row as u32 + 1)]);
    Some(out)
}

/// Pasted text. A program that knows about pasting is told where it starts and ends.
pub fn paste(text: &str, mode: TermMode) -> Vec<u8> {
    if mode.contains(TermMode::BRACKETED_PASTE) {
        // The text must not be able to end the paste early and type the rest.
        let text = text.replace('\x1b', "");
        format!("\x1b[200~{text}\x1b[201~").into_bytes()
    } else {
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(name: &str, mode: TermMode) -> String {
        let bytes = key(name.parse().unwrap(), mode).unwrap_or_default();
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn keys_as_every_terminal_sends_them() {
        let none = TermMode::NONE;
        for (name, want) in [
            ("a", "a"),
            ("A", "A"),
            ("å", "å"),
            ("space", " "),
            ("ret", "\r"),
            ("S-ret", "\r"),
            ("A-ret", "\x1b\r"),
            ("tab", "\t"),
            ("S-tab", "\x1b[Z"),
            ("esc", "\x1b"),
            ("backspace", "\x7f"),
            ("A-backspace", "\x1b\x7f"),
            ("C-c", "\x03"),
            ("C-space", "\0"),
            ("C-/", "\x1f"),
            ("A-b", "\x1bb"),
            ("C-A-x", "\x1b\x18"),
            ("up", "\x1b[A"),
            ("C-left", "\x1b[1;5D"),
            ("A-S-up", "\x1b[1;4A"),
            ("home", "\x1b[H"),
            ("del", "\x1b[3~"),
            ("pageup", "\x1b[5~"),
        ] {
            assert_eq!(sent(name, none), want, "{name}");
        }
        assert_eq!(sent("up", TermMode::APP_CURSOR), "\x1bOA");
    }

    #[test]
    fn keys_for_a_program_that_wants_them_told_apart() {
        let kitty = TermMode::DISAMBIGUATE_ESC_CODES;
        for (name, want) in [
            ("a", "a"),
            ("A", "A"),
            ("ret", "\r"),
            ("S-ret", "\x1b[13;2u"),
            ("A-ret", "\x1b[13;3u"),
            ("C-ret", "\x1b[13;5u"),
            ("S-tab", "\x1b[9;2u"),
            ("esc", "\x1b[27u"),
            ("C-c", "\x1b[99;5u"),
            ("A-b", "\x1b[98;3u"),
            ("C-A", "\x1b[97;6u"),
            ("backspace", "\x7f"),
            ("C-backspace", "\x1b[127;5u"),
            ("up", "\x1b[A"),
        ] {
            assert_eq!(sent(name, kitty), want, "{name}");
        }
        let every = TermMode::REPORT_ALL_KEYS_AS_ESC;
        assert_eq!(sent("a", every), "\x1b[97u");
        assert_eq!(sent("ret", every), "\x1b[13u");
    }

    fn at(kind: MouseEventKind) -> MouseEvent {
        MouseEvent {
            kind,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn the_mouse_is_only_reported_when_asked_for() {
        let left = MouseButton::Left;
        let say = |kind, mode| {
            mouse(&at(kind), 4, 2, mode).map(|b| String::from_utf8_lossy(&b).into_owned())
        };
        assert_eq!(say(MouseEventKind::Down(left), TermMode::SGR_MOUSE), None);
        let clicks = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(
            say(MouseEventKind::Down(left), clicks).unwrap(),
            "\x1b[<0;5;3M"
        );
        assert_eq!(
            say(MouseEventKind::Up(MouseButton::Right), clicks).unwrap(),
            "\x1b[<2;5;3m"
        );
        assert_eq!(say(MouseEventKind::Drag(left), clicks), None);
        assert_eq!(say(MouseEventKind::Moved, clicks), None);
        assert_eq!(
            say(MouseEventKind::ScrollDown, clicks).unwrap(),
            "\x1b[<65;5;3M"
        );
        let drags = TermMode::MOUSE_DRAG | TermMode::SGR_MOUSE;
        assert_eq!(
            say(MouseEventKind::Drag(left), drags).unwrap(),
            "\x1b[<32;5;3M"
        );
        assert_eq!(
            say(MouseEventKind::Down(left), TermMode::MOUSE_REPORT_CLICK).unwrap(),
            "\x1b[M %#"
        );
    }

    #[test]
    fn a_paste_cannot_end_itself() {
        let marked = paste("a\n\x1b[201~b", TermMode::BRACKETED_PASTE);
        assert_eq!(marked, b"\x1b[200~a\n[201~b\x1b[201~");
        assert_eq!(paste("a\r\nb\nc", TermMode::NONE), b"a\rb\rc");
    }
}
