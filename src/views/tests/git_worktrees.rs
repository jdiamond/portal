use super::harness::*;
use crate::item::Item;
use crate::keymap::ActionKind;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Output;

/// A clone, `local`, with a worktree for each way a branch can stand with its
/// remote: `gone` was pushed and its remote branch deleted by someone else,
/// `wip` has a commit that was never pushed, and `merged` has nothing the main
/// branch lacks. `detached` has no branch.
pub(super) fn repo_with_worktrees(home: &Home) -> PathBuf {
    let repo = home.repo_with_remote();
    home.run(
        "cd code/local \
         && git worktree add -q ../../gone -b gone && git -C ../../gone commit -q --allow-empty -m g \
         && git -C ../../gone push -q -u origin gone && git -C ../../remote.git update-ref -d refs/heads/gone \
         && git worktree add -q ../../wip -b wip && git -C ../../wip commit -q --allow-empty -m w \
         && git worktree add -q ../../merged -b merged \
         && git worktree add -q --detach ../../detached \
         && git fetch -q --prune",
    );
    repo
}

/// What the `worktrees` list reports for a repository, by worktree name.
pub(super) fn listed_worktrees(
    home: &Home,
    repo: &Path,
) -> std::collections::HashMap<String, Value> {
    let view = worktrees_view();
    let script = format!("repo='{}'\n{}", repo.display(), view.list.command);
    home.run(&script)
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .map(|row| (row["name"].as_str().unwrap().to_string(), row))
        .collect()
}

#[test]
fn the_worktrees_view_says_how_each_branch_stands_with_its_remote() {
    let home = Home::new();
    let repo = repo_with_worktrees(&home);

    let rows = listed_worktrees(&home, &repo);

    assert_eq!(rows.len(), 5, "{rows:?}");
    // The clone is the main worktree, named for its directory.
    assert_eq!(rows["local"]["main"], true);
    assert_eq!(rows["local"]["id"], rows["local"]["path"]);
    // A deleted remote branch is the sign the work is done. Its commit was
    // never merged into main here, as after a squash, so only that says so.
    let gone = &rows["gone"];
    assert_eq!(gone["branch"], "gone");
    assert_eq!(gone["remote"], "gone");
    assert_eq!(gone["merged"], false);
    assert_eq!(gone["unpushed"], 1);
    // A branch that was never pushed has work that exists nowhere else.
    let wip = &rows["wip"];
    assert_eq!(wip["remote"], "local");
    assert_eq!(wip["merged"], false);
    assert_eq!(wip["unpushed"], 1);
    // Nothing on it that main lacks.
    let merged = &rows["merged"];
    assert_eq!(merged["remote"], "local");
    assert_eq!(merged["merged"], true);
    assert_eq!(merged["unpushed"], 0);
    // No branch, so nothing to say about a remote.
    let detached = &rows["detached"];
    assert!(detached["branch"].is_null() && detached["remote"].is_null());
    assert_eq!(detached["main"], false);
    assert!(detached["head"].as_str().unwrap().len() >= 7);
    for row in rows.values() {
        assert!(row["committed"].is_number(), "{row}");
        assert!(row["age"].is_string(), "{row}");
    }
}

#[test]
fn a_pushed_branch_is_tracking_or_just_pushed() {
    let home = Home::new();
    let repo = repo_with_worktrees(&home);
    home.run(
        "cd code/local \
         && git worktree add -q ../../tracked -b tracked && git -C ../../tracked commit -q --allow-empty -m t \
         && git -C ../../tracked push -q -u origin tracked \
         && git worktree add -q ../../pushed -b pushed && git -C ../../pushed commit -q --allow-empty -m p \
         && git -C ../../pushed push -q origin pushed",
    );

    let rows = listed_worktrees(&home, &repo);

    assert_eq!(rows["tracked"]["remote"], "tracking");
    assert_eq!(rows["pushed"]["remote"], "pushed");
    assert_eq!(rows["pushed"]["unpushed"], 0);
}

