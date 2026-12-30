use super::harness::*;
use crate::config::Config;
use crate::keymap::{ActionKind, RunOn};

#[test]
fn the_built_in_views_that_are_handed_values_show_the_full_path_in_their_titles() {
    let here = std::env::current_dir().unwrap();
    let above = here.parent().unwrap().display().to_string();
    let here = here.display().to_string();

    let dirs = loaded("");
    assert_eq!(title(&dirs, &[]), format!("Directories: {here}"));
    assert_eq!(
        title(&dirs, &[("hidden", "true")]),
        format!("Directories: {here} (with hidden)")
    );
    assert_eq!(
        title(&dirs, &[("root", "..")]),
        format!("Directories: {above}")
    );
    for (view, label) in [
        (worktrees_view(), "Worktrees"),
        (branches_view(), "Branches"),
        (commits_view(), "Commits"),
    ] {
        assert_eq!(title(&view, &[]), format!("{label}: {here}"));
        assert_eq!(
            title(&view, &[("repo", "/code/portal")]),
            format!("{label}: /code/portal")
        );
    }
    let commits = commits_view();
    assert_eq!(
        title(&commits, &[("repo", "/code"), ("rev", "v1.0")]),
        "Commits: /code, v1.0"
    );
    assert_eq!(
        title(
            &commits,
            &[
                ("repo", "/code"),
                ("rev", "refs/heads/x"),
                ("rev_name", "x")
            ]
        ),
        "Commits: /code, x"
    );
    assert_eq!(
        title(&commits, &[("repo", "/code"), ("rev", "HEAD")]),
        "Commits: /code"
    );
}

#[test]
fn only_fetching_and_pulling_run_several_at_once() {
    // What writes `.git/config` is left at one at a time.
    for (view, names, limit) in [
        (view(), &["fetch", "fetch_all", "pull", "pull_all"][..], 4),
        (branches_view(), &["delete"], 1),
        (worktrees_view(), &["remove", "remove_branch"], 1),
    ] {
        for name in names {
            let ActionKind::Run(command) = &view.actions[*name].kind else {
                panic!("`{name}` runs a command");
            };
            assert_eq!(command.background_limit.limit(), limit, "{name}");
        }
    }
}

#[test]
fn built_in_actions_use_selected_or_current_and_unselect_when_they_remove_or_upgrade() {
    let temp = tempfile::tempdir().unwrap();
    let config_path = temp.path().join("config.toml");
    std::fs::write(&config_path, "").unwrap();
    let config = Config::load_view(Some(config_path), None).unwrap();
    let running_on = |run_on: RunOn| {
        let mut names: Vec<String> = Vec::new();
        for name in [
            "git-repos",
            "git-branches",
            "git-worktrees",
            "git-commits",
            "brew",
            "npm-global",
            "dirs",
            "file-system",
        ] {
            let view = config.open(name).unwrap();
            for (action, config) in &view.actions {
                if matches!(&config.kind, ActionKind::Run(command) if command.run_on == run_on) {
                    names.push(format!("{}.{action}", view.name));
                }
            }
        }
        names.sort();
        names
    };
    assert_eq!(
        running_on(RunOn::SelectedOrCurrent),
        [
            "brew.upgrade",
            "dirs.trash",
            "file-system.trash",
            "git-branches.delete",
            "git-repos.fetch",
            "git-repos.pull",
            "npm-global.upgrade",
        ]
    );
    assert!(running_on(RunOn::Selected).is_empty());

    let unselecting = |name: &str| {
        let view = config.open(name).unwrap();
        let mut names: Vec<String> = view
            .actions
            .iter()
            .filter(
                |(_, action)| matches!(&action.kind, ActionKind::Run(command) if command.unselect),
            )
            .map(|(name, _)| format!("{}.{name}", view.name))
            .collect();
        names.sort();
        names
    };
    assert_eq!(unselecting("git-branches"), ["git-branches.delete"]);
    assert_eq!(
        unselecting("git-worktrees"),
        ["git-worktrees.remove", "git-worktrees.remove_branch"]
    );
    assert_eq!(unselecting("file-system"), ["file-system.trash"]);
    assert_eq!(unselecting("dirs"), ["dirs.trash"]);
    assert_eq!(unselecting("brew"), ["brew.upgrade"]);
    assert_eq!(unselecting("npm-global"), ["npm-global.upgrade"]);
    assert!(unselecting("git-repos").is_empty());
    assert!(unselecting("git-commits").is_empty());
}
