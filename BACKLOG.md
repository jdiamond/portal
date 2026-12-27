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

### clear-names — Say `select` only of the selection

To do before `selection-bag`, on its own. "Select" means the rows selected to act
on, so what puts the cursor somewhere or opens a picker needs another word:

| Now | New |
|---|---|
| `select` on a `view` action | `cursor` |
| `select_view` | `view_picker` |
| `select_sort` | `sort_picker` |
| `select_theme` | `theme_picker` |
| `action_menu` | `action_picker` |

`toggle_select` and `select_range` stay. So does what `cursor` does in a lazy
view, which reads until the row turns up: going up from something far down a list
should land on it.

### selection-bag — A selection that no filter or reload touches

A selected item stays selected until you say otherwise, as in fzf: select a row,
filter for something else, select that too, and act on both. Now an action skips
the selected rows that the filter hides, and a selection has to be found again
among the rows, each of which may be hidden, not read yet, gone, or removed by an
action.

Portal keeps a copy of each selected item, so an action needs no row for it.
Listing the item again updates the copy.

- `run_on = "selected"` runs on every selected item, shown or not. With none it
  does nothing and says `Nothing selected`. `"selected_or_current"` falls back to
  the current row, as `"selected"` does now, and is what the built-in views would
  use.
- An action with `refresh = "list"` that runs on the selection empties it as it
  starts, since its items may be gone after. Others leave it, so you can fetch
  and then pull the same repositories.
- `x` selects or unselects, as in Gmail, and so does `Space`. Neither moves the
  cursor. `X` still extends to the cursor.
- `Ctrl+X` clears the selection, with an action of its own. `clear` (`Esc`) no
  longer does: a selection made over several filters is too easy to lose.
- `*` is `show_selected`, a toggle that shows only the selected items in the same
  table, in the order they were selected. The filter is set aside and comes back
  with the search and the cursor. A row unselected there stays, without its mark,
  until you leave, by `*` or `Esc`. It isn't a step in the history, the status bar
  says `Selected only`, and `run_on = "matching"` means the rows still selected.
- The status bar counts those out of sight, whatever the reason, as
  `5 selected, 3 not shown · * to show`.
- Portal adds the names of the items to a `confirm`, so no view has to.

Each open view has a selection of its own, not one for all directories or
repositories: actions also use the view's vars, so a branch selected in one
repository could be deleted from another. A copy can be out of date, so a command
that destroys something should check again when it runs.

This removes reading a lazy list further for selected rows, `acted_on`, and the
message about selected rows no longer listed. It leaves the rest of `lazy-limits`
as it is. Maybe later: selecting every row shown, which could replace
`run_on = "matching"`.

### safer-deletes — Warn when deleting loses work

`D` in `git-worktrees` and `d` in `git-branches` use `git branch -D` on a branch
whose remote is `gone`, as if it had been merged. A pull request closed without
merging looks the same. Counting unpushed commits doesn't tell them apart, since a
squash merge leaves them too.

Ask whether merging the branch into the default branch would change anything, for
`gone` branches only. If it would, or it conflicts, the question says that work
will be lost. `git merge-tree --write-tree` should be able to tell; not tried yet.

Also, `d` and `D` ask about the main worktree and then fail. A `when` can leave it
out.

### refresh-keys — `R` lists again

`r` and `R` run only details, so in a view without any, such as `file-system`,
they do nothing and say nothing, and listing again has no key. Make `R` reload, as
in a browser, which refreshes details on screen too. `r` still refreshes the
current row, and says `This view has no details to refresh` where there are none.
Refreshing the details of all matching rows stays as an action without a key,
which `load = "manual"` needs.

### search-feedback — Say when a search finds nothing

In a whole list, a search without a match says nothing, on `Enter`, `n`, or `N`.
Only a list not read to its end says `No match below in 200 loaded rows`.

### startup-jump — `p NAME` seldom jumps in `dirs`

`dirs` matches the whole path below you, so `gamma` matches `gamma/docs` too and
the list opens. Of 35 directories in `~/code`, 4 names would jump, against 29 of
31 repositories in `git-repos`. The README's `p stickr` says otherwise. Either
start on another view, or let a view say what an exact match is, without Portal
knowing about paths.

### startup-settings — Fewer ways to turn the jump off

Not decided. Keep the startup filter, the jump to a single match by
`default_action`, and `--no-startup-actions`. Drop
`startup_single_match_action`, in a view and globally, and
`disable_startup_single_match_action`: five levels of precedence that no built-in
view uses. They are there on purpose, so first decide whether anyone needs them.

### filter-settings — Always filter as you type

Not decided. Pickers filter as you type, and so does the list unless told
otherwise. Waiting for `Enter` only makes sense where a view's list command is
expensive, so make `filter_on` a setting of the view, and drop the global one and
`toggle_filter_on`.

### unsort-picker — Offer the listed order in the sort picker

`unsort` has no key, so the order a view was listed in is hard to get back to,
such as directories first in `file-system`. Add `As listed` to the sort picker.
`s` stays as it is.

### pull-all — Leave pulling everything to the user

Remove `P` from `git-repos`, and show it in the docs as an action to add, with a
`confirm` that gives the count.

### dirs-files — Tell files from directories in `dirs`

After `f`, files and directories look alike in `dirs`, whose column shows only
the name. Mute the files, so that a list of directories looks as it does now.

### view-hints — Show some of the view's own keys

The hints and `?` show only keys that work everywhere, so `w`, `b`, and `c` in
`git-repos` are found only in the action picker, among 38 entries. Show two or
three of the view's actions in the hints, in place of ones like `t themes`. See
`hint-config`, which this needn't wait for.

### docs-search-key — `?` doesn't search

`docs/writing-views.md` says incremental search is `/` and `?`. `?` is help, and
searching backward has no key.

### mouse — Basic mouse support

Low priority. Portal doesn't read the mouse today. Start small: click a row to make it current,
and scroll the list with the wheel. Then, each on its own:

- Right-click a row to open its action picker.
- Click the view's name for the view picker, and the sort for the sort picker.
- Click to toggle a row's selection.

Portal uses the alternate screen, so the wheel has no terminal scrollback to
conflict with there. Many terminals turn it into arrow keys in that case, which
can look like mouse support. The real conflict is selecting text: capturing the
mouse takes over dragging to copy, so it needs a setting to turn it off. Many
terminals keep Shift+click for their own selection, and macOS often treats
Ctrl+click as a right click, so nothing should depend on either.

### named-filters — More than one filter, by name

