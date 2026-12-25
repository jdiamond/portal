//! Timings for preparing and drawing rows, run on request with `just perf`.
//!
//! They are `#[ignore]`d so `just` and `cargo test` skip them, and they need
//! `--release` to mean anything. Each prints one table of milliseconds per
//! list size. Save the output before a change and again after to compare;
//! compare runs on the same machine, since the numbers are only as steady as
//! the machine is.
use std::task::Poll;

use futures_util::stream;
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use super::*;

/// How many list sizes to try.
const SIZES: [usize; 3] = [100, 1_000, 10_000];

/// How many times to repeat what is quick, taking the median.
const REPEATS: usize = 25;

/// The columns of the shipped `repos` view: nine elements across five columns.
const COLUMNS: &str = r#"
[views.perf.list]
command = "true"

[views.perf.table]
show_header = true

[[views.perf.table.columns]]
header = "Name"
selector = "name"
width = "auto"

[[views.perf.table.columns]]
header = "Branch"
selector = "branch"
format = '{value != null ? value : "..."}'
width = "pct:20"

[[views.perf.table.columns]]
header = "Ahead/Behind"
width = "pct:12"
elements = [
  { selector = "ahead", format = '{value != null ? "↑" + string(value) : ""}', class = "warning" },
  { selector = "behind", format = '{value != null ? "↓" + string(value) : ""}', class = "error" },
  { selector = "even", format = '{value == true ? "—" : ""}', class = "muted" },
]

[[views.perf.table.columns]]
header = "Dirty"
joiner = ""
width = "pct:8"
elements = [
  { selector = "staged", format = '{value == true ? "S" : ""}' },
  { selector = "modified", format = '{value == true ? "M" : ""}' },
  { selector = "untracked", format = '{value == true ? "U" : ""}' },
  { selector = "conflict", format = '{value == true ? "!" : ""}', class = "critical" },
]

[[views.perf.table.columns]]
header = "Stash"
selector = "stash"
class = "info"
width = "pct:8"
"#;

/// An app showing `count` repositories whose details have all arrived.
fn app_with(count: usize) -> App {
    let mut app = App::new(Config::from_str(COLUMNS).unwrap(), None, None);
    for i in 0..count {
        let mut item = Item::new(format!("id{i}"));
        item.set_value("name", serde_json::json!(format!("owner/repo-{i}")));
        item.set_value("path", serde_json::json!(format!("/home/u/owner/repo-{i}")));
        item.set_value("branch", serde_json::json!("main"));
        item.set_value("ahead", serde_json::json!(i % 5));
        item.set_empty("behind");
        for flag in ["even", "staged", "modified", "untracked", "conflict"] {
            item.set_value(flag, serde_json::json!(i % 7 == 0));
        }
        item.set_value("stash", serde_json::json!(1));
        app.view.items.push(item);
    }
    app.recompute_cache();
    app
}

fn time<T>(work: impl FnOnce() -> T) -> (Duration, T) {
    let start = Instant::now();
    let result = work();
    (start.elapsed(), result)
}

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() / 2]
}

fn ms(time: Duration) -> String {
    format!("{:>9.2}", time.as_secs_f64() * 1000.0)
}

fn draw(app: &App, terminal: &mut Terminal<TestBackend>) -> Duration {
    time(|| terminal.draw(|frame| app.draw(frame)).unwrap()).0
}

fn search(app: &mut App) -> Duration {
    app.search_query = "zzz-no-match".into();
    let look = Look {
        from: None,
        including: true,
        direction: SearchDirection::Forward,
        seen: 0,
    };
    let (elapsed, found) = time(|| app.find_search_match(&look));
    assert!(found.is_none());
    elapsed
}

