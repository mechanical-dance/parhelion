//! The one panel type. A panel draws its inside and answers keys and clicks. Opening, focus,
//! closing, resizing, title rows and remembering belong to the frame and are the same for all.

use helix_core::Position;
use helix_view::{
    graphics::{CursorKind, Rect},
    input::{KeyEvent, MouseEvent},
    Editor,
};

use super::{
    menu::Item,
    paint::Paint,
    problems::Problems,
    term::{Kind, Terminal},
    Frame,
};
use crate::{compositor::Context, key};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Right,
    Bottom,
}

impl Side {
    pub const ALL: [Side; 3] = [Side::Left, Side::Right, Side::Bottom];
}

/// What a panel made of a key or a click.
pub enum Reply {
    Done,
    /// Not mine. Space then opens the space menu; any other key does nothing.
    Pass,
    /// Put the focus back in the editor.
    Editor,
    /// Open a context menu at this cell.
    Menu(u16, u16, Vec<Item>),
}

/// What a panel asks of the frame.
pub enum Request {
    /// What it showed is over: close it.
    Close,
    /// Do something that takes the whole frame and the editor.
    Run(Job),
}

pub type Job = Box<dyn FnOnce(&mut Frame, &mut Context)>;

pub trait Panel {
    /// Used to open and remember it.
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    /// The key in its title row that opens it.
    fn key(&self) -> &'static str;
    fn side(&self) -> Side;

    /// The fewest rows a bottom panel can work in, its title row included. It is shown that tall
    /// even when its side is set smaller, screen permitting.
    fn least_height(&self) -> u16 {
        0
    }

    /// A quiet word after the name, such as a count.
    fn note(&self) -> Option<String> {
        None
    }

    /// Before every frame, shown or not: what the title row says may depend on the editor.
    fn update(&mut self, _editor: &Editor) {}

    /// Before every frame, shown or not. A panel whose own threads have news asks for a redraw
    /// and hands it over here.
    fn request(&mut self) -> Option<Request> {
        None
    }

    /// True for a panel that can change files or the repository, such as one with a program in
    /// it. Everyone is told to look again when the focus leaves it.
    fn changes_files(&self) -> bool {
        false
    }

    /// One of the typed commands that belongs to this panel.
    fn command(&mut self, _name: &str, _editor: &mut Editor) {}

    /// A file was just saved here, or ph has focus again and files may have changed elsewhere.
    fn files_changed(&mut self, _saved: bool) {}

    /// Draw the inside. The frame has already drawn the title row and the background.
    fn draw(&mut self, area: Rect, focused: bool, paint: &mut Paint, cx: &mut Context);

    /// A key while focused. F-keys, Cmd keys and Ctrl+Shift+arrows never get here.
    fn key_event(&mut self, key: KeyEvent, cx: &mut Context) -> Reply;

    /// A click, drag, scroll or move that began inside. A click has already focused the panel.
    fn mouse_event(&mut self, _event: &MouseEvent, _area: Rect, _cx: &mut Context) -> Reply {
        Reply::Pass
    }

    fn paste(&mut self, _text: &str, _cx: &mut Context) {}

    /// Where the text cursor goes while focused.
    fn cursor(&self, _area: Rect) -> (Option<Position>, CursorKind) {
        (None, CursorKind::Hidden)
    }

    /// What its keys do, for the bottom line. The frame adds how to close it.
    fn hints(&self) -> &'static str;

    /// What a right-click on this cell offers.
    fn menu(&mut self, _x: u16, _y: u16, _area: Rect, _cx: &mut Context) -> Vec<Item> {
        Vec::new()
    }

    /// Do one of its own menu items.
    fn act(&mut self, _name: &'static str, _cx: &mut Context) -> Reply {
        Reply::Done
    }
}

/// Holds a panel's place until its part is built.
struct Placeholder {
    id: &'static str,
    name: &'static str,
    key: &'static str,
    side: Side,
}

impl Panel for Placeholder {
    fn id(&self) -> &'static str {
        self.id
    }
    fn name(&self) -> &'static str {
        self.name
    }
    fn key(&self) -> &'static str {
        self.key
    }
    fn side(&self) -> Side {
        self.side
    }
    fn draw(&mut self, _: Rect, _: bool, _: &mut Paint, _: &mut Context) {}
    fn key_event(&mut self, key: KeyEvent, _: &mut Context) -> Reply {
        match key {
            key!(Esc) => Reply::Editor,
            _ => Reply::Pass,
        }
    }
    fn hints(&self) -> &'static str {
        "esc back  ⌘⇧[ ] move on"
    }
}

/// Every panel, in the order of their keys.
pub fn all() -> Vec<Box<dyn Panel>> {
    let hold = |id, name, key, side| -> Box<dyn Panel> {
        Box::new(Placeholder {
            id,
            name,
            key,
            side,
        })
    };
    vec![
        hold("files", "Files", "F1", Side::Left),
        Box::new(Terminal::new(Kind::Git)),
        Box::new(Terminal::new(Kind::Terminal)),
        Box::<Problems>::default(),
        Box::new(Terminal::new(Kind::Chat)),
    ]
}
