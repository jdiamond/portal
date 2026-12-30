use super::harness::*;
use crate::config::SortBy;
use serde_json::{Value, json};
use std::collections::HashMap;

#[test]
fn the_repo_view_lists_git_repos_under_home_by_default() {
    let home = Home::new();
    home.repo("work/project");
    home.repo("Desktop/ignored");
    home.repo(".nvm/ignored");
    std::fs::create_dir(home.path("work/plain")).unwrap();
    let view = loaded("default_view = \"git-repos\"");

    let output = home.sh_in(&home.path("work"), &view.list.command, &view);
    let rows: Vec<Value> = output
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();

    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["name"], "work/project");
    assert!(rows[0]["path"].as_str().unwrap().ends_with("/work/project"));
    assert!(rows[0]["path"].as_str().unwrap().starts_with('/'));
}

#[test]
fn lists_git_repos_with_names_relative_to_root() {
    let home = Home::new();
    home.repo("code/zeta");
    home.repo("code/GitHub/org/project");
    home.repo("dotfiles");
    std::fs::create_dir(home.path("code/plain")).unwrap();
    std::fs::create_dir(home.path("code/.hidden")).unwrap();
    std::fs::write(home.path("code/notes.txt"), "not a directory").unwrap();

    let rows: Vec<Value> = home
        .run(&view().list.command)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();

    let summary: Vec<_> = rows
        .iter()
        .map(|row| (row["search_name"].clone(), row["name"].clone()))
        .collect();
    assert_eq!(
        summary,
        [
            (
                json!("code/GitHub/org/project"),
                json!("GitHub/org/project")
            ),
            (json!("code/zeta"), json!("zeta")),
            (json!("dotfiles"), json!("dotfiles")),
        ]
    );
    assert_eq!(rows[1]["path"], json!(home.path("code/zeta")));
}

#[test]
fn list_expands_roots_with_spaces_and_skips_missing() {
    let home = Home::new();
    for directory in [
        "work space/client one/app",
        "work space/client two/app",
        "notes",
        "elsewhere/tool",
    ] {
        home.repo(directory);
    }
    std::fs::create_dir(home.path("work space/plain")).unwrap();
    let outside = tempfile::tempdir().unwrap();
    let vendored = outside.path().join("vendored");
    std::fs::create_dir(&vendored).unwrap();
    home.run(&format!(
        "cd '{}' && git init -q --initial-branch=main",
        vendored.display()
    ));

    let rows = home.list(&format!(
        "~/work space\n~/notes\n~/elsewhere\n~/missing\n{}\n~/notes",
        outside.path().display()
    ));

    let mut names: Vec<_> = rows
        .iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "client one/app",
            "client two/app",
            "notes",
            "tool",
            "vendored"
        ]
    );
}

#[test]
fn open_uses_z_when_the_shell_has_it_and_cd_otherwise() {
    let home = Home::new();
    std::fs::create_dir_all(home.path("a dir")).unwrap();
    let open = script(&view().actions["open"])
        .replace("{{path}}", &format!("'{}'", home.path("a dir").display()));

    let with_z = home.run(&format!("z() {{ echo \"z got $1\"; }}\n{open}"));
    let without_z = home.run(&format!("PATH=/usr/bin:/bin\n{open}\npwd"));

    assert_eq!(
        with_z.trim(),
        format!("z got {}", home.path("a dir").display())
    );
    assert!(without_z.trim().ends_with("/a dir"), "got: {without_z}");
}

#[test]
fn frecency_scores_are_zoxide_output_or_nothing() {
    let home = Home::new();
    let SortBy::Score { command, .. } = view().sorts["frecency"].by.clone() else {
        panic!("`frecency` sorts by scores");
    };

    let without = home.run(&format!("PATH=/nowhere\n{command}"));
    let with = home.run(&format!(
        "mkdir bin; printf '#!/bin/sh\\necho \"  12.5 /a dir\"\\n' >bin/zoxide; chmod +x bin/zoxide\n\
         PATH=$PWD/bin:/usr/bin:/bin\n{command}"
    ));

    assert!(without.is_empty(), "got: {without}");
    let mut scores = HashMap::new();
    crate::sort::parse_score_line(with.trim_end(), 1, &mut scores).unwrap();
    assert!((scores["/a dir"] - 12.5).abs() < f64::EPSILON);
}