Low priority: `git-commits` does well enough with one filter, and an author's name is
what it would want next. Filters would be declared like sorts, each going to a
var or, where Portal does the filtering, to fields. `text_filter` names the one
that gets plain text, and `filter_var` and perhaps `search_fields` would go away:

```toml
text_filter = "message"

[filters.message]
var = "grep"

[filters.author]
var = "author"
```

Typing `crash author:linus` sets both vars and lists once. Rows match every
filter given. In an ordinary view, `fields = ["branch"]` in place of `var` would
match in memory.

- Only names the view declares count, so `fix: typo` stays plain text. Quotes
  hold a value with spaces, and make anything plain text.
- Ready-made filters, such as `mine` or `open`, are left out: `author:@me` and
  `state:open` say the same, and one name holding one value settles which of them
  exclude each other.
- Maybe later: `values = ["open", "closed"]` on a filter, and a picker that
  offers them and types `state:open` into the prompt.

### enter-runs — `Enter` at the filter prompt runs the default action

Low priority, and only if `Enter` twice (once for the filter, once for the
default action) turns out to bother: a setting for `Enter` at the prompt to run
the default action on the current row, however many rows are left. Not only when
one is left: that is one key doing two things, by a count that changes while rows
are still coming. Typing would then have to move the cursor to the best match, as
fzf does; now it stays on its row while that matches.

### select-option — Say whether a view's rows can be selected

`Space` selects rows in every view, even one where no action uses the
selection. A view could say whether its rows can be selected. Not needed yet.

The alternative is to work it out from whether any of the view's actions has
`run_on = "selected"`, with nothing to set. Global and inline keybindings can use
`run_on = "selected"` too, so they would have to count. So would
`"selected_or_current"` (see `selection-bag`).

### view-output — Show a command's output

Low priority: a foreground action piped to a pager does this well today, with
search and the pager's own settings. This would only save leaving Portal for a
moment.

An action mode, `mode = "output"`, that shows what a command prints in a popup
over the list, for things like `git show` or `npm view`. It isn't a preview pane
(see Rejected): it shows what one action printed, and goes away.

- It opens at once and fills as the command prints, stderr included, as in a
  terminal. If the command fails, the popup says so at its end. It runs on the
  current row only.
- It reads about 1,000 lines past what's on screen and then the command waits, as
  with a lazy list, and the border says `30 of 120+`. Of the last 400 commits in
  `ghostty`, half are up to 35 lines, 99% are under 800, and one is 1.5 million
  (82 MB), so reading everything first isn't safe.
- Closing it stops the command. So it's for commands that show something, not
  ones that change something: `brew upgrade` stays in the foreground.
- The command picks what colors it, with paging off: `git show --color=always`,
  or a pipe to `bat --color=always --paging=never -l diff` or `delta
  --paging=never`. `ansi-to-tui` would turn the color codes into Ratatui's.
- It scrolls as the error log does (see `popup-scroll`): wrap the text to the
  popup's width, keeping the colors, and give `Scroll` the lines. Keep the wrapped
  lines until the width changes, rather than wrapping at every draw.
- In `git-commits`, `Enter` would open it, and the pager would move to another key.

### output-search — Search what a command printed

Low priority. `/` in the popup of `view-output` finds text in it, and `n` and `N`
go on, as in a list.

### view-cookbook — More views to ship

Views for `config/`, built in, where a row has a status to show or something to
do to it: containers, and `just` recipes. Not plain searches, such as shell
history, where fzf and television are better.

### goto-later — What goto leaves out

Each on its own, when someone needs it:

- A way to set a view's vars from the command line for one run.
- Prompting for a value, typing a path to open, say (see `source-prompts`).

### sort-setting — An action that sets the sort and the columns

Later, if wanted: a `set` action (see `set-action` under Done) sets vars only.
It could set the sort, and the columns shown, which need names first. Hiding a
column saves room, not work: the details command still runs whole.

### presets — Name what an action sets

Change several things about the view on screen with one key. An action's `set`
already does that for vars, so this waits until a view repeats the same `set`,
wants to cycle through a few, or wants the sort and columns to change with them.
A preset is what such an action sets, with a name:

```toml
[presets.attention]
label = "Needs attention"
columns = ["name", "dirty", "ahead"]
sort = "name"
set = { show = "changed" }

[actions]
attention = { preset = "attention" }
both = { preset = "attention", set = { show = "all" } }
```

The preset is applied first, and what is written beside it wins. A preset can't
name another, so that reading one says all it does. Names allow a key for the
next one, in the order they are written, a `default_preset`, and overriding one
in `config.toml`. A variant that deserves a name of its own is a view that
`extends` another instead.

A picker comes last, when some view has enough presets that the action picker
isn't enough. It would offer the view's defaults too, and mark the last preset
applied only while everything it set still holds.

Showing only the rows whose details say something, such as repositories with
changes, is not part of this: details load for the rows on screen, and it would
need them for every row.

### column-fit — Leave out columns by the terminal's width

First fix the widths of the built-in views, whose headers are cut at 80 columns,
as `Ahead/Behi` in `git-repos` and `Unpushe` in `git-worktrees`.

A narrow terminal leaves out the columns on the right, whichever they are. Let a
column say how wide the terminal must be to show it, so that the least important
go first and come back when it is resized:

```toml
[[table.columns]]
header = "Stash"
min_terminal_width = 100
```

This is apart from `sort-setting` and `presets`: those choose the columns, and the
width decides which of them fit, so resizing never undoes a choice. A column
shown only *below* some width would allow a shorter form of others; wait for a
view that wants it.

### hint-config — Choose the hints and when they show

The line along the bottom shows a fixed set of hints, read from the live keymap.
Let config list them, relabel built-in actions (view actions already have
`help`), and give each a condition:

```toml
hints = [
  { action = "show_errors", when = '{errors > 0}' },
  { action = "clear", when = '{filter != ""}' },
  { action = "help" },
]
```

The order is which to keep when they don't all fit. The key always comes from
the keymap. `when` is CEL (see `cel-uniform`) over facts such as the number of
errors, the filter, and how many rows are selected. The hints are one piece of a
bar (see `bars`).

### bar-config — Say what goes where in the bars

Read the two lists of each bar from config (see `bars`). Nobody needs it yet.

### position-later — Decide the rest after using the position

Whether the end of the list needs more than equal numbers in `257 of 257`, such as
`end` or another style.

The alternative is a line under the last row, in lists too long for the screen:
`↓ 89 more`, `loading more…`, or `end`. It is nearer to where you look, but it
costs a row.

