//! Runs the shell commands of the embedded `repos` and `dirs` views against real git
//! repositories in a temporary home directory.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use portal::config::{Config, ViewConfig};
use serde_json::{Value, json};
use tempfile::TempDir;

struct Home(TempDir);

impl Home {
    fn new() -> Self {
        let home = Self(tempfile::tempdir().unwrap());
        std::fs::create_dir(home.path("code")).unwrap();
        home
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.0.path().join(relative)
    }

    /// Run a shell script isolated from the user's home and git config.
    fn sh(&self, script: &str) -> Output {
        Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .current_dir(self.0.path())
            .envs(view().env().unwrap())
            .env("HOME", self.0.path())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .output()
            .unwrap()
    }

    fn run(&self, script: &str) -> String {
        let output = self.sh(script);
        assert!(
            output.status.success(),
            "{script}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    /// A repository with one commit on `main`.
    fn repo(&self, relative: &str) -> PathBuf {
        let path = self.path(relative);
        std::fs::create_dir_all(&path).unwrap();
        self.run(&format!(
            "cd '{}' && git init -q --initial-branch=main && echo one > file \
             && git add file && git commit -qm one",
            path.display()
        ));
        path
    }

    /// A bare `remote.git`, a clone of it at `code/local`, and a second clone
    /// at `other` for pushing new commits.
    fn repo_with_remote(&self) -> PathBuf {
        self.repo("seed");
        self.run(
            "git clone -q --bare seed remote.git && git clone -q remote.git code/local \
             && git clone -q remote.git other",
        );
        self.path("code/local")
    }

    fn push_from_other(&self) {
        self.run("cd other && echo two >> file && git commit -qam two && git push -q");
    }

    /// Run a view's command from a directory, with the settings Portal passes.
    fn sh_in(&self, directory: &Path, script: &str, view: &ViewConfig) -> String {
        let output = Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .current_dir(directory)
            .envs(view.env().unwrap())
            .env("HOME", self.0.path())
            // The shell reports the directory it is in, not an inherited one.
            .env_remove("PWD")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{script}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    /// The rows the source lists when `dirs` is set to these patterns.
    fn list(&self, dirs: &str) -> Vec<Value> {
        let script = format!("dirs='{dirs}'\n{}", view().source.command);
        self.run(&script)
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    /// The fields the details command reports for one directory.
    fn details(&self, path: &Path) -> Value {
        let command = fill(&view().details.unwrap().command, path);
        let output = self.run(&command);
        if output.trim().is_empty() {
            return Value::Null;
        }
        serde_json::from_str(&output).unwrap()
    }

    fn action(&self, name: &str, path: &Path) -> Output {
        self.sh(&fill(&view().actions[name].run, path))
    }
}

/// The view a fresh install starts on, or the one this config puts first.
fn loaded(config: &str) -> ViewConfig {
    let temp = tempfile::tempdir().unwrap();
    let config_path = temp.path().join("config.toml");
    std::fs::write(&config_path, config).unwrap();
    Config::load(Some(config_path)).unwrap().active_view()
}

/// The repo view, listing directories in the places a test creates them.
fn view() -> ViewConfig {
    loaded(
        r#"
view_files = ["builtin:repos"]
[views.repos.vars]
dirs = ["~/code/*", "~/code/GitHub/*/*", "~/dotfiles"]
"#,
    )
}

fn fill(command: &str, path: &Path) -> String {
    command.replace("{{path}}", &format!("'{}'", path.display()))
}

#[test]
fn an_empty_config_starts_on_the_dirs_view() {
    assert_eq!(loaded("").name, "dirs");
}

#[test]
fn the_dirs_view_lists_everything_below_the_current_directory() {
    let home = Home::new();
    for path in [
        "a/deep/nested",
        "a/.hidden/inside",
        "a/node_modules/package",
        "Library/inside",
        "b/Library",
        "with space",
    ] {
        std::fs::create_dir_all(home.path(path)).unwrap();
    }

    let output = home.sh_in(&home.path(""), &loaded("").source.command, &loaded(""));
    let mut names: Vec<&str> = output
        .lines()
        .map(|line| line.split_once('\t').unwrap().1)
        .collect();
    // Shallow directories lead.
    assert!(!names[0].contains('/'));
    names.sort();
    names.dedup();

    assert_eq!(
        names,
        [
            "a",
            "a/deep",
            "a/deep/nested",
            "b",
            "b/Library",
            "code",
            "with space"
        ]
    );
}

#[test]
fn the_repo_view_lists_the_current_directory_by_default() {
    let home = Home::new();
    home.repo("work/project");
    std::fs::create_dir(home.path("work/plain")).unwrap();
    let view = loaded("view_files = [\"builtin:repos\"]");

    let output = home.sh_in(&home.path("work"), &view.source.command, &view);
    let rows: Vec<Value> = output
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();

    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1]["name"], "project");
    assert_eq!(rows[1]["is_git"], true);
    assert!(rows[1]["path"].as_str().unwrap().ends_with("/work/project"));
    assert!(rows[1]["path"].as_str().unwrap().starts_with('/'));
}

#[test]
fn the_examples_view_copies_a_view_without_overwriting() {
    let home = Home::new();
    let config_path = home.path("portal/config.toml");
    std::fs::create_dir(home.path("portal")).unwrap();
    std::fs::write(&config_path, "").unwrap();
    let mut view = Config::load(Some(config_path.clone()))
        .unwrap()
        .view_configs()
        .into_iter()
        .find(|view| view.name == "examples")
        .unwrap();
    // Under test, the running executable isn't Portal.
    for (name, value) in &mut view.portal_env {
        if name == "PORTAL" {
            *value = env!("CARGO_BIN_EXE_portal").into();
        }
    }
    let run = |command: &str| {
        let command = command.replace("{{name}}", "'repos'");
        home.sh_in(&home.path(""), &command, &view)
    };

    let listed = run(&view.source.command);
    let names: Vec<&str> = listed
        .lines()
        .map(|line| line.split_once('\t').unwrap().0)
        .collect();
    assert_eq!(names, ["dirs", "repos", "npm-global"]);

    let details = &view.details.as_ref().unwrap().command;
    assert_eq!(run(details).trim(), r#"{"status": null}"#);
    run(&view.actions["install"].run);
    assert_eq!(run(details).trim(), r#"{"status": "installed"}"#);

    // The copy is a view Portal loads, and installing again leaves it alone.
    let installed = home.path("portal/views/repos.toml");
    let loaded = Config::load(Some(config_path)).unwrap();
    assert_eq!(loaded.active_view().name, "repos");
    std::fs::write(&installed, "changed").unwrap();
    let again = format!("! ( {} )", view.actions["install"].run);
    run(&again);
    assert_eq!(std::fs::read_to_string(&installed).unwrap(), "changed");
}

#[test]
fn source_lists_directories_with_short_names() {
    let home = Home::new();
    home.repo("code/zeta");
    home.repo("code/GitHub/org/project");
    home.repo("dotfiles");
    std::fs::create_dir(home.path("code/plain")).unwrap();
    std::fs::create_dir(home.path("code/.hidden")).unwrap();
    std::fs::write(home.path("code/notes.txt"), "not a directory").unwrap();

    let rows: Vec<Value> = home
        .run(&view().source.command)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();

    let summary: Vec<_> = rows
        .iter()
        .map(|row| {
            (
                row["search_name"].clone(),
                row["name"].clone(),
                row["is_git"].clone(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (json!("code/GitHub"), json!("GitHub"), json!(false)),
            (
                json!("code/GitHub/org/project"),
                json!("org/project"),
                json!(true)
            ),
            (json!("code/plain"), json!("plain"), json!(false)),
            (json!("code/zeta"), json!("zeta"), json!(true)),
            (json!("dotfiles"), json!("dotfiles"), json!(true)),
        ]
    );
    assert_eq!(rows[3]["path"], json!(home.path("code/zeta")));
}

#[test]
fn source_expands_whatever_patterns_it_is_given() {
    let home = Home::new();
    for directory in [
        "work space/client one/app",
        "work space/client two/app",
        "notes",
        "elsewhere/tool",
    ] {
        std::fs::create_dir_all(home.path(directory)).unwrap();
    }
    let outside = tempfile::tempdir().unwrap();
    std::fs::create_dir(outside.path().join("vendored")).unwrap();

    let rows = home.list(&format!(
        "~/work space/*/*\n~/notes\n~/elsewhere/t*\n~/missing/*\n{}/*\n~/notes",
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
    let open = view().actions["open"]
        .run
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
    let command = view().sorts["frecency"].command.clone().unwrap();

    let without = home.run(&format!("PATH=/nowhere\n{command}"));
    let with = home.run(&format!(
        "mkdir bin; printf '#!/bin/sh\\necho \"  12.5 /a dir\"\\n' >bin/zoxide; chmod +x bin/zoxide\n\
         PATH=$PWD/bin:/usr/bin:/bin\n{command}"
    ));

    assert!(without.is_empty(), "got: {without}");
    let scores = portal::sort::parse_scores(&with).unwrap();
    assert_eq!(scores["/a dir"], 12.5);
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
fn a_plain_directory_has_no_details_and_actions_skip_it() {
    let home = Home::new();
    let plain = home.path("code/plain");
    std::fs::create_dir(&plain).unwrap();

    assert_eq!(home.details(&plain), Value::Null);
    for name in ["fetch", "fetch_all", "pull", "pull_all"] {
        assert!(home.action(name, &plain).status.success(), "{name}");
    }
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