#[test]
fn tracking_a_local_branch_never_has_a_worktree_branch_force_deleted() {
    let home = Home::new();
    let repo = home.repo_with_remote();
    home.run(
        "cd code/local && git branch base \
         && git worktree add -q --track ../../topic -b topic base \
         && git -C ../../topic commit -q --allow-empty -m t",
    );
    // Another local branch is no remote, while it's there or after.
    assert_eq!(listed_worktrees(&home, &repo)["topic"]["remote"], "local");
    home.run("git -C code/local branch -q -D base");
    assert_eq!(listed_worktrees(&home, &repo)["topic"]["remote"], "local");

    let removed = act_on(&home, &repo, "remove_branch", "topic");

    assert!(!removed.status.success());
    assert!(branches(&home, &repo).contains(&"topic".to_string()));
}

#[test]
fn the_worktrees_view_marks_locked_and_missing_worktrees() {
    let home = Home::new();
    let repo = home.repo_with_remote();
    home.run(
        "cd code/local \
         && git worktree add -q ../../locked -b locked && git worktree lock ../../locked \
         && git worktree add -q ../../missing -b missing && rm -rf ../../missing",
    );

    let rows = listed_worktrees(&home, &repo);

    assert_eq!(rows["locked"]["locked"], true);
    assert_eq!(rows["locked"]["prunable"], false);
    assert_eq!(rows["missing"]["locked"], false);
    assert_eq!(rows["missing"]["prunable"], true);
    // With no directory to run in, its commands run where Portal is.
    assert_eq!(rows["locked"]["path"], rows["locked"]["id"]);
    assert!(rows["missing"]["path"].is_null());

    let removed = act_on(&home, &repo, "remove", "missing");

    assert!(removed.status.success());
    assert!(!listed_worktrees(&home, &repo).contains_key("missing"));
}

#[test]
fn the_worktrees_list_in_something_that_is_not_a_repository_says_so() {
    let home = Home::new();
    std::fs::create_dir(home.path("plain")).unwrap();
    let script = format!(
        "repo='{}'\n{}",
        home.path("plain").display(),
        worktrees_view().list.command
    );

    let output = home.sh(&script);

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("is not a Git repository"));
}

#[test]
fn worktree_details_report_changes_that_are_not_committed() {
    let home = Home::new();
    repo_with_worktrees(&home);
    std::fs::write(home.path("wip/new"), "x").unwrap();
    std::fs::write(home.path("merged/file"), "changed").unwrap();
    let details = |name: &str| {
        let item = json!({ "id": home.path(name) });
        let command = fill_item(&worktrees_view().details.unwrap().command, &item);
        let output = home.run(&command);
        serde_json::from_str::<Value>(output.trim()).unwrap_or(Value::Null)
    };

    let clean = details("gone");
    for flag in ["staged", "modified", "untracked", "conflict"] {
        assert_eq!(clean[flag], false, "{flag}");
    }
    assert_eq!(details("wip")["untracked"], true);
    assert_eq!(details("merged")["modified"], true);
    // Nothing is known of a worktree that is gone.
    std::fs::remove_dir_all(home.path("detached")).unwrap();
    assert!(details("detached").is_null());
}

#[test]
fn the_repos_details_count_the_other_worktrees() {
    let home = Home::new();
    let repo = repo_with_worktrees(&home);
    assert_eq!(home.details(&repo)["worktrees"], 4);

    let plain = home.repo("code/plain");
    assert!(home.details(&plain)["worktrees"].is_null());
}

/// Run one of the `worktrees` view's actions on one of its rows, answering
/// what it asks with `input`.
pub(super) fn act_on(home: &Home, repo: &Path, action: &str, name: &str) -> std::process::Output {
    let rows = listed_worktrees(home, repo);
    let command = script(&worktrees_view().actions[action]).to_string();
    home.act(&fill_item(&command, &rows[name]), repo)
}