### item-counts — Count items in a bar

Counts over the items, such as "3 behind" or "5 dirty": the number of items with
a given field set, as a piece of a bar (see `bars`).

### title-fit — Choose how a long title fits

A title too long is cut at its start (see `title-format` under Done), so at 40
columns a path often leaves no room for what the view is.

Do first: a function, beside `absolute`, that writes the home directory as `~`,
only at the start of a path and only as a whole directory name. The built-in views'
titles would use it.

Later, if wanted: which end to cut, or the room there is for the title as a
variable of the expression, with functions to shorten text to it; and counts over
the items (see `item-counts`).

### translations — Portal's own words in other languages

Labels such as "search", "filter", and the hints are English in the code. Not
needed yet; worth knowing before more text is added.

### narrow-terminals — Handle terminals too narrow to use

Portal targets terminals at least 40 columns wide (half of a classic 80-column
terminal, such as a tmux split). Below 40, columns and single words such as
picker tab tokens can clip silently; review findings that only appear below 40
are deferred here. Decide whether to fail fast with a clear minimum-size
message or degrade gracefully as practical. A horizontal-scroll or wrap toggle
like less/vim is another option, but Ratatui's `Table` has no horizontal
scrolling (`Paragraph` has a horizontal scroll offset, which would need custom
row rendering), so fail-fast may be simplest for a tabular UI. Low priority:
the tabular layout isn't practical at such sizes.

### glyphs — Say what a blank means

A plain directory and a repository without an upstream both show blank cells.
Choose default `format` expressions for them. Details that report nothing and
details still on the way both read as `null`, so a blank can't tell them apart.

### worktrees-more — More about worktrees

`git-repos` counts a repository's worktrees and `w` lists them (see `goto`). Later,
maybe mark a repository whose branch is checked out in a worktree elsewhere, and
leave linked worktrees out of `git-repos`, where they show as rows of their own.

### source-prompts — A list command that asks for input

List, details, and score commands have no terminal, so they can't prompt. If a
view ever needs to, let its list command use the terminal before the interface
opens, which is when a prompt can be answered.

### demo — An animated demo in the README

Low priority. Add an animated demo near the top of the README, either an animated
GIF/WebP committed to the repository (convert `demo/portal-demo.cast`, e.g. with
`agg`) or the asciinema.org SVG preview linked to the cast. That cast may be out
of date and need recording again, which `demo/record.sh` does; `*.cast` files
are ignored by Git.

### scoped-keybindings — Rebindable keys for popups and other modes

Popups and prompts handle keys locally: confirm uses `Enter`/`y`, pickers use
`Tab`, `BackTab`, `Enter`, and `Esc`, and the error log uses a fixed clear key.
Those keys are not rebindable through `[keybindings]`. Consider scoped
keybindings for modes or popups (for example errors, help, and pickers),
keeping in mind that pickers type-to-filter from an insert-mode-like state while
normal mode does not. Low priority: hardcoded local keys are practical for now.

### tweak-names — Catch misspelled action names in global keys

A global key naming an action no view has does nothing and says nothing. Telling
takes reading every view file, which only the picker does now. Low priority, and
maybe not worth it. A `[views.NAME]` tweak that matches no view
stays ignored on purpose (see `view-per-file`).

### flaky-ctrl-c-test — A Ctrl+C test that fails on a busy machine

`ctrl_c_stops_the_rest_even_when_the_command_carries_on` fails now and then when
the machine is overloaded: 5 of 25 full runs with 40 busy loops on 10 cores.
A guess, not confirmed: the signal reaches another thread after the child has
been reaped. Find out whether it's the test or Portal.

### test-helpers — One helper where tests repeat themselves

An `app(toml)` helper for the 63 places that end in
`App::new(config, None, None)`, and one name for each helper written twice.

### decompose-app — Give what belongs to one open view a type of its own

`App` holds too much that any of its methods can change. What belongs to the view
on screen or to one off it is `List`'s, and which views are open and the history
among them are `OpenLists`'; what is left is what there is to choose from, and
what is shared between views.

Spreading `impl App` over files would hide that, not fix it. A type earns its
place by owning state and rules, and none is given `&mut App`. The aim is parts
that can be read and reviewed alone; the total hardly shrinks. In order, each step
its own change that leaves everything working:

7. Optional: the theme in use and the one to go back to as a `ThemeChoice`, and
   pickers as functions that return an `ActionMenu`.

Looked at and left alone: `dispatch_action`, which reads as a table; `Popups`,
`Prompt`, `ActionMenu`, `Rows`, and how `View` replaces a list; `config.rs` and
`keymap.rs`, long but read in order. Working out when to wake from the pieces of
the bars, and how many rows fit before drawing, would touch how Portal sleeps, for
little. Turned down: messages with one update function, since the state would
still be one struct; listing again on `back` in place of keeping views; and a task
for each view that sends copies of its rows.

### missing-directory — Don't run a command somewhere else when `path` is gone

When an item's `path` isn't a directory, `process::shell` leaves it out, so a
background action or a details command runs where Portal was started, and says
nothing. In the foreground the same action fails with "No such file or directory".
The docs say both run in `path`, and a command that deletes or changes files could
reach the wrong ones. Make it an error in the background too. Check first whether
any view's details count on a `path` that is a file.

### task-panics — End Portal when a background task panics

The panic hook gives the terminal back, but Tokio catches a panic in a spawned
task, so Portal goes on drawing on the normal screen with raw mode off, and what
the task was doing never ends. Seen by making a details command panic; nothing is
known to cause one now. Start tasks through one helper that hands a panic to the
main loop, which ends Portal, as on the main thread (see `panic-guard`).
`panic = "abort"` won't do: `panics::catch` needs unwinding.

### no-terminal — An error, not a panic, without a terminal

With no terminal to open, `open_terminal` panics with "Failed to set raw mode" and
a note about backtraces. `App::run` returns a `Result`, so return an error that
says what's wrong.

### allocator — Maybe use `mimalloc`

A possibility, and not one of much interest. On a Mac, `just perf` had searching
10,000 rows go from about 100 ms to 36 ms, or from about 13 ms to 3.4 ms with their
cells ready, and reading a million rows from about 820 ms to 445 ms. It takes a
dependency that compiles C, and about 365 KB more in the binary. Linux wasn't
tried. There would be one build with it, not a choice of two.

### config-tests — Divide the tests of `config.rs`

About 3,050 of its 5,100 lines are tests in one module. Move them to
`src/config/tests.rs` and `src/config/tests/*.rs`, as with `app` (see
`split-tests`). The code above them stays as it is (see `decompose-app`).

