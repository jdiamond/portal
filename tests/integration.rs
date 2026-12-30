//! Runs the shell commands of the embedded Git views against real git
//! repositories in a temporary home directory, those of `dirs` and `file-system`
//! against files there, and those of `ssh` against real ssh reading a temporary
//! config.

#![expect(clippy::unwrap_used, reason = "a test should fail loudly")]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;

use portal::config::{Config, ListFormat, SortBy, ViewConfig};
use portal::expr::Scope;
use portal::item::Item;
use portal::keymap::{ActionConfig, ActionKind, KeyBindingConfig, RunOn};
use portal::sort;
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

    /// A shell script isolated from the user's home and git config.
    fn command(&self, script: &str) -> Command {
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
    fn sh(&self, script: &str) -> Output {
        self.command(script).output().unwrap()
    }

    /// Run a view's command for `repo`, answering what it asks with `input`.
    /// Run a script of a view with `repo` set, as Portal does.
    fn act(&self, script: &str, repo: &Path) -> Output {
        self.command(script).env("repo", repo).output().unwrap()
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

    /// The rows the list command prints when `roots` is set to these paths.
    fn list(&self, roots: &str) -> Vec<Value> {
        let script = format!("roots='{roots}'\n{}", view().list.command);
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
        self.sh(&fill(script(&view().actions[name]), path))
    }
}

/// The script an action runs.
fn script(action: &ActionConfig) -> &str {
    match &action.kind {
        ActionKind::Run(command) => &command.run,
        does => panic!("it runs no command: {does:?}"),
    }
}

/// The view this config starts on; a fresh install's, if it's empty.
fn loaded(config: &str) -> ViewConfig {
    let temp = tempfile::tempdir().unwrap();
    let config_path = temp.path().join("config.toml");
    std::fs::write(&config_path, config).unwrap();
    let config = Config::load_view(Some(config_path), None).unwrap();
    Arc::unwrap_or_clone(config.active_view())
}

/// The `git-repos` view, listing repositories in the places a test creates them.
fn view() -> ViewConfig {
    loaded(
        r#"
default_view = "git-repos"
[views.git-repos.vars]
roots = ["~/code", "~/dotfiles"]
"#,
    )
}

fn worktrees_view() -> ViewConfig {
    loaded("default_view = \"git-worktrees\"")
}

fn branches_view() -> ViewConfig {
    loaded("default_view = \"git-branches\"")
}

fn commits_view() -> ViewConfig {
    loaded("default_view = \"git-commits\"")
}

/// A command with each `{{field}}` filled from an item, quoted as Portal does.
fn fill_item(command: &str, item: &Value) -> String {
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

fn fill(command: &str, path: &Path) -> String {
    command.replace("{{path}}", &format!("'{}'", path.display()))
}

/// The name in a line a list command of JSON rows prints.
fn name_in(line: &str) -> String {
    let row: Value = serde_json::from_str(line).expect(line);
    row["name"].as_str().unwrap().to_string()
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

    let output = home.sh_in(&home.path(""), &loaded("").list.command, &loaded(""));
    let mut names: Vec<String> = output.lines().map(name_in).collect();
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
fn the_dirs_view_lists_hidden_directories_when_asked_but_never_git_ones() {
    let home = Home::new();
    for path in [
        "a/.hidden dir/inside it",
        ".top/below",
        "a/.git/objects",
        "a/plain dir",
        "a/.config/node_modules/package",
    ] {
        std::fs::create_dir_all(home.path(path)).unwrap();
    }
    let view = loaded("");
    let list = |hidden: &str| {
        let script = format!("hidden={hidden}\n{}", view.list.command);
        let output = home.sh_in(&home.path(""), &script, &view);
        let mut names: Vec<String> = output.lines().map(name_in).collect();
        names.sort();
        names.dedup();
        names
    };

    assert_eq!(list("false"), ["a", "a/plain dir", "code"]);
    assert_eq!(
        list("true"),
        [
            ".top",
            ".top/below",
            "a",
            "a/.config",
            "a/.hidden dir",
            "a/.hidden dir/inside it",
            "a/plain dir",
            "code",
        ]
    );
}

/// What an action's expression sees in a view with its vars at their defaults.
fn scope<'a>(view: &'a ViewConfig, item: Option<&'a Item>) -> Scope<'a> {
    Scope {
        item,
        view: &view.name,
        vars: &view.vars,
        args: &[],
    }
}

/// What a view's title says when it was opened with these values.
fn title(view: &ViewConfig, args: &[(&str, &str)]) -> String {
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
fn the_dirs_view_goes_in_with_l_and_up_with_h() {
    let view = loaded("");
    for (key, action) in [("l", "into"), ("h", "up")] {
        assert!(
            view.actions.contains_key(action),
            "`{action}` is an action of the view"
        );
        assert!(
            matches!(view.keybindings.get(key), Some(KeyBindingConfig::Named(names)) if names.0 == [action]),
            "`{key}` is bound to `{action}`"
        );
    }
}

#[test]
fn the_dirs_view_toggles_hidden_directories_with_a_dot_and_keeps_that_going_in_and_up() {
    let view = loaded("");
    assert!(
        matches!(view.keybindings.get("."), Some(KeyBindingConfig::Named(names)) if names.0 == ["toggle_hidden"])
    );
    let ActionKind::Set(set) = &view.actions["toggle_hidden"].kind else {
        panic!("it sets a var");
    };
    assert_eq!(set["hidden"].source(), "{!vars.hidden}");
    for action in ["into", "up"] {
        let ActionKind::Goto(goto) = &view.actions[action].kind else {
            panic!("`{action}` goes to a view");
        };
        assert_eq!(goto.view.source(), "{view.name}", "{action}");
        assert_eq!(goto.with["hidden"].source(), "{vars.hidden}", "{action}");
    }
}

#[test]
fn the_dirs_view_lists_below_its_root_when_given_one() {
    let home = Home::new();
    for path in ["a/deep/nested", "a/other", "b/elsewhere"] {
        std::fs::create_dir_all(home.path(path)).unwrap();
    }
    let view = loaded("");
    let list = |root: &str| {
        let script = format!("root='{root}'\n{}", view.list.command);
        let output = home.sh_in(&home.path(""), &script, &view);
        let mut names: Vec<String> = output.lines().map(name_in).collect();
        names.sort();
        names.dedup();
        names
    };

    // Names are relative to the root, and ids are full paths.
    assert_eq!(list("a"), ["deep", "deep/nested", "other"]);
    assert_eq!(list("a/deep"), ["nested"]);
    // Going up is the same root with `/..` on it.
    assert_eq!(list("a/deep/.."), list("a"));
    let output = home.sh_in(
        &home.path(""),
        &format!("root='a/deep'\n{}", view.list.command),
        &view,
    );
    let row: Value = serde_json::from_str(output.lines().next().unwrap()).unwrap();
    let id = row["id"].as_str().unwrap();
    assert!(id.ends_with("/a/deep/nested"), "{id}");

    // A root that isn't there is an error, not an empty list.
    let output = Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("root=nowhere\n{}", view.list.command))
        .current_dir(home.path(""))
        .envs(view.env().unwrap())
        .output()
        .unwrap();
    assert!(!output.status.success());
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(message.contains("no directory nowhere"), "{message}");
}

#[test]
fn the_dirs_view_is_the_file_system_view_listing_directories() {
    let home = tree();
    let view = loaded("");

    assert_eq!(view.based_on, ["file-system"]);
    assert_eq!(view.default_action.0, ["cd"]);
    assert_eq!(view.default_sort.as_deref(), Some("frecency"));
    let sorts: Vec<&str> = view.sorts.keys().map(String::as_str).collect();
    assert_eq!(sorts, ["name", "frecency"]);
    assert_eq!(view.empty.as_deref(), Some("No directories to list here"));
    assert!(!view.table.show_header);
    assert_eq!(view.table.columns.len(), 1);
    let item = item_of(&json!({ "id": "/x", "name": "x", "kind": "directory" }));
    let element = &view.table.columns[0].elements[0];
    let shown = element.evaluate(&item, &mut |path, error| panic!("{path}: {error}"));
    assert_eq!((shown.text.as_str(), shown.class.as_str()), ("x", ""));

    // No files and no links.
    let rows = rows(&home, &home.path("tree"), &view);
    assert_eq!(names_of(&rows), ["a", "a/b", "a/b/c"]);
}

/// The `file-system` view, with these lines in its vars.
fn file_view(vars: &str) -> ViewConfig {
    loaded(&format!(
        "default_view = \"file-system\"\n[views.file-system.vars]\n{vars}\n"
    ))
}

/// The rows a view lists from a directory, without the repeats Portal drops.
fn rows(home: &Home, directory: &Path, view: &ViewConfig) -> Vec<Value> {
    let mut seen = std::collections::HashSet::new();
    home.sh_in(directory, &view.list.command, view)
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect(line))
        .filter(|row| seen.insert(row["id"].as_str().unwrap().to_string()))
        .collect()
}

fn names_of(rows: &[Value]) -> Vec<&str> {
    rows.iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect()
}

/// The names `file-system` lists in `tree`, with these lines in its vars.
fn file_names(home: &Home, vars: &str) -> Vec<String> {
    let rows = rows(home, &home.path("tree"), &file_view(vars));
    names_of(&rows).into_iter().map(str::to_string).collect()
}

fn row<'a>(rows: &'a [Value], name: &str) -> &'a Value {
    rows.iter()
        .find(|row| row["name"] == name)
        .unwrap_or_else(|| panic!("`{name}` isn't listed"))
}

