use ratatui::Frame;
/// Tree view: repos as leaves in a filesystem hierarchy.
use ratatui::layout::Rect;

use crate::app::App;
use crate::ui;

/// Draw the tree view.
pub fn draw(frame: &mut Frame, area: Rect, app: &App) {
    if app.repos.is_empty() {
        ui::centered_message(
            frame,
            area,
            "No repos found. Configure roots in ~/.config/workspace-browser/config.toml",
        );
        return;
    }

    // TODO: build a tree structure from the repo paths, group by shared parent dirs,
    // and render with collapsible nodes. For now, fall back to a placeholder.
    ui::centered_message(
        frame,
        area,
        "Tree view — not yet implemented. Press 't' for flat view.",
    );
}