### ci — Run the checks on GitHub

Later: with one developer the notifications aren't worth it yet. Run `just`, and
`cargo audit`, which looks for known vulnerabilities in dependencies and found none
in December 2026.

## Done

- `docs-split` — the README is a short front door, and the reference moved, not
  rewritten, to `docs/`: built-in views, using Portal, writing views, actions,
  and configuration. The animated demo is now `demo`
- `readme-sync` — the README's claims checked against the code: among them,
  details commands get no `ITEM`, a handoff without the wrapper says so rather
  than quitting, and `repos` has `y`. Quick start has both ways to install and
  the shell setup, and the default keys are left to `config/defaults.toml`
- `ssh-view` — the first of `view-cookbook`: a built-in `ssh` view of the hosts
  named in the SSH config, where `Enter` connects. `ssh -v -G` says which files
  are read, so `Include` isn't reimplemented, and `ssh -G` gives a
  row's address, user, and port. No host is checked for being up
- `type-to-filter` — `default_mode = "filter"` in `config.toml` opens the filter
  prompt whenever a view is opened, but not on going back to one; `normal` is the
  default. Pickers are unchanged: a normal mode in them would need its own ways
  to start typing and to close, for little gain.
- `paste` — Portal asks for bracketed paste, so pasted text is no longer keys: a
  pasted line break closed the filter prompt and ran the rest as list keys. It
  goes into the prompt or a picker's query as one line, and elsewhere is dropped.
  Terminals without bracketed paste are as before
- `filter-keys` — at the filter prompt, `Up` and `Down`, `Ctrl+P` and `Ctrl+N`,
  and `Ctrl+K` and `Ctrl+J` move through the list as they move through a picker,
  from one list of keys for both. So the text box's `Ctrl+K` and `Ctrl+J`, which
  delete to either end, are gone there; the search prompt keeps them, as its
  cursor shows the match. `Enter` still only leaves the prompt and keeps the
  filter. `Ctrl+M` is `Enter` at both prompts, where the text box broke the line
- `prompt` — a step of `decompose-modules`: what is being typed, for a filter or
  a search, is one `Prompt` in `src/prompt.rs`, in place of six fields that had to
  agree. It takes the keys and says what happened: `Enter`, cancelled, or text for
  the list to follow. What is in effect stays in `App`. A closed prompt holds
  nothing, so reopening the filter prompt puts the text cursor at the end, with
  nothing to undo or paste back
- `view-keys-off` — `"j" = false` in a view's keybindings turns `j` off in that
  view, a global `j` included, where it did nothing to a global key before. A
  shifted key that's off doesn't act as the unshifted one. A key that goes with
  a removed action is only no longer the view's, so a global binding applies
- `strict-config` — Portal doesn't start with a setting it doesn't understand:
  an unknown setting, a column width, color, or key that isn't one, two
  spellings of one key, an empty sort `field` or inline `run`. A view file
  opened later is checked then. A tweak for a view the open file doesn't have is
  still left alone, as it may be for another file. Also refused: a theme class
  that isn't one of Portal's, in a theme or written on a column or element;
  `false` for an action or sort the view doesn't have; and a var a tweak gives a
  view that doesn't declare it, even for something else the tweak adds. The old
  action names `search_forward`, `next_match`, and `previous_match` are gone.
  Chosen instead of warnings, and may be relaxed
- `action-parallel` — `parallel` on a background action or inline keybinding
  says how many of its commands run at once. Unset is 1, as with `xargs`: one at
  a time is safe whatever the command does, and running several is for the
  action's author to ask for, as fetch and pull in `repos` do with 4. The limit
  is the action's, shared by every run of it within one Portal, and one run's
  rows start in the order listed; rows of two runs take turns. The limit is kept
  with the action in the config, so clones of it find the same one. `d` in
  `branches` deletes the selected rows, one at a time. Now `background_limit`: a
  setting for one mode is named after it, and has no effect in the others
- `branches-view` — a built-in `branches` view of one repository's local
  branches, reached with `b` from `repos` and `worktrees`: how each stands with
  its remote and the default branch, with actions to switch to one and delete
  one. It asks Git about all of them at once, so hundreds list quickly. `commits`
  gained a `rev` var to list a branch's history
- `cursor-verbs` — a step of `decompose-modules`: `Rows` owns the cursor, whether
  it stays with its item or follows the top row (held), and how many rows fit.
  What changes it says why: `go_to`, `step`, and `go_to_top` for the user,
  `hold` for a cursor used where it is, `put` and `put_on_row` for one moved
  under them, `keep_shown`, and `restore` for a cancelled search
- `view-updates` — a step of `decompose-modules`: a view takes in what its
  commands sent, in `View::take_updates`, and returns an `UpdateOutcome`,
  without being told whether it is on screen. `App` asks every view, takes the
  changes to rows from the one on screen, and decides about the cursor, the
  errors, and what to run again
- `popups` — a step of `decompose-modules`: help, the error log, a picker, and a
  question are one list in `src/popups.rs`, back to front. Drawing goes through
  it and keys go to its last, so the two orders can't disagree. A kind has its
  place whichever opens first, in the order just named, and at most one of each
  is open
- `split-tests` — tests stay at the bottom of the file they test until they are
  worth dividing into several files; then they go to `src/NAME/tests.rs`, for
  what the files share, and `src/NAME/tests/*.rs`. Only `app` has so far,
  divided by what the user does, with `perf.rs` beside them. The command line
  left `main.rs` for `cli.rs`, and the zsh script has a file of its own
- `foreground-pause` — `pause = true` on a command in the foreground, off by
  default, keeps its output on screen until `Enter` or `Ctrl+C`: once, after the
  last row, whether it succeeded or failed, but not after `Ctrl+C` stopped it.
  Keys typed while it ran are thrown away. It is per action, since waiting after
  an editor or Lazygit is jarring. On for upgrading in `brew` and `npm-global`.
  Portal reads `/dev/tty` itself for it: crossterm reads a terminal that has gone
  away forever. Now `foreground_pause`: a setting for one mode is named after it,
  and has no effect in the others
- `empty-message` — a view's `empty` says in plain text what an empty list means,
  in place of `No items found for view 'NAME'.` and nothing else: loading, a
  failed or stopped listing, and a filter with no match keep Portal's words.
  Blank is unset. Every built-in view sets it