fn item_of(row: &Value) -> Item {
    let mut item = Item::new(row["id"].as_str().unwrap());
    for (field, value) in row.as_object().unwrap() {
        item.set_value(field, value.clone());
    }
    item
}

/// Directories and files at several depths, hidden and skipped ones among them,
/// and each kind of symlink.
fn tree() -> Home {
    let home = Home::new();
    for directory in [
        "a/b/c",
        ".hidden",
        "a/.git/objects",
        "node_modules/package",
        "a/target",
    ] {
        std::fs::create_dir_all(home.path("tree").join(directory)).unwrap();
    }
    for file in [
        "b.txt",
        "a/z.txt",
        "a/b/c/f",
        ".dot",
        "node_modules/package/index.js",
        "a/target/out",
    ] {
        std::fs::write(home.path("tree").join(file), "text").unwrap();
    }
    for (link, to) in [
        ("to-dir", "a"),
        ("to-file", "b.txt"),
        ("to-nothing", "nowhere"),
    ] {
        std::os::unix::fs::symlink(to, home.path("tree").join(link)).unwrap();
    }
    home
}

#[test]
fn the_file_system_view_lists_one_level_with_directories_first() {
    let home = tree();

    let rows = rows(&home, &home.path("tree"), &file_view(""));

    // `node_modules` is skipped only in a deep list.
    assert_eq!(
        names_of(&rows),
        [
            "a",
            "node_modules",
            "to-dir",
            "b.txt",
            "to-file",
            "to-nothing"
        ]
    );
    let kinds: Vec<&str> = rows
        .iter()
        .map(|row| row["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "directory",
            "directory",
            "directory",
            "file",
            "file",
            "file"
        ]
    );
    assert!(row(&rows, "a")["id"].as_str().unwrap().ends_with("/tree/a"));
    assert_eq!(
        file_names(&home, "hidden = true"),
        [
            ".hidden",
            "a",
            "node_modules",
            "to-dir",
            ".dot",
            "b.txt",
            "to-file",
            "to-nothing"
        ]
    );
}

