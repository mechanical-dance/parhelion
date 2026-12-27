//! Drawing the frame: title rows, the lines between the panels with the halo moving along them,
//! and the hint line. Helix draws its splits and their status lines itself.

use std::time::Instant;

use helix_view::{
    document::{Mode, SCRATCH_BUFFER_NAME},
    graphics::{Modifier, Rect},
    Editor,
};
use tui::buffer::Buffer as Surface;

use super::{
    frame::{Frame, Hit},
    look::{dress, Look},
    paint::*,
    panel::Side,
};
use crate::compositor::Context;

impl Frame {
    /// Before Helix draws: settle the layout and return the area for its splits.
    pub fn begin(&mut self, screen: Rect, cx: &mut Context) -> Rect {
        dress(&mut cx.editor.theme, self.terminal);
        // A command started from a panel took the editor somewhere, so go there too.
        if self.left(cx.editor) {
            self.set_focus(None);
        }
        self.set_screen(screen);
        let menu = cx.editor.autoinfo.is_some();
        self.menu_since = menu.then(|| self.menu_since.unwrap_or_else(Instant::now));
        if self.tick() {
            helix_event::request_redraw();
        }
        self.settle_sizes();
        self.note(cx.editor);
        self.watch_git(cx.editor);
        self.attend(cx);
        self.areas().splits
    }

    /// After Helix has drawn its splits: everything around them.
    pub fn draw(&mut self, surface: &mut Surface, cx: &mut Context) {
        let look = Look::of(&cx.editor.theme);
        let mut p = Paint::new(surface, look);
        self.hits.clear();
        if self.focus().is_some() {
            rest(&mut p, cx.editor);
        }
        self.draw_preview(&mut p, cx.editor);
        self.draw_files(&mut p, cx.editor);
        for side in Side::ALL {
            self.draw_panel(side, &mut p, cx);
        }
        self.draw_lines(&mut p);
        // Helix's messages take the hint's place.
        let hint = match cx.editor.status_msg {
            Some(_) => String::new(),
            None => self.hint(cx.editor),
        };
        p.hint(&hint);
        if let Some(review) = &self.review {
            self.draw_review(&mut p, &review.path, &review.diff);
        }
    }

    /// The review overlay: what omp wants to change, and the keys to accept or reject it.
    fn draw_review(&self, p: &mut Paint, path: &str, diff: &str) {
        let look = p.look;
        let screen = self.screen();
        let width = (screen.width.saturating_sub(4)).min(72);
        let height = 12u16.min(screen.height.saturating_sub(2));
        let x = screen.x + 2;
        let y = screen.y + screen.height.saturating_sub(height) - 1;
        let box_ = Rect::new(x, y, width, height);
        p.fill(box_, mix(look.base, look.soft, 0.06));
        p.outline(box_, look.accent);
        let mut row = y + 1;
        let title = if path.is_empty() { "omp wants to edit".to_string() } else { format!("omp wants to edit {path}") };
        p.put(x + 2, row, box_.right() - 1, &title, text(look.accent, true));
        row += 1;
        let hunks = crate::ide::term::agent::split_hunks(diff);
        let multi = hunks.len() > 1;
        let mut shown = 0usize;
        for (i, hunk) in hunks.iter().enumerate() {
            if row >= box_.bottom() - 2 || shown >= 6 {
                break;
            }
            if multi {
                p.put(x + 2, row, box_.right() - 1, &format!("  hunk {}", i + 1), text(look.accent, true));
                row += 1;
            }
            for line in hunk.lines() {
                if row >= box_.bottom() - 2 || shown >= 6 {
                    break;
                }
                let ink = if line.starts_with('-') { look.error } else if line.starts_with('+') { look.added } else { look.soft };
                p.put(x + 2, row, box_.right() - 1, line, text(ink, false));
                row += 1;
                shown += 1;
            }
        }
        let total: usize = hunks.iter().map(|h| h.lines().count()).sum();
        if total > shown {
            p.put(x + 2, row, box_.right() - 1, "…", text(look.dim, false));
        }
        let hint = if multi { "1-9 hunk   y all   n reject" } else { "y accept   n reject" };
        p.put(x + 2, box_.bottom() - 2, box_.right() - 1, hint, text(look.dim, false));
    }

    fn title_row(&self, p: &mut Paint, row: Rect, lit: f32) {
        p.fill(row, mix(p.look.bar, p.look.accent, lit * 0.12));
    }