/// Run one of the `worktrees` view's actions on a specific listed row, even if
/// the list has changed since.
pub(super) fn act_on_worktree_row(home: &Home, repo: &Path, action: &str, row: &Value) -> Output {
    let command = script(&worktrees_view().actions[action]).to_string();
    home.act(&fill_item(&command, row), repo)
}

pub(super) fn branches(home: &Home, repo: &Path) -> Vec<String> {
    home.run(&format!(
        "git -C '{}' branch --format='%(refname:short)'",
        repo.display()
    ))
    .lines()
    .map(str::to_string)
    .collect()
}

#[test]
fn removing_a_worktree_keeps_its_branch() {
    let home = Home::new();
    let repo = repo_with_worktrees(&home);

    let removed = act_on(&home, &repo, "remove", "merged");

    assert!(removed.status.success());
    assert!(!home.path("merged").exists());
    assert!(branches(&home, &repo).contains(&"merged".to_string()));
}

#[test]
fn removing_asks_what_it_will_do_before_it_does() {
    let home = Home::new();
    let repo = repo_with_worktrees(&home);
    let rows = listed_worktrees(&home, &repo);
    let view = worktrees_view();
    let ask = |action: &str, name: &str| {
        let ActionKind::Run(command) = &view.actions[action].kind else {
            panic!("`{action}` runs a command");
        };
        let mut item = Item::new(rows[name]["id"].as_str().unwrap());
        for (field, value) in rows[name].as_object().unwrap() {
            item.set_value(field, value.clone());
        }
        let question = command.confirm.as_ref().expect("it asks");
        question
            .ask(&scope(&view, Some(&item)), std::slice::from_ref(&item))
            .unwrap()
    };

    assert_eq!(ask("remove", "merged"), "Remove worktree merged?");
    assert!(ask("remove_branch", "merged").contains("delete branch merged, if it is merged?"));
    assert!(
        ask("remove_branch", "gone").contains("forcing it, since its remote is gone"),
        "the one that forces says so"
    );
    // Without a branch there is nothing more to say, and the script refuses.
    assert_eq!(
        ask("remove_branch", "detached"),
        "Remove worktree detached?"
    );
}

#[test]
fn removing_the_repository_itself_is_refused() {
    let home = Home::new();
    let repo = repo_with_worktrees(&home);

    // It's the main worktree, listed under its directory's name.
    for action in ["remove", "remove_branch"] {
        let refused = act_on(&home, &repo, action, "local");
        assert!(!refused.status.success(), "{action}");
        let said = String::from_utf8_lossy(&refused.stderr);
        assert!(
            said.contains("repository itself") || said.contains("no worktree"),
            "{said}"
        );
        assert!(repo.join(".git").exists(), "{action}");
    }
}

#[test]
fn removing_with_the_branch_forces_only_where_the_remote_is_gone() {
    let home = Home::new();
    let repo = repo_with_worktrees(&home);

    // Its remote is gone, so a branch that was squashed away is deleted.
    let gone = act_on(&home, &repo, "remove_branch", "gone");
    assert!(
        gone.status.success(),
        "{}",
        String::from_utf8_lossy(&gone.stderr)
    );
    assert!(!home.path("gone").exists());
    assert!(!branches(&home, &repo).contains(&"gone".to_string()));

    // Never pushed and not merged, so Git won't delete it: the worktree goes
    // and the branch with its commit stays.
    let wip = act_on(&home, &repo, "remove_branch", "wip");
    assert!(!wip.status.success());
    assert!(!home.path("wip").exists());
    assert!(branches(&home, &repo).contains(&"wip".to_string()));

    // Merged, so the safe delete does it.
    let merged = act_on(&home, &repo, "remove_branch", "merged");
    assert!(
        merged.status.success(),
        "{}",
        String::from_utf8_lossy(&merged.stderr)
    );
    assert!(!branches(&home, &repo).contains(&"merged".to_string()));
}

