//! The one panel type. A panel draws its inside and answers keys and clicks. Opening, focus,
//! closing, resizing, title rows and remembering belong to the frame and are the same for all.

use std::path::Path;

use helix_core::Position;
use helix_view::{
    graphics::{CursorKind, Rect},
    input::{KeyEvent, MouseEvent},
    Editor,
};

use super::{files::Files, menu::Item, paint::Paint, problems::Problems};
use crate::{
    compositor::{Component, Context},
    key,
};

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
    /// Put this over everything, such as a prompt. If it takes the editor somewhere, focus
    /// goes there too.
    Open(Box<dyn Component>),
}

pub trait Panel {
    /// Used to open and remember it.
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    /// The key in its title row that opens it.
    fn key(&self) -> &'static str;
    fn side(&self) -> Side;

    /// A quiet word after the name, such as a count.
    fn note(&self) -> Option<String> {
        None
    }

    /// Before every frame, shown or not: what the title row says may depend on the editor.
    fn update(&mut self, _editor: &Editor) {}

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

    /// The keys have been quiet for a moment: a good time for a panel on screen to look at the
    /// outside world. Must not block.
    fn idle(&mut self, _cx: &mut Context) {}

    /// The project's folder, when it isn't to be found from the working directory.
    fn set_root(&mut self, _root: &Path) {}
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
        Box::new(Files::default()),
        hold("git", "Git", "F2", Side::Bottom),
        hold("terminal", "Terminal", "F3", Side::Bottom),
        Box::<Problems>::default(),
        hold("chat", "Chat", "F5", Side::Right),
    ]
}
