# Portal Backlog

Work items have **stable slugs**: refer to them by slug, never by position.
Nothing under "Open" is promised or ordered. Finished items' original designs are
in this file's Git history.

## Principles

- **No unrequested work.** Portal runs a command only for something you are
  looking at or asked to refresh. A view says how eagerly its details load; refreshing never fetches more than that.
- **Opinions live in the default config**, where they can be overridden, not in
  the code.
- **The core doesn't know what a view is about.** Git, npm, and zoxide appear
  only in view files.
- **Never hardcode keys in UI text.** Hints and labels come from the live keymap.

## Open

### theme-persistence — Remember the theme picked with `t`

The picker lasts for the session. Save the choice by setting `theme` in
`config.toml` with `toml_edit`, which keeps comments and layout: replace the
value if the key is there, and otherwise add it among the top-level keys, before
the first table. Write through a symlink rather than replacing it, since the
config is often a dotfile, and refuse to write a file that doesn't parse. Show
when a theme came from `--theme` and not the config.

### theme-colors — Hex colors on terminals without 24-bit color

A hex color shows wrongly in macOS's Terminal.app. When `COLORTERM` isn't
`truecolor` or `24bit`, round hex colors to the nearest of the 256 indexed ones.

### startup-action — Let the startup filter run its own action

The positional argument is a startup filter: it always narrows the list, best
fuzzy match first. When it leaves exactly one item, the source finished without
errors, and the view's `startup_single_match_action` is a `handoff` action, run
it without starting the TUI. Zero or several matches open the TUI with the
filter applied, cursor on the best match, prompt not in editing mode. The
shortcut happens only at startup; filtering later never runs an action.
`startup_single_match_action` defaults to `default_action` when unset; `false`
removes it; names are validated like `default_action`.

```toml
[views.repos]
startup_single_match_action = "open"   # optional; false disables
```

### startup-default — Default the single-match action for views that set none

Top-level `startup_single_match_action` is a boolean default for views whose own
`startup_single_match_action` is unset after all overlays. Absent means run
`default_action`; `false` means off by default, with views opting in by naming
an action. Boolean only, since action names are view-scoped.

### startup-veto — Turn the startup shortcut off everywhere

A global-only property (`disable_startup_single_match_action = true` or
`no_startup_single_match_action = true`) ignores every view's
`startup_single_match_action`, so one setting reliably disables the shortcut
without auditing views. A CLI flag (`--no-startup-actions`) does the same for
one run while still applying the positional filter; its shorter name reads as a
safety veto against anything running automatically. Precedence: CLI flag, global
veto, per-view `startup_single_match_action` (view file, config overlay), global
default, `default_action`.

### drop-local-sidecar — Remove `.local.toml` view sidecars

Tweaks live in `config.toml` under `[views.NAME]`, keeping one config file for
all of Portal's settings, the way Starship keeps all its modules in one
`starship.toml`. Delete sidecar discovery in `open()` by name and by path, the
filter in `available()` that hides `.local` files, the sidecar tests, and the
README text. Existing `[views.NAME]` overlays in `config.toml` stay; there is
no replacement for a per-file sidecar for now.

### hidden-views — Hide a view with a view property

`hidden = true` on `[views.NAME]`, false by default; `false` unhides through
overlays. Hidden views are skipped by `v`, by resolution, and by a space's bar (see
`view-spaces`); when every view in a file is hidden, the file is
hidden too. A view made only to be gone to, such as a viewer for one kind of
file, is what this is for: it doesn't show in `v`, and `goto` still reaches it.
Hiding a built-in is `[views.npm-global] hidden = true` in `config.toml`. The `v`
picker gets a "show hidden" toggle (design it with `view-sources` and
`picker-labels`, which also add to the picker).

### view-output — Show a command's output

An action mode that captures stdout and shows it in a scrollable popup, for
things like `git log` or `npm view`. A foreground action piped to a pager does
much of this today. It isn't a preview pane (see Rejected): it shows what one
action printed, and goes away.