#[test]
fn a_worktree_with_changes_is_not_removed() {
    let home = Home::new();
    let repo = repo_with_worktrees(&home);
    std::fs::write(home.path("merged/file"), "changed").unwrap();

    let output = act_on(&home, &repo, "remove", "merged");

    assert!(!output.status.success());
    assert!(home.path("merged").exists(), "Git refuses, so it stays");
}

#[test]
fn fetching_drops_the_branches_deleted_on_the_remote() {
    let home = Home::new();
    let repo = home.repo_with_remote();
    home.run(
        "cd code/local && git worktree add -q ../../topic -b topic \
         && git -C ../../topic commit -q --allow-empty -m t && git -C ../../topic push -q -u origin topic \
         && git -C ../../remote.git update-ref -d refs/heads/topic",
    );
    assert_eq!(
        listed_worktrees(&home, &repo)["topic"]["remote"],
        "tracking"
    );

    let command = script(&worktrees_view().actions["fetch"]).to_string();
    let output = home.act(&command, &repo);
    assert!(output.status.success());

    assert_eq!(listed_worktrees(&home, &repo)["topic"]["remote"], "gone");
}

/// Branch names that a shell, Git's options, or a path could mistake.

#[test]
fn stale_worktree_rows_are_refused() {
    let home = Home::new();
    let repo = repo_with_worktrees(&home);
    let rows = listed_worktrees(&home, &repo);
    let stale_branch = &rows["merged"];
    let stale_head = &rows["wip"];

    // Switching a worktree to another branch leaves its HEAD the same.
    home.run("git -C merged switch -q -c moved-branch");
    let changed_branch = act_on_worktree_row(&home, &repo, "remove", stale_branch);
    assert!(!changed_branch.status.success());
    assert!(
        String::from_utf8_lossy(&changed_branch.stderr)
            .contains("has a different branch since it was listed"),
        "{}",
        String::from_utf8_lossy(&changed_branch.stderr)
    );
    assert!(home.path("merged").exists());

    // A new commit in a worktree changes its HEAD.
    home.run("git -C wip commit -q --allow-empty -m moved");
    let moved = act_on_worktree_row(&home, &repo, "remove_branch", stale_head);
    assert!(!moved.status.success());
    assert!(
        String::from_utf8_lossy(&moved.stderr).contains("has a different HEAD since it was listed"),
        "{}",
        String::from_utf8_lossy(&moved.stderr)
    );
    assert!(home.path("wip").exists());
    assert!(branches(&home, &repo).contains(&"wip".to_string()));

    // A worktree removed since it was listed no longer matches the path.
    let stale_missing = &listed_worktrees(&home, &repo)["detached"];
    home.run(&format!(
        "git -C code/local worktree remove '{}'",
        home.path("detached").display()
    ));
    let removed = act_on_worktree_row(&home, &repo, "remove", stale_missing);
    assert!(!removed.status.success());
    assert!(
        String::from_utf8_lossy(&removed.stderr).contains("is no longer listed"),
        "{}",
        String::from_utf8_lossy(&removed.stderr)
    );
}

#[test]
fn the_main_worktree_is_left_out_of_destructive_actions() {
    let home = Home::new();
    let repo = repo_with_worktrees(&home);
    let rows = listed_worktrees(&home, &repo);
    let view = worktrees_view();
    let main = item_of(&rows["local"]);
    let linked = item_of(&rows["merged"]);

    for action in ["remove", "remove_branch"] {
        let when = view.actions[action].when.as_ref().expect("it has a when");
        assert_eq!(
            when.holds(&scope(&view, Some(&main))),
            Ok(false),
            "{action}"
        );
        assert_eq!(
            when.holds(&scope(&view, Some(&linked))),
            Ok(true),
            "{action}"
        );
    }
    // The main row's other actions still apply.
    for action in ["open", "branches", "commits"] {
        assert!(view.actions[action].when.is_none(), "{action}");
    }
}

