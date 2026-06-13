/// View state: which view is active and per-view selection/tree state.
use std::collections::HashSet;

use crate::discovery::RepoEntry;
use crate::ui::tree::{self as tree_mod, FlatNode, TreeNode};

// ── Tree view state ───────────────────────────────────────────────────

pub(crate) struct TreeState {
    nodes: Vec<TreeNode>,
    pub(crate) flat: Vec<FlatNode>,
    pub(crate) selected: usize,
    collapsed: HashSet<String>,
}

impl TreeState {
    pub(crate) fn new() -> Self {
        Self {
            nodes: Vec::new(),
            flat: Vec::new(),
            selected: 0,
            collapsed: HashSet::new(),
        }
    }

    pub(crate) fn flat_nodes(&self) -> &[FlatNode] {
        &self.flat
    }

    pub(crate) fn selected_idx(&self) -> usize {
        self.selected
    }

    pub(crate) fn selected_repo_index(&self) -> Option<usize> {
        self.flat.get(self.selected).and_then(|n| n.repo_index)
    }

    pub(crate) fn visible_repo_indices(&self) -> Vec<usize> {
        self.flat.iter().filter_map(|n| n.repo_index).collect()
    }

    pub(crate) fn rebuild(&mut self, repos: &[RepoEntry], filtered_indices: &[usize]) {
        let repo_pairs: Vec<(usize, &RepoEntry)> =
            filtered_indices.iter().map(|&i| (i, &repos[i])).collect();
        self.nodes = tree_mod::build_tree(&repo_pairs);
        self.rebuild_flat();
        self.clamp();
    }

    fn rebuild_flat(&mut self) {
        self.flat = tree_mod::flatten(&self.nodes, &self.collapsed, "");
    }

    pub(crate) fn clamp(&mut self) {
        if self.flat.is_empty() {
            self.selected = 0;
        } else if self.selected >= self.flat.len() {
            self.selected = self.flat.len() - 1;
        }
    }

    pub(crate) fn move_selection(&mut self, delta: isize) {
        self.selected = if self.flat.is_empty() {
            0
        } else {
            (self.selected as isize + delta).clamp(0, self.flat.len() as isize - 1) as usize
        };
    }

    pub(crate) fn jump_top(&mut self) {
        self.selected = 0;
    }

    pub(crate) fn jump_bottom(&mut self) {
        if !self.flat.is_empty() {
            self.selected = self.flat.len() - 1;
        }
    }

    pub(crate) fn expand(&mut self) {
        let path = match self.flat.get(self.selected) {
            Some(n) if n.is_dir && !n.expanded => n.path.clone(),
            _ => return,
        };
        self.collapsed.remove(&path);
        self.rebuild_flat();
        if let Some(pos) = self.find_dir_pos(&path) {
            self.selected = (pos + 1).min(self.flat.len().saturating_sub(1));
        }
    }

    pub(crate) fn collapse(&mut self) {
        let Some(path) = self.collapse_target_path() else {
            return;
        };
        self.collapsed.insert(path.clone());
        self.rebuild_flat();
        if let Some(pos) = self.find_dir_pos(&path) {
            self.selected = pos;
        }
    }

    fn collapse_target_path(&self) -> Option<String> {
        let node = self.flat.get(self.selected)?;
        let (is_dir, expanded, path, idx) =
            (node.is_dir, node.expanded, node.path.clone(), self.selected);
        if is_dir {
            if expanded {
                Some(path)
            } else {
                self.find_parent_dir_path(idx)
            }
        } else {
            self.find_parent_dir_path(idx)
        }
    }

    fn find_parent_dir_path(&self, idx: usize) -> Option<String> {
        let node_depth = self.flat.get(idx)?.depth;
        for i in (0..idx).rev() {
            if let Some(n) = self.flat.get(i) {
                if n.is_dir && n.depth < node_depth {
                    return Some(n.path.clone());
                }
            }
        }
        None
    }

    fn find_dir_pos(&self, path: &str) -> Option<usize> {
        self.flat.iter().position(|n| n.is_dir && n.path == path)
    }

    /// After rebuilding, try to keep the same repo selected as was selected in list view.
    pub(crate) fn sync_from_list_selected(&mut self, list_selected: usize) {
        if let Some(pos) = self
            .flat
            .iter()
            .position(|n| n.repo_index == Some(list_selected))
        {
            self.selected = pos;
        } else if !self.flat.is_empty() {
            self.selected = 0;
        }
    }
}

// ── View state ────────────────────────────────────────────────────────

pub(crate) enum ViewState {
    List { selected: usize },
    Tree(TreeState),
}