    /// Open files, in the editor's own title row. The current one shares the page's colour.
    fn draw_files(&mut self, p: &mut Paint, editor: &Editor) {
        let row = self.areas().title;
        if row.area() == 0 {
            return;
        }
        let look = p.look;
        self.title_row(p, row, self.lit[3]);
        let current = view!(editor).doc;
        let files: Vec<_> = editor
            .documents()
            .map(|doc| {
                let name = doc.path().and_then(|p| p.file_name());
                let name = name.map_or(SCRATCH_BUFFER_NAME.into(), |n| n.to_string_lossy());
                let wide = width(&name) + 2 + 2 * doc.is_modified() as u16;
                (doc.id(), name, wide, doc.is_modified())
            })
            .collect();
        // Leave out files from the left until the current one fits.
        let room = row.width.saturating_sub(1) as u32;
        let at = files.iter().position(|f| f.0 == current).unwrap_or(0);
        let mut from = 0;
        while from < at && files[from..=at].iter().map(|f| f.2 as u32).sum::<u32>() > room {
            from += 1;
        }
        let mut x = row.x + 1;
        for (id, name, wide, changed) in &files[from..] {
            let on = *id == current;
            let tab = Rect::new(x, row.y, *wide, 1).intersection(row);
            if tab.width < *wide && !on {
                break;
            }
            if on {
                p.fill(tab, look.base);
            }
            let ink = if on { look.text } else { look.soft };
            let end = p.put(x + 1, row.y, tab.right(), name, text(ink, on));
            if *changed {
                p.put(end + 1, row.y, tab.right(), "•", text(look.warn, false));
            }
            self.hits.push((tab, Hit::File(*id)));
            x = tab.right();
        }
        let inside = self.enclosing(editor);
        if !inside.is_empty() && x + width(inside) + 3 < row.right() {
            p.right(row.right() - 1, row.y, inside, text(look.dim, false));
        }
    }

    /// The function or type the cursor is in. Looked up again only when the cursor changes line.
    fn enclosing(&mut self, editor: &Editor) -> &str {
        let (view, doc) = current_ref!(editor);
        let line = doc.cursor_line_in_sight(view.id, &doc.selection(view.id).primary());
        let key = Some((doc.id(), doc.version(), line));
        if self.inside.0 != key {
            let loader = editor.syn_loader.load();
            let name = crate::commands::syntax::enclosing_symbol(doc, &loader, line);
            self.inside = (key, name.unwrap_or_default());
        }
        &self.inside.1
    }

    fn draw_panel(&mut self, side: Side, p: &mut Paint, cx: &mut Context) {
        let (Some(area), Some(shown)) = (self.areas().side(side), self.shown(side)) else {
            return;
        };
        let look = p.look;
        let focused = self.focus() == Some(side);
        let lit = self.lit[side as usize];
        p.fill(area, look.base);
        self.title_row(p, area.with_height(1), lit);

        let dim = text(look.dim, false);
        let end = area.right();
        let tabs: Vec<usize> = (0..self.panels.len())
            .filter(|&i| self.panels[i].side() == side)
            .collect();
        let mut x = area.x + 1;
        // The names of its own tabs stand after the panels' names.
        let first_hit = self.hits.len();
        for &i in &tabs {
            let panel = &self.panels[i];
            let from = x;
            x = p.put(x, area.y, end, panel.key(), dim) + 1;
            // A panel alone on its side shows focus by its name; among others, which one it is.
            let name = if tabs.len() == 1 {
                text(mix(look.soft, look.text, lit), lit > 0.5)
            } else if i == shown {
                text(look.text, true)
            } else {
                text(look.soft, false)
            };
            x = p.put(x, area.y, end, panel.name(), name);
            if let Some(note) = panel.note() {
                x = p.put(x + 1, area.y, end, &note, dim);
            }
            let tab = Rect::new(from, area.y, x.saturating_sub(from), 1);
            self.hits.push((tab.intersection(area), Hit::Panel(i)));
            x += 2;
        }
        self.draw_tabs(shown, first_hit, x, area.with_height(1), p);
        self.panels[shown].draw(area.clip_top(1), focused, p, cx);
    }

    /// The tabs of the panel showing, in what is left of its title row from `x`: the current one
    /// marked as the current file is. What doesn't fit is counted at the ends.
    fn draw_tabs(&mut self, panel: usize, first_hit: usize, x: u16, row: Rect, p: &mut Paint) {
        let look = p.look;
        let Some((names, current)) = self.panels[panel].tabs() else {
            return;
        };
        let dim = text(look.dim, false);
        let end = row.right().saturating_sub(1);
        let widths: Vec<u16> = names.iter().map(|name| width(name)).collect();
        // After a faint divider.
        let start = x.saturating_add(2);
        let Some(fit) = super::tabs::fit(&widths, current, end.saturating_sub(start)) else {
            // No room for a name: which one of how many, over the end of the row.
            let label = format!(" {}/{} ", current + 1, names.len());
            let from = row.right().saturating_sub(width(&label)).max(row.x);
            // A panel's name it would cover only in part goes altogether.
            let covered = self.hits[first_hit..].iter();
            let clear = covered
                .filter(|(r, _)| r.right() > from)
                .map(|(r, _)| r.x)
                .fold(from, u16::min);
            let blank = " ".repeat(usize::from(from - clear));
            p.put(clear, row.y, from, &blank, dim);
            self.hits.retain(|(r, _)| r.y != row.y || r.right() <= from);
            p.put(from, row.y, row.right(), &label, text(look.text, true));
            let next = Hit::Tab(panel, (current + 1) % names.len());
            let area = Rect::new(from, row.y, row.right() - from, 1);
            self.hits.push((area, next));
            return;
        };
        p.put(x, row.y, end, "│", text(look.faint, false));
        let mut x = start;
        let mut more = |p: &mut Paint, x: &mut u16, label: String, at: usize| {
            let from = *x;
            *x = p.put(from, row.y, end, &label, dim);
            let area = Rect::new(from, row.y, x.saturating_sub(from), 1);
            self.hits.push((area, Hit::Tab(panel, at)));
        };
        if fit.from > 0 {
            more(p, &mut x, format!("‹{} ", fit.from), fit.from - 1);
        }
        let mut hits = Vec::new();
        for i in fit.from..fit.to {
            let name = widths[i].min(fit.longest);
            let tab = Rect::new(x, row.y, name + 2, 1).intersection(row);
            let on = i == current;
            if on {
                p.fill(tab, look.base);
            }
            let style = text(if on { look.text } else { look.soft }, on);
            p.put(x + 1, row.y, x + 1 + name, names[i], style);
            hits.push((tab, Hit::Tab(panel, i)));
            x = tab.right();
        }
        if fit.to < names.len() {
            more(p, &mut x, format!(" {}›", names.len() - fit.to), fit.to);
        }
        self.hits.extend(hits);
    }

