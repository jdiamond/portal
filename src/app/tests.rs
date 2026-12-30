use super::*;
use crate::config::DetailsLoad;
use crate::item::Item;
use crate::keymap::Key;
use crate::keymap::Refresh;
use crate::list::List;
use crate::updates;
use crate::view::{Sought, StatusUpdate, View};
use crate::workers;
use futures_util::stream;
use ratatui::backend::TestBackend;
use std::collections::HashMap;

mod action_picker;
mod actions;
mod confirming;
mod copying;
mod cursor;
mod default_mode;
mod details;
mod errors;
mod event_loop;
mod filtering;
mod history;
mod invalidating;
mod loading;
mod pasting;
mod perf;
mod popups;
mod searching;
mod selecting;
mod setting;
mod show_selected;
mod sorting;
mod startup;
mod status_bar;
mod themes;
mod titles;
mod view_picker;
mod views;
mod waiting;
mod when;

/// A list on this view, with no keys.
fn list_of(view: View) -> List {
    List::new(view, HashMap::new())
}

impl App {
    /// Put a filter in effect without the prompt, leaving the rows for the
    /// caller to work out.
    pub(crate) fn set_filter(&mut self, text: &str) {
        self.lists.shown_mut().set_filter_text(text);
    }

    /// What the open prompt holds, if one is open.
    fn typed(&self) -> Option<&str> {
        self.prompt().map(Prompt::text)
    }

    /// Whether the prompt holds a filter that isn't in effect.
    fn filter_unapplied(&self) -> bool {
        self.filtering() && self.typed() != Some(self.lists.shown().filter_text())
    }

    /// Put the cursor on an item, for tests outside this module.
    pub(crate) fn put_cursor(&mut self, item: usize) {
        self.lists.shown_mut().rows_mut().put(item);
    }

    fn help(&self) -> Option<&Scroll> {
        self.popups.iter().find_map(|popup| match popup {
            Popup::Help(scroll) => Some(scroll),
            _ => None,
        })
    }

    fn error_log(&self) -> Option<&Scroll> {
        self.popups.error_log()
    }

    /// The picker that is open.
    fn menu(&self) -> Option<&ActionMenu> {
        self.popups.iter().find_map(|popup| match popup {
            Popup::Menu(menu) => Some(menu),
            _ => None,
        })
    }

    fn confirming(&self) -> Option<&Confirm> {
        self.popups.iter().find_map(|popup| match popup {
            Popup::Confirm(confirm) => Some(confirm),
            _ => None,
        })
    }

    /// Close the error log, if it is up, which takes it being in front.
    fn dismiss_errors(&mut self) {
        if self.error_log().is_some() {
            let closed = self.popups.close();
            assert!(matches!(closed, Some(Popup::Errors(_))));
        }
    }

    /// Take away the question in front, unanswered.
    fn take_question(&mut self) -> String {
        match self.popups.close() {
            Some(Popup::Confirm(confirm)) => confirm.question,
            _ => panic!("no question is asked"),
        }
    }
}

fn app_with_repos(names: &[(&str, &str)]) -> App {
    let config = Config::with_views(
        include_str!("../config.toml"),
        &[(
            "repos",
            r#"
search_fields = ["search_name"]
default_sort = "frecency"
[list]
command = "true"

[sorts.name]
field = "name"

[sorts.frecency]
label = "most used"
score = "true"
order = "desc"
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    for (name, path_str) in names {
        let mut item = Item::new(*path_str);
        item.set_value("name", serde_json::Value::String((*name).into()));
        item.set_value("search_name", serde_json::Value::String((*name).into()));
        item.set_value("path", serde_json::Value::String((*path_str).into()));
        app.lists.shown_mut().view_mut().items.push(item);
    }
    app.lists.shown_mut().recompute_cache();
    app
}

async fn wait_for_lists(app: &mut App) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while app.lists.shown().view().listing
            || app.lists.others().iter().any(|list| list.view().listing)
        {
            app.drain_status();
            tokio::task::yield_now().await;
        }
        app.drain_status();
    })
    .await
    .unwrap();
}

