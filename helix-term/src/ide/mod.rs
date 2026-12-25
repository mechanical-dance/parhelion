//! Parhelion's own layer: panels around Helix's splits, and the look.
//!
//! `EditorView` owns one [`Frame`]. It asks the frame first about every event ([`events`]), lets it
//! take its share of the screen ([`frame`]) and then draw around the splits ([`draw`]). A new panel
//! implements [`Panel`] and takes its placeholder's place in [`panel::all`]. Changes to Helix's own
//! files are marked `// ph:`.

pub mod commands;
pub mod config;
mod draw;
mod events;
mod frame;
mod keymenu;
pub mod look;
pub mod menu;
pub mod paint;
pub mod panel;
pub mod state;
pub mod themes;

pub use frame::{Areas, Frame, Hit};
pub use panel::{Panel, Reply, Side};

use helix_view::{info::Info, Editor};
use tui::buffer::Buffer as Surface;

use crate::{keymap::KeyTrie, ui::EditorView};

impl EditorView {
    /// Draw the menu of keys that can follow the ones typed so far.
    pub(crate) fn draw_key_menu(&mut self, info: &Info, surface: &mut Surface, editor: &Editor) {
        let map = self.keymaps.map();
        let map = &map[&editor.mode()];
        let node = match self.keymaps.sticky() {
            Some(node) => Some(KeyTrie::Node(node.clone())),
            None if self.keymaps.pending().is_empty() => None,
            None => Some(map.clone()),
        };
        let node = node
            .as_ref()
            .and_then(|t| t.search(self.keymaps.pending())?.node());
        let columns = match node {
            Some(node) => keymenu::columns(node, &info.title, &map.reverse_map()),
            None => keymenu::plain(info),
        };
        let look = look::Look::of(&editor.theme);
        self.frame
            .draw_keys(&mut paint::Paint::new(surface, look), columns);
    }
}
