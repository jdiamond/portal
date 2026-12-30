use super::git_worktrees::{branches, listed_worktrees};
use super::harness::*;
use crate::item::Item;
use crate::keymap::ActionKind;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Output;

const AWKWARD: [&str; 6] = [
    "zoë/張#1",
    "say\"hi\"-'x'",
    "$HOME-`ls`",
    "a;b|c&d",
    "%h(1)",
    "file",
];

/// A clone, `local`, on `main`, with a branch for each way one can stand with
/// its remote, and `elsewhere`, checked out in another worktree.
pub(super) fn repo_with_branches(home: &Home) -> PathBuf {
    let repo = home.repo_with_remote();
    home.run(
        "cd code/local \
         && new() { git switch -q -c \"$1\" main && git commit -q --allow-empty -m \"$1\"; } \
         && new gone && git push -q -u origin gone && git -C ../../remote.git update-ref -d refs/heads/gone \
         && new tracked && git push -q -u origin tracked && git commit -q --allow-empty -m more \
         && new pushed && git push -q origin pushed \
         && new wip \
         && git switch -q main && git branch merged \
         && git worktree add -q ../../other-tree -b elsewhere \
         && git fetch -q --prune",
    );
    repo
}

/// The `branches` list command, run on `repo`.
pub(super) fn branches_list(home: &Home, repo: &Path) -> Output {
    let view = branches_view();
    home.command(&view.list.command)
        .envs(view.env().unwrap())
        .env("repo", repo)
        .output()
        .unwrap()
}

/// What the `branches` list reports for a repository, by branch name.
pub(super) fn listed_branches(
    home: &Home,
    repo: &Path,
) -> std::collections::HashMap<String, Value> {
    let output = branches_list(home, repo);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .map(|row| (row["name"].as_str().unwrap().to_string(), row))
        .collect()
}

/// Run a git command on `repo` with `name` as `$name`, so it needs no quoting.
pub(super) fn git_on(home: &Home, repo: &Path, script: &str, name: &str) -> Output {
    home.command(script)
        .current_dir(repo)
        .env("name", name)
        .output()
        .unwrap()
}