#[test]
fn removing_a_worktree_with_gone_branch_work_warns_it_will_be_lost() {
    let home = Home::new();
    let repo = repo_with_worktrees(&home);
    home.run(
        "cd code/local \
         && git worktree add -q ../../gone-work -b gone-work \
         && echo work > ../../gone-work/work && git -C ../../gone-work add work \
         && git -C ../../gone-work commit -qm work \
         && git -C ../../gone-work push -q -u origin gone-work \
         && git -C ../../remote.git update-ref -d refs/heads/gone-work \
         && git fetch -q --prune",
    );
    let rows = listed_worktrees(&home, &repo);
    assert_eq!(rows["gone-work"]["risk"], "changes");
    assert_eq!(rows["gone-work"]["base"], "origin/main");
    assert_eq!(rows["gone-work"]["head_full"].as_str().unwrap().len(), 40);
    assert!(rows["gone"]["risk"].is_null());

    let view = worktrees_view();
    let ask = |action: &str, name: &str| {
        let ActionKind::Run(command) = &view.actions[action].kind else {
            panic!("`{action}` runs a command");
        };
        let item = item_of(&rows[name]);
        command
            .confirm
            .as_ref()
            .unwrap()
            .ask(&scope(&view, Some(&item)), std::slice::from_ref(&item))
            .unwrap()
    };
    let warned = ask("remove_branch", "gone-work");
    assert!(warned.contains("work will be lost"), "{warned}");
    assert!(warned.contains("origin/main"), "{warned}");
    assert_eq!(ask("remove", "gone-work"), "Remove worktree gone-work?");
    assert!(
        ask("remove_branch", "gone").contains("forcing it, since its remote is gone"),
        "already-merged gone branch keeps the ordinary question"
    );

    // A conflicting gone branch also warns.
    home.run(
        "cd code/local \
         && git worktree add -q ../../conflict -b conflict \
         && echo branch > ../../conflict/file && git -C ../../conflict commit -qam conflict \
         && git -C ../../conflict push -q -u origin conflict \
         && git -C ../../remote.git update-ref -d refs/heads/conflict \
         && echo main > file && git commit -qam main && git push -q origin main \
         && git fetch -q --prune",
    );
    let rows = listed_worktrees(&home, &repo);
    assert_eq!(rows["conflict"]["risk"], "conflict");
    let ActionKind::Run(command) = &view.actions["remove_branch"].kind else {
        panic!("`remove_branch` runs a command");
    };
    let item = item_of(&rows["conflict"]);
    let conflict = command
        .confirm
        .as_ref()
        .unwrap()
        .ask(&scope(&view, Some(&item)), std::slice::from_ref(&item))
        .unwrap();
    assert!(conflict.contains("work will be lost"), "{conflict}");
    assert!(conflict.contains("conflicts"), "{conflict}");
}

#[test]
fn removing_a_worktree_whose_branch_remote_is_restored_refuses_and_removes_nothing() {
    let home = Home::new();
    let repo = repo_with_worktrees(&home);
    home.run(
        "cd code/local \
         && git worktree add -q ../../gone-work -b gone-work \
         && echo work > ../../gone-work/work && git -C ../../gone-work add work \
         && git -C ../../gone-work commit -qm work \
         && git -C ../../gone-work push -q -u origin gone-work \
         && git -C ../../remote.git update-ref -d refs/heads/gone-work \
         && git fetch -q --prune",
    );
    let rows = listed_worktrees(&home, &repo);
    let stale = &rows["gone-work"];
    assert_eq!(stale["remote"], "gone");

    // The remote branch is back, tracking a commit without this branch's work.
    home.run("git -C code/local update-ref refs/remotes/origin/gone-work origin/main");
    let refused = act_on_worktree_row(&home, &repo, "remove_branch", stale);

    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr)
            .contains("remote is no longer gone since it was listed; nothing was removed"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );
    assert!(home.path("gone-work").exists());
    assert!(home.path("gone-work").join("work").exists());
    assert!(branches(&home, &repo).contains(&"gone-work".to_string()));
}
