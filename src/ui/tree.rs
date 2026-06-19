/// Tree view: repos as leaves in a filesystem hierarchy.
use std::collections::HashSet;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::widgets::{Block, Borders, Padding, Row, Table, TableState};

use crate::app::{self, App};
use crate::discovery::RepoEntry;
use crate::ui;

// ── Tree data structures ──────────────────────────────────────────

#[derive(Debug, Clone)]
pub(crate) enum TreeNode {
    Dir {
        name: String,
        children: Vec<TreeNode>,
        depth: usize,
    },
    Repo {
        index: usize,
        depth: usize,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct FlatNode {
    pub name: String, // display name (dir name or repo leaf name)
    pub path: String, // full path key for dirs (e.g. "github/org"), empty for repos
    pub depth: usize,
    pub is_dir: bool,
    pub expanded: bool,
    pub repo_index: Option<usize>,
}

// ── Tree building ──────────────────────────────────────────────────

/// Build a tree from repo display names. Assumes repos are sorted by path.
pub(crate) fn build_tree(repos: &[(usize, &RepoEntry)]) -> Vec<TreeNode> {
    let mut roots = Vec::new();
    for (index, repo) in repos {
        let parts: Vec<&str> = repo.display_name.split('/').collect();
        insert(&mut roots, &parts, *index, 0);
    }
    roots
}

fn insert(nodes: &mut Vec<TreeNode>, parts: &[&str], repo_index: usize, depth: usize) {
    let name = parts[0].to_string();

    if parts.len() == 1 {
        nodes.push(TreeNode::Repo {
            index: repo_index,
            depth,
        });
    } else {
        let dir = nodes.iter_mut().find_map(|n| {
            if let TreeNode::Dir { name: n_name, .. } = n {
                if n_name == &name { Some(n) } else { None }
            } else {
                None
            }
        });

        if let Some(TreeNode::Dir { children, .. }) = dir {
            insert(children, &parts[1..], repo_index, depth + 1);
        } else {
            let mut children = Vec::new();
            insert(&mut children, &parts[1..], repo_index, depth + 1);
            nodes.push(TreeNode::Dir {
                name,
                children,
                depth,
            });
        }
    }
}

// ── Flattening ─────────────────────────────────────────────────────

/// Flatten a tree into visible nodes, respecting the expanded set.
/// A dir is expanded *unless* it appears in `collapsed`.
pub(crate) fn flatten(
    tree: &[TreeNode],
    collapsed: &HashSet<String>,
    prefix: &str,
) -> Vec<FlatNode> {
    let mut result = Vec::new();
    for node in tree {
        match node {
            TreeNode::Dir {
                name,
                children,
                depth,
            } => {
                let path = if prefix.is_empty() {
                    name.clone()
                } else {
                    format!("{}/{}", prefix, name)
                };
                let expanded = !collapsed.contains(&path);
                result.push(FlatNode {
                    name: name.clone(),
                    path: path.clone(),
                    depth: *depth,
                    is_dir: true,
                    expanded,
                    repo_index: None,
                });
                if expanded {
                    result.extend(flatten(children, collapsed, &path));
                }
            }
            TreeNode::Repo { index, depth } => {
                result.push(FlatNode {
                    name: String::new(), // filled in during draw from repo
                    path: String::new(),
                    depth: *depth,
                    is_dir: false,
                    expanded: false,
                    repo_index: Some(*index),
                });
            }
        }
    }
    result
}

// ── Drawing ────────────────────────────────────────────────────────

pub fn draw(frame: &mut Frame, area: Rect, app: &App) {
    if ui::draw_empty_state(frame, area, app) {
        return;
    }

    let flat = app.tree_flat();

    let rows: Vec<Row> = flat
        .iter()
        .map(|node| {
            if node.is_dir {
                let icon = if node.expanded { "▼" } else { "▶" };
                let indent = "  ".repeat(node.depth);
                let name = format!("{}{} {}", indent, icon, node.name);
                Row::new(vec![
                    name,
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                ])
                .style(ui::theme::tree_dir_style())
            } else if let Some(index) = node.repo_index {
                let repo = &app.repos[index];
                let indent = "  ".repeat(node.depth);
                let leaf = repo
                    .display_name
                    .rsplit('/')
                    .next()
                    .unwrap_or(&repo.display_name);
                // Only add icon-column gap when nested (depth > 0).
                let gap = if node.depth > 0 { "  " } else { "" };
                let name = format!("{}{}{}", indent, gap, leaf);
                let branch = repo.branch.as_deref().unwrap_or("...");
                let ab = repo.ahead_behind.as_deref().unwrap_or("");
                let dirty_str = ui::dirty_indicator(&repo.dirty);
                let stash = ui::stash_display(repo.stash_count);
                let fetch = repo
                    .last_fetch
                    .map(app::format_relative)
                    .unwrap_or_default();
                Row::new(vec![
                    name,
                    branch.to_string(),
                    ab.to_string(),
                    dirty_str,
                    stash,
                    fetch,
                ])
            } else {
                Row::default()
            }
        })
        .collect();

    let visible = flat.iter().filter(|n| n.repo_index.is_some()).count();

    let mut table_state = TableState::default();
    if !flat.is_empty() {
        table_state.select(Some(app.tree_selected_idx()));
    }

    let table = Table::new(rows, ui::TABLE_WIDTHS)
        .header(ui::table_header())
        .block(
            Block::default()
                .borders(Borders::ALL)
                .padding(Padding::new(1, 1, 0, 0))
                .title(tree_title(app, visible)),
        )
        .row_highlight_style(ui::theme::selected_style());

    frame.render_stateful_widget(table, area, &mut table_state);
}

pub(crate) fn tree_title(app: &App, visible: usize) -> String {
    ui::title_string(
        visible,
        app.repos.len(),
        &app.filter,
        app.filtering,
        " (tree view)",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::config::Config;

    fn make_app(filtering: bool, filter: &str) -> App {
        let mut app = App::new(Config::default(), None, None);
        app.filtering = filtering;
        app.filter = filter.to_string();
        app
    }

    #[test]
    fn filtering_true_shows_filter_prompt() {
        let app = make_app(true, "");
        let t = tree_title(&app, 0);
        assert!(
            t.contains("filter:"),
            "expected 'filter:' in title, got: {t}"
        );
        assert!(t.contains('│'), "expected '│' cursor in title, got: {t}");
        assert!(t.contains("(tree view)"), "got: {t}");
    }

    #[test]
    fn filtering_true_shows_typed_text() {
        let app = make_app(true, "abc");
        let t = tree_title(&app, 0);
        assert!(t.contains("filter: abc│"), "got: {t}");
    }

    #[test]
    fn not_filtering_empty_filter_shows_repo_count() {
        let app = make_app(false, "");
        let t = tree_title(&app, 0);
        assert!(!t.contains("filter:"), "got: {t}");
        assert!(t.contains("(tree view)"), "got: {t}");
    }

    #[test]
    fn not_filtering_active_filter_shows_bracket() {
        let app = make_app(false, "xyz");
        let t = tree_title(&app, 0);
        assert!(t.contains("[filter: xyz]"), "got: {t}");
    }

    // ── build_tree ────────────────────────────────────────────

    use crate::discovery::RepoEntry;
    use std::path::PathBuf;

    fn repo(name: &str) -> RepoEntry {
        RepoEntry {
            display_name: name.into(),
            full_path: PathBuf::from(format!("/code/{name}")),
            branch: None,
            ahead_behind: None,
            dirty: Default::default(),
            stash_count: None,
            last_fetch: None,
        }
    }

    fn pairs(repos: &[RepoEntry]) -> Vec<(usize, &RepoEntry)> {
        repos.iter().enumerate().collect()
    }

    #[test]
    fn build_tree_flat_repos() {
        let r = vec![repo("alpha"), repo("beta")];
        let tree = build_tree(&pairs(&r));
        assert_eq!(tree.len(), 2);
        for node in &tree {
            assert!(matches!(node, TreeNode::Repo { depth: 0, .. }));
        }
    }

    #[test]
    fn build_tree_single_nested() {
        let r = vec![repo("a/b/c")];
        let tree = build_tree(&pairs(&r));
        assert_eq!(tree.len(), 1);
        let TreeNode::Dir {
            name,
            children,
            depth,
        } = &tree[0]
        else {
            panic!("expected Dir");
        };
        assert_eq!(name, "a");
        assert_eq!(*depth, 0);
        assert_eq!(children.len(), 1);

        let TreeNode::Dir {
            name,
            children,
            depth,
        } = &children[0]
        else {
            panic!("expected Dir");
        };
        assert_eq!(name, "b");
        assert_eq!(*depth, 1);
        assert_eq!(children.len(), 1);

        let TreeNode::Repo { index, depth } = children[0] else {
            panic!("expected Repo");
        };
        assert_eq!(index, 0);
        assert_eq!(depth, 2);
    }

    #[test]
    fn build_tree_shared_prefix() {
        let r = vec![repo("a/b/x"), repo("a/b/y")];
        let tree = build_tree(&pairs(&r));
        assert_eq!(tree.len(), 1);
        let TreeNode::Dir {
            name,
            children,
            depth: 0,
        } = &tree[0]
        else {
            panic!("expected root Dir");
        };
        assert_eq!(name, "a");
        assert_eq!(children.len(), 1);

        let TreeNode::Dir {
            name,
            children,
            depth: 1,
        } = &children[0]
        else {
            panic!("expected nested Dir");
        };
        assert_eq!(name, "b");
        assert_eq!(children.len(), 2);
        assert!(matches!(children[0], TreeNode::Repo { index: 0, depth: 2 }));
        assert!(matches!(children[1], TreeNode::Repo { index: 1, depth: 2 }));
    }

    #[test]
    fn build_tree_mixed_depths() {
        let r = vec![repo("alpha"), repo("a/b")];
        let tree = build_tree(&pairs(&r));
        assert_eq!(tree.len(), 2);
        assert!(matches!(tree[0], TreeNode::Repo { index: 0, depth: 0 }));
        let TreeNode::Dir {
            name,
            children,
            depth: 0,
        } = &tree[1]
        else {
            panic!("expected Dir");
        };
        assert_eq!(name, "a");
        assert_eq!(children.len(), 1);
        assert!(matches!(children[0], TreeNode::Repo { index: 1, depth: 1 }));
    }

    #[test]
    fn build_tree_empty() {
        let tree = build_tree(&[]);
        assert!(tree.is_empty());
    }
}