pub(super) fn current_branch(home: &Home, repo: &Path) -> String {
    let output = git_on(home, repo, "git branch --show-current", "");
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

/// Run one of the `branches` view's actions on a row, as Portal does.
pub(super) fn act_on_branch(home: &Home, repo: &Path, action: &str, row: &Value) -> Output {
    let command = script(&branches_view().actions[action]).to_string();
    home.act(&fill_item(&command, row), repo)
}

#[test]
fn the_branches_view_says_how_each_branch_stands() {
    let home = Home::new();
    let repo = repo_with_branches(&home);

    let rows = listed_branches(&home, &repo);

    assert_eq!(rows.len(), 7, "{rows:?}");
    let remote = |name: &str| rows[name]["remote"].as_str().unwrap();
    assert_eq!(remote("gone"), "gone");
    assert_eq!(remote("tracked"), "tracking");
    assert_eq!(remote("pushed"), "pushed");
    assert_eq!(remote("wip"), "local");
    assert_eq!(remote("main"), "tracking");
    for (name, merged) in [("main", true), ("merged", true), ("elsewhere", true)] {
        assert_eq!(rows[name]["merged"], merged, "{name}");
    }
    for name in ["gone", "tracked", "pushed", "wip"] {
        assert_eq!(rows[name]["merged"], false, "{name}");
    }
    assert_eq!(rows["tracked"]["ahead"], 1);
    assert!(rows["tracked"]["behind"].is_null());
    assert_eq!(rows["tracked"]["even"], false);
    assert_eq!(rows["main"]["even"], true);
    assert_eq!(rows["wip"]["even"], false);
    // Only the branch checked out here is marked, and only the one checked out
    // in another worktree names it.
    for (name, row) in &rows {
        assert_eq!(row["current"], name == "main", "{name}");
        assert_eq!(row["id"], format!("refs/heads/{name}"));
        assert!(row["committed"].is_number() && row["age"].is_string());
        let worktree = (name == "elsewhere").then_some("other-tree");
        assert_eq!(row["worktree"].as_str(), worktree, "{name}");
    }
    // Seen from that worktree it's the other way round.
    let rows = listed_branches(&home, &home.path("other-tree"));
    assert_eq!(rows["elsewhere"]["current"], true);
    assert!(rows["elsewhere"]["worktree"].is_null());
    assert_eq!(rows["main"]["worktree"], "local");
}

#[test]
fn listing_branches_and_worktrees_in_a_treeless_clone_does_not_need_the_base_tree() {
    let home = Home::new();
    home.repo("seed");
    let remote = home.path("remote.git");
    let worktree = home.path("gone-wt");
    home.run(&format!(
        "git clone -q --bare seed '{remote}' \
         && git -C '{remote}' config uploadpack.allowFilter true \
         && git clone -q --filter=tree:0 --no-checkout --no-local 'file://{remote}' code/local \
         && git -C code/local branch gone main \
         && git -C code/local update-ref refs/remotes/origin/gone refs/heads/main \
         && git -C code/local branch --set-upstream-to=origin/gone gone \
         && git -C code/local update-ref -d refs/remotes/origin/gone \
         && git -C code/local worktree add -q --no-checkout '{worktree}' gone \
         && rm -rf '{remote}'",
        remote = remote.display(),
        worktree = worktree.display()
    ));
    let repo = home.path("code/local");

    let rows = listed_branches(&home, &repo);
    assert_eq!(rows["main"]["merged"], true, "{}", rows["main"]);
    assert_eq!(rows["gone"]["remote"], "gone");
    assert_eq!(rows["gone"]["merged"], true, "{}", rows["gone"]);
    assert!(rows["gone"]["risk"].is_null(), "{}", rows["gone"]);
    assert!(rows["main"]["base"].is_string(), "{}", rows["main"]);

    let worktrees = listed_worktrees(&home, &repo);
    assert_eq!(worktrees["local"]["branch"], "main");
    assert_eq!(worktrees["gone-wt"]["branch"], "gone");
    assert_eq!(worktrees["gone-wt"]["remote"], "gone");
    assert_eq!(
        worktrees["gone-wt"]["merged"], true,
        "{}",
        worktrees["gone-wt"]
    );
    assert!(
        worktrees["gone-wt"]["risk"].is_null(),
        "{}",
        worktrees["gone-wt"]
    );
}

#[test]
fn a_signed_base_commit_does_not_confuse_the_base_tree() {
    let home = Home::new();
    home.repo("seed");
    home.run(
        "git clone -q --bare seed remote.git && git clone -q remote.git code/local \
         && ssh-keygen -q -t ed25519 -N '' -f key \
         && git -C code/local config gpg.format ssh \
         && git -C code/local config user.signingkey \"$PWD/key\" \
         && git -C code/local config log.showSignature true \
         && git -C code/local switch -q -c gone main \
         && echo squash > code/local/squash-file && git -C code/local add squash-file \
         && git -C code/local commit -qm gone \
         && git -C code/local push -q -u origin gone \
         && git -C remote.git update-ref -d refs/heads/gone \
         && git -C code/local switch -q main \
         && git -C code/local worktree add -q ../../gone-wt gone \
         && echo squash > code/local/squash-file && git -C code/local add squash-file \
         && git -C code/local -c commit.gpgSign=true commit -qm signed-on-main \
         && git -C code/local push -q origin main \
         && git -C code/local fetch -q --prune",
    );
    let repo = home.path("code/local");

    let rows = listed_branches(&home, &repo);
    assert_eq!(rows["gone"]["remote"], "gone");
    assert_eq!(rows["gone"]["merged"], false);
    assert!(rows["gone"]["risk"].is_null(), "{}", rows["gone"]);

    let worktrees = listed_worktrees(&home, &repo);
    assert_eq!(worktrees["gone-wt"]["remote"], "gone");
    assert_eq!(worktrees["gone-wt"]["merged"], false);
    assert!(
        worktrees["gone-wt"]["risk"].is_null(),
        "{}",
        worktrees["gone-wt"]
    );
}

#[test]
fn a_local_base_name_that_is_also_a_path_still_has_a_base_tree() {
    let home = Home::new();
    home.repo("code/collide");
    home.run(
        "cd code/collide \
         && mkdir main && echo dir > main/file && git add main && git commit -qm dir \
         && git switch -q -c squash main \
         && echo same > same-file && git add same-file && git commit -qm squash \
         && git remote add origin . \
         && git update-ref refs/remotes/origin/squash main \
         && git branch --set-upstream-to=origin/squash squash \
         && git update-ref -d refs/remotes/origin/squash \
         && git switch -q main \
         && echo same > same-file && git add same-file && git commit -qm same-on-main \
         && git worktree add -q ../../squash-wt squash",
    );
    let repo = home.path("code/collide");

    let rows = listed_branches(&home, &repo);
    assert_eq!(rows["main"]["merged"], true, "{}", rows["main"]);
    assert_eq!(rows["squash"]["remote"], "gone");
    assert_eq!(rows["squash"]["merged"], false, "{}", rows["squash"]);
    assert!(rows["squash"]["risk"].is_null(), "{}", rows["squash"]);

    let worktrees = listed_worktrees(&home, &repo);
    assert_eq!(worktrees["squash-wt"]["branch"], "squash");
    assert_eq!(worktrees["squash-wt"]["remote"], "gone");
    assert_eq!(
        worktrees["squash-wt"]["merged"], false,
        "{}",
        worktrees["squash-wt"]
    );
    assert!(
        worktrees["squash-wt"]["risk"].is_null(),
        "{}",
        worktrees["squash-wt"]
    );
}

#[test]
fn a_branch_behind_and_one_tracking_a_local_branch_are_told_apart() {
    let home = Home::new();
    let repo = home.repo_with_remote();
    home.push_from_other();
    home.run(
        "cd code/local && git fetch -q && git branch --track child main \
         && git branch base && git branch --track orphan base && git branch -q -D base",
    );

    let rows = listed_branches(&home, &repo);

    assert_eq!(rows["main"]["behind"], 1);
    // Another local branch is no remote, and one that was deleted leaves no
    // reason to force deleting what tracked it.
    assert_eq!(rows["child"]["remote"], "local");
    assert_eq!(rows["orphan"]["remote"], "local");
}

#[test]
fn a_branch_tracking_a_deleted_local_branch_is_not_gone_and_has_no_risk() {
    let home = Home::new();
    let repo = home.repo_with_remote();
    home.run(
        "cd code/local \
         && git branch base main && git branch --track orphan base && git switch -q orphan \
         && echo orphan > orphan-file && git add orphan-file && git commit -qm orphan \
         && git branch -q -D base",
    );

    let rows = listed_branches(&home, &repo);

    assert_eq!(rows["orphan"]["remote"], "local");
    assert!(rows["orphan"]["risk"].is_null(), "{}", rows["orphan"]);
    assert_eq!(rows["orphan"]["merged"], false);
}

#[test]
fn the_branches_view_lists_what_it_can_of_unusual_repositories() {
    let home = Home::new();
    home.run("git init -q code/unborn");
    assert!(listed_branches(&home, &home.path("code/unborn")).is_empty());

    // Detached, so no branch is checked out, and with no default branch there
    // is nothing to have merged into.
    let repo = home.repo("code/solo");
    home.run("cd code/solo && git branch -m topic && git switch -q --detach");
    let rows = listed_branches(&home, &repo);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows["topic"]["current"], false);
    assert_eq!(rows["topic"]["remote"], "local");
    assert!(rows["topic"]["merged"].is_null());

    // A bare repository has a `HEAD` but nothing checked out.
    home.run("git clone -q --bare code/solo bare.git && git -C bare.git branch other topic");
    home.run("git -C bare.git symbolic-ref HEAD refs/heads/topic");
    let rows = listed_branches(&home, &home.path("bare.git"));
    for row in rows.values() {
        assert_eq!(row["current"], false, "{row}");
        assert!(row["worktree"].is_null(), "{row}");
    }
    assert_eq!(rows.len(), 2);

    let output = branches_list(&home, &home.path("code"));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("is not a Git repository"));
}