- `popup-scroll` — no popup is cut off without saying so. The error log scrolls
  and shows every error it keeps, the last 100, and only `Esc`, `Ctrl+C`, `c`,
  and the keys for quitting and for the log close it. A question too long for the
  screen scrolls above its answers, which always show, and moving never declines
  it. The help scrolls too. The bottom border says the last line showing, as
  `30 of 80`, and a picker the highlighted entry's place. The keys for moving
  through the list scroll, and `Up`, `Down`, the page keys, `Home`, and `End`
  always do. Pickers gained those last four. Scrolling text is `Scroll` in
  `src/ui/scroll.rs`, which takes lines already wrapped to the popup's width
- `short-help` — `?` explains a few keys in words written for someone new,
  instead of listing them all, which the action picker does. The words are one
  table in `src/ui/popup.rs`, the keys are the live ones, and a cell with no key
  is left out. `Esc`, `Ctrl+C`, and the help key close it, every action it shows
  works from it except moving, and nothing else does anything
- `all-actions` — the action picker holds everything there is to do, with its
  keys: it gained moving, searching, filtering, clearing, back and forward, and
  the commands bound straight to a key, which run on the item it was opened for,
  as the view's actions do. It always opens on All. It leaves out the keys that
  open it, and `default_action`'s where a view has no default, since that opens
  it too. Tabs stayed, with no headings. The built-ins' names, tabs, and order
  are one table in `keymap.rs`
- `list-position` — the right end of the status bar says where you are, as
  `168 of 257`, with the title's `+` while more may come. It is a piece of the
  bar that shows whole or not at all, and only the hints give way before it.
  What it left open is in `position-later`
- `filter-feedback` — five things that came up trying `commits` on 1.4 million
  commits. The rows of a new filter or `vars` sort replace outdated ones as soon
  as the first arrives, and the cursor goes back to its row if that turns up
  later and it hasn't been moved. `Esc` drops a new list that hasn't replaced
  the rows yet, and otherwise stops reading and keeps what has come. A view with
  no rows keeps its title and headers, and says why, such as
  `Nothing matches "text"`. Bytes that aren't UTF-8 are replaced, so they no
  longer end a list. A tab in a cell shows as a space. Then, a foreground
  command ended by `SIGPIPE`, as when a pager is left early, isn't a failure,
  and `jump_bottom` says when the last row loaded isn't the end
- `commits-view` — `c` in `repos` and `worktrees` goes to a `commits` view of
  `git log`, the first built-in view to use `lazy`, `filter_var`, and `vars`
  sorts. It opens at once in 1.4 million commits. One filter, of the commit
  message as plain text, and two sorts, newest and oldest first, so that `s`
  has a way back. `Enter` shows a commit in the pager, `y` copies its hash, and
  `h` goes up to `repos`
- `lazy-limits` — only moving through a lazy view loads more, so that nothing
  reads a million rows for someone who won't look at them. It needs `filter_var`,
  and can't have a `field` or `score` sort: loading says so, once every tweak is
  in. `jump_bottom` goes to the last row loaded, in any view. A search covers the
  rows loaded, waits for none, and until the rows are a whole list doesn't go
  around but says where it looked. A reload reads as far as the cursor and the
  selected rows were. Opening a view on a row (`select`) still reads until it's
  found. While the status bar says Portal is loading, `Esc` stops it, in any
  view, until `jump_bottom`, a reload, or a new listing. `src/rows.rs` stays:
  ordinary views would otherwise sort everything for every batch
- `lazy-list` — `lazy = true` in `[views.X.list]` reads a few screens past the
  cursor and then stops, so the pipe fills and the command waits, as with
  `git log | less`. Portal sends it nothing. How many rows are wanted is worked
  out in one place, and `lazy-limits` says from what. The reader is allowed that
  many, in batches, in every view, so a long list doesn't freeze the screen. A
  reload swaps in once it has the rows wanted. In every view, a `+` in the title
  says the rows are not yet a whole list, and `run_on = "matching"` won't run on
  them
- `list-sort` — a third kind of sort, beside `field` and `score`: `vars` sets
  vars of the view and the list command runs again, and rows keep the order
  printed. It takes no `order`, and can't name `filter_var`. The sort's values
  stand over the vars the view was opened with, for its commands and
  expressions, and leaving the sort puts those back; history and other views
  get only what it was opened with. The list runs only when a value changes,
  and one rule covers filter and sort: rows listed with other vars than those in
  effect are `outdated`. A score command still ranks a full list by something
  else, such as zoxide
- `bars` — the title bar and the status bar are each two lists of pieces, on the
  left and on the right, in `src/ui/bar.rs`: a list says where a piece goes, and
  one order of priority says which gives way, in both bars. From the highest: the
  prompt being typed in, warnings and notices, errors, the applied filter and
  search, activity, counts and the sort, then hints. One function fits them,
  shortening what it can. The filter and search pieces are also their prompts,
  so moving one is a change to a list. Errors stay at the right edge and shorten
  to `⚠ 2 · e to show`, then `⚠ 2`, which is all they are at a prompt; hints use
  the room left; the warning about
  unfinished actions shows whole at 40 columns, and a prompt takes it back.
  `notice_duration`, in milliseconds, is how long a notice and `✓ Done` show,
  3000 unless set
- `list-filter` — `filter_var` in `[views.X.list]` names a var the filter text
  is written to, and applying a filter runs the list command again with it,
  cancelling the listing before. The var is the filter: a view opens with its
  default or `with` value, a startup filter wins over both, and `Esc` empties
  it. Portal filters nothing itself there, so every listed row matches, and the
  debounce nothing sets is 250 ms. Rows left from another filter are called
  `outdated` in the title, and `run_on = "matching"` won't run on them.
  Narrowing by a field needs nothing more: go to the same view with
  `with = { author = '{item.author}' }`
- `filter-timing` — `filter_on = "change"` (the default) applies the filter as
  you type, and `"enter"` waits for `Enter`; `filter_debounce` is the
  milliseconds typing must pause with `"change"`, 0 when unset. Both are set
  globally, by a view, or by its overlay, and `toggle_filter_on` overrides
  `filter_on` for the session. Nothing follows typed text that hasn't been
  applied
- `multi-select` — `Space` (`toggle_select`) toggles the current row and `X` or
  `<S-Space>` (`select_range`) selects from the last one toggled to the cursor,
  in the order shown. An action with `run_on = "selected"` runs once per
  selected row, or on the current row when none are selected; hidden selected
  rows are left out and counted in the title. The selection goes by ID, drops
  rows no longer listed, belongs to a view instance, and is cleared by `clear`
  once there is no filter or search. Foreground actions take `"selected"` and
  `"matching"`: Portal leaves the screen once, runs each row, and refreshes
  once; failures are reported and `Ctrl+C` stops them all without quitting
  Portal. A handoff allows only `"current"`. The rows of a `confirm` are fixed
  when it asks. `refresh_selected` became `refresh_current`, since "selected"
  now means these rows