#[test]
fn a_deep_file_system_list_has_the_shallowest_levels_first_and_skips_at_each_depth() {
    let home = tree();

    // Nothing below `to-dir`, which is a link, or below a skipped directory.
    assert_eq!(
        file_names(&home, "deep = true"),
        [
            "a",
            "to-dir",
            "b.txt",
            "to-file",
            "to-nothing",
            "a/b",
            "a/z.txt",
            "a/b/c",
            "a/b/c/f"
        ]
    );
    let mut all = file_names(&home, "deep = true\nhidden = true\nskip = [\".git\"]");
    all.sort();
    for name in [
        ".dot",
        ".hidden",
        "a/target/out",
        "node_modules/package/index.js",
    ] {
        assert!(all.iter().any(|listed| listed == name), "{name}: {all:?}");
    }
    assert!(!all.iter().any(|name| name.contains(".git")), "{all:?}");

    // `~/name` leaves out only that directory, at any depth.
    std::fs::create_dir_all(home.path("tree/a/Library/inside")).unwrap();
    std::fs::create_dir_all(home.path("tree/Library/inside")).unwrap();
    let below = file_names(&home, "deep = true\nskip = [\"~/tree/a/Library\"]");
    assert!(below.iter().any(|name| name == "Library/inside"));
    assert!(!below.iter().any(|name| name.starts_with("a/Library")));
}

#[test]
fn the_file_system_view_shows_all_files_or_directories() {
    let home = tree();

    assert_eq!(
        file_names(&home, "show = \"files\""),
        ["b.txt", "to-file", "to-nothing"]
    );
    assert_eq!(
        file_names(&home, "show = \"directories\""),
        ["a", "node_modules", "to-dir"]
    );
    assert_eq!(
        file_names(&home, "show = \"directories\"\nlinks = false"),
        ["a", "node_modules"]
    );
    assert_eq!(
        file_names(&home, "links = false"),
        ["a", "node_modules", "b.txt", "to-file", "to-nothing"]
    );

    let view = file_view("show = \"some\"");
    let output = home
        .command(&view.list.command)
        .envs(view.env().unwrap())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not some"));
}

#[test]
fn the_file_system_view_keeps_odd_names_as_they_are() {
    let home = Home::new();
    let names = [
        "-dash",
        "a \"quoted\" one",
        "back\\slash",
        "it's",
        "star*",
        "tab\there",
        "with space",
        "ünï 張",
    ];
    for name in names {
        std::fs::create_dir_all(home.path("tree").join(name).join("-in")).unwrap();
    }
    std::fs::create_dir(home.path("tree/line\nbreak")).unwrap();

    // A name with a line break can't be listed, and takes no other with it.
    assert_eq!(file_names(&home, ""), names);
    let deep = file_names(&home, "deep = true");
    assert_eq!(deep.len(), names.len() * 2, "{deep:?}");
    assert!(deep.iter().any(|name| name == "star*/-in"));

    // A root with a space, a quote, and a backslash in its name.
    let root = file_view("root = \"back\\\\slash\"");
    assert_eq!(names_of(&rows(&home, &home.path("tree"), &root)), ["-in"]);
}

#[test]
fn the_file_system_view_says_how_big_and_how_old_each_entry_is() {
    let home = Home::new();
    std::fs::create_dir_all(home.path("tree/dir")).unwrap();
    std::fs::write(home.path("tree/small"), "x".repeat(12)).unwrap();
    std::fs::write(home.path("tree/large"), "x".repeat(1536)).unwrap();
    // In local time, as the date is shown.
    home.run("touch -t 202401021403.00 tree/small");
    let view = file_view("");

    let rows = rows(&home, &home.path("tree"), &view);

    let small = row(&rows, "small");
    assert_eq!(small["size"], 12);
    assert_eq!(small["date"], "2024-01-02 14:03");
    let modified = std::fs::metadata(home.path("tree/small"))
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    assert_eq!(small["modified"], modified);
    assert_eq!(row(&rows, "dir")["size"], Value::Null);
    assert!(row(&rows, "dir")["modified"].is_u64());

    let shown = |column: usize, name: &str| {
        let item = item_of(row(&rows, name));
        let element = &view.table.columns[column].elements[0];
        element.evaluate(&item, &mut |path, error| panic!("{path}: {error}"))
    };
    assert_eq!(shown(0, "dir").text, "dir/");
    assert_eq!(shown(0, "dir").class, "info");
    assert_eq!(shown(0, "small").text, "small");
    assert_eq!(shown(0, "small").class, "");
    assert_eq!(shown(1, "dir").text, "");
    assert_eq!(shown(1, "small").text, "12 B");
    assert_eq!(shown(1, "large").text, "1.5 KB");

    // By the raw values, with what has none last.
    let order = |sort: &str| {
        let sort = &view.sorts[sort].by;
        let mut items: Vec<Item> = rows.iter().map(item_of).collect();
        items.sort_by(|a, b| {
            let (a, b) = (sort::key(sort, None, a), sort::key(sort, None, b));
            sort::compare(sort, a.as_ref(), b.as_ref())
        });
        let names = items.iter().map(|item| item.id.rsplit('/').next().unwrap());
        names.map(str::to_string).collect::<Vec<_>>()
    };
    assert_eq!(order("largest"), ["large", "small", "dir"]);
    assert_eq!(order("name"), ["dir", "large", "small"]);
    assert_eq!(order("newest").last().unwrap(), "small");
    assert_eq!(view.default_sort, None);
}