It would also keep Portal from looking like it returned to the shell while
something like `brew upgrade` runs. That is only cosmetic, and nothing waits on it.

### foreground-pause — Optionally wait before returning from a foreground action

A foreground action's output is gone the moment Portal redraws, so a failed
`brew upgrade` can't be read. An option on the action, off by default, would wait
for `Enter` before returning, for commands whose output the user wants to read.
It has to be per action: waiting after an editor or Lazygit is jarring, which is
why Lazygit's own version of this is often turned off. Until then, a view can end
its own command with `read`. `view-output` is the other way to see the output.

### view-cookbook — More views to ship

Views for `config/`, built in, where a row has a status to show or something to do to it: SSH hosts
first; then Git branches (reached from `repos` with a
`goto`, as `worktrees` is), containers, and `just` recipes. Not plain searches, such as shell history, where fzf and
television are better.

### goto-later — What goto leaves out

Each on its own, when someone needs it:

- A target chosen per item, such as a viewer by extension: `view` as an
  expression, like `with`, reading the item's fields. A key names one action, so
  the action has to choose. A literal is still checked at load; an expression
  can't be.
- A way to set a view's vars from the command line for one run.
- `when`, to say that an action doesn't apply to some rows.
- Prompting for a value, typing a path to open, say (see `source-prompts`).

The target and `when` are CEL over `item` and `vars`, like `with`
(see `cel-uniform`); `when` is a boolean, such as `'{item.remote == "gone"}'`.

### cel-uniform — Use CEL wherever Portal takes a value

A value is literal text or one whole-field `{expression}`, so the expression
language is one thing to learn. Elements read `item` and `value`; the rest read
`item` and `vars` (the vars of the view you leave, with what it was opened with).
The rest of Portal's values should follow, each its own change:

- `view` on a goto, and `when` on an action (see `goto-later`).
- `title` (see `title-format`), over `vars`, the counts, and the sort.

Already CEL: elements, `with`, `select`, `confirm`, and `invalidates.item`.

Left alone: the `{{field}}` placeholders in a command's `run`. They are text
with holes in it, so the whole-field rule can't fit, and they shell-quote what
they paste in, which is a safety property. Retiring them means handing item
fields to commands some other way, such as environment variables as `vars` are;
that is its own item.