/// A view with a sort by a field and one by a command's scores.
fn sorted_app(extra: &str) -> App {
    let config = Config::with_views(
        r#"
[keybindings]
"s" = "next_sort"
"S" = "sort_picker"
"u" = "unsort"
"#,
        &[(
            "v",
            &format!(
                r#"
{extra}

[list]
command = """printf 'beta\\ncharlie\\nalpha\\n'"""

[sorts.name]
label = "A to Z"
field = "name"

[sorts.used]
label = "Popular"
score = "printf '1 beta\\n9 alpha\\n'"
order = "desc"
"#
            ),
        )],
    )
    .unwrap();
    App::new(config, None, None)
}

fn shown(app: &App) -> Vec<&str> {
    app.lists
        .shown()
        .filtered_indices()
        .iter()
        .map(|&index| app.lists.shown().view().items[index].id.as_str())
        .collect()
}

/// A view listing the lines of a file, so a test can change what's there.
fn file_app(lines: &str) -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let list = temp.path().join("list");
    std::fs::write(&list, lines).unwrap();
    let config = Config::with_views(
        "",
        &[(
            "v",
            &format!(
                r#"
[list]
command = """cat '{}'"""

[details]
command = """printf '{{"seen":"%s"}}' {{{{id}}}}"""

[actions]
fail = {{ run = "sleep 0.2; echo broke >&2; exit 1", mode = "background" }}

[keybindings]
"x" = "fail"
"#,
                list.display()
            ),
        )],
    )
    .unwrap();
    (App::new(config, None, None), temp)
}

async fn reload_with(app: &mut App, temp: &tempfile::TempDir, lines: &str) {
    std::fs::write(temp.path().join("list"), lines).unwrap();
    finish_list(app).await;
}

fn current(app: &App) -> &str {
    &app.lists.shown().view().items[app.lists.shown().list_selected()].id
}

/// The items fetched since the last call, in name order.
fn fetched(temp: &tempfile::TempDir) -> Vec<String> {
    let log = temp.path().join("log");
    let mut ids: Vec<String> = std::fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    let _ = std::fs::remove_file(log);
    ids.sort();
    ids
}

fn details_app(list: &str, details: &str, filter: Option<&str>) -> (App, tempfile::TempDir) {
    details_app_with(list, details, filter, "")
}

fn details_app_with(
    list: &str,
    details: &str,
    filter: Option<&str>,
    extra: &str,
) -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let config = Config::with_views(
        &format!(
            r#"
[keybindings]
"<Enter>" = "default_action"
{extra}
"#
        ),
        &[(
            "listed",
            &format!(
                r#"
default_action = "enter"

[list]
command = '''{list}'''

[details]
command = '''{details}'''

[table]
show_header = false

[[table.columns]]
elements = [{{ selector = "name" }}, {{ selector = "branch" }}]
width = "fill"

[actions]
enter = {{ run = 'z "$ITEM"', mode = "handoff" }}
"#
            ),
        )],
    )
    .unwrap();
    let handoff = temp.path().join("handoff");
    let app = App::new(config, Some(handoff), filter.map(str::to_string));
    (app, temp)
}

async fn finish_list(app: &mut App) {
    // Tests don't draw, so say the screen is tall enough for every row.
    app.lists.shown().set_rows_on_screen(100);
    app.lists.shown_mut().load();
    while app.lists.shown().view().listing {
        tokio::time::sleep(Duration::from_millis(5)).await;
        app.drain_status();
    }
}

