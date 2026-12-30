use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;

use crate::config::{Config, ViewConfig};
use crate::expr::Scope;
use crate::item::Item;
use crate::keymap::{ActionConfig, ActionKind};
use serde_json::Value;
use tempfile::TempDir;

pub(super) struct Home(TempDir);

impl Home {
    pub(super) fn new() -> Self {
        let home = Self(tempfile::tempdir().unwrap());
        std::fs::create_dir(home.path("code")).unwrap();
        home
    }

    pub(super) fn path(&self, relative: &str) -> PathBuf {
        self.0.path().join(relative)
    }

    /// A shell script isolated from the user's home and git config.
    pub(super) fn command(&self, script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command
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
            .env("GIT_COMMITTER_EMAIL", "test@example.com");
        command
    }

    /// Run a shell script isolated from the user's home and git config.
    pub(super) fn sh(&self, script: &str) -> Output {
        self.command(script).output().unwrap()
    }

    /// Run a view's command for `repo`, answering what it asks with `input`.
    /// Run a script of a view with `repo` set, as Portal does.
    pub(super) fn act(&self, script: &str, repo: &Path) -> Output {
        self.command(script).env("repo", repo).output().unwrap()
    }

    pub(super) fn run(&self, script: &str) -> String {
        let output = self.sh(script);
        assert!(
            output.status.success(),
            "{script}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    /// A repository with one commit on `main`.
    pub(super) fn repo(&self, relative: &str) -> PathBuf {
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
    pub(super) fn repo_with_remote(&self) -> PathBuf {
        self.repo("seed");
        self.run(
            "git clone -q --bare seed remote.git && git clone -q remote.git code/local \
             && git clone -q remote.git other",
        );
        self.path("code/local")
    }

    pub(super) fn push_from_other(&self) {
        self.run("cd other && echo two >> file && git commit -qam two && git push -q");
    }

    /// Run a view's command from a directory, with the settings Portal passes.
    pub(super) fn sh_in(&self, directory: &Path, script: &str, view: &ViewConfig) -> String {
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

    /// The rows the list command prints when `roots` is set to these paths.
    pub(super) fn list(&self, roots: &str) -> Vec<Value> {
        let script = format!("roots='{roots}'\n{}", view().list.command);
        self.run(&script)
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    /// The fields the details command reports for one directory.
    pub(super) fn details(&self, path: &Path) -> Value {
        let command = fill(&view().details.unwrap().command, path);
        let output = self.run(&command);
        if output.trim().is_empty() {
            return Value::Null;
        }
        serde_json::from_str(&output).unwrap()
    }

    pub(super) fn action(&self, name: &str, path: &Path) -> Output {
        self.sh(&fill(script(&view().actions[name]), path))
    }
}

/// The script an action runs.
pub(super) fn script(action: &ActionConfig) -> &str {
    match &action.kind {
        ActionKind::Run(command) => &command.run,
        does => panic!("it runs no command: {does:?}"),
    }
}

/// The view this config starts on; a fresh install's, if it's empty.
pub(super) fn loaded(config: &str) -> ViewConfig {
    let temp = tempfile::tempdir().unwrap();
    let config_path = temp.path().join("config.toml");
    std::fs::write(&config_path, config).unwrap();
    let config = Config::load_view(Some(config_path), None).unwrap();
    Arc::unwrap_or_clone(config.active_view())
}

/// The `git-repos` view, listing repositories in the places a test creates them.
pub(super) fn view() -> ViewConfig {
    loaded(
        r#"
default_view = "git-repos"
[views.git-repos.vars]
roots = ["~/code", "~/dotfiles"]
"#,
    )
}

pub(super) fn worktrees_view() -> ViewConfig {
    loaded("default_view = \"git-worktrees\"")
}

pub(super) fn branches_view() -> ViewConfig {
    loaded("default_view = \"git-branches\"")
}

pub(super) fn commits_view() -> ViewConfig {
    loaded("default_view = \"git-commits\"")
}

/// A command with each `{{field}}` filled from an item, quoted as Portal does.
pub(super) fn fill_item(command: &str, item: &Value) -> String {
    let mut command = command.to_string();
    for (field, value) in item.as_object().unwrap() {
        let text = match value {
            Value::String(text) => text.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        let quoted = format!("'{}'", text.replace('\'', "'\\''"));
        command = command.replace(&format!("{{{{{field}}}}}"), &quoted);
    }
    command
}

pub(super) fn fill(command: &str, path: &Path) -> String {
    command.replace("{{path}}", &format!("'{}'", path.display()))
}

/// The name in a line a list command of JSON rows prints.
pub(super) fn name_in(line: &str) -> String {
    let row: Value = serde_json::from_str(line).expect(line);
    row["name"].as_str().unwrap().to_string()
}

pub(super) fn scope<'a>(view: &'a ViewConfig, item: Option<&'a Item>) -> Scope<'a> {
    Scope {
        item,
        view: &view.name,
        vars: &view.vars,
        args: &[],
    }
}

/// What a view's title says when it was opened with these values.
pub(super) fn title(view: &ViewConfig, args: &[(&str, &str)]) -> String {
    let args: Vec<(String, String)> = args
        .iter()
        .map(|(var, value)| (var.to_string(), value.to_string()))
        .collect();
    let title = view.title.as_ref().expect("the view has a title");
    let opened = Scope {
        args: &args,
        ..scope(view, None)
    };
    title.evaluate(&opened).unwrap()
}

pub(super) fn item_of(row: &Value) -> Item {
    let mut item = Item::new(row["id"].as_str().unwrap());
    for (field, value) in row.as_object().unwrap() {
        item.set_value(field, value.clone());
    }
    item
}