- `config-names` — clearer names in view files, with no other change in
  behavior: `[views.X.source]` became `[views.X.list]`, a sort's `command`
  became `score`, `all = true` became `run_on = "matching"` (the default is
  `"current"`), `refresh = true` became `refresh = "list"`, and details'
  `load = "selected"` became `load = "current"`. The commands are the **list**,
  **details**, and **score** commands. "Current" is the row under the cursor,
  "matching" is every row the filter leaves, and "selected" is kept for
  `multi-select`. The old names are refused like any other unknown key or value
- `theme-colors` — unless `COLORTERM` is `truecolor` or `24bit`
  (case-insensitive), a hex color in a theme is rounded to the nearest fixed
  256-color palette entry, the color cube and grayscale ramp (16–255), rather
  than the terminal profile's own first 16 colors. Named and indexed colors are
  unchanged, and theme resolution takes the color capability explicitly for
  deterministic tests.
- `error-log` — while the error log popup is visible, a fixed local `c` clears
  the whole log and closes the popup, and any other key dismisses it without
  clearing; the title says so. Clearing stops the status bar's error report.
  Wrapped continuation lines and explicit newlines indent under the message
  after the number/name prefix when there is room; long prefixes near 40 columns
  (or otherwise leaving too little room) finish the prefix line and start the
  message on the next line with a small indent. The title fits the popup width,
  and newest-first order and the 30-error limit are unchanged.
- `copy-field` — an action can have `copy = "..."` instead of `run` or `view`,
  copying a literal or one whole-field CEL expression over `item` and `vars`
  to the system clipboard with `arboard`, with optional `help` and no default
  key. It is validated at load (expression errors name the action path), is
  exclusive with `run` and `view`, and rejects shell/goto-only options
  (`mode`, `refresh`, `all`, `confirm`, `invalidates`, `with`, `select`). It
  copies only the selected item (a no-op without one), shows a `Copied`
  notice, and reports evaluation or clipboard failures in the error log. The
  clipboard sits behind a small interface so tests record copies without
  touching the real clipboard.
- `refresh-reload` — refresh is about details and reload is about the list.
  `keymaps_for_view` no longer rewrites `RefreshSelected`/`Refresh` into `Reload`
  for views without details: `r` refreshes the selected item's details, `R`
  refreshes details of matching items while filtered or all items otherwise
  (following `load`), and both do nothing without details, never listing the
  source again. `Reload` remains the explicit list operation, unbound by
  default, in the View/All action picker, where Refresh and Refresh this item
  are hidden for views without details. Labels, help, and the README now say
  Refresh this item / Refresh details / Reload everything.
- `action-picker-tabs` — the `a` picker has **Item**, **View**, **Global**, and
  **All** tabs. Item lists the selected item's view actions with the default
  first; View lists Reload, Refresh, RefreshSelected, NextSort, SelectSort, and
  Unsort; Global lists Choose view, Choose theme, Toggle help, Show error log,
  and Quit; All lists Item, then View, then Global. It opens on Item when there
  are item actions and otherwise on All, and Tab/Shift+Tab cycle tabs keeping
  the query and resetting selection. Keys come from the live keymap, unbound
  actions show no key hint, and built-in View/Global actions dispatch through
  the normal action path, including opening other pickers. No new default
  keybinding. Menu tab filtering is now by scope/group rather than view source
  alone.
- `remove-global-commands` — the top-level `[commands]` table is gone, along
  with global-command resolution in `[keybindings]`, view keybindings,
  `default_action`, `startup_single_match_action`, and the action menu. Global
  keys bind built-in actions, inline shell commands, or the active view's
  actions; view keys bind that view's actions or built-ins. `default_action`
  and `startup_single_match_action` name view actions, and an old `[commands]`
  table was ignored like any other unknown top-level key.
- `sort-picker` — `s` (`next_sort`) cycles and `S` (`select_sort`) opens a
  **Sorts** picker listing the view's sorts by label, with the active one marked
  `(current)`, filtering by label or stable sort name, and applying the choice
  by name. Choosing the sort already in effect does nothing and doesn't rerun
  its score command. A view without `default_sort` starts unsorted in source
  order, with the right of the title bar empty; a `default_sort` still must name
  a sort. `unsort` (no default key; bind e.g. `"u" = "unsort"`) clears the sort,
  cancels its score command, and returns to source order, while `Esc`/`clear`
  leave sorts alone. Unsorted is not a picker entry or cycle step, and `s` goes
  from unsorted to the first sort. Views with no sorts show "This view has no
  sorts" for `s` and `S` and do nothing. Built-in views with `default_sort`
  (`dirs`, `repos`, `worktrees`) keep their starting sort.
- `hidden-views` — `hidden = true` on `[views.NAME]` hides a view, false by
  default and `false` in `config.toml` unhides it through overlays, including a
  built-in's view (`[views.npm-global] hidden = true`). Hidden views are left
  out of `v`, `available()`, `--list-views`, and normal opening; a file whose
  views are all hidden is hidden too, a partly hidden file opens on its first
  visible view, and opening an all-hidden file reports that every view in it is
  hidden. `goto` and `invalidates` still reach hidden views of the open file,
  which keeps all its views. The `v` picker has a per-open `Ctrl+H` show-hidden
  toggle beside its tabs that lists hidden files in **Yours**, **Built-in**, and
  **All** with a `hidden` note. Label, origin, and name resolution stay the
  same.
- `view-sources` — the `v` picker splits your view files from the built-ins
  with **Yours**, **Built-in**, and **All** tabs, starting on **All**. `Tab`
  and `Shift+Tab` cycle the tabs and wrap, keeping the typed query, applying it
  to the new tab, and resetting the selection to the top match. Entries say
  whether they are yours or built-in and show the file name when it differs
  from the label; label-or-name filtering and opening by name still work. A
  file of yours with a built-in's name replaces it, appearing under **Yours**
  and **All** but no longer under **Built-in**. Action and theme pickers stay
  single-list.
- `picker-labels` — the `v` picker shows each view file's label: its top-level
  `label`, else its first view's `label`, else its name, read when the picker
  opens (a file that fails to parse falls back to its name). Choosing still
  opens the file by name, filtering matches the label or file name, blank
  labels fall back, and the help popup's per-view section is titled "This view"