#[test]
fn awkward_branch_names_are_listed_switched_to_and_deleted() {
    let home = Home::new();
    let repo = home.repo("code/odd");
    for name in AWKWARD {
        assert!(
            git_on(&home, &repo, "git branch -- \"$name\"", name)
                .status
                .success()
        );
    }
    // `git branch` won't make this one, but plumbing and remotes can.
    home.run("git -C code/odd update-ref refs/heads/-f HEAD");
    // A tag of the same name doesn't take its place.
    home.run("git -C code/odd tag file");

    let rows = listed_branches(&home, &repo);

    for name in AWKWARD.into_iter().chain(["-f"]) {
        let row = &rows[name];
        let switched = act_on_branch(&home, &repo, "switch", row);
        assert!(
            switched.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&switched.stderr)
        );
        assert_eq!(current_branch(&home, &repo), name);
        home.run("git -C code/odd switch -q main");
        let deleted = act_on_branch(&home, &repo, "delete", row);
        assert!(
            deleted.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&deleted.stderr)
        );
    }
    assert_eq!(branches(&home, &repo), ["main"]);
}

#[test]
fn switching_neither_creates_a_branch_nor_loses_changes() {
    let home = Home::new();
    let repo = repo_with_branches(&home);
    let rows = listed_branches(&home, &repo);
    let refused = |row: &Value| {
        let output = act_on_branch(&home, &repo, "switch", row);
        assert!(!output.status.success(), "{row}");
        assert_eq!(current_branch(&home, &repo), "main", "{row}");
        String::from_utf8_lossy(&output.stderr).into_owned()
    };

    // Another worktree has it.
    assert!(refused(&rows["elsewhere"]).contains("elsewhere"));
    // Deleted since it was listed: the remote's isn't used to make it again.
    home.run("git -C code/local branch -q -D pushed");
    refused(&rows["pushed"]);
    assert!(!branches(&home, &repo).contains(&"pushed".to_string()));
    // Changes that would be lost.
    home.run("cd code/local && git switch -q wip && echo mine > file && git commit -qam mine && git switch -q main && echo dirty > file");
    assert!(refused(&rows["wip"]).contains("overwritten"));
    assert_eq!(
        std::fs::read_to_string(repo.join("file")).unwrap(),
        "dirty\n"
    );
}