async fn finish_operations(app: &mut App) {
    loop {
        app.drain_status();
        app.schedule_details();
        if !app.lists.shown().view().is_busy() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Drain updates until `done`, giving up after a few seconds.
async fn drain_until(app: &mut App, done: impl Fn(&App) -> bool) {
    for _ in 0..600 {
        app.drain_status();
        app.schedule_details();
        if done(app) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("timed out waiting for updates");
}

/// A view of one package with three actions.
fn menu_app(default: &str) -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let config = Config::with_views(
        r#"
[keybindings]
"<Enter>" = "default_action"
"a" = "action_picker"
"<S-Enter>" = "action_picker"
"#,
        &[(
            "pkgs",
            &format!(
                r#"
{default}

[list]
command = "printf 'alpha\\n'"

[actions]
upgrade = {{ run = 'echo up {{{{id}}}}', mode = "handoff", help = "Upgrade" }}
remove = {{ run = 'echo rm {{{{id}}}}', mode = "handoff" }}
remove_all = {{ run = 'echo rm {{{{id}}}}', mode = "background", run_on = "matching" }}

[keybindings]
"u" = "upgrade"
"U" = "remove_all"
"#
            ),
        )],
    )
    .unwrap();
    let app = App::new(config, Some(temp.path().join("handoff")), None);
    (app, temp)
}

async fn listed_menu_app(default: &str) -> (App, tempfile::TempDir) {
    let (mut app, temp) = menu_app(default);
    finish_list(&mut app).await;
    (app, temp)
}

/// Something to do to an app.
type Step = fn(&mut App);

/// Have the view on screen say this many actions are running.
fn run_actions(app: &mut App, count: usize) {
    app.lists.shown_mut().view_mut().actions_running = HashMap::from([("alpha".into(), count)]);
}

fn press(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::from(code));
}

fn offered(app: &App) -> Vec<(String, String)> {
    let menu = app.menu().expect("the menu is open");
    menu.visible()
        .into_iter()
        .map(|entry| (entry.label.clone(), entry.keys.clone()))
        .collect()
}

/// Press Tab until the open picker's active tab has this label.
fn cycle_to_tab(app: &mut App, label: &str) {
    for _ in 0..4 {
        let menu = app.menu().expect("a picker is open");
        if menu.tabs[menu.active_tab].label == label {
            return;
        }
        press(app, KeyCode::Tab);
    }
    panic!("no tab named {label}");
}

/// The default keys and two rows, the second current, with a default
/// action that is on `z` too.
async fn help_app() -> App {
    let defaults = include_str!("../config.toml");
    let config = Config::with_views(
        &format!(
            r"{defaults}
"
        ),
        &[(
            "v",
            r#"
default_action = "open"

[list]
command = "printf 'alpha\\nbeta\\n'"

[actions]
open = { run = "echo {{id}}" }

[keybindings]
"z" = "open"
"#,
        )],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    finish_list(&mut app).await;
    press(&mut app, KeyCode::Char('j'));
    app
}

struct RecordingClipboard {
    copied: Arc<std::sync::Mutex<Vec<String>>>,
    error: Option<String>,
}

impl Clipboard for RecordingClipboard {
    fn copy(&mut self, text: &str) -> Result<(), String> {
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        self.copied.lock().unwrap().push(text.to_string());
        Ok(())
    }
}

fn recording_clipboard() -> (Box<dyn Clipboard>, Arc<std::sync::Mutex<Vec<String>>>) {
    let copied = Arc::new(std::sync::Mutex::new(Vec::new()));
    (
        Box::new(RecordingClipboard {
            copied: copied.clone(),
            error: None,
        }),
        copied,
    )
}

/// A config folder holding views of these names, each listing its own name,
/// loaded.
fn app_with(config: &str, views: &[&str]) -> (tempfile::TempDir, App) {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join("views")).unwrap();
    for name in views {
        let toml = format!("[list]\ncommand = \"printf {name}\"\n");
        std::fs::write(temp.path().join(format!("views/{name}.toml")), toml).unwrap();
    }
    let path = temp.path().join("config.toml");
    std::fs::write(&path, config).unwrap();
    let app = App::new(Config::load(Some(path)).unwrap(), None, None);
    (temp, app)
}

fn press_all(app: &mut App, keys: &[KeyCode]) {
    for key in keys {
        app.handle_key(KeyEvent::from(*key));
    }
}

fn ctrl(app: &mut App, c: char) {
    app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
}

/// Settings for the tests of keys that act on the filter and views.
const BOUND: &str = r#"
default_view = "branches"
[keybindings]
"j" = "navigate_down"
"q" = "quit"
"=" = "filter"
"<Esc>" = "clear_filter"
"<C-c>" = "clear_filter"
"[" = "back"
"]" = "forward"
"#;

/// An app using the embedded defaults over a simple list of named items.
fn searchable_app(names: &[&str]) -> App {
    // `?` searches backward only where it's bound to, which it isn't by default.
    let config = Config::with_views(
        &format!(
            "{}\n",
            include_str!("../config.toml")
                .replace("\"?\" = \"help\"", "\"?\" = \"search_backward\"")
        ),
        &[("v", "[list]\ncommand = \"true\"\n")],
    )
    .unwrap();
    let mut app = App::new(config, None, None);
    for name in names {
        let mut item = Item::new(*name);
        item.set_value("name", serde_json::Value::String((*name).into()));
        app.lists.shown_mut().view_mut().upsert_item(item);
    }
    app.lists.shown_mut().recompute_cache();
    app
}

fn type_keys(app: &mut App, text: &str) {
    for ch in text.chars() {
        press(app, KeyCode::Char(ch));
    }
}

/// A list command that does the filtering: it logs the filter it was given,
/// then lists the words holding it. Files beside the log change how it goes:
/// `hold` keeps it waiting, `fail` fails it, `partial` prints a row before
/// waiting, `spawn` has it start a child and wait, once, and `all` has it
/// list every word.
const FILTERING_LIST: &str = r#"
printf '[%s]\n' "$q" >> "$dir/runs"
if [ -e "$dir/spawn" ]; then rm "$dir/spawn"; sleep 30 & echo $! > "$dir/child"; wait; fi
if [ -e "$dir/partial" ]; then echo ant; fi
while [ -e "$dir/hold" ]; do sleep 0.01; done
if [ -e "$dir/fail" ]; then echo broke >&2; exit 1; fi
for word in ant bee cat; do
  if [ -e "$dir/all" ]; then echo "$word"; else case $word in *"$q"*) echo "$word";; esac; fi
