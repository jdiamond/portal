# Actions

What a view lets you do with its items, and what happens when you do.

There are four kinds of action, by which of these keys it has. It has exactly
one:

| Key | What the action does |
|---|---|
| `run` | Runs a shell command; see [running a command](#running-a-command) |
| `view` | Goes to another view; see [going to another view](#going-to-another-view) |
| `copy` | Copies text to the clipboard; see [copying a field](#copying-a-field) |
| `set` | Sets vars of the view; see [setting the view's vars](#setting-the-views-vars) |

Any of them can have `help`, its label in the action picker, and
[`when`](#when-an-action-applies), which says where it applies. The other options
belong to one kind, and are an error on another.

A key binding is optional. Press `a` to open the action picker, which holds
everything you can do here, with the keys for each: type to narrow the list, and
press `Enter` to run one. The picker has tabs by scope:

| Tab | Shows |
|---|---|
| **Item** | The view's actions that [apply](#when-an-action-applies) to the current item, with the default action `Enter` would run first, then those [written where a key is bound](config.md#keybindings) |
| **View** | Actions for the current view or session: reload, refresh details, refresh the current item's details, next sort, choose sort, clear the sort, toggle the current row's selection, select a range, show selected only, and clear the selection; then searching, filtering, clearing, and moving. Refresh entries are hidden when the view has no details |
| **Global** | App-wide actions: choose view, back, forward, choose theme, toggle filtering on Enter, toggle help, show error log, and quit |
| **All** | Item, then View, then Global |

The picker always opens on **All**, so with a `default_action`, `a` then `Enter`
runs it on the current item. `Tab` goes to the next tab and `Shift+Tab` to the
previous one, wrapping around. Switching tabs keeps the typed query and resets
the selection to the top match. Keys shown beside actions come from your keymap,
and unbound actions such as `unsort` appear with no key hint. A key that
[lists several actions](config.md#keybindings) is shown beside the one it would
run now. Choosing an action does what its key does. With no current item, such as
in an empty list or when the filter matches nothing, the **Item** tab holds only
what can still act: [`view`](#going-to-another-view) and
[`set`](#setting-the-views-vars) actions that read none, such as the one that
goes up from a directory, and `run` actions whose `run_on` takes the selection
(`"selected"`, or `"selected_or_current"`, with something selected). The keys that open the picker aren't listed in it, and
nor is `default_action`'s `Enter` in a view with no default, where it opens the
picker too. `Shift+Enter` opens the same picker in terminals that can tell it
apart from `Enter`, such as Ghostty, kitty, and WezTerm; tmux needs
`extended-keys` set up for it.

Actions belong to their view. If several views need the same command, define it
in each view's `[actions]`, or add it to each view through a `[views.NAME]`
table in `config.toml`.

## When an action applies

`when` says which rows an action applies to. Any kind of action can have one:

```toml
default_action = ["into", "edit"]    # `Enter` runs the one that applies

[actions]
into = { view = '{view.name}', with = { root = '{item.id}' }, when = '{item.kind == "directory"}' }
edit = { run = '${VISUAL:-${EDITOR:-vi}} {{id}}', mode = "foreground", when = '{item.kind == "file"}' }

[keybindings]
"l" = "into"                         # does nothing on a file
```

It is one expression in curlies, seeing what a
[`with` value](#going-to-another-view) does, and it must give `true` or `false`.
Where it gives `false`, the action's key does nothing, and the action picker
leaves it out. A goto, `copy`, or `set` action is judged by the current item. A
command is judged by each row [`run_on`](#running-a-command) gives, and runs on
those it applies to: `count` in its [question](#asking-first) counts only them.
With no current item, a `when` that reads `item` means the action doesn't apply.

[`default_action`](#default-action) and a [key](config.md#keybindings) can each
list several actions, and the first that applies runs.

A `when` that fails, or gives anything else, such as `null`, is reported in the
[error log](using-portal.md#the-error-log), and nothing runs: not on the other
rows, and not a later action of a list. The picker still lists such an action, so
that choosing it says what's wrong. For `run_on = "matching"`, the picker doesn't
try every row: it lists the action, and `when` is worked out when it's used.

## Running a command

An action with `run` runs a shell command:

```toml
[actions]
upgrade = { run = "npm install -g {{name}}@latest", mode = "foreground", foreground_pause = true, refresh = "list" }
fetch_all = { run = "git -C {{path}} fetch --quiet", mode = "background", run_on = "matching", background_limit = 4, refresh = "details" }

[keybindings]
"u" = "upgrade"
"F" = "fetch_all"
```

`{{field}}` is replaced with the current item's field, here and in `details`.
Values arrive already shell-quoted, so don't put quotes around a placeholder,
and a literal `}}` elsewhere in the command is rejected. Actions also get the
variables `ITEM` (the `path` field, or else the item's ID) and `ITEM_NAME`.
Details and actions run in the `path` directory when an item has one, except a
handoff, which runs where your shell is. If that directory doesn't exist, the
command doesn't run, and the error log says so.

| Option | Meaning |
|---|---|
| `mode` | See [shell modes](#shell-modes) |
| `foreground_pause = true` | Wait for `Enter` before returning from a [foreground](#shell-modes) command (default `false`) |
| `background_limit` | How many of the action's commands run at once in the background (default `1`, as with `xargs`, which is safe whatever the command does; never `0`). The limit holds however many times the action is run, for as long as Portal runs. With `1`, one run's rows go in the order listed |
| `run_on` | Which rows to run on: `"current"` (default), the row under the cursor; `"selected"`, every [selected item](using-portal.md#selecting-rows), shown or hidden, in the order selected; `"selected_or_current"`, those or the current row when none are selected; or `"matching"`, every row the filter leaves, once [the whole list](writing-views.md#refreshing) is there. A handoff takes only `"current"` |
| `unselect = true` | Unselect the items it runs on when it starts, after `when` picks them and any `confirm` is accepted; an item whose command couldn't be worked out stays selected (default `false`) |
| `refresh = "list"` | Run the view's list command again afterwards (not for a handoff), once, after the last item it ran on. If you've left the view by then, it runs when the view is next shown. This doesn't clear the selection; use `unselect` for that |
| `refresh = "details"` | Run details for the items it ran on |
| `refresh = false` | Refresh nothing (default) |
| `invalidates` | Make rows of another view stale; see [below](#invalidating-another-view) |
| `confirm` | Ask first; see [below](#asking-first) |

A setting for one mode is named after it, and has no effect in the others, so a
tweak can change an action's `mode` alone.

See [`config/views/npm-global.toml`](../config/views/npm-global.toml) for a complete view.

## Shell modes

- `"foreground"` — suspend the TUI, run the command (for [each selected item](using-portal.md#selecting-rows), if it says to), then return. `Ctrl+C` stops the command without quitting Portal. Good for `lazygit`, `nvim`, `git log`.

  With `foreground_pause = true`, on an action or an inline keybinding, Portal returns only after `Press Enter to go back to Portal` is answered, so the output can be read. It asks once, after the last row, whether the commands succeeded or failed, but not after `Ctrl+C` stopped them. `Ctrl+C` at the question goes back too. Upgrading in `brew` and `npm-global` does this.
- `"background"` — the TUI stays active; a failure is reported against its item, with what the command printed to stderr, in the status bar, with a hint for the errors log (`e`). Good for `git fetch`, `open .`.
- `"handoff"` — Portal quits and your shell runs the command, so it can change
  your shell's directory. Needs [shell integration](using-portal.md#shell-integration).

In the foreground, Portal leaves the screen once, runs the command for one row
after another, and returns after the last, refreshing once. A failure is
reported in the status bar and `e`, and the rest still run. `Ctrl+C` stops the
command running and the rows after it; Portal stays open. This is so for any
foreground action, on one row or many. A command that ends with status 130, as
programs that read `Ctrl+C` themselves do, stops the rest too.

A command ended by `SIGPIPE`, or with status 141, hasn't failed: what was reading
its output quit first, as a pager does when you leave it before the end. Nothing
is reported, the rest still run, and what the action refreshes is refreshed.

## Copying a field

An action with `copy` copies a value for the current item to the system
clipboard instead of running a shell command. The value is literal text or one
CEL expression in curlies, like a [`with` value](#going-to-another-view), seeing
what one does:

```toml
[actions]
copy_branch = { copy = '{item.branch}', help = "Copy branch" }
copy_head = { copy = '{item.head}' }

[keybindings]
"y" = "copy_branch"
```

A `copy` expression is compiled when the config loads, with mistakes reported at
the action's path. Copying applies only to the current item: it does nothing
when there is none, never runs for every item, and doesn't ask for
confirmation. On success a short `Copied` notice appears in the status bar; a
value that fails to evaluate, such as one that comes to `null` or a list, or a
clipboard that can't be opened (for example without a display) is reported in
the error log. Bind it with a key like
any view action, use it as `default_action`, or choose it from the action
picker's **Item** tab. There is no default key.

## Setting the view's vars

An action with `set` gives [vars](writing-views.md#variables) of the view on
screen new values, each written like a `with` value, and seeing what one does:

```toml
[vars]
hidden = false

[actions]
toggle_hidden = { set = { hidden = "{!vars.hidden}" }, help = "Show or hide hidden directories" }

[keybindings]
"." = "toggle_hidden"
```

`set` only sets: a toggle is an expression that says the opposite of what the var
holds. A var keeps the type of its default, so `!vars.hidden` works however
often it was set. To go through three values, write the expression, or an action
for each.

All the values are worked out from the vars as they are, and then set together,
so `{ a = "{vars.b}", b = "{vars.a}" }` swaps two. If any of them fails, such as
one that comes to `null`, a list, or text that doesn't fit the var's type,
nothing is set and the [error log](using-portal.md#the-error-log) says why. A
value that changes a var [lists the view again](writing-views.md#refreshing), as
a sort that sets vars does, and setting what is set already runs nothing.

A `set` action needs a current item only if a value reads `item`, and never runs
over several rows. Without `help`, the action picker describes one bound
straight to a key by its vars, such as `Set hidden`. It can't set a var the
view doesn't declare, its `filter_var`, or a var that one of its
[sorts](writing-views.md#letting-the-list-command-sort) sets. That is checked
when the view loads, except for an action in the global `[keybindings]`, which
is checked when it's used.

What is set stays with the view for as long as it is open, and is not a step in
the history: `[` and `]` return to a view as you left it. A view you go to gets
only what `with` passes, so to keep a setting, pass it on, as
`with = { hidden = '{vars.hidden}' }` does. A view that an action opens again,
rather than one you return to, starts with nothing set, while a reload keeps
what was set. An action that goes to the view you are in, opened with the same
values, puts back the vars that its `with` names, and leaves the rest as set.

## Asking first

An action with `confirm` puts a question over the list before it runs, and runs
only if you press `Enter` or `y`. Any other key, `Esc` included, declines, so
the question is the last thing between a keystroke and something you can't
undo. The exception is the keys that [scroll](using-portal.md#popups-that-scroll): they never
answer, and do nothing where the whole question fits.

```toml
remove = { run = 'git worktree remove {{path}}', confirm = '{"Remove worktree " + item.name + "?"}' }
```

The question is literal text or one expression in curlies, like an element's
fields. It sees what a `with` value does, and `count`,
how many items the action will run on. `item` is the current item if the action
will run on it, and otherwise the first item it will run on. `items` is every
item the action will run on, in order, each a map with the same fields as
`item`, so a question about several items can look at all of them, as
`items.exists(i, i.risk == "changes")` does. Those items are fixed when the
question is asked: the list
[holds still](writing-views.md#refreshing) until you answer. Nothing is asked when
there is nothing to run on. A question that fails, such as one that comes to `null`, is
reported and the action doesn't run.

When the action runs on more than one item — with `selected`, `matching`, or
`selected_or_current` when it resolves to several — Portal lists their names
under the question, one per line, using each item's `name` field or its ID if it
has none. Say what the action will do, such as `'{"Delete these files?"}'`; the
names are all listed, and the question popup scrolls when they don't fit. A
question for one item stays exactly as written.

A tweak in `config.toml` turns a question off for an action that has one:

```toml
[views.git-worktrees.actions.remove]
confirm = false
```

## Going to another view

An action with a `view` opens the view of that name, and `with`
hands it values from the current item. In a `repos.toml`:

```toml
[actions]
branches = { view = "branches", with = { repo = '{item.path}' }, help = "List its branches" }

[keybindings]
"b" = "branches"
```

and in `branches.toml` beside it:

```toml
[vars]
repo = "."      # what it lists when opened on its own

[list]
command = 'git -C "$repo" branch --format "%(refname:short)"'
```

Each name in `with` is a [var](writing-views.md#variables) of the view, and each value is what
to set it to, written like an [element's](writing-views.md#columns) fields: literal text, or one
expression in curlies. Here `$repo` is the current item's `path`. An expression
sees:

- `item`, the current item's fields.
- `vars`, the vars of the view you're leaving, as it was opened and with what its
  filter, [sort](writing-views.md#letting-the-list-command-sort), or
  [`set` actions](#setting-the-views-vars) have set since.
- `view.name`, the name of the view you're leaving.

An action that reads `item` needs a current one, and one that doesn't can run
without:

```toml
# Above the directory the view lists, even where it lists nothing.
up = { view = "dirs", with = { root = '{vars.root + "/.."}' } }
# The same text each time.
log = { view = "commits", with = { rev = "main" } }
```

`view` can be an expression too, seeing the same: the name of the view can come
from the item, a var, or the view you're in. A view that hands over its name can
be gone back to, even by a copy of it under another name:

```toml
# repos.toml
branches = { view = "branches", with = { repo = '{item.path}', repos_view = '{view.name}' } }

# branches.toml, which also has `repos_view = "repos"` in its `vars`
up = { view = '{vars.repos_view}' }
```

`'{view.name}'` alone opens the view you're in, such as for another directory.
Without `help`, the action picker calls a `view` expression `Go to another view`.

The result of a `with` value must be a single value: a `null`, such as `item.path` for an item
without one, or a list or map, is an error, and you stay where you are.

`cursor` is the ID of an item of the view you go to, to put the cursor on once
it's listed: as text or an expression like a `with` value. Going up from a
directory lands on the directory you left:

```toml
up = { view = "dirs", with = { root = '{absolute(vars.root + "/..")}' }, cursor = '{absolute(vars.root)}' }
```

An item the view doesn't list, or a `cursor` that comes to `null`, only leaves
the cursor at the top. Moving the cursor before the item arrives keeps it where
you put it. If you are in that view already, opened with the same values, the
cursor moves to the item without the view being listed again.

The view's own `vars` are its parameters, with defaults for when nothing is
passed, and values come only from these, never from a prompt. Loading checks
that the expressions compile. A view isn't read until you go to it, so what
`view` comes to, that there is a view of that name, and that it declares each var
in `with` are checked then. If not, the
[error log](using-portal.md#the-error-log) says why, and you stay where you are.

- The view is listed afresh each time, keeping its selection when the location
  is the same as the one it had: the same view name and the same explicit `with`
  values. A startup or default view is opened with none, so the first `view`
  action that opens it with an explicit value, such as an `up` action passing a
  `root`, counts as a different location and starts with no selection. `[` goes
  back to where you were, with your filter, search, cursor, and selection,
  including the original view and its selection, while history still leads to
  it; `]` forward again, and neither runs anything. A view opened with values
  that history no longer leads to is let go, with its selection.
- The title bar doesn't say by itself what a view was opened with. Two views of
  the same file opened with different values look alike there unless its
  [`title`](writing-views.md#the-title) tells them apart, as
  `title = '{"Branches: " + absolute(vars.repo)}'` does.
- A view gets only what `with` hands it, and its defaults for the rest. To keep
  being about the same repository, say so: `with = { repo = '{vars.repo}' }`.
- An action without `with` needs no current item, so it can go to a view that
  isn't about one.

Nothing comes back from the view you go to. Put the verb there: a view of a
package's versions gets the package as a var, and its action installs the one
chosen. The view you left isn't refreshed when you return, unless the action that
changed something says what it changed with `invalidates`; see below.

## Invalidating another view

An action that changes something shown in another view says which
rows with `invalidates`:

```toml
remove = { run = 'git worktree remove {{path}}', mode = "background", refresh = "list",
           invalidates = { view = "repos", item = '{absolute(vars.repo)}' } }
```

When it finishes, the rows of that view with those IDs have their details run
again the next time they're on screen, in every instance of the view that is
open, however it was reached. That includes views that
[extend](writing-views.md#basing-a-view-on-another) it, directly or through
others; naming a view that extends doesn't reach the one it extends. Here the
`Trees` count of a repository is right when you go back after removing one of
its worktrees. In a view with [`load = "manual"`](writing-views.md#refreshing),
only rows whose details were
asked for before run again. `view` is the name of a view, never an expression;
one that isn't open has nothing to run again, and isn't read. `item` is literal
text or an expression like a `with` value, where `item` is the item the action
ran on, and `vars` and `view` are of the view it ran in. It gives one ID or a
list of them. A
background action on several items names the rows of all of them, and it
invalidates once, after the last. Without `item`, the whole view is listed again
the next time it's shown. A handoff can't use it.

`refresh` says what an action changes in its own view; `invalidates` says what it
changes in another.

## Default action

A view can set `default_action`, the semantic default that the built-in
`default_action` key binding runs (`<Enter>` by default):

```toml
default_action = "open"

[actions.open]
run = "cd -- {{path}}"      # always cd, even if zoxide is installed
mode = "handoff"
```

It can list several, and the first that
[applies](#when-an-action-applies) runs; where none does, `Enter` does nothing:

```toml
default_action = ["into", "edit"]
```

In a view with actions but no `default_action`, `Enter` opens the action picker;
a view with no actions does nothing.

A view can also name the action a single startup filter match runs:

```toml
startup_single_match_action = "open"   # optional; false disables
```

The positional argument, such as `portal stickr`, is a startup filter: it
narrows the list, best fuzzy match first, or is handed to a
[list command that filters](writing-views.md#letting-the-list-command-filter). When it leaves
exactly one item, the list command finished without errors, and the effective
startup action is a `handoff` action without `confirm`, Portal runs it straight
away, without opening the list or running any details. Like any handoff, that
needs [shell integration](using-portal.md#shell-integration). Zero or several matches open the
TUI with the filter applied and the cursor on the first match, and no filter
prompt unless [`default_mode`](using-portal.md#searching-and-filtering) is `"filter"`. The
shortcut happens only at startup; filtering later never runs an action.

`startup_single_match_action` names one action of the view, and is validated
like `default_action`. Unset falls back to `default_action`;
`false` turns the shortcut off for that view. Top-level
`startup_single_match_action` is a boolean default for views whose own key is
unset after all overlays: absent or `true` runs `default_action`, and `false`
turns it off by default, with views opting in by naming an action:

```toml
# ~/.config/portal/config.toml
startup_single_match_action = false
```

To ignore every view's `startup_single_match_action` at once, set the global
veto `disable_startup_single_match_action = true`. `--no-startup-actions` does
the same for one run while still applying the startup filter:

```bash
portal --no-startup-actions stickr
```

Where the startup action has `confirm` or another mode, or doesn't
[apply](#when-an-action-applies) to the match, Portal opens the list with the
single match as the current item instead. Of a `default_action` that lists
several, the first that applies is the startup action. No details have run by
then, so a `when` that reads a [detail field](writing-views.md#item-details) finds
none. Precedence is CLI flag,
global veto, per-view `startup_single_match_action` (view file then config
overlay), global default, then `default_action`.