#[test]
fn deleting_a_branch_forces_only_where_the_remote_is_gone() {
    let home = Home::new();
    let repo = repo_with_branches(&home);
    let rows = listed_branches(&home, &repo);
    let delete = |name: &str| act_on_branch(&home, &repo, "delete", &rows[name]);
    let kept = |name: &str| branches(&home, &repo).contains(&name.to_string());

    // Never merged, as after a squash, but its remote is gone.
    assert!(delete("gone").status.success());
    assert!(!kept("gone"));
    // Merged, so the safe delete does it.
    assert!(delete("merged").status.success());
    assert!(!kept("merged"));
    // Never pushed and not merged.
    let refused = delete("wip");
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("not fully merged"));
    assert!(kept("wip"));
    // Checked out, here or elsewhere.
    for name in ["main", "elsewhere"] {
        assert!(!delete(name).status.success(), "{name}");
        assert!(kept(name), "{name}");
    }
}

#[test]
fn deleting_a_branch_asks_and_says_when_it_forces() {
    let home = Home::new();
    let repo = repo_with_branches(&home);
    let rows = listed_branches(&home, &repo);
    let view = branches_view();
    let ActionKind::Run(command) = &view.actions["delete"].kind else {
        panic!("`delete` runs a command");
    };
    let ask = |name: &str, count: usize| {
        let item = item_of(&rows[name]);
        let items = vec![item.clone(); count];
        let question = command.confirm.as_ref().expect("it asks");
        question.ask(&scope(&view, Some(&item)), &items).unwrap()
    };

    assert_eq!(ask("merged", 1), "Delete branch merged, if it is merged?");
    assert_eq!(
        ask("gone", 1),
        "Delete branch gone, forcing it, since its remote is gone?"
    );
    assert_eq!(
        ask("merged", 3),
        "Delete branches, if they are merged, forcing those whose remote is gone?"
    );
}