#[test]
fn the_file_system_view_reports_a_root_it_cannot_list_and_lists_around_one_below() {
    use std::os::unix::fs::PermissionsExt;
    let home = tree();
    let locked = home.path("tree/a/b");
    let mode = |mode| std::fs::Permissions::from_mode(mode);
    std::fs::set_permissions(&locked, mode(0o000)).unwrap();
    let fails = |root: &str| {
        let view = file_view(&format!("root = \"{root}\""));
        let mut command = home.command(&view.list.command);
        command.current_dir(home.path("tree"));
        let output = command.envs(view.env().unwrap()).output().unwrap();
        assert!(!output.status.success(), "{root}");
        String::from_utf8_lossy(&output.stderr).into_owned()
    };

    assert!(fails("nowhere").contains("there is no directory nowhere"));
    assert!(fails("a/b").contains("can't read directory a/b"));
    let deep = file_names(&home, "deep = true");
    for name in ["a/b", "a/z.txt", "b.txt"] {
        assert!(deep.iter().any(|listed| listed == name), "{name}: {deep:?}");
    }

    std::fs::set_permissions(&locked, mode(0o755)).unwrap();
}

#[test]
fn the_file_system_view_goes_into_a_symlink_to_a_directory() {
    let home = tree();

    let linked = file_view("root = \"to-dir\"");
    let rows = rows(&home, &home.path("tree"), &linked);

    assert_eq!(names_of(&rows), ["b", "target", "z.txt"]);
    // The path keeps the name of the link, so `h` goes back beside it.
    assert!(rows[0]["id"].as_str().unwrap().ends_with("/to-dir/b"));
}

#[test]
fn the_file_system_title_says_what_is_shown_and_where() {
    let view = file_view("");
    let here = std::env::current_dir().unwrap().display().to_string();

    assert_eq!(title(&view, &[]), format!("File system: {here}"));
    assert_eq!(
        title(&view, &[("show", "files"), ("root", "/x")]),
        "Files: /x"
    );
    assert_eq!(
        title(
            &view,
            &[("show", "directories"), ("root", "/x"), ("hidden", "true")]
        ),
        "Directories: /x (with hidden)"
    );
}

#[test]
fn going_in_and_up_in_the_file_system_view_passes_on_what_was_set() {
    let view = file_view("");
    let item = item_of(&json!({ "id": "/x/y", "name": "y", "kind": "directory" }));
    let args: Vec<(String, String)> = [
        ("root", "/x"),
        ("hidden", "true"),
        ("deep", "true"),
        ("show", "files"),
    ]
    .map(|(var, value)| (var.to_string(), value.to_string()))
    .into();
    let opened = Scope {
        args: &args,
        ..scope(&view, Some(&item))
    };

    for (action, root) in [("into", "/x/y"), ("up", "/")] {
        let ActionKind::Goto(goto) = &view.actions[action].kind else {
            panic!("`{action}` goes to a view");
        };
        assert_eq!(goto.view.evaluate(&opened).unwrap(), "file-system");
        let with: HashMap<&str, String> = goto
            .with
            .iter()
            .map(|(var, value)| (var.as_str(), value.evaluate(&opened).unwrap()))
            .collect();
        let expected = [
            ("root", root),
            ("hidden", "true"),
            ("deep", "true"),
            ("show", "files"),
        ]
        .map(|(var, value)| (var, value.to_string()));
        assert_eq!(with, HashMap::from(expected), "{action}");
        if action == "up" {
            let cursor = goto.cursor.as_ref().expect("it puts the cursor somewhere");
            assert_eq!(cursor.evaluate(&opened).unwrap(), "/x");
            assert!(!view.actions[action].needs_item());
        }
    }
}

#[test]
fn the_file_system_toggles_and_keys() {
    let view = file_view("");
    for (key, action) in [
        ("h", "up"),
        ("l", "into"),
        ("c", "cd"),
        (".", "toggle_hidden"),
        ("L", "toggle_deep"),
        ("f", "next_show"),
        ("d", "trash"),
    ] {
        assert!(
            matches!(view.keybindings.get(key), Some(KeyBindingConfig::Named(names)) if names.0 == [action]),
            "`{key}` is bound to `{action}`"
        );
    }
    for (name, action) in &view.actions {
        assert!(action.help.is_some(), "{name}");
    }
    let set = |action: &str, var: &str, from: &str| {
        let ActionKind::Set(set) = &view.actions[action].kind else {
            panic!("`{action}` sets a var");
        };
        let args = [(var.to_string(), from.to_string())];
        let opened = Scope {
            args: &args,
            ..scope(&view, None)
        };
        set[var].evaluate(&opened).unwrap()
    };
    assert_eq!(set("toggle_hidden", "hidden", "false"), "true");
    assert_eq!(set("toggle_deep", "deep", "true"), "false");
    assert_eq!(set("next_show", "show", "all"), "files");
    assert_eq!(set("next_show", "show", "files"), "directories");
    assert_eq!(set("next_show", "show", "directories"), "all");
}

