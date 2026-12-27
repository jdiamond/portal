# Writing views

How a view file says what to list and what to show about each item.

## View files

A view file is TOML that describes one view. The file's name is the view's:
`views/hosts.toml` in your config folder is `portal -v hosts`. The view picker
shows its `label`, else its name; a blank label counts as unset. The title bar
shows the same, unless the view [says its own title](#the-title).

Portal reads a view's file when you first go to it, and keeps what it read until
it exits. The exception is the view picker, which reads them all for their
labels.

An action can [go to another view](actions.md#going-to-another-view) by name,
such as from a list of repositories to the worktrees of one. A view that only
makes sense when it's reached that way can set `hidden = true`, false by
default. That leaves it out of the view picker and `--list-views`; it still opens
by name, with `-v` or `default_view`, and from another view.

```toml
# ~/.config/portal/config.toml
default_view = "git"                          # without it, `dirs`
view_files = ["views/*.toml", "~/work/portal/*.toml"]
```

`view_files` says where to look, and is `["views/*.toml"]` if you don't set it.
Paths are relative to the config file, and a `*` matches within one file or
directory name. When two files have the same name, the first one found wins, and
any of them wins over a built-in view. So your own `git-branches.toml` is where
the built-in `git-repos` goes for branches.

A path opens a file that isn't in those places:

```bash
portal -v path/to/view.toml
alias deploys='portal -v "$HOME/.config/portal/adhoc/deploys.toml"'
```

For that run, the file's folder is looked in first for the views it names, ahead
of `view_files` and the built-in views, so a set of related files can be kept
together anywhere. The view picker doesn't list that folder.

`--config PATH` uses another config file. The global keys are in
[`config/defaults.toml`](../config/defaults.toml). Those, the built-in views, and
the built-in [themes](config.md#theme) are embedded in the binary, so editing them in
this repository takes effect after `just install`.

Portal doesn't start with a setting it doesn't understand: it says which one and
where. A view file read later is checked then, and its mistakes go to the
[error log](using-portal.md#the-error-log).

## Basing a view on another

A view file can name a view to start from with `extends`, and say only what
differs:

```toml
# ~/.config/portal/views/work-repos.toml
extends = "git-repos"
label = "Work repositories"

[vars]
roots = ["~/work"]
```

`work-repos` is a view like any other, with its own name: in the view picker, for
`-v`, as `default_view`, and in a goto. The view it extends is laid beneath it as
you have it: its file, then your `[views.git-repos]`. Over that go this file and
then `[views.work-repos]`. The layers merge as
[a config's changes](config.md#customizing-views) do: tables key by key, other
values replaced whole, and `false` removing an action or a sort.

- Any view can be extended, built in or yours, including one that extends
  another. It is named, not given by a path, and found as other views are. A loop
  is an error.
- Everything is inherited, `title` included, except `label` and `hidden`, which
  are about the one view. Without a `label` of its own it is shown by its name.
- The file can add vars, as it can add actions. `[views.work-repos]` can only set
  the vars the view has, inherited ones included.
- `extends` belongs in the view's file, not in `config.toml`.
- In expressions, `view.name` is the new view's name, so the views that
  `git-repos` goes to [come back](built-in-views.md#git-repos) to `work-repos`.
- [Invalidating](actions.md#invalidating-another-view) a view reaches the views
  that extend it too.

## Variables

A view's `vars` become environment variables for its list, details, and score
commands, and for its foreground and background actions. A var that is a list
arrives as one entry per line:

```toml
[vars]
names = ["ada", "grace"]

[list]
command = 'printf "%s\n" "$names"'
```

Values are single-line strings, numbers, booleans, or lists of them. `PATH`,
`HOME`, `IFS`, `ITEM`, `ITEM_NAME`, `PORTAL`, and `PORTAL_CONFIG_DIR` can't be
used as names.

Portal sets the last two for every view: the path of the running `portal`, and
the folder of its config file.

A var keeps the type of its default. When an [action](actions.md#going-to-another-view)
or a [sort](#letting-the-list-command-sort) sets it, a boolean must be set to `true`
or `false`, and a number to a number, and an expression sees it as one. A list is
set to a list of one. Commands always get text.

An action can also [set vars of the view on screen](actions.md#setting-the-views-vars),
such as to toggle what the list command leaves out. A changed var lists the view
again. The default is what a view starts with, and `config.toml` can give a
built-in view another one:

```toml
[views.dirs.vars]
hidden = true
```

## The title

A view's `title` is what the [title bar](using-portal.md#the-title-and-status-bars)
says. It is literal text or one expression in curlies, like the fields of a
[column](#columns), and it is plain text:

```toml
label = "Directories"
title = '{"Directories: " + absolute(vars.root)}'

[vars]
root = "."
```

The expression sees `vars`: the view's vars as it was opened, and with what its
filter, [sort](#letting-the-list-command-sort), and
[`set` actions](actions.md#setting-the-views-vars) have set since. It has no
`item`, and no `view`. Without a `title`, or where it comes to blank text, the title bar shows
the `label`. Lists and messages always use the label. Two views of the same file
opened with different values therefore look alike in the title bar unless
`title` tells them apart.

A title too long for the bar is cut at its start, so end it with what says the
most, such as a path.

Portal works the title out with the default vars when it reads the view, so a var
that doesn't exist, or a result that is `null`, a list, or a map, is an error
then. If it fails later, with other values, the title bar shows the label, and
the [error log](using-portal.md#the-error-log) says why.

## List commands

A view's list command is a shell command that prints its items. In the default
`lines` format, each non-empty stdout line becomes an item's ID and name:

```toml
default_action = "open"

[actions]
open = { run = "cd -- {{name}}", mode = "handoff" }

[list]
command = '''
find "$HOME" -maxdepth 4 \
  \( -path "$HOME/Library" \
     -o -path "$HOME/.Trash" \
     -o -path "$HOME/.cache" \
     -o -name node_modules \
     -o -name target \) -prune -o \
  \( -name .git \( -type d -o -type f \) -prune -print \) |
  sed 's#/.git$##'
'''

[table]
show_header = false

[[table.columns]]
selector = "name"
width = "fill"
```

Commands run through `/bin/sh -c`, so roots, exclusions, and other choices stay
in the command rather than becoming Portal options. Output is read and rendered
line by line, and a non-zero exit is reported with its stderr. Bytes that aren't
UTF-8 show as `�`, so an ID that has any won't reach a command as it was, and two
IDs that differ only in such bytes become one row.

List, details, and score commands have no terminal, so they can't prompt for
input. Cancelling one, by reloading, leaving its sort, or quitting, also stops
everything it started. Actions that have started are cancelled only by quitting,
which also drops those still waiting for a turn, so Portal warns you first and
leaves on the second try.

A command may leave a process running after it ends, as `open-something &` does.
An action is done once its own command has ended. The output of the others is
read until nothing has it open, so there send the output of such a process
elsewhere, as in `open-something >/dev/null &`.

For structured output, declare the format: TSV needs column names and an
identity field, while JSONL carries field names in each object and needs only
the identity field.

```toml
[list]
command = "my-package-query"
format = "tsv"
fields = ["id", "name", "current", "latest"]
key_field = "id"
# delimiter defaults to a tab
```

JSONL records with the same key update the same item; a `null` value clears that
field.

A view can set `search_fields` to choose which fields fuzzy filtering searches;
otherwise it searches `name`. Incremental search (`/` and `?`) instead matches
the text shown in the row as a substring with smart case.

### Reading a long list as you scroll

`lazy = true` reads a few screens past the cursor and then stops, for a list too
long to read when its view opens. Portal can't filter or sort what it hasn't
read, so the list command does both:

```toml
[vars]
grep = ""
direction = ""

[list]
lazy = true
filter_var = "grep"
command = 'git log $direction ${grep:+--grep="$grep"} --format=%h%x09%s'
format = "tsv"
fields = ["id", "subject"]
key_field = "id"

[sorts.oldest]
vars = { direction = "--reverse" }
```

The filter and the sort look different because you type a filter's value, while
the view's author writes a sort's: [`filter_var`](#letting-the-list-command-filter)
names the var that gets whatever you type, and a
[sort's `vars`](#letting-the-list-command-sort) says what each var gets. A lazy
view without `filter_var`, or with a `field` or `score` sort, is an error.

The built-in [`git-commits`](built-in-views.md#git-commits) view is one, in full.

Nothing is sent to the command, which needs no paging of its own. When Portal
stops reading, the pipe between them fills and the command waits, as with
`git log | less`. A script that pages through an API works the same way: print a
page, then get the next. The status bar counts the rows read so far, as
`1 of 200+`, and loses the `+` once the list has ended.

Only moving through the list reads more of it:

- Scrolling down reads on, and `jump_bottom` (`G`) goes to the last row read,
  which reads a few screens more. That isn't the end of the list, and `G` again
  goes on.
- A [search](using-portal.md#searching-and-filtering) looks only through the rows read.
- A reload reads as far as the cursor and any selected rows were, and a few
  screens more.

The one exception is the [`select`](actions.md#going-to-another-view) of an action that
opened the view, which reads until its row turns up. Moving the cursor or `Esc`
gives up on it.

An action with `run_on = "matching"` needs the whole list, so it runs only on
one short enough to have been read to its end.

A lazy list has its costs. The command stays, waiting, for as long as its view is
open or in the history behind `[` and `]`. It also runs ahead of what is shown by
what fits in the pipe, often 64 KB, so a script may get several pages before you
scroll to any. And the whole list is kept in memory once read.

### Letting the list command filter

For a list too big to filter in memory, or a source that searches better than a
fuzzy match, `filter_var` names a var the filter text is written to:

```toml
[vars]
grep = ""

[list]
filter_var = "grep"
command = 'git log ${grep:+--grep="$grep"} --format=%h%x09%s'
format = "tsv"
fields = ["id", "subject"]
key_field = "id"
```

Applying a filter then runs the list command again with that var set, stopping a
run still going, along with everything it started. The text arrives exactly as
typed, in the environment like any var: quote it (`"$grep"`), and don't `eval`
it. The same text applied again runs nothing; `Reload` always lists again.

Portal filters nothing itself in such a view, so every listed row matches, in the
order listed or sorted, and the status bar gives no total. `/` still searches the
rows listed. The var must be declared with a string as its default, which is the
filter the view opens with, as is a value given by `with`; a
[startup filter](actions.md#default-action) wins over both, and `Esc` empties it. In an
expression, `vars.grep` reads the filter in effect.

The old rows stay until the new list has a row, and the rest stream in after it.
So until then, or for good if the command fails or you
[stop it](using-portal.md#stopping-a-list-thats-loading) before that, they are another filter's.
The status bar then says `outdated`, and an action with `run_on = "matching"` doesn't
run. The current row and selected rows can still be acted on. Applying the filter
those rows were listed for makes them current again.

The cursor stays on its row if that is among the first new ones. Otherwise it
goes to the top, and returns to its row if that turns up later, unless by then
you have moved it, or copied from or run an action on the row it's on. Portal
reads no further to find it. As on a reload, rows no longer listed leave the
selection, so a new filter can drop selected rows, and
the status bar says how many. A
[sort that sets vars](#letting-the-list-command-sort) lists again in the same
way, and leaves rows outdated in the same way, as does a
[`set` action](actions.md#setting-the-views-vars).

A row listed again keeps what it had for any field the new list leaves out,
which here may be from another filter. For a field that no longer applies,
print `null` in a JSONL record, or leave the TSV column empty.

A startup filter is set before the list command first runs, and so is the query
of `portal --list`, which [shell completion](using-portal.md#shell-integration) uses. Completion
offers each row's first search field, so it only finds rows again if the command
matches that field.

## Item details

When listing items is quick but describing them is slow, split the two. The
list command prints the items, and an optional `details` command then runs once
per item to add fields:

```toml
[list]
command = 'ls -d "$HOME"/code/*'

[details]
command = '''
branch=$(git -C {{id}} branch --show-current 2>/dev/null)
jq -cn --arg branch "$branch" '{branch: $branch}'
'''
```

Each run prints one JSON object, which is merged into that item; `null` clears a
field, and printing nothing adds none.

Details run several at a time, and only while the view is on screen. `load`
says which items get them:

```toml
[details]
load = "manual"
```

| `load` | Details run for |
|---|---|
| `"visible"` (default) | Rows on screen, with more as you scroll |
| `"manual"` | Only rows you ask for, as described under [Refreshing](#refreshing) |
| `"all"` | Every row, those on screen first |

`"manual"` is for details that are slow, limited, such as by an API's rate
limit, or not usually needed. It works on a built-in view too: to try it on
`git-repos`, put that line under `[views.git-repos.details]` in `config.toml`.

A field details haven't reported yet reads as `null`, so a row shows nothing
for it until its details arrive, unless an expression says otherwise (see
[Columns](#columns)). A row keeps its old details until new ones replace them.
Sorting by a field that only details provide isn't reliable unless every row's
details load with `"all"`, and even then only once they have arrived. Prefer a
field the list command returns, or a `score` sort to compute the order lazily
when that sort is chosen.

## Refreshing

Refresh updates details; reload runs the list command again.

| Key | No filter | Filter on |
|---|---|---|
| `r` | The current item's details | The same |
| `R` | Details of all items | Details of matching items |

Where the [list command filters](#letting-the-list-command-filter), every listed
row matches, so `R` is the same either way.

Refreshing fetches details as `load` says: in a `"visible"` view, those of rows
off screen wait until you scroll to them.

A `"manual"` view loads none when it lists its rows, so they are asked for:

- `r` loads the current row's details.
- `R` loads those of the matching rows: the ones on screen, then others as you
  scroll to them.
- An action with `refresh = "details"` loads those of the rows it ran on.

After that, a reload, or an action that [invalidates](actions.md#invalidating-another-view)
the row, refreshes them. Rows never asked for are left alone.

Refresh never runs the list command again. A view without details has nothing to
refresh, so `r` and `R` do nothing there. `Reload` is the explicit list
operation: it runs the list command again, then refreshes details and sort
scores. Choose "Reload everything" in the `a` picker's **View** tab (and **All**), or
bind a key to `reload` (it has no default key).

A reload of rows that aren't `outdated` keeps the rows and cursor in place until
the new list is complete, and keeps the old list if the list command fails.
Running actions carry on. A
[lazy list](#reading-a-long-list-as-you-scroll) takes the old one's place once
it has been read as far as the cursor and any selected rows were, and a few
screens more.

An action that changes the list of a view you've left, with `refresh = "list"` or
with [`invalidates`](actions.md#invalidating-another-view) and no `item`,
reloads it when it's next shown, and runs nothing for it before then.

Until a list has ended without failing, its rows may be only part of it. The
status bar says so with a `+`, as `3 of 12+`, and an action with `run_on = "matching"`
doesn't run. This is so while a view is first being listed or a new filter or
sort is streaming in, after such a listing failed or a reload cut it short, and
for a list you [stopped](using-portal.md#stopping-a-list-thats-loading).

While a picker or a [question](actions.md#asking-first) is open, the list holds still:
commands carry on, and what they send is taken in when it closes, so an action
runs on what you were looking at. A long list still loading gets no more than
a few thousand rows further.

A failed list command opens the error log, except while you're typing a filter
or search, where the popup would take your next key. The error is logged all the
same, and the [status bar](using-portal.md#the-title-and-status-bars) counts it beside the
prompt, as `⚠ 1`.

A startup filter such as `portal stickr` can skip the list: see
[default action](actions.md#default-action).

## Sorting

A view can declare sorts, which `s` cycles through and `S` chooses from a
picker. Each orders by one thing: a `field` the list command returns, the scores
a `score` command prints, or `vars` for a
[list command that sorts](#letting-the-list-command-sort):

```toml
default_sort = "frecency"   # without it, the view starts unsorted

[sorts.name]
field = "name"

[sorts.frecency]
label = "most used"         # what the title bar and picker say; the name if unset
score = "command -v zoxide >/dev/null || exit 0; zoxide query --list --score"
order = "desc"              # for field and score; the default is "asc"
```

A view without `default_sort` starts unsorted, in the order the list command
printed its items, and the right of the title bar is empty. `s` goes from
unsorted to the first sort, then cycles and wraps among the sorts. `S` opens a **Sorts**
picker listing them by label, marking the one in effect `(current)` (none is
marked when unsorted), filtering by label or sort name, and applying the chosen
sort by its name. Choosing the sort already in effect does nothing and doesn't
run its score command again. A view with no sorts shows "This view has no sorts"
in the status bar and does nothing for either key.

The `unsort` action clears the active sort so items return to the order listed and
cancels any running score command. It has no default key; bind one in
`[keybindings]` if you want it, such as `"u" = "unsort"`, or choose it from the
`a` picker's **View** tab. Unsorted is not a sort-picker entry or a cycle step,
and neither `Esc` nor `clear` changes the sort.

A score command prints a number, whitespace, and an item ID on each line, which
is the shape `zoxide query --list --score` and `du -sk` print. It runs only
while its sort is in effect: when you first switch to it, and again whenever the
list command runs again, as for a reload, a
[filter it applies](#letting-the-list-command-filter), or a
[sort's vars](#letting-the-list-command-sort). Switching away cancels it. Items
with no score or field value go last, in the order they were listed. A view
without sorts keeps the order they were listed in.

A view with no rows yet that has a `field` or `score` sort in effect shows none
until the list command has ended, and the score command too, so that rows don't
move once they're on screen. A slow command therefore leaves the view empty,
though [`Esc`](using-portal.md#stopping-a-list-thats-loading) shows what has come.
Without such a sort, rows show as they are printed, as they do with a `vars`
sort, which includes every [lazy list](#reading-a-long-list-as-you-scroll). Rows
already showing stay through a reload, and are reordered when new scores arrive.

While filtering, the best matches come first and the sort settles ties. Where
the [list command filters](#letting-the-list-command-filter), the sort alone
orders the rows.

### Letting the list command sort

For a list too long to sort in memory, or an order only its source knows, a sort
can set `vars` and run the list command again:

```toml
[vars]
direction = ""

[list]
command = 'git log $direction --format=%h%x09%s'
format = "tsv"
fields = ["id", "subject"]
key_field = "id"

[sorts.oldest]
vars = { direction = "--reverse" }
```

Rows keep the order they are printed in, so such a sort takes no `order`. Each
name in `vars` is a [var](#variables) the view declares, other than its
`filter_var`, and each value is text. The vars arrive in the environment like
any others: `$direction` is left unquoted here so that when empty it is no
argument at all.

While the sort is in effect its values stand in for the vars, for every command
of the view and for `vars` in an action's
[expressions](actions.md#going-to-another-view). Leaving it, for another
sort or with `unsort`, puts back what each var held: its default, or what the
view was [opened with](actions.md#going-to-another-view). What a sort sets doesn't go on
to other views.

The list command runs only when a var's value changes, so switching between two
`field` sorts runs nothing, while leaving a `vars` sort for one lists again. A
view whose `default_sort` has `vars` uses them from its first listing, as does
`portal --list`. Switching stops a run still going, and rows, cursor, and
selection behave as with a
[list command that filters](#letting-the-list-command-filter): the status bar
says `outdated` until the rows are the ones listed for the sort in effect.

## Columns

A column shows either one element, written in the column itself, or several in
`elements`. An element has a `selector` that finds a raw value, a `format` that
turns it into text, and a `class` that styles it:

```toml
[[table.columns]]
header = "Branch"
selector = "branch"
format = '{value != null ? value : "..."}'
class = '{value == "main" ? "success" : ""}'
width = "pct:20"

[[table.columns]]
header = "Ahead/Behind"
width = "pct:12"
elements = [
  { selector = "ahead", format = '{value != null ? "↑" + string(value) : ""}', class = "warning" },
  { selector = "behind", format = '{value != null ? "↓" + string(value) : ""}', class = "error" },
]
```

Each of the three is either **literal text** or **one expression**, written
between curlies as a whole field: `"{item.branch}"` is an expression and
`"branch"` is text. Text and expressions don't mix in one field, so build text
inside the expression (`'{"↑" + string(value)}'`), not around it.

- `selector` (required) is a field name, or an expression that gives the raw
  value, such as `'{item.owner + "/" + item.name}'`.
- `format` is the text to show: literal text, or an expression whose result is
  shown as it is. Without one, the raw value is shown. `null` and `""` show
  nothing, and the element drops out of the row, but `0`, `false`, and empty
  lists show as themselves. A tab shows as a space; copying and commands still
  get the tab. A boolean shows as `true` or `false`; to show something else,
  map it with a condition, such as `'{value == true ? "S" : ""}'`.
- `class` is one of the [theme classes](config.md#theme), or an expression that gives
  one, or `""` for none.

Expressions are [CEL](https://cel.dev). They see `item`, the item's fields as a
map, and in `format` and `class` also `value`, the selector's raw result. A field
the item doesn't have, or hasn't loaded, is `null`, so `item.branch` never fails
for want of one; there is no separate loading state. Because CEL is strict,
conditions must be booleans (`value != null ? ...`, not `value ? ...`; a `null`
or missing flag is not `false`, so write `value == true`) and joining a number
to text needs `string(value)`. Arithmetic needs both sides to be the same
type, so `item.size * 2` fails when `size` is a decimal such as `1.5`: write
`item.size * 2.0`, or convert with `double(...)` or `int(...)`. Comparisons mix
them freely. JSON whole numbers are ints. Portal adds three functions, since CEL has no
`printf`:

| Function | Result |
|---|---|
| `fixed(number, digits)` | The number with that many decimals: `fixed(1.5, 2)` is `"1.50"`. `digits` is from 0 to 100 |
| `truncate(text, max)` | The text cut to `max` characters, ending in `…` if it was cut |
| `absolute(path)` | The path from the root, with `.` and `..` worked out as text, without looking at the disk. A relative one starts where Portal did: `absolute("./..")` is the directory above |

Expressions are checked when the view loads, and a mistake is reported with its
place, such as `views.repos.table.columns[1].elements[0].format`. One that fails
when a row is prepared shows `⚠` in the cell and is listed in the errors (`e`)
once for each time a view is opened, and the rest of the screen carries on.

A column is one element or `elements`, not both. `joiner` is for `elements`
only.

Column options: `width` (required), `header` (required when `show_header` is
on, as it is by default), `joiner` (default `" "`), and `align` (`"left"`, the
default, `"center"`, or `"right"`). Widths: `"auto"` (as wide as the widest content shown so far, so it grows as you scroll to wider rows and doesn't shrink back until the rows change), `"fill"`
(remaining space), `"pct:N"` with N up to 100, `"min:N"`, `"max:N"`, or an exact integer.

Columns are two cells apart. A view changes that with `column_spacing`, which
needs no copy of its columns:

```toml
[table]
column_spacing = 1
```