/// A clone with gone branches for every way merging into the default branch can
/// go: `gone-clean` has work not in `main`, `gone-conflict` conflicts with it,
/// `gone-merged` was merged, `gone-squash` has the same work already squashed
/// onto `main`, and `wip` is local and unmerged.
pub(super) fn repo_with_gone_work(home: &Home) -> PathBuf {
    let repo = home.repo_with_remote();
    home.run(
        "cd code/local \
         && git switch -q -c gone-clean main && echo clean > gone-clean-file && git add gone-clean-file \
         && git commit -qm clean && git push -q -u origin gone-clean \
         && git switch -q -c gone-conflict main && echo branch > file && git commit -qam conflict \
         && git push -q -u origin gone-conflict \
         && git switch -q -c gone-merged main && echo merged > merged-file && git add merged-file \
         && git commit -qm merged && git push -q -u origin gone-merged \
         && git switch -q -c gone-squash main && echo squash > squash-file && git add squash-file \
         && git commit -qm squash && git push -q -u origin gone-squash \
         && git switch -q -c wip main && echo wip > wip-file && git add wip-file \
         && git commit -qm wip \
         && git switch -q main \
         && echo main > file && git commit -qam main \
         && echo squash > squash-file && git add squash-file && git commit -qm squash-on-main \
         && git merge -q --no-edit gone-merged \
         && git push -q origin main gone-merged \
         && git -C ../../remote.git update-ref -d refs/heads/gone-clean \
         && git -C ../../remote.git update-ref -d refs/heads/gone-conflict \
         && git -C ../../remote.git update-ref -d refs/heads/gone-merged \
         && git -C ../../remote.git update-ref -d refs/heads/gone-squash \
         && git fetch -q --prune",
    );
    repo
}

