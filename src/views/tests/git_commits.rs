use super::git_branches::{listed_branches, repo_with_branches};
use super::harness::*;
use crate::config::{ListFormat, SortBy};
use crate::item::Item;
use crate::keymap::ActionKind;
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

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

/// Add a commit that changes nothing to the repository at `repo`.
pub(super) fn commit(home: &Home, repo: &Path, author: &str, message: &str) {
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
pub(super) fn commits_command(home: &Home, repo: &Path) -> Command {
    let view = commits_view();
    let mut command = home.command(&view.list.command);
    command.envs(view.env().unwrap()).env("repo", repo);
    command
}

/// The rows a `commits` list command prints, each by field name.
pub(super) fn commit_rows(command: &mut Command) -> Vec<HashMap<String, String>> {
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

pub(super) fn subjects(command: &mut Command) -> Vec<String> {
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