- `theme-labels` — themes have a `label` and put their styles under
  `[themes.NAME.classes]`, so a theme's own keys don't share a table with class
  names. The theme picker shows `default` first and lists themes by label while
  `--theme` and `theme` still take names; filtering matches label or theme name,
  blank labels fall back to the name, and selection and the current marker go by
  name
- `theme-persistence` — the theme picked with `t` is saved as `theme` in
  `config.toml` with `toml_edit`: an existing value is replaced, else the key is
  added among the top-level keys before the first table, keeping comments and
  layout. It writes through a symlink, refuses a config that doesn't parse, and
  the picker marks a theme that came from `--theme` and not the config
- `drop-local-sidecar` — `.local.toml` view sidecars are gone; tweaks live only
  in `config.toml` under `[views.NAME]`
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
  checks that the view and its vars exist. `Tab` and `Shift+Tab` stopped
  cycling, and `next_view`, `previous_view`,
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
  failure still doesn't open the log, so it can't steal a keystroke.
- `startup-action` — a view's `startup_single_match_action` names the action a
  single startup filter match runs without opening the TUI: only a `handoff`
  action without `confirm` runs, while unset falls back to `default_action` and
  `false` disables the shortcut for the view. Names are validated like
  `default_action`, and filtering later never runs an action. Zero or several
  matches open the TUI with the filter applied, cursor on the best match, and
  the prompt not in editing mode
- `startup-default` — top-level `startup_single_match_action` is a boolean
  default for views whose own key is unset after all overlays: absent or `true`
  runs `default_action`, and `false` turns the shortcut off by default with
  views opting in by naming an action
- `startup-veto` — `disable_startup_single_match_action = true` at the top
  level ignores every view's `startup_single_match_action`, and
  `--no-startup-actions` does the same for one run while still applying the
  positional filter. Precedence is CLI flag, global veto, per-view
  `startup_single_match_action` (view file, config overlay), global default,
  then `default_action`
- `one-action-type` — what a key is bound to inline is an action like a view's
  own, written the same way: `{ run = … }`, where it was `{ shell = … }`, with
  `confirm`, `help`, `copy`, and the rest. One that names a view, with `view` or
  `invalidates`, is only for that view's file. Expressions compile once, as the
  config is read
- `leave-warning` — leaving Portal asks for a second press while background
  actions are running, not only while some are queued, in views left behind too.
  Leaving stops them, which was silent before
- `leftover-processes` — an action is done once its own command has ended,
  whatever it left running, and quitting leaves that alone. The output of list,
  details, and score commands is still read to its end, since a list cut short
  without a word is worse than one that waits
- `details-manual` — `load = "manual"` loads details only for rows asked for,
  by `r`, `R`, or an action with `refresh = "details"`, for details that are
  slow, limited, or not usually needed. It is `"visible"` except that a listed
  row isn't marked stale until something asks, so a reload or `invalidates`
  refreshes only rows asked for before. It replaced `"current"`, which no
  built-in view used, and took the resting-cursor timer and the `stale` theme
  class with it. `repos` stays `"visible"`
- `view-per-file` — a view file is one view, named after the file, so "file" and
  "view" are one thing and `view` and `invalidates` can name any view, a global
  key's too. Its file is read when it's first gone to, not all of them at
  startup, which would be work nobody asked for; so a view or a `with` that
  doesn't exist is found when its key is pressed. `repos.toml` became
  `git-repos`, `git-worktrees`, `git-branches`, and `git-commits`, since names
  are now shared by all views. `hidden` means only that the picker and
  `--list-views` leave a view out, and no second word for that was needed. A file
  opened by path has its folder looked in first, for that run. Only `with` goes
  from one view to the next, since a var of the same name may mean something else
  elsewhere. A `[views.NAME]` in the config that matches no view stays ignored
  without a word: one config is shared between machines that don't have the same
  view files
- `reopened-view` — a step of `decompose-app`: going to a view that was already
  open dropped the old copy and any action running in it, so its failure was never
  told and leaving didn't warn. The view is still a new one, listed afresh, and
  it takes over the old one's running actions. Keeping the old copy beside it
  would have made two views with one location, and showing the old copy again
  would have meant resetting all that a new one starts with
- `wait-to-relist` — a step of `decompose-app`: an action with `refresh = "list"`
  that ends off screen lists its view again when it's shown, not at once, as
  `invalidates` already did. One rule in place of two, and no command runs for
  what nobody sees. The old rows show until the new list takes their place
- `commands-module` — a step of `decompose-app`: working out the command text
  and targets for rows, running them in the foreground, and writing a handoff are
  in `src/commands.rs`, and opening, closing, and waiting on the terminal are in
  `src/terminal.rs`. Neither sees `App`: errors come back in the result, and
  `App` reports them. What runs background actions stayed, as it mostly keeps
  the view's own count of them
- `list-module` — a step of `decompose-app`: `List` in `src/list.rs` is one open
  view as the user sees it, and showing another swaps one for another. It takes
  in updates the same way on screen and off, and hands `App` only what matters
  wherever it happened. A view come back to is exactly as it was left. Rows that
  arrive off screen are placed when it's next shown: placing them as they come
  made a million sorted rows take 3.3 s to read while away, in place of 0.5 s
- `steady-rows` — a view with no rows that Portal sorts or filters shows none
  until the list and the scores are there, then draws once; a list in the order
  it's printed still shows rows as they come. There is no timer or maximum wait:
  `Esc` shows what has come. Placing a million rows at once holds up the keys for
  some 270 ms, with nothing on screen, and the whole load is four times faster
  than placing them as they come
- `one-filter` — a step of `decompose-app`: the filter text was in `List` and,
  where the list command filters, also in the view's var. `View` holds it for
  every view and `env()` puts it in the var. How a filter matches an item is one
  `FilterMatcher`, which the list and `--list` share, so shell completion can't
  come to match differently from the list
- `small-oddities` — found while studying `App`: "✓ Done" is timed with a clock
  that can't be set back; each open view says when it's done, not held up by the
  one on screen loading; and an action's `select` moves the cursor even when it
  goes to the view it is in
- `typed-vars` — a var that an action or a sort sets keeps the type of its
  default, so `!vars.hidden` works however often it was set, where it was text
  before. Text that doesn't fit is an error: at load for a sort, and in the log
  for `with`. A list that is set has one entry, or none when set to nothing