#[test]
fn enter_goes_into_a_directory_and_edits_a_file() {
    let view = file_view("");
    assert_eq!(view.default_action.0, ["into", "edit"]);
    let applies = |action: &str, kind: &str| {
        let item = item_of(&json!({ "id": "/x", "kind": kind }));
        let when = view.actions[action].when.as_ref().expect("it says where");
        when.holds(&scope(&view, Some(&item))).unwrap()
    };
    assert!(applies("into", "directory") && !applies("into", "file"));
    assert!(applies("edit", "file") && !applies("edit", "directory"));

    let home = Home::new();
    let item = json!({ "id": "/a dir/it's" });
    let output = home
        .command(&fill_item(script(&view.actions["edit"]), &item))
        .env_remove("VISUAL")
        .env("EDITOR", "echo editing")
        .output()
        .unwrap();
    assert_eq!(output.stdout, b"editing /a dir/it's\n");
}

#[test]
fn cd_goes_to_a_directory_or_to_the_one_a_file_is_in() {
    let home = Home::new();
    std::fs::create_dir_all(home.path("tree/-a dir/below")).unwrap();
    std::fs::write(home.path("tree/-a dir/it's a file"), "").unwrap();
    let view = file_view("deep = true");
    let rows = rows(&home, &home.path("tree"), &view);
    let below = row(&rows, "-a dir/below")["id"].as_str().unwrap();
    let directory = below.strip_suffix("/below").unwrap();

    for (name, expected) in [("-a dir/below", below), ("-a dir/it's a file", directory)] {
        let command = fill_item(script(&view.actions["cd"]), row(&rows, name));
        assert_eq!(
            home.run(&format!("{command}\npwd")),
            format!("{expected}\n")
        );
        let with_z = format!("z() {{ echo \"z $1\"; }}\n{command}");
        assert_eq!(home.run(&with_z), format!("z {expected}\n"));
    }
}

