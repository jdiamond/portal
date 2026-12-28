# Using Portal

What you do in Portal, whichever view is on screen, and how it works with your
shell.

## Switching views

Press `v` to open another view: type to narrow the list by label or name, move
with the arrow keys, and press `Enter`. It lists every view in your view files
and the built-in ones by label. The picker's tabs split them into **Yours**,
**Built-in**, and **All** (the default). `Tab` goes to the next tab and
`Shift+Tab` to the previous one, wrapping around. Switching tabs keeps the typed
query, narrows the new tab's entries by it, and resets the selection to the top
match. Each entry says whether it is yours or built in, and shows the view's
name when that differs from the label. A file of yours with a built-in's name
replaces the built-in: it appears under **Yours** and **All**, and the built-in
no longer appears under **Built-in**. Hidden views stay out of all three tabs
until you press `Ctrl+H` to show hidden; with it on, they appear in the tabs
that apply to them with a `hidden` note beside the label. The toggle starts off
each time the picker opens and keeps its state while you switch tabs.

A view runs its commands the first time you show it, and keeps its results while
you're elsewhere.

`[` goes back to the view you came from, and `]` forward again, counting each
way of getting somewhere: `v`, or an action that goes to a view. Each view keeps
your filter, search, and cursor until you return to it. A view that was opened
with values is let go once going somewhere else drops it from `]`, and Portal
remembers the last hundred places.

## Searching and filtering

Press `/` to search forward incrementally. Backward search is the `search_backward`
action, with no key until you bind one, such as `"?" = "search_backward"`. Search
matches substrings with smart case (case-insensitive unless the query contains
an uppercase letter), keeps the whole list, moves the cursor to the first match
as you type, and highlights matched characters. `n` repeats the search in the
direction it ran (up after a backward search), and `N` reverses it. `Enter` keeps the search;
`Enter` on an empty prompt clears the search and its highlights, and `Esc`
cancels the prompt without changing the active search. The status bar shows the
active search with `↓` for forward or `↑` for backward.