    /// One line between neighbouring panels, and between the parts of one. The halo lights the lines around the focused panel
    /// and moves along them.
    fn draw_lines(&self, p: &mut Paint) {
        let (look, areas) = (p.look, self.areas());
        let [hx, hy, hw, hh] = self.halo.unwrap_or_default();
        let screen = self.screen();
        let (w, h) = (screen.width as f32, screen.height as f32 * 2.0);
        let line = |p: &mut Paint, x: u16, y: u16, symbol: &str| {
            let (px, py) = (x as f32 + 0.5, y as f32 * 2.0 + 1.0);
            let d = round_box(
                px - hx - hw / 2.0,
                py - hy - hh / 2.0,
                hw / 2.0,
                hh / 2.0,
                1.0,
            );
            let d = (d - 1.0).max(0.0);
            let ring = around(&look.ring, 0.17 + px / w * 0.35 + py / h * 0.24);
            let glow = mix(ring, look.accent, 0.4);
            p.fill(Rect::new(x, y, 1, 1), look.base);
            p.set(
                x,
                y,
                symbol,
                mix(look.line(), glow, 0.85 * (-d / 5.0).exp()),
            );
        };
        let bottom = areas.side(Side::Bottom);
        if let Some(b) = bottom {
            for x in b.x..b.right() {
                line(p, x, b.y - 1, "─");
            }
        }
        for (side, x) in [
            (Side::Left, areas.splits.x.wrapping_sub(1)),
            (Side::Right, areas.splits.right()),
        ] {
            let Some(r) = areas.side(side) else { continue };
            for y in r.y..r.bottom() {
                line(p, x, y, "│");
            }
            if bottom.is_some() {
                line(p, x, r.bottom(), "┴");
            }
        }
        for side in Side::ALL {
            if let (Some(i), Some(inside)) = (self.shown(side), self.inside(side)) {
                for (x, y, symbol) in self.panels[i].lines(inside) {
                    line(p, x, y, symbol);
                }
            }
        }
    }

    /// What the focused thing can do.
    fn hint(&self, editor: &Editor) -> String {
        if editor.autoinfo.is_some() {
            return "esc never mind".into();
        }
        if let Some(i) = self.focus().and_then(|side| self.shown(side)) {
            let panel = &self.panels[i];
            return format!("{}  {} close", panel.hints(), panel.key());
        }
        if let Some(hint) = self.preview_hint() {
            return hint;
        }
        match editor.mode() {
            Mode::Normal => "space menu  g go to  [ ] jump  i type  : command  F1–F5 panels",
            Mode::Insert => "esc back to normal  tab indent",
            Mode::Select => "esc back to normal  hjkl select more  y copy  d delete",
        }
        .into()
    }
}

/// The editor while a panel has focus: the cursor's line and the cursor stay visible, but faint.
fn rest(p: &mut Paint, editor: &Editor) {
    let look = p.look;
    let (view, doc) = current_ref!(editor);
    let status = Rect::new(
        view.area.x,
        view.area.bottom().saturating_sub(1),
        view.area.width,
        1,
    );
    // The mode is there, only not lit.
    let quiet = ink(look.dim);
    for x in status.x..status.right() {
        if let Some(cell) = p.surface.get_mut(x, status.y) {
            if cell.modifier.contains(Modifier::BOLD) {
                cell.set_fg(quiet);
            }
        }
    }
    let text = doc.text().slice(..);
    let cursor = doc.selection(view.id).primary().cursor(text);
    let Some(at) = view.screen_coords_at_pos(doc, text, cursor) else {
        return;
    };
    let inner = view.inner_area(doc);
    let y = inner.y + at.row as u16;
    if editor.config().cursorline {
        let row = Rect::new(view.area.x, y, view.area.width, 1);
        p.lift(row, mix(look.base, look.accent, 0.04));
    }
    if (at.col as u16) < inner.width {
        let cell = Rect::new(inner.x + at.col as u16, y, 1, 1);
        p.tint(cell, look.cursor, 0.35);
    }
}