/// Run the `trash` action on a path with only these commands to be found, each
/// recording what it is given. The real ones are never on the `PATH`.
fn trash(path: &str, commands: &[&str]) -> (Output, String) {
    use std::os::unix::fs::PermissionsExt;
    let home = Home::new();
    let bin = home.path("bin");
    std::fs::create_dir(&bin).unwrap();
    for name in commands {
        let stub = bin.join(name);
        std::fs::write(
            &stub,
            "#!/bin/sh\nprintf '%s\\n' \"${0##*/}\" \"$@\" >> \"$LOG\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let view = file_view("");
    let command = fill_item(script(&view.actions["trash"]), &json!({ "id": path }));
    let output = home
        .command(&command)
        .env("PATH", &bin)
        .env("LOG", home.path("log"))
        .output()
        .unwrap();
    let log = std::fs::read_to_string(home.path("log")).unwrap_or_default();
    (output, log)
}

#[test]
fn trashing_uses_trash_or_gio_and_never_deletes() {
    let path = "/a dir/-it's *";

    let (output, log) = trash(path, &["trash", "gio"]);
    assert!(output.status.success());
    assert_eq!(log, format!("trash\n{path}\n"));

    let (output, log) = trash(path, &["gio"]);
    assert!(output.status.success());
    assert_eq!(log, format!("gio\ntrash\n{path}\n"));

    let (output, log) = trash(path, &[]);
    assert!(!output.status.success());
    assert_eq!(log, "");
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(said.contains("no `trash` or `gio`"), "{said}");

    // What it is given is a full path, even for a name like an option.
    let home = Home::new();
    std::fs::create_dir_all(home.path("tree")).unwrap();
    std::fs::write(home.path("tree/-rf"), "").unwrap();
    let rows = rows(&home, &home.path("tree"), &file_view(""));
    assert!(row(&rows, "-rf")["id"].as_str().unwrap().starts_with('/'));
}

#[test]
fn trashing_asks_about_one_by_name_and_about_many_by_number() {
    let view = file_view("");
    let ActionKind::Run(command) = &view.actions["trash"].kind else {
        panic!("it runs a command");
    };
    assert_eq!(command.run_on, RunOn::SelectedOrCurrent);
    let question = command.confirm.as_ref().expect("it asks");
    let ask = |kind: &str, count| {
        let item = item_of(&json!({ "id": "/x/y", "name": "y", "kind": kind }));
        let items = vec![item.clone(); count];
        question.ask(&scope(&view, Some(&item)), &items).unwrap()
    };

    assert_eq!(ask("file", 1), "Move y to the trash?");
    assert_eq!(ask("directory", 1), "Move y/ to the trash?");
    assert_eq!(ask("file", 3), "Move these entries to the trash?");
}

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
    portal::sort::parse_score_line(with.trim_end(), 1, &mut scores).unwrap();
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

/// A clone, `local`, with a worktree for each way a branch can stand with its
/// remote: `gone` was pushed and its remote branch deleted by someone else,
/// `wip` has a commit that was never pushed, and `merged` has nothing the main
/// branch lacks. `detached` has no branch.
fn repo_with_worktrees(home: &Home) -> PathBuf {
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
fn listed_worktrees(home: &Home, repo: &Path) -> std::collections::HashMap<String, Value> {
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
fn act_on(home: &Home, repo: &Path, action: &str, name: &str) -> std::process::Output {
    let rows = listed_worktrees(home, repo);
    let command = script(&worktrees_view().actions[action]).to_string();
    home.act(&fill_item(&command, &rows[name]), repo)
}

/// Run one of the `worktrees` view's actions on a specific listed row, even if
/// the list has changed since.
fn act_on_worktree_row(home: &Home, repo: &Path, action: &str, row: &Value) -> Output {
    let command = script(&worktrees_view().actions[action]).to_string();
    home.act(&fill_item(&command, row), repo)
}

fn branches(home: &Home, repo: &Path) -> Vec<String> {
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
fn repo_with_branches(home: &Home) -> PathBuf {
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
fn branches_list(home: &Home, repo: &Path) -> Output {
    let view = branches_view();
    home.command(&view.list.command)
        .envs(view.env().unwrap())
        .env("repo", repo)
        .output()
        .unwrap()
}

/// What the `branches` list reports for a repository, by branch name.
fn listed_branches(home: &Home, repo: &Path) -> std::collections::HashMap<String, Value> {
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
fn git_on(home: &Home, repo: &Path, script: &str, name: &str) -> Output {
    home.command(script)
        .current_dir(repo)
        .env("name", name)
        .output()
        .unwrap()
}

fn current_branch(home: &Home, repo: &Path) -> String {
    let output = git_on(home, repo, "git branch --show-current", "");
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

/// Run one of the `branches` view's actions on a row, as Portal does.
fn act_on_branch(home: &Home, repo: &Path, action: &str, row: &Value) -> Output {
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
fn repo_with_gone_work(home: &Home) -> PathBuf {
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
fn the_commits_view_lists_the_branch_it_is_given() {
    let home = Home::new();
    let repo = repo_with_branches(&home);
    // A tag of the same name is another commit.
    home.run("git -C code/local tag wip main");
    let rows = listed_branches(&home, &repo);
    let rev = rows["wip"]["id"].as_str().unwrap();

    let listed = subjects(commits_command(&home, &repo).env("rev", rev));

    assert_eq!(listed, ["wip", "one"]);
    assert_eq!(subjects(&mut commits_command(&home, &repo)), ["one"]);
    // A branch deleted since is a mistake, not a history with nothing in it.
    let output = commits_command(&home, &repo)
        .env("rev", "refs/heads/nope")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("is not a commit"));
}

#[test]
fn list_views_omits_hidden_files_and_builtins() {
    let temp = tempfile::tempdir().unwrap();
    let views = temp.path().join("views");
    std::fs::create_dir(&views).unwrap();
    std::fs::write(views.join("visible.toml"), "[list]\ncommand = \"true\"\n").unwrap();
    std::fs::write(
        views.join("hidden.toml"),
        "hidden = true\n[list]\ncommand = \"true\"\n",
    )
    .unwrap();
    let config = temp.path().join("config.toml");
    std::fs::write(&config, "[views.npm-global]\nhidden = true\n").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_portal"))
        .arg("--config")
        .arg(&config)
        .arg("--list-views")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let names: Vec<&str> = std::str::from_utf8(&output.stdout)
        .unwrap()
        .lines()
        .collect();
    assert!(names.contains(&"visible"), "{names:?}");
    assert!(!names.contains(&"hidden"), "{names:?}");
    assert!(!names.contains(&"npm-global"), "{names:?}");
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

/// Add a commit that changes nothing to the repository at `repo`.
fn commit(home: &Home, repo: &Path, author: &str, message: &str) {
    let output = home
        .command(r#"git -C "$dir" commit -q --allow-empty -m "$message""#)
        .env("dir", repo)
        .env("GIT_AUTHOR_NAME", author)
        .env("message", message)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The `commits` list command, ready to run on `repo` as Portal runs it.
fn commits_command(home: &Home, repo: &Path) -> Command {
    let view = commits_view();
    let mut command = home.command(&view.list.command);
    command.envs(view.env().unwrap()).env("repo", repo);
    command
}

/// The rows a `commits` list command prints, each by field name.
fn commit_rows(command: &mut Command) -> Vec<HashMap<String, String>> {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let ListFormat::Tsv {
        fields, delimiter, ..
    } = commits_view().list.format
    else {
        panic!("`commits` lists TSV");
    };
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| {
            let values: Vec<&str> = line.split(&delimiter).collect();
            assert_eq!(values.len(), fields.len(), "{line:?}");
            let values = values.into_iter().map(str::to_string);
            fields.iter().cloned().zip(values).collect()
        })
        .collect()
}

fn subjects(command: &mut Command) -> Vec<String> {
    commit_rows(command)
        .into_iter()
        .map(|mut row| row.remove("subject").unwrap())
        .collect()
}

#[test]
fn the_commits_view_lists_history_newest_first_and_keeps_awkward_text() {
    let home = Home::new();
    let repo = home.repo("code/history");
    home.run("git -C code/history tag v1.0");
    let subject = "say \"hi\"\tto 'Zoë' and 張偉: $HOME `ls` %H \\n";
    commit(&home, &repo, "O'Brien\t\"Ünï\" Person", subject);

    let rows = commit_rows(&mut commits_command(&home, &repo));

    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0]["subject"], subject);
    assert_eq!(rows[0]["author"], "O'Brien\t\"Ünï\" Person");
    assert_eq!(rows[0]["id"].len(), 40);
    assert!(rows[0]["id"].starts_with(&rows[0]["name"]));
    assert!(rows[0]["name"].len() < 40, "{}", rows[0]["name"]);
    assert!(rows[0]["age"].ends_with("ago"), "{}", rows[0]["age"]);
    // Branches and tags, without `HEAD`.
    assert_eq!(rows[0]["refs"], "main");
    assert_eq!(rows[1]["refs"], "tag: v1.0");
    assert_eq!(rows[1]["subject"], "one");
}

#[test]
fn the_commits_filter_is_plain_text_found_in_the_message_ignoring_case() {
    let home = Home::new();
    let repo = home.repo("code/history");
    commit(
        &home,
        &repo,
        "Ada",
        "Fix [the] (parser\n\nIt lost a Needle.",
    );
    commit(&home, &repo, "Needle", "-v means a.c");
    commit(&home, &repo, "Ada", "abc and café");
    let found = |text: &str| subjects(commits_command(&home, &repo).env("grep", text));

    // In the body too, and not in the author's name.
    assert_eq!(found("needle"), ["Fix [the] (parser"]);
    // What would be an error, or match more, as a pattern.
    assert_eq!(found("[the] (par"), ["Fix [the] (parser"]);
    assert_eq!(found("["), ["Fix [the] (parser"]);
    assert_eq!(found("a.c"), ["-v means a.c"]);
    assert_eq!(found("-v"), ["-v means a.c"]);
    assert_eq!(found("CAFÉ"), ["abc and café"]);
    assert_eq!(found("nowhere"), [""; 0]);
    assert_eq!(found("").len(), 4);
}

#[test]
fn the_commits_sorts_list_from_either_end_with_the_filter() {
    let home = Home::new();
    let repo = home.repo("code/history");
    commit(&home, &repo, "Ada", "two");
    commit(&home, &repo, "Ada", "three too");
    let view = commits_view();
    let sorted = |sort: &str, grep: &str| {
        let SortBy::Vars(vars) = &view.sorts[sort].by else {
            panic!("`{sort}` sets vars");
        };
        subjects(commits_command(&home, &repo).envs(vars).env("grep", grep))
    };

    assert_eq!(sorted("newest", ""), ["three too", "two", "one"]);
    assert_eq!(sorted("oldest", ""), ["one", "two", "three too"]);
    assert_eq!(sorted("oldest", "t"), ["two", "three too"]);
}

#[test]
fn settings_of_your_own_do_not_change_what_the_commits_view_reads() {
    let home = Home::new();
    let repo = home.repo("code/history");
    // A signed commit, whose signature `log.showSignature` prints about.
    home.run(
        "ssh-keygen -q -t ed25519 -N '' -f key \
         && git -C code/history -c gpg.format=ssh -c user.signingKey=\"$PWD/key\" \
              commit -q --allow-empty -S -m 'signed (a.c) café'",
    );
    let plain = commit_rows(&mut commits_command(&home, &repo));
    std::fs::write(
        home.path("gitconfig"),
        "[log]\nshowSignature = true\ndecorate = full\ndate = unix\nabbrevCommit = false\n\
         [format]\npretty = oneline\n[color]\nui = always\n[core]\npager = false\n\
         [grep]\npatternType = perl\n[i18n]\nlogOutputEncoding = ISO-8859-1\n",
    )
    .unwrap();
    let configured = |text: &str| {
        let mut command = commits_command(&home, &repo);
        command
            .env("GIT_CONFIG_GLOBAL", home.path("gitconfig"))
            .env("grep", text);
        command
    };

    let rows = commit_rows(&mut configured(""));

    assert_eq!(rows.len(), 2);
    for (row, expected) in rows.iter().zip(&plain) {
        for field in ["id", "name", "author", "refs", "subject"] {
            assert_eq!(row[field], expected[field], "{field}");
        }
    }
    // Still plain text, where `a.c` as a pattern would match `abc` too.
    commit(&home, &repo, "Ada", "abc");
    assert_eq!(subjects(&mut configured("(a.c")), ["signed (a.c) café"]);
    assert_eq!(subjects(&mut configured("a.c")), ["signed (a.c) café"]);
}

#[test]
fn a_repository_without_commits_lists_nothing_and_that_is_not_an_error() {
    let home = Home::new();
    home.run("git init -q code/empty");

    assert!(commit_rows(&mut commits_command(&home, &home.path("code/empty"))).is_empty());
}

#[test]
fn the_commits_list_in_something_that_is_not_a_repository_says_so() {
    let home = Home::new();

    let output = commits_command(&home, &home.path("code")).output().unwrap();

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("is not a Git repository"));
}

#[test]
fn copying_a_commit_copies_its_full_hash() {
    let home = Home::new();
    let repo = home.repo("code/history");
    let view = commits_view();
    let row = commit_rows(&mut commits_command(&home, &repo)).remove(0);
    let mut item = Item::new(&row["id"]);
    for (field, value) in &row {
        item.set_value(field, json!(value));
    }
    let ActionKind::Copy(copy) = &view.actions["copy"].kind else {
        panic!("`copy` copies");
    };

    let copied = copy.evaluate(&scope(&view, Some(&item))).unwrap();

    assert_eq!(
        copied,
        home.run("git -C code/history rev-parse HEAD").trim()
    );
}

#[test]
fn the_commits_view_shows_the_commit_under_the_cursor() {
    let home = Home::new();
    let repo = home.repo("code/history");
    let id = commit_rows(&mut commits_command(&home, &repo))[0]["id"].clone();
    let command = script(&commits_view().actions["show"]).to_string();

    let shown = home.act(&fill_item(&command, &json!({ "id": id })), &repo);

    assert!(shown.status.success());
    let shown = String::from_utf8_lossy(&shown.stdout);
    assert!(shown.contains(&id) && shown.contains("+one"), "{shown}");
}

/// The `ssh` view, with an `ssh` first on `PATH` that reads a config of the
/// test's own and never connects. The real one finds `~/.ssh` without `HOME`,
/// so it must not run without `-F`.
struct Ssh(Home);

impl Ssh {
    fn new(config: &str) -> Self {
        let ssh = Self(Home::new());
        ssh.write("config", config);
        ssh.stand_in(
            r#"case $1 in
  -G | -v) exec /usr/bin/ssh -F "$HOME/config" "$@" ;;
esac
echo "connecting: $*"
exit "${STATUS:-0}""#,
        );
        ssh
    }

    fn write(&self, name: &str, contents: &str) {
        std::fs::write(self.0.path(name), contents).unwrap();
    }

    fn stand_in(&self, script: &str) {
        use std::os::unix::fs::PermissionsExt;
        self.write("code/ssh", &format!("#!/bin/sh\n{script}\n"));
        let executable = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(self.0.path("code/ssh"), executable).unwrap();
    }

    fn command(&self, script: &str) -> Command {
        let mut command = self.0.command(script);
        let path = std::env::var("PATH").unwrap();
        let bin = self.0.path("code");
        command.env("PATH", format!("{}:{path}", bin.display()));
        command
    }

    fn list(&self) -> Output {
        let view = loaded("default_view = \"ssh\"");
        self.command(&view.list.command).output().unwrap()
    }

    fn names(&self) -> Vec<String> {
        let output = self.list();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn details(&self, name: &str) -> Value {
        let view = loaded("default_view = \"ssh\"");
        let command = fill_item(&view.details.unwrap().command, &json!({ "id": name }));
        let output = self.command(&command).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }

    /// Connect to `name`, where ssh ends with `status`.
    fn connect(&self, name: &str, status: i32) -> Output {
        let view = loaded("default_view = \"ssh\"");
        let command = script(&view.actions["connect"]);
        self.command(&fill_item(command, &json!({ "id": name })))
            .env("STATUS", status.to_string())
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
    }
}

#[test]
fn the_ssh_view_lists_the_names_on_host_lines() {
    let ssh = Ssh::new(
        "# Host commented\n\
         Host one two\t three # four\n\
         HOST=five\n  \
         host = six\n\
         Host \"seven\" 'eight' a#b\n\
         Host *.example.com web? !not nine\n\
         Host one five\n\
         \tHostName host.example.com\n\
         Host *\n  User someone\n\
         Host ten\r\n",
    );

    assert_eq!(
        ssh.names(),
        [
            "one", "two", "three", "five", "six", "seven", "eight", "a#b", "nine", "ten"
        ]
    );
}

#[test]
fn the_ssh_view_lists_included_hosts_after_the_file_including_them() {
    let ssh = Ssh::new("");
    let home = ssh.0.path("with space");
    std::fs::create_dir_all(home.join("more/a dir's.conf")).unwrap();
    let home = home.display();
    ssh.write(
        "config",
        &format!(
            "Host first\nInclude \"{home}/more/*.conf\" \"{home}/absent\"\nHost middle\n\
             Match host nothing\n  Include \"{home}/in match\"\nHost last\n"
        ),
    );
    ssh.write(
        "with space/more/a.conf",
        &format!("Host a\n  Include \"{home}/nested\"\nHost after-nested\n"),
    );
    ssh.write("with space/more/b.conf", "Host b\n");
    ssh.write("with space/nested", "Host nested\n");
    ssh.write("with space/in match", "Host matched\n");

    // The order ssh reads the files in.
    assert_eq!(
        ssh.names(),
        [
            "first",
            "middle",
            "last",
            "a",
            "after-nested",
            "nested",
            "b",
            "matched"
        ]
    );
}

#[test]
fn the_ssh_view_is_empty_without_hosts() {
    let ssh = Ssh::new("Host *\n  User someone\n");

    assert!(ssh.names().is_empty());
}

#[test]
fn the_ssh_view_fails_with_what_ssh_says_of_a_config_it_refuses() {
    let ssh = Ssh::new("Host a\nNonsense yes\n");

    let output = ssh.list();

    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(
        said.contains("Bad configuration option: nonsense"),
        "{said}"
    );
    assert!(!said.contains("debug") && !said.contains('\r'), "{said}");
}

#[test]
fn ssh_details_are_what_ssh_would_use() {
    let ssh = Ssh::new(
        "Host web\n  HostName web.example.com\n  User deploy\n  Port 2222\nHost *\n  User me\n",
    );

    assert_eq!(
        ssh.details("web"),
        json!({ "hostname": "web.example.com", "user": "deploy", "port": "2222" })
    );
    assert_eq!(
        ssh.details("plain"),
        json!({ "hostname": "plain", "user": "me", "port": "22" })
    );
}

#[test]
fn connecting_asks_before_going_back_only_when_ssh_itself_failed() {
    let ssh = Ssh::new("");

    // The status of the last remote command is no failure to connect.
    for status in [0, 1, 130] {
        let output = ssh.connect("web", status);
        assert!(output.status.success(), "{status}");
        assert_eq!(output.stdout, b"connecting: -- web\n");
        assert!(output.stderr.is_empty(), "{status}");
    }

    let output = ssh.connect("web", 255);
    assert_eq!(output.status.code(), Some(255));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Press Enter"));
}

#[test]
fn an_ssh_host_name_is_never_read_as_an_option_or_by_the_shell() {
    let ssh = Ssh::new("Host -V $(false);`false`&\n");
    let view = loaded("default_view = \"ssh\"");

    for name in ssh.names() {
        let connected = ssh.connect(&name, 0);
        let said = String::from_utf8_lossy(&connected.stdout);
        assert_eq!(said, format!("connecting: -- {name}\n"));

        let command = fill_item(
            &view.details.as_ref().unwrap().command,
            &json!({ "id": name }),
        );
        let output = ssh.command(&command).output().unwrap();
        let said = String::from_utf8_lossy(&output.stderr);
        // ssh refuses such a name, rather than taking `-V` to print its version.
        assert!(!said.contains("OpenSSH_"), "{said}");
    }
}