done
"#;

/// An app on view `v`, whose list command filters by `q`, and view `w`.
/// `default` is the default of `q`, and `global` goes in `config.toml`.
fn filtering_app(global: &str, default: &str, initial: Option<&str>) -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().display();
    let config = Config::with_views(
        &format!(
            r#"
{global}

[keybindings]
"=" = "filter"
"/" = "search"
"<Esc>" = "clear"
"#
        ),
        &[
            (
                "v",
                &format!(
                    r#"
default_action = "open"

[vars]
q = "{default}"
dir = "{dir}"

[list]
filter_var = "q"
command = '''{FILTERING_LIST}'''

[actions]
open = {{ run = 'echo {{{{name}}}}', mode = "handoff" }}
each = {{ run = 'echo {{{{name}}}} >> "$dir/ran"', mode = "background", run_on = "matching" }}
one = {{ run = 'echo {{{{name}}}} >> "$dir/ran"', mode = "background" }}
marked = {{ run = 'echo {{{{name}}}} >> "$dir/ran"', mode = "background", run_on = "selected" }}
ask = {{ run = 'true', confirm = '{{"q is " + vars.q}}' }}
away = {{ view = "w" }}
narrow = {{ view = "v", with = {{ q = "b" }} }}
"#
                ),
            ),
            (
                "w",
                r#"
[vars]
q = "w"

[list]
command = 'echo "$q"'

[actions]
narrow = { view = "v", with = { q = "b" } }
"#,
            ),
        ],
    )
    .unwrap();
    let handoff = temp.path().join("handoff");
    let app = App::new(config, Some(handoff), initial.map(str::to_string));
    (app, temp)
}

/// Wait for the list command to end, however it does.
async fn listed(app: &mut App) {
    drain_until(app, |app| !app.lists.shown().view().listing).await;
}

async fn open(app: &mut App) {
    app.lists.shown().set_rows_on_screen(100);
    app.lists.shown_mut().load();
    listed(app).await;
}

/// Apply a filter, as `Enter` at the prompt does.
fn filter_by(app: &mut App, text: &str) {
    app.apply_filter(text);
}

fn flag(temp: &tempfile::TempDir, name: &str) {
    std::fs::write(temp.path().join(name), "").unwrap();
}

