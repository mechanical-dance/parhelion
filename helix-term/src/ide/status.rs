//! The status bar. With the parts left as ph sets them it is drawn like the prototype's, and
//! parts drop out when there is no room. With parts of the user's own, Helix draws them, and the
//! Git, problem and language server parts are elements like any other.

use helix_core::{coords_at_pos, diagnostic::Severity};
use helix_lsp::Client;
use helix_view::{
    document::{Mode, DEFAULT_LANGUAGE_NAME},
    editor::{StatusLineConfig, StatusLineElement as E},
    graphics::{Rect, Style},
    Editor,
};
use tui::buffer::Buffer as Surface;

use super::{look::Look, paint::*};
use crate::ui::statusline::RenderContext;

/// ph's own parts. `config.rs` sets them.
const LEFT: &[E] = &[
    E::Mode,
    E::GitBranch,
    E::GitChanges,
    E::Problems,
    E::LanguageServer,
];
const RIGHT: &[E] = &[
    E::Selections,
    E::Position,
    E::PositionPercentage,
    E::FileType,
    E::FileEncoding,
];

/// Whether nobody chose other parts.
pub fn is_ours(config: &StatusLineConfig) -> bool {
    config.left == LEFT && config.center.is_empty() && config.right == RIGHT
}

/// The branch: what git said, or else what Helix read for this file.
pub fn branch(context: &RenderContext) -> Option<String> {
    let read = context.git.as_ref().map(|s| s.branch.clone());
    let branch = read.or_else(|| context.doc.version_control_head().map(|h| h.to_string()));
    branch.filter(|b| !b.is_empty())
}

pub fn changes(context: &RenderContext) -> Option<String> {
    let changes = context.git.as_ref()?.changes();
    (!changes.is_empty()).then_some(changes)
}

/// How many problems the open files have of each type that is to be shown, worst first. The
/// types are those of `statusline.workspace-diagnostics`.
pub fn problems(editor: &Editor) -> Vec<(Severity, usize)> {
    let wanted = &editor.config().statusline.workspace_diagnostics;
    [
        Severity::Error,
        Severity::Warning,
        Severity::Info,
        Severity::Hint,
    ]
    .into_iter()
    .filter(|s| wanted.contains(s))
    .map(|severity| {
        let count = editor
            .documents()
            .flat_map(|doc| doc.diagnostics())
            .filter(|d| d.severity.unwrap_or_default() == severity)
            .count();
        (severity, count)
    })
    .filter(|&(_, count)| count > 0)
    .collect()
}

pub fn scope(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "info",
        Severity::Hint => "hint",
    }
}

/// The file's language server: at work, still starting, or fine.
pub fn server(context: &RenderContext) -> Option<String> {
    // A file keeps a server that has died.
    let alive = |server: &&Client| {
        let servers = &context.editor.language_servers;
        servers.get_by_id(server.id()).is_some()
    };
    let servers: Vec<_> = context.doc.language_servers().filter(alive).collect();
    let busy = servers.iter().find_map(|server| {
        let frame = context.spinners.get(server.id())?.frame()?;
        Some(format!("{} {frame}", server.name()))
    });
    busy.or_else(|| {
        let starting = context.doc.starting_language_servers().find(alive);
        starting.map(|server| format!("{} starting", server.name()))
    })
    .or_else(|| {
        servers
            .first()
            .map(|server| format!("{} ok", server.name()))
    })
}

pub fn render(context: &mut RenderContext, viewport: Rect, surface: &mut Surface) {
    let editor = context.editor;
    let config = editor.config();
    let look = Look::of(&editor.theme);
    let focused = context.focused;
    let base = editor.theme.get(if focused {
        "ui.statusline"
    } else {
        "ui.statusline.inactive"
    });
    let row = viewport.with_height(1);
    surface.set_style(row, base);
    if row.width < 2 || row.height == 0 {
        return;
    }
    let end = row.right() - 1;
    let ink_of = |c: C| base.patch(text(c, false));
    let quiet = ink_of(look.dim);
    let mut put = |x: u16, s: &str, style: Style| -> u16 {
        let room = end.saturating_sub(x);
        surface
            .set_stringn(x, row.y, &cut(s, room), room as usize, style)
            .0
    };

    // Only the split in use says its mode.
    let names = &config.statusline.mode;
    let (name, scope_name) = match editor.mode() {
        Mode::Insert => (&names.insert, "ui.statusline.insert"),
        Mode::Select => (&names.select, "ui.statusline.select"),
        Mode::Normal => (&names.normal, "ui.statusline.normal"),
    };
    let mut x = row.x + 1;
    if focused {
        let style = if config.color_modes {
            base.patch(editor.theme.get(scope_name))
        } else {
            base
        };
        x = put(x, name, style) + 2;
    } else {
        x += width(name) + 2;
    }

    if let Some(branch) = branch(context) {
        let ink = if focused { ink_of(look.text) } else { quiet };
        x = put(x, &branch, ink) + 1;
        if let Some(changes) = changes(context) {
            if x + width(&changes) <= end {
                x = put(x, &changes, quiet) + 1;
            }
        }
        x += 1;
    }

    let counts = problems(editor);
    for &(severity, count) in &counts {
        let c = editor.theme.get(scope(severity)).fg.and_then(rgb);
        x = put(x, &format!("●{count}"), ink_of(c.unwrap_or(look.dim))) + 1;
    }
    if !counts.is_empty() {
        x += 1;
    }

    let doc = context.doc;
    let slice = doc.text().slice(..);
    let selection = doc.selection(context.view.id);
    let cursor = doc.cursor_in_sight(context.view.id, &selection.primary());
    let at = coords_at_pos(slice, cursor);
    let place = format!("{}:{}", at.row + 1, at.col + 1);
    let full = format!(
        "{place}  {}%  {}  {}",
        (at.row + 1) * 100 / doc.text().len_lines(),
        doc.language_name().unwrap_or(DEFAULT_LANGUAGE_NAME),
        doc.encoding().name().to_lowercase(),
    );
    let room = end.saturating_sub(x);
    // Said only when there is more than one, in Helix's words.
    let many = (selection.len() > 1)
        .then(|| format!("{}/{} sels", selection.primary_index() + 1, selection.len()))
        .filter(|many| room >= width(many) + 2 + width(&full));
    let many_width = many.as_ref().map_or(0, |many| width(many) + 2);
    if let Some(server) = server(context) {
        if room > width(&server) + many_width + width(&full) + 2 {
            put(x, &server, quiet);
        }
    }
    let right = if room >= width(&full) { full } else { place };
    if room >= width(&right) {
        let soft = ink_of(if focused { look.soft } else { look.dim });
        let x = end - width(&right);
        put(x, &right, soft);
        if let Some(many) = many {
            put(x - many_width, &many, quiet);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_parts_are_ours() {
        let config: helix_view::editor::Config =
            super::super::config::settings().try_into().unwrap();
        assert!(is_ours(&config.statusline));
        let other: helix_view::editor::Config = super::super::config::over(
            super::super::config::settings(),
            toml::from_str("[statusline]\nleft = [\"mode\", \"git-branch\"]").unwrap(),
        )
        .try_into()
        .unwrap();
        assert!(!is_ours(&other.statusline));
    }
}