/// What drawing and searching cost, in milliseconds, by list size.
///
/// - `first draw`: the first frame, with no cells worked out yet.
/// - `redraw`: the median of later frames with the cursor on the first row,
///   and with it in the middle of the list.
/// - `search`: looking through every row for text that isn't there, with the
///   cells already worked out, and with none worked out.
/// - `fill cells`: working out the cells of every item, with the cells of none
///   kept, which is the cost of evaluating every expression of every row.
#[test]
#[ignore = "timing: run with `just perf`"]
fn rows() {
    println!();
    println!(
        "{:<26}{}",
        "milliseconds",
        SIZES.map(|n| format!("{n:>10}")).concat()
    );
    let mut rows: Vec<(&str, Vec<Duration>)> = [
        "first draw",
        "redraw, cursor at top",
        "redraw, cursor in middle",
        "search, cells ready",
        "search, no cells",
        "fill cells",
    ]
    .map(|name| (name, Vec::new()))
    .into();

    for count in SIZES {
        let mut app = app_with(count);
        let mut terminal = Terminal::new(TestBackend::new(120, 50)).unwrap();
        let mut results = Vec::new();

        results.push(draw(&app, &mut terminal));
        results.push(median(
            (0..REPEATS).map(|_| draw(&app, &mut terminal)).collect(),
        ));
        app.selected = count / 2;
        results.push(median(
            (0..REPEATS).map(|_| draw(&app, &mut terminal)).collect(),
        ));
        app.selected = 0;

        // Work out every row's cells, whether or not drawing already has.
        for item in &app.view.items {
            app.view.cells(item, &app.reports);
        }
        results.push(median((0..REPEATS).map(|_| search(&mut app)).collect()));

        app.view.forget_cells();
        results.push(search(&mut app));

        app.view.forget_cells();
        let (fill, _) = time(|| {
            for item in &app.view.items {
                app.view.cells(item, &app.reports);
            }
        });
        results.push(fill);

        for (row, result) in rows.iter_mut().zip(results) {
            row.1.push(result);
        }
    }
    for (name, times) in rows {
        println!(
            "{name:<26}{}",
            times.into_iter().map(|t| ms(t) + " ").collect::<String>()
        );
    }
}

/// How long all of a lazy list takes to read, in milliseconds, by what needs it.
///
/// - `total`: until the list has ended.
/// - `longest pause`: the most a key would have had to wait. It is the longest
///   the event loop went without looking for one, which counts any sleep.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "timing: run with `just perf`"]
async fn reading() {
    const ROWS: usize = 1_000_000;
    let config = format!(
        r#"
[views.perf.list]
lazy = true
command = '''awk "BEGIN {{ for (i = 0; i < {ROWS}; i++) printf \"%07x\tPerson %d\tfix the thing in part %d\n\", i, (i * 7919) % 20011, i }}"'''
format = "tsv"
fields = ["id", "author", "name"]
key_field = "id"

[views.perf.sorts.author]
field = "author"
"#
    );
    let asks: [(&str, fn(&mut App)); 4] = [
        ("jump to the bottom", |app| app.jump_bottom()),
        ("filter", |app| {
            app.filter_textarea = filter_input(&app.theme, "part9".into());
            app.apply_filter();
        }),
        ("field sort", |app| app.apply_sort(Some(0))),
        ("search", |app| {
            app.start_search(SearchDirection::Forward);
            app.search_textarea.insert_str("zzz-no-match");
            app.update_search_preview();
        }),
    ];
    println!();
    println!(
        "{:<26}{:>10}{:>16}",
        format!("{ROWS} rows"),
        "total",
        "longest pause"
    );
    for (name, ask) in asks {
        let mut app = App::new(Config::from_str(&config).unwrap(), None, None);
        let mut terminal = Terminal::new(TestBackend::new(120, 50)).unwrap();
        app.load_view();
        let start = Instant::now();
        ask(&mut app);
        let (mut looked, mut longest) = (start, Duration::ZERO);
        let mut events = stream::poll_fn(|_| {
            longest = longest.max(looked.elapsed());
            looked = Instant::now();
            Poll::Pending
        });
        while app.view.listing {
            app.turn(&mut terminal, &mut events).await.unwrap();
        }
        assert_eq!(app.view.items.len(), ROWS, "{:?}", app.errors);
        println!("{name:<26}{} {:>15}", ms(start.elapsed()), ms(longest));
    }
}