fn unflag(temp: &tempfile::TempDir, name: &str) {
    std::fs::remove_file(temp.path().join(name)).unwrap();
}

/// The filter each run of the list command was given, in brackets.
fn filters(temp: &tempfile::TempDir) -> Vec<String> {
    std::fs::read_to_string(temp.path().join("runs"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// Go to a view of the file, with these values for its vars.
fn go_to(app: &mut App, view: &str, with: &[(&str, &str)]) {
    let with = with
        .iter()
        .map(|(var, value)| (var.to_string(), Argument::compile(value).unwrap()));
    app.goto(&GotoConfig {
        view: Argument::compile(view).unwrap(),
        with: with.collect(),
        cursor: None,
    });
}

fn run_named(app: &mut App, name: &str) {
    let action = app.lists.shown().view().config.actions[name].clone();
    app.dispatch_action(Action::Custom(action));
}

/// What the actions have run on since last asked, sorted.
async fn ran(app: &mut App, temp: &tempfile::TempDir) -> Vec<String> {
    finish_operations(app).await;
    let path = temp.path().join("ran");
    let mut names: Vec<String> = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    let _ = std::fs::remove_file(path);
    names.sort();
    names
}

/// The ID of the item under the cursor, if any.
fn current_id(app: &App) -> Option<&str> {
    app.lists
        .shown()
        .current_item()
        .map(|item| item.id.as_str())
}

fn alive(process: i32) -> bool {
    // Signal 0 only asks whether the process exists.
    rustix::process::Pid::from_raw(process)
        .is_some_and(|process| rustix::process::test_kill_process(process).is_ok())
}

fn sort_name(app: &App) -> Option<&str> {
    let (name, _) = app
        .lists
        .shown()
        .view()
        .config
        .sorts
        .get_index(app.lists.shown().view().active_sort?)?;
    Some(name)
}

fn sort_by(app: &mut App, name: &str) {
    let sort = app.lists.shown().view().config.sorts.get_index_of(name);
    app.lists
        .shown_mut()
        .apply_sort(Some(sort.expect("there is such a sort")));
}

/// What the status bar says of the rows: how many are selected, whether they're
/// outdated, and then those shown, without the cursor's place among them.
fn counts_of(app: &App) -> String {
    use ui::bar::{Slot, words};
    let position = words(app, Slot::Position).map(|position| match position.split_once(" of ") {
        Some((_, counts)) => counts.to_string(),
        None => position,
    });
    let counts: Vec<String> = [Slot::Selected, Slot::Outdated]
        .into_iter()
        .filter_map(|slot| words(app, slot))
        .chain(position)
        .collect();
    counts.join(" │ ")
}

/// Ten rows, then nothing until `hold` is gone, and then up to a thousand.
/// They all fit in the pipe, so `printed` appears whether they are read or
/// not.
const HELD: &str = r#"seq 10
while [ -e "$dir/hold" ]; do sleep 0.01; done
seq 11 1000; touch "$dir/printed""#;

/// An app on view `v`, whose list command starts by logging the run. `list`
/// prints the rows, `view` goes in the view's table, and `keys` in the list
/// command's.
fn list_app_with(list: &str, view: &str, keys: &str) -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().display();
    let config = Config::with_views(r#"
[keybindings]
"=" = "filter"
"/" = "search"
"?" = "search_backward"
"n" = "search_next"
"N" = "search_previous"
"j" = "navigate_down"
"G" = "jump_bottom"
"g" = "jump_top"
"<Space>" = "toggle_select"
"<Esc>" = "clear"
"#, &[("v", &format!(r#"
{view}

[vars]
dir = "{dir}"
q = ""
order = ""

[list]
{keys}
command = """
echo "[$q$order]" >> "$dir/runs"
{list}
"""

[sorts.vars]
vars = {{ order = "down" }}

[actions]
each = {{ run = 'true', mode = "background", run_on = "matching" }}
remove = {{ run = 'while [ -e "$dir/busy" ]; do sleep 0.01; done; echo {{{{name}}}} >> "$dir/gone"', mode = "background", run_on = "selected", refresh = "list" }}
one = {{ run = 'true', mode = "background" }}
away = {{ view = "w" }}
"#)), ("w", r#"
[list]
command = "echo w"

[actions]
back = { view = "v", cursor = "300" }
"#)])
        .unwrap();
    let app = App::new(config, None, None);
    // Ten rows fit, so a lazy view wants forty at first.
    app.lists.shown().set_rows_on_screen(10);
    (app, temp)
}

/// Wait until this many rows have come of the listing under way.
async fn loaded(app: &mut App, rows: usize) {
    drain_until(app, |app| app.lists.shown().view().loaded() == rows).await;
}

/// Select these rows, as the user would. A row the view doesn't list yet is
/// selected as a copy of an item with just its ID for a name.
fn select(app: &mut App, ids: &[&str]) {
    for id in ids {
        let mut item = app
            .lists
            .shown()
            .view()
            .items
            .iter()
            .find(|item| item.id == *id)
            .cloned()
            .unwrap_or_else(|| {
                let mut item = Item::new(*id);
                item.set_value("name", serde_json::Value::String((*id).into()));
                item
            });
        item.set_value("name", item.display_name().to_string().into());
        app.lists.shown_mut().view_mut().selected.select(&item);
    }
}

/// What a terminal 40 columns wide shows.
fn screen(app: &mut App) -> String {
    app.take_redraw();
    let mut terminal = Terminal::new(TestBackend::new(40, 10)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let row = |y| (0..40).map(|x| buffer[(x, y)].symbol()).collect::<String>();
    (0..10).map(row).collect::<Vec<_>>().join("\n")
}

fn themed_app() -> App {
    searchable_app(&["alpha"])
}

async fn finished(app: &mut App) {
    drain_until(app, |app| {
        app.lists.shown().view().actions_running.is_empty()
    })
    .await;
}

const ASKING: (&str, &[(&str, &str)]) = (
    "",
    &[(
        "pk",
        r#"
[list]
command = "true"
[actions]
drop = { run = "echo gone {{name}}", mode = "foreground", confirm = '{"Drop " + item.name + "?"}' }
sweep = { run = "echo {{name}}", mode = "background", run_on = "matching", confirm = '{"Sweep " + string(count) + " items?"}' }
plain = { run = "echo {{name}}", mode = "foreground" }
vague = { run = "echo {{name}}", mode = "foreground", confirm = '{item.nothing}' }
[keybindings]
"d" = "drop"
"s" = "sweep"
"p" = "plain"
"v" = "vague"
"#,
    )],
);

fn asking_app(names: &[&str]) -> App {
    let mut app = App::new(Config::with_views(ASKING.0, ASKING.1).unwrap(), None, None);
    for name in names {
        let mut item = Item::new(*name);
        item.set_value("name", serde_json::Value::String((*name).into()));
        app.lists.shown_mut().view_mut().upsert_item(item);
    }
    app.lists.shown_mut().recompute_cache();
    app
}

fn question(app: &App) -> Option<&str> {
    app.confirming().map(|confirm| confirm.question.as_str())
}

/// What a reload that lists these does to the view's rows.
fn list_again(app: &mut App, ids: &[&str]) {
    app.lists.shown_mut().view_mut().begin_listing();
    for id in ids {
        let mut item = Item::new(*id);
        item.set_value("name", serde_json::Value::String((*id).into()));
        app.lists.shown_mut().view_mut().list_item(item);
    }
    app.lists.shown_mut().view_mut().finish_listing(true);
    app.lists.shown_mut().recompute_cache();
    app.lists.shown_mut().rows_mut().keep_shown();
}

impl App {
    /// What the status bar says besides the filter, search, and hints.
    fn footer_text(&self) -> Option<String> {
        let messages = ui::bar::messages(self);
        (!messages.is_empty()).then(|| messages.join(" │ "))
    }
}

type NoEvents = stream::Pending<std::io::Result<Event>>;

fn no_events() -> NoEvents {
    stream::pending()
}

/// How long the wait is given, in tests that expect it to end.
const PROMPTLY: Duration = Duration::from_secs(2);

/// A view whose commands add the row they ran on to `$log`, sorted by name,
/// with `rank` to sort the other way.
fn selecting_app(names: &[&str]) -> (App, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let log = temp.path().join("log").display().to_string();
    let listed = temp.path().join("listed").display().to_string();
    let config = Config::with_views(&format!(r"{defaults}
", defaults = include_str!("../config.toml")), &[("v", &format!(r#"
default_sort = "name"

[list]
command = "echo listed >> '{listed}'; printf 'alpha\\nbravo\\ncharlie\\ndelta\\n'"

[sorts.name]
field = "name"
[sorts.back]
field = "name"
order = "desc"

[actions]
up = {{ run = "echo {{{{name}}}} >> '{log}'", mode = "foreground", run_on = "selected", refresh = "list" }}
bg = {{ run = "echo {{{{name}}}} >> '{log}'", mode = "background", run_on = "selected" }}
one = {{ run = "echo {{{{name}}}} >> '{log}'", mode = "foreground" }}
every = {{ run = "echo {{{{name}}}} >> '{log}'", mode = "foreground", run_on = "matching" }}
ask = {{ run = "echo {{{{name}}}} >> '{log}'", mode = "foreground", run_on = "selected", confirm = '{{"Do " + string(count) + " from " + item.name + "?"}}' }}
fails = {{ run = "echo {{{{name}}}} >> '{log}'; [ {{{{name}}}} != bravo ]", mode = "foreground", run_on = "selected", refresh = "list" }}
dies = {{ run = "echo {{{{name}}}} >> '{log}'; [ {{{{name}}}} != bravo ] || kill -INT $$", mode = "foreground", run_on = "selected", refresh = "list" }}
signals = {{ run = "trap '' INT; echo {{{{name}}}} >> '{log}'; [ {{{{name}}}} != bravo ] || kill -INT $PPID", mode = "foreground", run_on = "selected" }}
waits = {{ run = "[ {{{{name}}}} != bravo ]", run_on = "selected", foreground_pause = true }}
quits = {{ run = "[ {{{{name}}}} != bravo ] || kill -INT $$", run_on = "selected", foreground_pause = true }}

[keybindings]
"u" = "up"
"b" = "bg"
"o" = "one"
"m" = "every"
"d" = "ask"
"f" = "fails"
"i" = "dies"
"p" = "signals"
"w" = "waits"
"z" = "quits"
"#))])
        .unwrap();
    let mut app = App::new(config, None, None);
    for name in names {
        let mut item = Item::new(*name);
        item.set_value("name", serde_json::Value::String((*name).into()));
        app.lists.shown_mut().view_mut().upsert_item(item);
    }

    app.lists.shown_mut().recompute_cache();
    app.lists.shown_mut().rows_mut().go_to_top();
    (app, temp)
}

const FOUR: [&str; 4] = ["alpha", "bravo", "charlie", "delta"];

/// The selected rows, by ID, sorted.
fn marked(app: &App) -> Vec<String> {
    let mut ids: Vec<String> = app
        .lists
        .shown()
        .view()
        .selected
        .items()
        .map(|item| item.id.clone())
        .collect();
    ids.sort();
    ids
}

/// Put the cursor on a row by its ID.
fn cursor_on(app: &mut App, id: &str) {
    let index = app.lists.shown().view().index_of(id).unwrap();
    app.lists.shown_mut().rows_mut().go_to(index);
}

fn toggle(app: &mut App, ids: &[&str]) {
    for id in ids {
        cursor_on(app, id);
        press(app, KeyCode::Char(' '));
    }
}

/// Run the waiting foreground action as the event loop does, without a
/// terminal to leave. One at a time, since `SIGINT` is for all of them.
fn run_waiting(app: &mut App) -> bool {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _held = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let spawn = app.pending_spawn.take().expect("an action is waiting");
    let foreground = Foreground::begin().unwrap();
    let ran = commands::run_rows(spawn, &foreground);
    drop(foreground);
    let foreground_pause = ran.foreground_pause;
    app.after_foreground(ran);
    foreground_pause
}