Also decide then: whether `vars` in an expression gives a var as written (a list
stays a list) or as the text a command sees, and what an expression sees when
there is no selected item (`item` is `null` now, and an expression that reads it
isn't run).

### view-spaces — A view file is a space, and shows its views

A view file is a **view space**: views about one subject, such as a repository's
list, branches, worktrees, and commits. The first is the one that opens, the
others are reached by a `goto` action, and file order is their order. A view
belongs to one space only, and the space is the unit you copy. `OpenFile` is this in everything but name, and nothing shows which
views a file has. This item adds a visible version:

- a bar listing the members, numbered and labelled, when there is more than one;
- `1`–`9` to go to a member by position, and `Tab` and `Shift+Tab` to the next and
  previous, which `goto` replaced. These move sideways: they carry the arguments,
  don't push history, and members keep their place and load when first shown.

Later, when the repetition shows up: keys and actions (so gotos) set for a whole
space instead of repeated in each view, shared `vars`, and a label for the space
(until then a file takes the label of its first view; see `picker-labels`). Those
need top-level tables in a view file, which holds only `[views.NAME]` today, and
a way to tweak them in the config.

A catch: a `[views.NAME]` tweak in `config.toml` applies to any opened file that
has a view of that name, so two spaces that each have a `branches` are both
tweaked. Keep names distinct, or let a tweak name its space.

Questions: where the bar goes (see `bars`); what happens past nine members; the
digits shadow other bindings of them while in a space.

### space-gotos — Go to another space

A `goto` that leaves the file (and gives `repos` something to go up to with `h`,
as `worktrees` goes up to it): it opens another view file, at its first view or at
a named one, with arguments of its own, since nothing carries across. It uses the
same history, loads fresh, and `[` comes back.

The address could follow HTML, so there is no second property: `#branches` is a
view of this file, `repo` is a file's first view, and `repo#branches` is one view
of another file. A bare name would then mean a file, not a view of this one, so
decide whether `view` should write `#branches` from the start.

Also here: a key for the few spaces used most, such as `1` for `repos`, which
clashes with `1`–`9` going to a member inside a space. A view that exists only to
be gone to shouldn't show in `v` (see `hidden-views`).

### hint-config — Choose the hints and their labels

The line along the bottom shows a fixed set of hints, read from the live keymap.
Let config choose which show, and relabel built-in actions; view actions already
have `help`.

### bars — Configurable top and bottom lines

Today the top line is the title (item count, view, sort) and the bottom line is
the filter, the status, or else key hints. A bar would be a list of named pieces
chosen in config, including counts over the items, such as "3 behind" or "5
dirty": the number of items with a given field set.

### title-format — An expression for the title

The title bar is fixed: the view's `label`, a `·`, the count, and on the right the
sort. A view could write its own `title` (see `labels`) as a CEL expression, like
every other value (see `cel-uniform`), over what the title shows today: the
label, the count, the visible count, the sort, and the view's vars. The title
shows the arguments a view was opened with, as `label: a, b`; this would let a
view write that itself.

Counts over the items (see `bars`) are the same need, so build them once. Don't
build this for the title alone.

### translations — Portal's own words in other languages

Labels such as "search", "filter", and the hints are English in the code. Not
needed yet; worth knowing before more text is added.

### toggle-headers — Turn the column headers on and off

An action, perhaps with a default key, that flips `show_header` for the view on
screen, for the session. The rows it frees go to the table.

### toggle-title — Turn the title bar on and off

The same for the title bar. With a `top` border the rule stays and only the title
goes; with `none` the row is given back. Whether `full` and `rounded` can lose
the title without losing the box is for whoever builds it to look at.

### toggle-columns — Show and hide columns

An action, perhaps with a default key, that shows or hides a column, so a wide
view can be narrowed to what you are looking at. It needs a way to name the
column: a menu of the view's columns, or one action per column.

### cycle-border — Cycle the border style

An action, perhaps with a default key, that steps through `full`, `rounded`,
`top` and `none`, as `s` steps through sorts.

All four toggles last for the session at first, like the theme picker. Keeping
them is the same question as `theme-persistence`.

### picker-labels — Show labels in the pickers and the help

The view picker lists names. It should show labels (see `labels`). The help
popup's section heading ("repos view") needn't name the view at all: the section
is the keys that apply only in the view on screen, so "This view" or "Only in
this view" will do.

The picker lists view files, which are spaces (see `view-spaces`) and can hold
several views, so a file needs a label. A view file holds only `[views.NAME]`
tables today, so a label for the file would be a top-level `label` key, a
deliberate exception that `view-spaces` may make ordinary. Without one, a file
takes the label of its first view, so a file with one view (nearly all of them)
sets it once; and without that, its name.

### theme-labels — Labels for themes, and the default first

The theme picker sorts by name, so `default` lands after every `catppuccin-*`.
Put it first, and give themes labels to show ("Catppuccin Mocha") while the name
stays what `--theme` and `theme` take.

A theme's keys are its classes, so a theme's own label sits among them, and a
class that someday shares its name would clash. Move the classes under their own
table, which settles that for any key a theme gains.

### view-sources — Your views and the built-in ones in the picker

The picker lists your view files and the built-in views together by name, so a
built-in one sits among yours and a file of yours with a built-in's name hides it
without saying so. Sort them out: tabs for yours, the built-in ones, and all,
so that a view seen once can still be found after you write your first. Also say
which a name is.

### sort-picker — Choose a sort from a list

`s` (`next_sort`) cycles, which is slow with several sorts. Add `select_sort`
beside `select_view` and `select_theme`, a picker listing the sorts by label
with the one in use marked, bound to `S` by default. Decide whether to keep both
keys.

**Unsorted.** A sort is applied on top of the items, and without one they are in
the order the source printed them. A view with sorts always has one in effect
today, and cycling only goes around them, so nothing gets back. Add an action
that takes the sort off, named `unsort`. It isn't `clear_sort`:
`Esc` is `clear`, and neither it nor `clear` touches the sort. Unsorted isn't an
entry in the picker or a step in the cycle. In that state the right of the title
bar is empty, not "sort: none", and `s` goes to the view's first sort.

**Starting state.** A view without `default_sort` starts unsorted, where
today it starts on its first sort. A `default_sort` must name a sort in the file,
as it does now. A view author who wants a sort sets one.

Where a view has no sorts, `s` and `S` say so in the status bar ("This view has
no sorts") and do nothing. A view with one sort has little to pick from. Choosing
the sort already in effect shouldn't run its score command again.

### glyphs — Say what a blank means

A plain directory and a repository without an upstream both show blank cells.
Choose default `format` expressions for them. Details that report nothing and
details still on the way both read as `null`, so a blank can't tell them apart.

### worktrees-more — More about worktrees

`repos` counts a repository's worktrees and `w` lists them (see `goto`). Later,
maybe mark a repository whose branch is checked out in a worktree elsewhere, and
leave linked worktrees out of `repos`, where they show as rows of their own.

### sort-detail-fields — Sorting by a field that details provide

A `field` sort only orders the rows whose details have been fetched. With the
default `load = "visible"` the list looks sorted but isn't, and nothing says so.
Choosing such a sort could count as asking for every item's details. A `command`
sort doesn't have this problem.

### source-prompts — A source that asks for input

Source, details, and sort commands have no terminal, so they can't prompt. If a
view ever needs to, let its source use the terminal before the interface opens,
which is when a prompt can be answered.

### readme-sync — Correct stale and duplicated README facts

- `Design`: "No built-in data sources" is false; say the core has none and the
  bundled views are ordinary view files embedded as defaults.
- The `repos` key table omits `y` (Yazi).
- Don't present lazygit, zoxide, yazi, jq, or npm as Portal requirements; state
  each view's needs where the view is described.
- Document `e` (`show_errors`).
- Move shell integration into Quick start; keep the detail section below.
- Replace "startup query" with "startup filter"; document `startup_action` and
  the single-match rule, including what multiple matches show.
- Deduplicate the keybinding list vs `config/defaults.toml`, shell modes vs
  handoff, and Install vs Quick start.

### docs-split — Short README plus reference docs

After `readme-sync`, split the README into a short front door: what it is,
install, quick start with shell integration, one custom view, and links. Move
the reference material into `docs/` files for the view schema, config, and
shell integration; a cookbook can follow. Add the animated demo near the top of
the new README, either an animated GIF/WebP committed to the repository (convert
`demo/portal-demo.cast`, e.g. with `agg`) or the asciinema.org SVG preview linked
to the cast.

### error-log — Clear errors, and show long ones well

The error list only grows: the newest 100 are kept, the oldest are dropped, and
nothing removes one you've read. The popup lists the newest first (up to 30), and
the status bar reports the newest and a total, so an old error keeps showing up
in the status bar until later ones push it out. Add a way to clear the log, and
maybe to clear one error, so an error you've seen stops reminding you. The status
bar shows only the first line of a message; the popup shows all of it, but wraps
the lines after the first to the left edge, under the number, and should indent
them instead.

### status-steady — Keep the status bar from jumping

The status bar is a row of parts joined by `│`, and the parts come and go: the
`✓ Done` that flashes after an action pushes the error text to the right while it
shows, then back. Put what is persistent, such as the error and warning counts
(see `config-warnings`), in a fixed place, as VS Code's status bar does, and let
what comes and goes use the rest. `✓ Done` is worth keeping; the question is
only where it goes so it doesn't move the text beside it. Overlaps `bars`.

### config-warnings — Warn about soft config mistakes without refusing to start

Keep hard errors for mistakes that could change what runs or make the config
meaningless: TOML syntax and types, missing `source.command`, bad references,
invalid action `mode`/`refresh`/`all` combinations, and malformed view files.
Those are refused at startup.

Other mistakes that are currently ignored or given a safe fallback should
become warnings: unknown keys in `config.toml`, element tables, and shell
keybinding tables; malformed width strings; unknown theme color tokens; empty
sort `field`s; and perhaps `[views.NAME]` tweaks that don't match the opened
file (discovered when that view is opened; don't eagerly read every view file
to lint it).

Warnings never block startup or auto-open a popup. Show a persistent status
hint such as `2 config warnings · e to show` (sharing the indicator from
`error-hint`), and let `e` list them with severity, file and config path
(such as `views.repos.table.columns[1].elements[0].empty_vale`), and the
fallback in effect. Keep them across view switches by carrying them on
`Config` and per-view load results.

### split-tests — Move large test modules out of their source files

Put the tests of `app.rs`, `config.rs`, and `keymap.rs` in child `tests.rs`
files (`#[cfg(test)] mod tests;`, e.g. `src/app/tests.rs`), leaving small test
modules inline unless a uniform rule is wanted. Keep integration tests in
`tests/`. Child modules keep private access; share helpers in a test-only
module rather than widening production visibility.

### decompose-modules — Split the big orchestrators by seam

After tests move out, `app.rs` and `config.rs` are still large. Don't split by line count or scatter `impl App` across arbitrary files.
Extract cohesive pieces when touched: from `app.rs`, shell command
templating/quoting/execution and view history (`OpenFile`, back/forward,
`Place`), plus narrower accessors or a screen view-model instead of many
`pub(crate)` fields; from `config.rs`, validation and glob/file discovery, with
re-exports to avoid churn. Accept the rest until a feature needs the seam.

## Done

- `incremental-search` — search keeps the whole list, moves to the first match
  as you type, and highlights matches; `/` searches forward, `?` backward, `n`/`N`
  step between matches, and filtering moved to `=`
- `views` — items are fields from shell commands, described in TOML
- `bundled-views` — `dirs` is the default view; the others are built in, and the
  `examples` view read and copied them, until the README linked to `config/`
  instead
- `one-view-file` — Portal opens one view file at a time, by name; `Tab` went
  through the views in it, until `goto`
- `back-forward` — return to the files you came from, with cursor and filter;
  `Esc` only clears the filter; Ctrl and Alt keys can be bound
- `view-overlays` — `[views.NAME]` definitions merge; `false` removes
- `view-keybindings` — per-view keys, listed by view in `?`
- `default-action` — views own `Enter`, with an action menu on `a`
- `view-sorts` — sorts by field or score command, run only while in use
- `retire-git-core` — `repos` is an ordinary view
- `refresh-on-exit` — an action's `refresh` reloads the view or its items'
  details when it finishes, such as after you quit Lazygit
- `columns`, `theme`, `flat-elements` — configurable tables and colors
- `themes` — a style for each class, in named themes that ship with Portal or
  come from `themes/*.toml` and the config, with palettes, a fallback to
  `default`, `--theme`, and a picker on `t` that previews as you move. Views
  name a class on an element, and never a color
- `hints` — a dim line along the bottom shows what you can press, read from the
  live keymap, until the status bar has something to say
- `borders` — `border = "full" | "rounded" | "top" | "none"`, set for every
  table and overridden by a view; `top` by default. The title bar has its own
  `title` class, and `selected` is only a background so rows keep their colors
- `view-names` — a view and each of its sorts can set a name to show (a `title`
  then, a `label` since `labels`), shown in the title bar in place of its name;
  the sort is right-aligned as `sort: most used`, and the view's place among the
  views is gone (the `views` hint says there are several)
- `fetch-pull-errors`, `structured-ahead-behind`, `kill-fetch-column`,
  `kill-tree-view`
- `error-truncation` — long error messages in the footer truncate by characters
  rather than by bytes, so multibyte text can't panic
- `handoff-warning` — a handoff without `--handoff` or with an unwritable file
  warns in the TUI instead of quitting; startup single matches open the TUI with
  the filter and warning
- `bounded-output` — command output is bounded: stderr keeps a tail, source and
  score lines are capped and scores stream line by line, details output is
  capped before parsing, and background actions discard stdout
- `element-expressions` — an element's `selector`, `format`, and `class` are each
  literal text or one whole-field CEL expression in curlies (`'{value != null ?
  value : "…"}'`), compiled at load with the view, column, and element in
  errors and evaluated while rows are prepared; a failure shows `⚠` and is
  listed once. A column is one element's fields or an `elements` array, not
  both. Missing and not-yet-loaded fields read as `null`, replacing `value`,
  `empty_value`, `loading_value`, `prefix`, `suffix`, and per-field loading
  tracking. `fixed` and `truncate` are the helpers
- `cell-cache` — an item's cells (each element's text and class) are worked out
  the first time a draw or search needs them, and again only after the item has
  changed. Items carry a revision that every field change replaces, from a
  counter that never repeats, so a cached cell can't outlive its item's state.
  A reload drops the cells of items no longer listed. Drawing and searching read
  the same cells, and a mistake in an expression is still told once
- `visible-rows` — drawing prepares only the rows on screen, computing the
  window as Ratatui would scroll it, so a redraw no longer grows with the list
  (about 0.14 ms for 10,000 items, from about 5 ms, and the first draw about
  1.3 ms, from about 250 ms). `auto` columns are as wide as the widest content
  shown since the rows last changed: they grow as wider rows scroll into view
  and don't shrink back, so columns don't shift with every step. Searching
  compares each cell's text without building lines. `just perf` times it
- `eval-cost` — a row's elements share one CEL context: the item is converted
  and the helpers are registered once per row, not once per expression, and
  `value` is bound by sharing the value. Evaluating 10,000 items went from about
  230 ms to about 46 ms (about 4.6 µs a row, from 23 µs). Registering the
  helpers per row costs nothing measurable, so they stay out of the environment
- `labels` — a display name is a `label`: a view's and a sort's `title` key
  became `label`, and the popup's `title` became `heading`. `title` now means
  only the title bar and its theme class, and `name`, `label`, and `help` are
  the other words for what a thing is called, what a person sees, and what it
  does
- `goto` — an action with a `view` and no `run` opens another view of the same
  file, and `with` sets that view's `vars` to literal text or a CEL expression
  over the selected item and the vars of the view it leaves
  (`with = { repo = '{item.path}' }`). Nothing is prompted for and nothing comes back.
  The view is listed afresh; `[` and `]` return to a location as it was left and
  run nothing. A location is a file, a view, and its arguments, history keeps the
  last hundred, and a view opened with arguments is let go once history forgets
  it. Arguments carry to the views that declare the same vars. The title shows
  them as `label: a, b`, shortened from the left when there is no room. Loading
  checks that the view and its vars exist, and a global command can't go to a
  view. `Tab` and `Shift+Tab` stopped cycling, and `next_view`, `previous_view`,
  and the hint that came with them are gone. Examples: `dirs` goes into a
  directory with `l`, and `repos` shows a `Trees` column and `w` goes to a
  `worktrees` view, which shows how each branch stands with its remote (gone,
  never pushed, tracking), unpushed commits, whether it's merged, the age of its
  last commit, and uncommitted changes, and removes a worktree, with its branch
  where the remote's is gone
- `go-up` — going up is a `goto` written in the view that needs it, not an
  action Portal knows or a parent a view declares. `dirs` goes up on `h`, with
  `root = '{absolute(vars.root + "/..")}'`, which needs no selected item and so
  works in an empty directory; `worktrees` goes up to `repos` on `h`. `select`
  on a goto puts the cursor on an item of the view it goes to once that lists
  it, so going up lands on the row you left. `absolute(path)` works out `.` and
  `..` as text, which keeps the title short and gives `select` an ID. Help moved
  to `?`, and `search_backward` has no default key, which freed `h` and `l`
- `confirm` — an action can ask a question before it runs, as literal text or a
  CEL expression over `item`, `vars`, and `count` (how many items it will run
  on). It is a popup over the list: `Enter` or `y` runs it, and any other key
  declines.
  A background action with `all` asks once. A question that fails is reported
  and nothing runs, and `confirm = false` in a tweak turns one off. Loading
  compiles the expression. The worktrees view's `remove` and `remove_branch`
  ask this way, not by reading from the shell
- `confirm-background` — `refresh = true` works on a background action too: the
  view's source runs again once, after the last of the items the action ran on
  has finished, whether or not they succeeded. The worktrees view's `remove`,
  `remove_branch`, and `fetch` run in the background, so Portal no longer leaves
  the screen, and their `read`s are gone: what a script prints to stderr is the
  error in the status bar and `e`
- `invalidates` — an action that changes something shown in another view of the
  file says which rows: `invalidates = { view = "repos", item = '{absolute(vars.repo)}' }`.
  When it finishes, those rows have their details run again the next time they're
  on screen, in every open instance of the view, with the IDs worked out when it
  started. Without `item`, the whole view is listed again when next shown. A
  background action on several items invalidates once, after the last. It names
  a view and not whatever opened this one, so how you got there doesn't matter.
  `remove` and `remove_branch` use it, so `repos` shows the right `Trees` count
  when you go back. Checking out a branch from a branches view can do the same

- `error-hint` — the status bar says how to see the error log when there are
  errors: `⚠ alpha: nope (1 total) · e to show`, with the key read from the
  live keymap and left off when `show_errors` has none. A background action's
  failure still doesn't open the log, so it can't steal a keystroke. The hint
  can carry config warnings later (see `config-warnings`)

## Rejected (don't re-litigate)

- **`jj` support** — agents fall back to Git in a `jj` repository, so it isn't
  worth it.
- **Timed refresh and auto-fetch** — both do work nobody asked for.
- **Filesystem watcher** — the same objection.
- **Preview panes** — action modes cover the need.
- **A source registry separate from views** — a view's columns and actions
  depend on its source's fields.
- **Merging sources inside Portal, or reshaping their output** — do it in the
  source command.
- **A long-lived source that Portal sends requests to** — stateless commands are
  enough.
- **Row-level class rules (`class-rules`)** — whole-row tinting was too narrow;
  `class` expressions on elements cover coloring by value, and composing
  elements still covers styled pieces. See `element-expressions`.
- **Element `empty_value`, `loading_value`, `prefix`, and `suffix`** —
  expressions decide missing values and text formatting; see
  `element-expressions`.
- **Dimming rows by frecency** — old repositories don't warrant a gradient.
- **Colors in views, or theme classes only a view knows** — a view names one of
  the classes every theme styles, so every theme works with every view. To look
  different somewhere, tweak the theme in the config.

## Facts worth keeping

- Portal fetches with `--no-write-fetch-head`, as Lazygit does: `FETCH_HEAD` is
  what you fetched in order to merge, and writing it can collide with a
  concurrent pull.
- Lazygit's `git.autoForwardBranches` fast-forwards branches that are only
  behind, so a repository's behind count can drop without a pull.
- Words for what a thing is called: the **name** is the key and what you type,
  the **label** is what a person sees in a list, picker, or bar, **help** is a
  longer description, and **title** is only the title bar. See `labels`.
- The parts of the screen: the **title bar** is the top line, the **header** is
  the row of column headers under it, the rows are the **content**, and the
  **status bar** is the bottom line. The classes and settings follow: `title`,
  `header` and `show_header`, and `status`. Say "header" only for the column
  headers, since the code already does.
