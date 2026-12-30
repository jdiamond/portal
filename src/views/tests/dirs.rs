use super::file_system::{names_of, rows, tree};
use super::harness::*;
use crate::keymap::{ActionKind, KeyBindingConfig};
use serde_json::{Value, json};
use std::process::Command;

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
