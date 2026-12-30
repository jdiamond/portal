use crate::app::App;
use crate::config::Config;
use crate::item::Item;
use crate::keymap::Action;
use crate::views::builtin_view;

/// A config folder with this `config.toml` and these view files, loaded.
fn folder(config: &str, views: &[(&str, &str)]) -> (tempfile::TempDir, App) {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join("views")).unwrap();
    for (name, contents) in views {
        std::fs::write(temp.path().join(format!("views/{name}.toml")), contents).unwrap();
    }
    let path = temp.path().join("config.toml");
    std::fs::write(&path, config).unwrap();
    let app = App::new(Config::load(Some(path)).unwrap(), None, None);
    (temp, app)
}

fn run_named(app: &mut App, name: &str) {
    let action = app.lists.shown().view().config.actions[name].clone();
    app.dispatch_action(Action::Custom(action));
}

/// An app on `view`, a copy of a built-in view under another name, with these
/// values for its vars and one item whose `path` is `dir`.
fn on_a_copy(
    view: &str,
    contents: &str,
    vars: &str,
    dir: &std::path::Path,
) -> (tempfile::TempDir, App) {
    let config = format!("default_view = \"{view}\"\n[views.{view}.vars]\n{vars}\n");
    let (temp, mut app) = folder(&config, &[(view, contents)]);
    put_item(&mut app, dir);
    (temp, app)
}

/// Stand in for a listing with one item for this directory.
fn put_item(app: &mut App, dir: &std::path::Path) {
    // A sort by a field shows no rows until a listing has ended.
    app.unsort();
    let dir = dir.display().to_string();
    let mut item = Item::new(dir.clone());
    item.set_value("name", serde_json::Value::String(dir.clone()));
    item.set_value("path", serde_json::Value::String(dir));
    item.set_value("kind", serde_json::Value::String("directory".into()));
    app.lists.shown_mut().view_mut().upsert_item(item);
    app.lists.shown_mut().recompute_cache();
}

#[tokio::test]
async fn a_copy_of_the_repositories_view_is_where_the_views_it_opens_go_up_to() {
    let dir = tempfile::tempdir().unwrap();
    let repos = builtin_view("git-repos").unwrap();
    let roots = format!("roots = [{:?}]", dir.path());
    // Each way through the views about one repository, ending on each of them.
    for way in [
        &["worktrees"][..],
        &["branches"],
        &["commits"],
        &["worktrees", "branches", "commits"],
        &["worktrees", "commits"],
        &["branches", "worktrees", "branches"],
    ] {
        let (_temp, mut app) = on_a_copy("work-repos", repos, &roots, dir.path());
        for action in way {
            run_named(&mut app, action);
            assert!(app.errors.is_empty(), "{way:?}: {:?}", app.errors);
            let shown = &app.lists.shown().view().config.name;
            assert_eq!(*shown, format!("git-{action}"), "{way:?}");
            put_item(&mut app, dir.path());
        }

        run_named(&mut app, "up");

        assert_eq!(
            app.lists.shown().view().config.name,
            "work-repos",
            "{way:?}"
        );
    }
}

#[tokio::test]
async fn a_copy_of_the_directories_view_stays_in_itself() {
    let dir = tempfile::tempdir().unwrap();
    let below = dir.path().join("below");
    std::fs::create_dir(&below).unwrap();
    let dirs = builtin_view("dirs").unwrap();
    let root = format!("root = {:?}", dir.path());
    let (_temp, mut app) = on_a_copy("my-dirs", dirs, &root, &below);

    for (moves, action) in [(1, "into"), (2, "up")] {
        run_named(&mut app, action);
        assert_eq!(app.lists.back().len(), moves, "{action} goes somewhere");
        assert!(app.errors.is_empty(), "{action}: {:?}", app.errors);
        assert_eq!(app.lists.shown().view().config.name, "my-dirs", "{action}");
    }
}

#[tokio::test]
async fn a_view_extending_the_repositories_is_where_their_views_go_up_to() {
    let dir = tempfile::tempdir().unwrap();
    let mine = format!(
        "extends = \"git-repos\"\n[vars]\nroots = [{:?}]\n",
        dir.path()
    );
    let (_temp, mut app) = folder("default_view = \"work\"\n", &[("work", &mine)]);
    put_item(&mut app, dir.path());

    run_named(&mut app, "worktrees");
    assert_eq!(app.lists.shown().view().config.name, "git-worktrees");
    put_item(&mut app, dir.path());
    run_named(&mut app, "up");

    assert!(app.errors.is_empty(), "{:?}", app.errors);
    assert_eq!(app.lists.shown().view().config.name, "work");
}

#[tokio::test]
async fn a_view_extending_the_directories_stays_in_itself() {
    let dir = tempfile::tempdir().unwrap();
    let below = dir.path().join("below");
    std::fs::create_dir(&below).unwrap();
    let mine = format!("extends = \"dirs\"\n[vars]\nroot = {:?}\n", dir.path());
    let (_temp, mut app) = folder("default_view = \"mine\"\n", &[("mine", &mine)]);
    put_item(&mut app, &below);

    for (moves, action) in [(1, "into"), (2, "up")] {
        run_named(&mut app, action);
        assert_eq!(app.lists.back().len(), moves, "{action} goes somewhere");
        assert!(app.errors.is_empty(), "{action}: {:?}", app.errors);
        assert_eq!(app.lists.shown().view().config.name, "mine", "{action}");
    }
}