#[test]
fn details_never_lock_the_index_against_a_command_of_yours() {
    let home = Home::new();
    let repo = home.repo("code/busy");
    let index = home.path("code/busy/.git/index");
    let before = std::fs::read(&index).unwrap();
    // The file looks changed until it is read, which `status` would write down.
    home.run("touch -t 200001010000 code/busy/file");

    let details = home.details(&repo);
    let script = format!("'{}'", repo.display());
    let script = worktrees_view()
        .details
        .unwrap()
        .command
        .replace("{{path}}", &script);
    home.run(&script);

    assert_eq!(details["modified"], json!(false));
    assert!(std::fs::read(&index).unwrap() == before, "it was rewritten");
    home.run("git -C code/busy status");
    assert!(std::fs::read(&index).unwrap() != before, "as `status` does");
}

#[test]
fn details_of_a_clean_repo_without_an_upstream() {
    let home = Home::new();
    let repo = home.repo("code/clean");

    let details = home.details(&repo);

    assert_eq!(details["branch"], json!("main"));
    for field in ["upstream", "ahead", "behind", "stash"] {
        assert_eq!(details[field], Value::Null, "{field}");
    }
    for field in ["even", "staged", "modified", "untracked", "conflict"] {
        assert_eq!(details[field], json!(false), "{field}");
    }
}

#[test]
fn details_report_dirty_flags_and_stashes() {
    let home = Home::new();
    let repo = home.repo("code/dirty");
    home.run("cd code/dirty && echo stashed >> file && git stash push -q");
    home.run("cd code/dirty && echo staged >> file && git add file && echo more >> file");
    std::fs::write(repo.join("new"), "untracked").unwrap();

    let details = home.details(&repo);

    assert_eq!(details["staged"], json!(true));
    assert_eq!(details["modified"], json!(true));
    assert_eq!(details["untracked"], json!(true));
    assert_eq!(details["conflict"], json!(false));
    assert_eq!(details["stash"], json!(1));
}

#[test]
fn details_report_a_merge_conflict() {
    let home = Home::new();
    let repo = home.repo("code/conflict");
    home.run(
        "cd code/conflict && git checkout -qb side && echo side > file && git commit -qam side \
         && git checkout -q main && echo main > file && git commit -qam main",
    );
    assert!(
        !home
            .sh("cd code/conflict && git merge -q side")
            .status
            .success()
    );

    let details = home.details(&repo);

    assert_eq!(details["conflict"], json!(true));
    assert_eq!(details["staged"], json!(false));
    assert_eq!(details["modified"], json!(false));
}

#[test]
fn details_name_a_detached_head() {
    let home = Home::new();
    let repo = home.repo("code/detached");
    home.run("cd code/detached && git checkout -q --detach");
    let hash = home.run("cd code/detached && git rev-parse --short HEAD");

    let details = home.details(&repo);

    assert_eq!(
        details["branch"],
        json!(format!("(HEAD detached at {})", hash.trim()))
    );
}

#[test]
fn fetch_then_pull_brings_a_clone_up_to_date() {
    let home = Home::new();
    let local = home.repo_with_remote();
    assert_eq!(home.details(&local)["even"], json!(true));
    home.push_from_other();

    assert!(home.action("fetch", &local).status.success());
    let fetched = home.details(&local);
    assert_eq!(fetched["behind"], json!(1));
    assert_eq!(fetched["even"], json!(false));
    assert!(!local.join(".git/FETCH_HEAD").exists());

    assert!(home.action("pull", &local).status.success());
    let pulled = home.details(&local);
    assert_eq!(pulled["behind"], Value::Null);
    assert_eq!(pulled["even"], json!(true));
}

#[test]
fn details_count_commits_ahead_of_the_upstream() {
    let home = Home::new();
    let local = home.repo_with_remote();
    home.run("cd code/local && echo ahead >> file && git commit -qam ahead");

    let details = home.details(&local);

    assert_eq!(details["upstream"], json!("origin/main"));
    assert_eq!(details["ahead"], json!(1));
    assert_eq!(details["behind"], Value::Null);
}

#[test]
fn pull_refuses_to_merge_diverged_history() {
    let home = Home::new();
    let local = home.repo_with_remote();
    home.push_from_other();
    home.run("cd code/local && echo mine > mine && git add mine && git commit -qm mine");

    assert!(!home.action("pull", &local).status.success());
}

#[test]
fn only_pulling_everything_skips_a_branch_without_an_upstream() {
    let home = Home::new();
    let repo = home.repo("code/solo");

    assert!(home.action("pull_all", &repo).status.success());
    assert!(!home.action("pull", &repo).status.success());
}
