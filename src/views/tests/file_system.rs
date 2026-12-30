use super::harness::*;
use crate::config::ViewConfig;
use crate::expr::Scope;
use crate::item::Item;
use crate::keymap::{ActionKind, KeyBindingConfig, RunOn};
use crate::sort;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::process::Output;

/// The `file-system` view, with these lines in its vars.
pub(super) fn file_view(vars: &str) -> ViewConfig {
    loaded(&format!(
        "default_view = \"file-system\"\n[views.file-system.vars]\n{vars}\n"
    ))
}

/// The rows a view lists from a directory, without the repeats Portal drops.
pub(super) fn rows(home: &Home, directory: &Path, view: &ViewConfig) -> Vec<Value> {
    let mut seen = std::collections::HashSet::new();
    home.sh_in(directory, &view.list.command, view)
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect(line))
        .filter(|row| seen.insert(row["id"].as_str().unwrap().to_string()))
        .collect()
}

pub(super) fn names_of(rows: &[Value]) -> Vec<&str> {
    rows.iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect()
}

/// The names `file-system` lists in `tree`, with these lines in its vars.
pub(super) fn file_names(home: &Home, vars: &str) -> Vec<String> {
    let rows = rows(home, &home.path("tree"), &file_view(vars));
    names_of(&rows).into_iter().map(str::to_string).collect()
}

pub(super) fn row<'a>(rows: &'a [Value], name: &str) -> &'a Value {
    rows.iter()
        .find(|row| row["name"] == name)
        .unwrap_or_else(|| panic!("`{name}` isn't listed"))
}

/// Directories and files at several depths, hidden and skipped ones among them,
/// and each kind of symlink.
pub(super) fn tree() -> Home {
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
pub(super) fn trash(path: &str, commands: &[&str]) -> (Output, String) {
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