A search looks through the rows there are, and never waits for more. While the
position in the status bar has a `+`, as with a [lazy list](writing-views.md#reading-a-long-list-as-you-scroll) or
one still loading, a search doesn't wrap around: with no match in its direction
the cursor stays, and after `Enter`, `n`, or `N` the status bar says where it
looked, as `No match below in 200 loaded rows`. So to look further, press `G`,
then `n` again. `n` looks below the cursor, so after `G` loads more rows, press
`n` before pressing `G` again, or use `N` for the rows passed over. Without a
`+`, a search wraps around.

Press `=` to filter the active view's search fields, and `Enter` to keep the
filter; it runs nothing. While the prompt is open, `Up` and `Down` move through
the list, as do `Ctrl+P` or `Ctrl+K` up and `Ctrl+N` or `Ctrl+J` down. With no
prompt open, `Esc` or `Ctrl+C` clears the filter and any active search, but not
the selection; while a list is
[loading](#stopping-a-list-thats-loading), it stops that instead. `clear_filter`
and `clear_search` are also bindable if you want them cleared separately, and
`Ctrl+X` clears the [selection](#selecting-rows). `q` quits.

Pasted text goes into the filter or search prompt, or a picker's query, as one
line, and never acts as keys, so press `Enter` yourself. Anywhere else a paste
does nothing. This needs a terminal with bracketed paste.

To type first, as in fzf, set this at the top of `config.toml`:

```toml
default_mode = "filter"   # "normal" (the default) leaves the keys on the list
```

The filter prompt then opens whenever a view is opened, at startup included,
holding the filter the view was opened with. It works as it does after `=`:
`Enter` keeps the filter and gives the action keys back, and `Esc` clears it.
Going [back or forward](#switching-views) returns to a view as you left it, so it
opens no prompt there. It is one setting for every view.

### When the filter applies

The filter applies as you type. Two settings change that, at the top of
`config.toml` for every view, or in a `[views.NAME]` table for one:

```toml
filter_on = "enter"      # "change" (the default) applies it as you type
filter_debounce = 250    # with "change": milliseconds typing must pause
```

`Enter` always applies the filter at once, and unset, `filter_debounce` is 0, or
250 where the [list command filters](writing-views.md#letting-the-list-command-filter), so that
it doesn't run for every key. A 0 that is set is followed there too.
Until typed text is applied, the rows, counts, and actions, including
`run_on = "matching"`, follow the filter already in effect. `Esc` clears at once
either way, and a [startup filter](actions.md#default-action) applies from the start.

Each setting comes from the strongest of these that has it: the global setting,
the view file, the view's table in `config.toml`. The `toggle_filter_on` action
switches `filter_on` for every view until Portal exits. It has no default key;
bind one, such as `"F" = "toggle_filter_on"`, or choose **Toggle filtering on
Enter** from the `a` picker's **Global** tab.

## Selecting rows

`x` or `Space` selects the current row, or unselects it, without moving, as in
Gmail. `X` selects everything from the row you last toggled to the cursor, in
the order on screen; `Shift+Space` does the same in terminals that can tell it
apart from `Space`, which many can't. `Ctrl+X` clears the selection, and `Esc`
(`clear`) doesn't: a selection made over several filters is too easy to lose. A
selected row has a `✓` beside it.

Portal keeps a copy of each selected item, in the order it was selected. It stays
selected through filtering, sorting, reloading, and running actions, even when
it is hidden or no longer listed. Whenever the item is listed again, its listed
fields update the copy while fields the listing leaves out are kept, including
details already loaded; a field listed as `null` or an empty TSV column clears
it. Its details update the fields they report. Otherwise the copy is kept as it
was. Each open
view has its own selection, and actions use that view's vars and the saved copy,
so a branch selected in one repository can't be acted on in another. The action
picker, `copy`, and `view` actions still use the current row. `[` and `]`
return to a view with its selection while history still leads to it, and a
`view` action that lists a view afresh at the same location keeps its
selection; a different location starts with none. A view opened with values
that history no longer leads to is let go, with its selection.

A location is a view's name and the vars it was explicitly opened with, not its
defaults. A startup or default view is opened with none, so the first `view`
action that opens the view with an explicit value, such as an `up` action
passing a `root`, can count as a different location and starts with no
selection. The original view is still in history: `[` returns to it with its
selection.

The status bar counts selected items that aren't shown, whatever the reason, as
`5 selected, 3 not shown · * to show`, with your key for `show_selected`.

`*` (`show_selected`) shows only the selected items, in the same table and in
the order they were selected. The filter and search are set aside and don't
change while it is on; pressing their keys says so and does nothing, and the
hints leave them out. A row unselected there stays visible, without its mark,
until you leave. `*` or `Esc` leaves and puts the filter and search back as they
were; the cursor is the list's own, which has kept up with any reload or cursor
it was given meanwhile. It isn't a step in the view history, and the status bar
says `Selected only`.

An action says which items to run on with `run_on`:

- `"selected"` runs once for each selected item, shown or hidden, in the order
  selected. With none selected it does nothing and says `Nothing selected`.
- `"selected_or_current"` does the same, falling back to the current row when
  none are selected. The built-in views use this where they act on a selection.
- `"matching"` runs on every row the filter leaves; while showing selected
  only, that means the rows still selected.

```toml
[actions]
upgrade = { run = "brew upgrade {{name}}", run_on = "selected_or_current", unselect = true, refresh = "list" }
```

`refresh = "list"` doesn't clear the selection. An action that wants to
clear what it acted on says `unselect = true`: when it actually starts, after a
`when` picks the eligible items and after any `confirm` is accepted, those items
are unselected at once. An item whose command couldn't be worked out stays
selected, since it didn't run. If nothing is eligible, or you decline the
question, the selection stays. The built-in delete, remove, trash, and upgrade
actions set it;
fetch and pull don't, so you can fetch and then pull the same repositories.

## While a view first loads

Rows show as the list command prints them in a view that keeps the order they're
printed in. A view that Portal sorts, or filters before its first row has come,
as with `portal foo`, shows none until the list has ended and any
[scores](writing-views.md#sorting) are in, and then all at once. Placing rows as
they came would move them under you as better ones arrived. The status bar says
`Loading` meanwhile, and `Esc` shows what there is.

## Stopping a list that's loading

While the status bar says Portal is loading, `Esc` (`clear`) stops it, and does
nothing else, except while showing selected only, where `Esc` leaves that first.
This is so in any view, lazy or not: think of a `git log --grep`
that has found three matches and keeps looking. What happens to the rows depends
on whether the new ones have taken their place yet:

- If the old rows are still on screen, the new list is dropped, its command and
  all, and they stay as they were, `outdated` if they were.
- Otherwise the rows read stay, and the position in the status bar keeps its `+`.

Rows that were [waiting to show](#while-a-view-first-loads) show now, sorted as
far as can be. Scores still to come are given up on and their command stopped,
so nothing reorders the rows later. With the list already ended, that is all
`Esc` does.

A stopped list stays stopped, however far you scroll, until you ask for more
with `G`, a reload, or a new filter, `vars` sort, or [`set`
action](actions.md#setting-the-views-vars). Its command isn't killed, so
it may keep working until it next has something to print, and that row still
turns up. After that it waits, as a lazy one does, once it has filled the pipe
to Portal. A dropped list's command is killed, so where the rows are only part of
a list, or `outdated`, `G` runs the list command again.

## The title and status bars

The title bar has the title on the left and the sort on the right. The title is
the view's label, unless the view [says its own](writing-views.md#the-title), as
the built-in views that are about a directory or a repository do to show its
path. The status bar, the bottom line, has on its left the filter, the search,
messages, and what Portal is doing, and on its right the last error, as
`⚠ portal: exited with 1 (2 total) · e to show`, then how many rows are
[selected](#selecting-rows), as `5 selected` or `5 selected, 3 not shown · * to show`,
or `Selected only`, then `outdated` while the rows were listed for other vars than
those in effect, and at the end where you are in the list.

That position is as `168 of 257`: the current row's place among the rows shown,
which with a filter are those it leaves, and how many those are. While Portal
filters the rows, it also says how many there are in all, as
`3 of 12 · 32 total`, or `0 · 32 total` when nothing matches. An empty list is
`0`, and with no rows while the list is loading it says nothing. A `+` follows
each count for as long as there may be
[more of the list](writing-views.md#refreshing) to come.

A dim line of hints shows what you can press, in whatever room the status bar
has left. It reads your keys, so a rebound key shows as rebound. Hints that don't
fit are left out, from the end, so the one for help, which leads to the rest,
comes first. There are none while you're typing.

When not everything fits, what matters least gives way first, shortening with
`…` where it can. From what matters most:

1. The filter or search being typed, which keeps at least 22 columns and takes
   what the rest leave.
2. Warnings and messages. Quitting stops background actions that are running and
   drops those still queued, so the first press only says so, and the second,
   within five seconds, quits. Opening a prompt takes the warning back.
3. The error. Its message shortens and then goes, leaving the item's name,
   which shortens too; then `⚠ 2 · e to show`, then `⚠ 2`. While you're typing a
   filter or search it is only `⚠ 2`, since `e` is text there.
4. How many rows are selected, which says that an action may run on more than
   the current one. It gives up the `* to show` key hint first, then how many
   are hidden, leaving `5 selected`, before it goes.
5. `outdated`, which warns that the rows are not those of the vars in effect.
6. The filter and search in effect. A long one keeps 20 columns before what is
   below takes any.
7. Loading, operations in progress, `✓ Done`, and sorting.
8. The title and the sort. The title is cut at its start. A long one keeps 20
   columns before the sort takes any.
9. The position, which is never cut. It leaves out the total before it goes.
10. Hints.

`✓ Done` follows the background actions and details commands that ran together,
from when the view had none running until it has none again, and only if all of
them succeeded. After a failure, only the error shows.

A message, such as `Copied`, and `✓ Done` show for three seconds.
`notice_duration` in `config.toml` sets that in milliseconds, and 0 shows none
of them:

```toml
notice_duration = 5000
```

## The error log

`e` opens the errors, newest first, as far back as the last 100. It
[scrolls](#popups-that-scroll), and opens at the top, to which a new error
brings it back. `c` clears it and closes it. `Esc`, `Ctrl+C`, `e`, and `q` close
it and keep the errors. Other keys do nothing.

## Popups that scroll

The error log, a [question](actions.md#asking-first), and the `?` help scroll when they
don't fit: with the keys that move through the list (`j`, `k`, `g`, and `G` as
shipped), and always with `Up`, `Down`, `PageUp`, `PageDown`, `Home`, and `End`.
The wheel works too in terminals that send it as arrow keys. The bottom border
then says at its right end how far you've read, as `30 of 80`: the last line
showing, of all of them.

A picker with more entries than fit says there where the highlighted one is, as
`12 of 100`, among those the typed text leaves. Letters are text in a picker, so
it moves with `Up`, `Down`, `PageUp`, `PageDown`, `Home`, and `End` (and
`Ctrl+P` or `Ctrl+K` up, `Ctrl+N` or `Ctrl+J` down).

## Shell integration

The line in [Quick start](../README.md#quick-start) defines a `p()` wrapper function and
sets up fuzzy tab completions for both `p` and `portal`. Completions run the
starting view's list command (`portal --list`) and match the same
`search_fields` as filtering, unless the [list command
filters](writing-views.md#letting-the-list-command-filter), so `p po<TAB>` can complete to `p
code/portal`. After `-v` they complete view names, or files once what you've
typed looks like a path.

A [`handoff`](actions.md#shell-modes) action, such as `Enter` on a directory, writes a
shell script to the handoff file and quits: `ITEM` and `ITEM_NAME` assignments,
then the command with its placeholders filled in. The wrapper `source`s it,
which is how you land there. Without the wrapper there is no handoff file, so
Portal stays open and says in the [error log](#the-error-log) that the handoff
needs shell integration.