- `status-counts` — the counts, `outdated`, and how many rows are selected left
  the title, which is the view's label and what it was opened with, for the right
  end of the status bar: `5 selected │ outdated │ 3 of 12 · 32 total`, the total
  only while Portal filters. The selected rows and `outdated` are pieces of their
  own that stay longer than the filter and the position, and `outdated` isn't
  dimmed, being a warning. Counts beside the filter, as `Filter: abc (12 of 32)`,
  were turned down: two pieces saying `x of y` would mean different things
- `set-action` — a fourth kind of action, `set`, sets vars of the view on screen
  to text or expressions, all of them or none, and lists again if any changed.
  It only sets: that an action toggles is in its name and its expression. A list
  of values to cycle through was turned down, since it made `set` mean more than
  set: write the expression, or an action for each. What is set is kept beside
  what the view was opened with, as the filter is, so it is no step in the
  history. The first use is hidden directories in `dirs`
- `title-format` — a view says its own `title`, literal text or an expression
  over its `vars`, and without one the title is its `label`. Portal no longer
  adds what the view was opened with, as it can't know which values matter or how
  to say them. It is checked with the defaults at load, worked out again only when
  the vars change, and cut at its start when too long
- `open-lists` — a step of `decompose-app`: `OpenLists` in `src/open_lists.rs`
  owns the view on screen, the others, the view files read, and `back` and
  `forward`, so the rules of opening, returning to, and letting go of views are
  in one place. A visit says whether another view took the screen, and `App`
  then does what follows: the notice, the prompt, and the row to select
- `goto-view-name` — a goto's `view` is literal text or an expression, and an
  action's expressions read `view.name`, the view it runs in. A view hands its
  name to the views it opens, in a var such as `repos_view`, and they go back to
  that, so a copy of `git-repos` or `dirs` keeps its place. A `view = "self"`
  was turned down: a reserved word to learn, and it can't be handed on. Portal
  knows nothing of parents
- `extends` — a view file names a view to start from and says only what differs.
  That view, as it would open, is laid beneath the file and its `[views.NAME]`,
  by the same rules, except that `label` and `hidden` are about the one view and
  stay with it. Its file can add vars, being a view of its own. Invalidating a
  view reaches the open views that extend it. Whoever extends a view shouldn't
  have to change the views around it: see `goto-view-name`
- `when` — an action's `when` says which rows it applies to: elsewhere its key
  does nothing and the picker leaves it out, and a command on several rows runs
  on the rest. A key, and `default_action`, can list actions, and the first that
  applies runs. A failing `when` runs nothing, not even the next in a list. The
  picker doesn't try every row of a `matching` action
- `cel-uniform` — every value Portal takes is literal text or one whole-field
  `{expression}`: elements read `item` and `value`, actions `item`, `vars`, and
  `view.name`, and a title `vars`. The `{{field}}` placeholders in a command's
  `run` stay: they are text with holes in it, so the whole-field rule can't fit,
  and they shell-quote what they paste in, which is a safety property
- `file-system` — a view of one directory, or of all below it, with files and
  directories, their sizes and times, and keys to go in and up, edit, `cd`, and
  trash. It trashes with `trash` or `gio trash`, never `rm`. `dirs` extends it
  with other vars and stays the default. The name isn't `files`, which sounds as
  if it leaves directories out
- `panic-guard` — a panic while an expression is compiled or evaluated, in one of
  Portal's functions or in CEL, is an error like any other: a marker and a line in
  the log. Found by `fixed(1.5, 70000)`, which ended Portal; `digits` now stops at
  100. Only expressions are guarded, since they run what a view wrote: elsewhere a
  panic is a bug that may leave things half done, and still ends Portal
- `lints` — Clippy's `pedantic` rules, without those that are noisy or meant for
  published libraries, and a few against shortcuts, such as `unwrap` outside tests
  and a suppressed rule without a reason. The list started from Ratatui's own.
  Files in `tests/` each allow `unwrap` themselves, since Clippy doesn't know their
  helpers for test code. Snapshot tests were considered and left out: the tests
  that draw already compare with the screen, written where it is read
- `guidelines-review` — the code held up to Microsoft's Rust guidelines and
  Ratatui's application patterns. It led to `missing-directory`, `task-panics`,
  `no-terminal`, and `allocator`. Turned down: a faster hasher, a few percent on top
  of `mimalloc`; Microsoft's other lints, which are mostly style and found no bugs;
  and splitting the crate, structured logging, and error types of our own, which
  suit libraries and services. Ratatui's patterns had nothing to add

## Rejected (don't re-litigate)

- **A key that loads more of a lazy list without moving (`load-more`)** — tried in
  `commits` on 1.4 million commits, `G` and then `n` isn't awkward, and looking
  far down a long list is what the filter is for.
- **`jj` support** — agents fall back to Git in a `jj` repository, so it isn't
  worth it.
- **Timed refresh and auto-fetch** — both do work nobody asked for.
- **Filesystem watcher** — the same objection.
- **Preview panes** — action modes cover the need.
- **A terminal inside a popup, for interactive commands** — crates do the hard
  parts (`portable-pty`, `vt100`, `tui-term`), but keys, resizing, and cleaning up
  would still be ours, and `lazygit`, `yazi`, a pager, or `brew upgrade` work well
  in the foreground.
- **`view-spaces`** — a view file as a generic space with a member bar and
  sideways switching. `goto` with history is the preferred navigation between
  views; repo-scoped tabs for worktrees, branches, and commits can be considered
  separately if needed.
- **`sort-detail-fields`** — field sorts should order by fields the list command
  returns. A field only details provide isn't reliable unless the view loads
  every row's details with `load = "all"`, and having sorting trigger details
  loading would couple two independent features and hide work. View authors can
  return the field from the list command, compute deferred ordering with a
  `score` sort, or explicitly accept loading all details.
- **`toggle-headers`, `toggle-title`, `cycle-border`** — rarely used cosmetic
  toggles that don't justify default keybindings. Header/title visibility is a
  config setting; runtime toggles would add keymap clutter. If needed later,
  unbound actions exposed through the action picker are enough.
- **A source registry separate from views** — a view's columns and actions
  depend on its source's fields.
- **Merging sources inside Portal, or reshaping their output** — do it in the
  list command.
- **A long-lived source that Portal sends requests to** — stateless commands are
  enough.
- **A paging protocol** (page numbers, cursors, or a JSON envelope from the list
  command) — a command that waits while Portal isn't reading pages by itself;
  see `lazy-list` under Done. Reconsider if reading ahead costs an API too many requests.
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