#[test]
fn gone_branches_warn_when_their_work_would_be_lost() {
    let home = Home::new();
    let repo = repo_with_gone_work(&home);
    let rows = listed_branches(&home, &repo);
    let view = branches_view();
    let ActionKind::Run(command) = &view.actions["delete"].kind else {
        panic!("`delete` runs a command");
    };
    let question = command.confirm.as_ref().expect("it asks");
    let ask = |name: &str| {
        let item = item_of(&rows[name]);
        question
            .ask(&scope(&view, Some(&item)), std::slice::from_ref(&item))
            .unwrap()
    };

    assert_eq!(
        rows["gone-clean"]["risk"], "changes",
        "{}",
        rows["gone-clean"]
    );
    assert_eq!(rows["gone-conflict"]["risk"], "conflict");
    assert!(rows["gone-merged"]["risk"].is_null());
    assert!(rows["gone-squash"]["risk"].is_null());
    assert!(rows["wip"]["risk"].is_null());
    assert_eq!(rows["gone-clean"]["base"], "origin/main");
    assert_eq!(rows["gone-clean"]["commit"].as_str().unwrap().len(), 40);

    // A clean merge with work not in the default branch says work will be lost.
    let clean = ask("gone-clean");
    assert!(clean.contains("work will be lost"), "{clean}");
    assert!(clean.contains("origin/main"), "{clean}");
    // A conflicting branch says so too.
    let conflict = ask("gone-conflict");
    assert!(conflict.contains("work will be lost"), "{conflict}");
    assert!(conflict.contains("conflicts"), "{conflict}");
    // Already merged, squashed same content, and non-gone branches keep the
    // ordinary questions.
    assert!(
        !ask("gone-merged").contains("lost"),
        "{}",
        ask("gone-merged")
    );
    assert!(
        !ask("gone-squash").contains("lost"),
        "{}",
        ask("gone-squash")
    );
    assert_eq!(ask("wip"), "Delete branch wip, if it is merged?");

    // The warning for several rows looks at all of them, not only the one the
    // question names.
    let safe = item_of(&rows["gone-merged"]);
    let risky = item_of(&rows["gone-clean"]);
    let conflict_item = item_of(&rows["gone-conflict"]);
    let risky_named = |name: &str| {
        let mut item = risky.clone();
        item.id = format!("refs/heads/{name}");
        item.set_value("name", json!(name));
        item.set_value("risk", json!("changes"));
        item
    };
    let unknown_named = |name: &str| {
        let mut item = safe.clone();
        item.id = format!("refs/heads/{name}");
        item.set_value("name", json!(name));
        item.set_value("remote", json!("gone"));
        item.set_value("risk", json!("unknown"));
        item
    };
    let ask_items = |items: &[Item]| question.ask(&scope(&view, Some(&items[0])), items).unwrap();

    let one_risky = ask_items(&[safe.clone(), risky.clone()]);
    assert!(
        one_risky.contains("Branch gone-clean has work"),
        "{one_risky}"
    );
    assert!(one_risky.contains("work will be lost"), "{one_risky}");
    assert!(!one_risky.contains("could not check"), "{one_risky}");

    let both_risky = ask_items(&[safe.clone(), risky.clone(), conflict_item.clone()]);
    assert!(both_risky.contains("work will be lost"), "{both_risky}");
    assert!(
        both_risky.contains("Branches gone-clean and gone-conflict have work"),
        "{both_risky}"
    );
    assert!(!both_risky.contains("2 of them"), "{both_risky}");

    let many_risky = ask_items(&[
        safe.clone(),
        risky.clone(),
        conflict_item,
        risky_named("gone-three"),
    ]);
    assert!(
        many_risky.contains("Branches gone-clean and 2 others have work"),
        "{many_risky}"
    );
    assert!(many_risky.contains("work will be lost"), "{many_risky}");

    let unknown_a = unknown_named("unknown-a");
    let unknown_b = unknown_named("unknown-b");
    let unknown_c = unknown_named("unknown-c");
    let one_unknown = ask_items(&[safe.clone(), unknown_a.clone()]);
    assert!(
        one_unknown.contains(
            "Could not check whether branch unknown-a is merged, so its work may be lost"
        ),
        "{one_unknown}"
    );
    let two_unknown = ask_items(&[safe.clone(), unknown_a.clone(), unknown_b.clone()]);
    assert!(two_unknown.contains("Could not check"), "{two_unknown}");
    assert!(
        two_unknown.contains("branches unknown-a and unknown-b are merged"),
        "{two_unknown}"
    );
    assert!(
        two_unknown.contains("their work may be lost"),
        "{two_unknown}"
    );

    let many_unknown = ask_items(&[
        safe.clone(),
        unknown_a.clone(),
        unknown_b.clone(),
        unknown_c.clone(),
    ]);
    assert!(
        many_unknown.contains("unknown-a and 2 others are merged"),
        "{many_unknown}"
    );
    assert!(
        many_unknown.contains("their work may be lost"),
        "{many_unknown}"
    );

    let mixed_one = ask_items(&[risky.clone(), unknown_a.clone()]);
    assert!(mixed_one.contains("work will be lost"), "{mixed_one}");
    assert!(mixed_one.contains("could not check"), "{mixed_one}");
    assert!(
        mixed_one.contains("Branch gone-clean has work"),
        "{mixed_one}"
    );
    assert!(
        mixed_one.contains("whether branch unknown-a is merged, so its work may be lost"),
        "{mixed_one}"
    );

    let mixed_many_unknown = ask_items(&[risky.clone(), unknown_a, unknown_b, unknown_c]);
    assert!(
        mixed_many_unknown.contains("Branch gone-clean has work"),
        "{mixed_many_unknown}"
    );
    assert!(
        mixed_many_unknown
            .contains("whether unknown-a and 2 others are merged, so their work may be lost"),
        "{mixed_many_unknown}"
    );

    let safe_other = item_of(&rows["gone-squash"]);
    let all_safe = ask_items(&[safe.clone(), safe_other]);
    assert!(!all_safe.contains("lost"), "{all_safe}");

    // Both kinds are still deleted as before.
    assert!(
        act_on_branch(&home, &repo, "delete", &rows["gone-clean"])
            .status
            .success()
    );
    assert!(!branches(&home, &repo).contains(&"gone-clean".to_string()));
    assert!(
        act_on_branch(&home, &repo, "delete", &rows["gone-squash"])
            .status
            .success()
    );
    assert!(!branches(&home, &repo).contains(&"gone-squash".to_string()));
}

#[test]
fn a_gone_branch_with_no_default_branch_says_it_could_not_check() {
    let home = Home::new();
    home.repo("seed");
    home.run(
        "git clone -q --bare seed remote.git && git clone -q remote.git code/local \
         && git -C code/local branch -m trunk \
         && git -C remote.git branch -m main trunk \
         && git -C code/local fetch -q --prune \
         && git -C code/local switch -q -c gone trunk \
         && echo work > code/local/work && git -C code/local add work \
         && git -C code/local commit -qm gone \
         && git -C code/local push -q -u origin gone \
         && git -C remote.git update-ref -d refs/heads/gone \
         && git -C code/local fetch -q --prune \
         && git -C code/local symbolic-ref -d refs/remotes/origin/HEAD",
    );
    let repo = home.path("code/local");
    let rows = listed_branches(&home, &repo);

    assert_eq!(rows["gone"]["remote"], "gone");
    assert!(rows["gone"]["base"].is_null());
    assert_eq!(rows["gone"]["risk"], "unknown");
    let view = branches_view();
    let ActionKind::Run(command) = &view.actions["delete"].kind else {
        panic!("`delete` runs a command");
    };
    let item = item_of(&rows["gone"]);
    let asked = command
        .confirm
        .as_ref()
        .unwrap()
        .ask(&scope(&view, Some(&item)), std::slice::from_ref(&item))
        .unwrap();
    assert!(asked.contains("could not check"), "{asked}");
    assert!(asked.contains("may be lost"), "{asked}");
    assert!(!asked.contains("work will be lost"), "{asked}");
}

#[test]
fn the_default_branch_itself_gone_has_unknown_risk_in_both_views() {
    let home = Home::new();
    let repo = home.repo_with_remote();
    home.run(
        "cd code/local \
         && echo work > work && git add work && git commit -qm work \
         && git -C ../../remote.git update-ref -d refs/heads/main \
         && git fetch -q --prune \
         && git symbolic-ref -d refs/remotes/origin/HEAD",
    );

    let rows = listed_branches(&home, &repo);
    assert_eq!(rows["main"]["remote"], "gone");
    assert_eq!(rows["main"]["base"], "main");
    assert_eq!(rows["main"]["risk"], "unknown", "{}", rows["main"]);

    let worktrees = listed_worktrees(&home, &repo);
    assert_eq!(worktrees["local"]["branch"], "main");
    assert_eq!(worktrees["local"]["remote"], "gone");
    assert_eq!(worktrees["local"]["base"], "main");
    assert_eq!(
        worktrees["local"]["risk"], "unknown",
        "{}",
        worktrees["local"]
    );
}

#[test]
fn deleting_a_branch_whose_remote_is_restored_does_not_force_it() {
    let home = Home::new();
    let repo = repo_with_gone_work(&home);
    let rows = listed_branches(&home, &repo);
    let stale = &rows["gone-clean"];

    // The remote branch is back at a commit that doesn't have the local work.
    home.run("git -C code/local update-ref refs/remotes/origin/gone-clean origin/main");
    let refused = act_on_branch(&home, &repo, "delete", stale);

    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("not fully merged"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );
    assert!(branches(&home, &repo).contains(&"gone-clean".to_string()));
}

#[test]
fn deleting_stale_selected_branch_rows_is_refused() {
    let home = Home::new();
    let repo = repo_with_branches(&home);
    let rows = listed_branches(&home, &repo);
    let stale_merged = &rows["merged"];

    // The branch moved after it was listed.
    home.run("cd code/local && git commit -q --allow-empty -m moved && git branch -f merged HEAD");
    let moved = act_on_branch(&home, &repo, "delete", stale_merged);
    assert!(!moved.status.success());
    assert!(
        String::from_utf8_lossy(&moved.stderr).contains("has moved since it was listed"),
        "{}",
        String::from_utf8_lossy(&moved.stderr)
    );
    assert!(branches(&home, &repo).contains(&"merged".to_string()));

    // The branch disappeared after it was listed.
    let stale_gone = &rows["gone"];
    home.run("git -C code/local update-ref -d refs/heads/gone");
    let missing = act_on_branch(&home, &repo, "delete", stale_gone);
    assert!(!missing.status.success());
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("no longer exists"),
        "{}",
        String::from_utf8_lossy(&missing.stderr)
    );

    // A branch recreated at a different commit also doesn't match the snapshot.
    home.run("git -C code/local branch gone HEAD");
    let recreated = act_on_branch(&home, &repo, "delete", stale_gone);
    assert!(!recreated.status.success());
    assert!(
        String::from_utf8_lossy(&recreated.stderr).contains("has moved since it was listed"),
        "{}",
        String::from_utf8_lossy(&recreated.stderr)
    );
    assert!(branches(&home, &repo).contains(&"gone".to_string()));
}
