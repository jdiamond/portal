# Portal

A terminal UI for lists you define with shell commands: browse them, filter
them, and act on what you pick.

Everything Portal lists comes from a **view**, a few lines of TOML that say what
the items are, what to show about them, and what you can do with them. Out of the
box it lists the directories below you. The rest is up to you, with some views
to copy from.

Portal tries to do no work you haven't asked for, on the network or on disk:

- A view runs nothing until you first show it.
- Details are fetched for the rows on screen. A view can fetch only the selected
  one instead, or all of them.
- A sort's command runs only while you're using that sort.
- Cancelling a command also stops everything it started.
- Portal makes no network calls of its own. A view's commands do what they say:
  `repos` uses the network only when you fetch or pull, and `npm-global` asks
  the registry when you open or reload it.

## Why

I wanted a customizable view of my repositories. [zoxide](https://github.com/ajeetdsouza/zoxide)
gets me back to places I've been, but not to a repository I cloned a minute ago
or a worktree an agent just created. I also wanted one screen showing the state
of all of them. I tried building that with [fzf](https://github.com/junegunn/fzf)
and [television](https://github.com/alexpasmantier/television). Both are great;
I wanted a slightly different set of features, and Portal is what came out.

## Quick start

```bash
cargo install --path .
portal            # or `p`, see shell integration
portal stickr     # one match jumps straight there; several open the list
```

With no config, Portal shows the [`dirs`](config/views/dirs.toml) view: every
directory below the one you're in, leaving out hidden ones, `node_modules`,
`target`, and `~/Library`. `Enter` goes to the selected one (which needs
[shell integration](#shell-integration)), `s` sorts by frecency (with zoxide) or
by name, and `Tab` shows the examples.

To leave out other directories, set them in `~/.config/portal/config.toml`:

```toml
[views.dirs.vars]
skip = ["node_modules", "target", "~/Library", "vendor"]
```

## A view of your own

A view needs a command that lists things. Give it an action and you have
something useful. Save this as `~/.config/portal/views/hosts.toml` to connect to
the hosts in your SSH config:

```toml
[views.hosts]
default_action = "connect"

[views.hosts.source]
command = '''awk '$1 == "Host" && $2 !~ /[*?]/ { print $2 }' "$HOME/.ssh/config"'''

[views.hosts.actions]
connect = { run = "ssh {{name}}", mode = "handoff" }
```

Views can also have columns filled in by a second command, sorts, and keys of
their own, all described below.

## Examples

The `examples` view lists the views that come with Portal. `Enter` reads one,
and `i` copies it to `~/.config/portal/views/`, where it's yours to change. It
loads the next time Portal starts. A copy doesn't change when Portal is updated;
to follow Portal's version instead, list `builtin:NAME` in
[`view_files`](#adding-views).

| Example | Lists | Needs |
|---|---|---|
| [`dirs`](config/views/dirs.toml) | Directories below the current one | |
| [`repos`](config/views/repos.toml) | Directories and their Git status | `git`, `jq` |
| [`npm-global`](config/views/npm-global.toml) | Outdated global npm packages, upgraded with `u` | `npm`, `jq` |

### `repos`

It lists the directories in the folder you start Portal in, whether or not
they're Git repositories.

| Key | Action in `repos` |
|---|---|
| `Enter` | Go to the directory (with zoxide's `z` if your shell has it) |
| `a` | Choose from all actions |
| `f` / `F` | Fetch the selected repo / all visible repos |
| `p` / `P` | Pull (fast-forward only) the selected repo / all visible repos |
| `r` | Refresh the selected repo's status |
| `R` | Reload the list and status; with a filter on, only refresh matches |
| `l` | Open Lazygit |
| `s` | Sort by frecency or by name |

To see the same repositories from anywhere, list where they are in
`~/.config/portal/config.toml`:

```toml
[views.repos.vars]
dirs = ["~/code/*", "~/work/*/*", "~/worktrees/*/*", "~/dotfiles"]
```

`~` and `*` are expanded, and a row's name is its path below the part of the
pattern before the first `*`.

## Adding views

`view_files` in `~/.config/portal/config.toml` says which views to load:

```toml
view_files = [
    "builtin:repos",     # ships with Portal, so it updates when Portal does
    "views/*.toml",      # relative to the config file
    "~/work/portal/*.toml",
    "builtin:examples",
]
```

The order is the `Tab` order, and Portal starts on the first view. A `*` matches
within one file or directory name, and matches are sorted by name. Without
`view_files`, the list is:

```toml
view_files = ["views/*.toml", "builtin:dirs", "builtin:examples"]
```

So you can add a view by dropping a file into `~/.config/portal/views/`, and
Portal starts on yours, or on `dirs` if you have none. Setting `view_files`
replaces that list.

The global keys and theme are in [`config/defaults.toml`](config/defaults.toml).
Those and the `builtin:` views are embedded in the binary, so editing them in
this repository takes effect after `just install`.

A view file holds one or more `[views.NAME]` tables and nothing else. You can
also write them in `config.toml`. Quote a name that has spaces:
`[views."git dirs".source]`.

To try a view without listing it:

```bash
portal --view-file path/to/view.toml
```

This adds the file's views for one run and starts on its first. Repeat
`--view-file` to add more, or use `--view NAME` to choose where to start. For a
rarely used view, make an alias:

```bash
alias deploys='portal --view-file "$HOME/.config/portal/adhoc/deploys.toml"'
```

`--config PATH` uses another config file, and relative `view_files` entries are
resolved beside it.

## Customizing views

Every definition of a view with the same name is merged into one, so a change
only needs to say what differs. With `repos` loaded, in `config.toml`:

```toml
[views.repos.vars]
dirs = ["~/src/*"]

[views.repos.actions]
lazygit = false             # remove an action and its keys

[views.repos.actions.pull]
help = "Fast-forward"       # change one setting of an action

[views.repos.keybindings]
"g" = "fetch"               # add a key
"P" = false                 # remove one
```

- Tables merge key by key. Other values, including lists (such as
  `table.columns`) and scripts, are replaced whole.
- `false` removes an action, a sort, a key (global keys too), `default_action`,
  `default_sort`, or `details`.
- A name that matches no loaded view defines a new one, which needs a
  `source.command`.

Definitions apply in this order, later ones winning:

1. `builtin:` views, so your files override them wherever they're listed.
2. Files listed in `view_files`, in order, then `--view-file` files.
3. Files among those whose names end in `.local.toml`.
4. `config.toml`.

Small changes fit in `config.toml`. For larger ones, or to tweak a view file you
share with others without editing it, use a `.local.toml` file beside it, such
as `views/repos.local.toml`.

### Variables

A view's `vars` become environment variables for its source, details, and
foreground and background actions. A list arrives as one entry per line:

```toml
[views.hello.vars]
names = ["ada", "grace"]

[views.hello.source]
command = 'printf "%s\n" "$names"'
```

Values are single-line strings, numbers, booleans, or lists of them. `PATH`,
`HOME`, `IFS`, `ITEM`, `ITEM_NAME`, `PORTAL`, and `PORTAL_CONFIG_DIR` can't be
used as names.

Portal sets the last two for every view: the path of the running `portal`, and
the folder of its config file. The `examples` view uses them with `portal
--list-examples` and `portal --print-example NAME`.

## Sources

A view's source is a shell command that lists its items. In the default `lines`
format, each non-empty stdout line becomes an item's ID and name:

```toml
[views.git-dirs]
default_action = "open"

[views.git-dirs.actions]
open = { run = "cd -- {{name}}", mode = "handoff" }

[views.git-dirs.source]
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

[views.git-dirs.table]
show_header = false

[[views.git-dirs.table.columns]]
elements = ["name"]
width = "fill"
```

Commands run through `/bin/sh -c`, so roots, exclusions, and other choices stay
in the command rather than becoming Portal options. Output is read and rendered
line by line, and a non-zero exit is reported with its stderr.

Source, details, and sort commands have no terminal, so they can't prompt for
input. Cancelling one, by reloading, leaving its sort, or quitting, also stops
everything it started. Actions that have started are never cancelled. Those
still waiting for a turn are dropped if you quit, so Portal warns you first and
leaves on the second try.

For structured output, declare the format: TSV needs column names and an
identity field, while JSONL carries field names in each object and needs only
the identity field.

```toml
[views.packages.source]
command = "my-package-query"
format = "tsv"
fields = ["id", "name", "current", "latest"]
key_field = "id"
# delimiter defaults to a tab
```

JSONL records with the same key update the same item; a `null` value clears that
field.

A view can set `search_fields` to choose which fields fuzzy filtering searches;
otherwise it searches `name`.

## Item details

When listing items is quick but describing them is slow, split the two. The
source lists the items, and an optional `details` command then runs once per
item to add fields:

```toml
[views.branches.source]
command = 'ls -d "$HOME"/code/*'

[views.branches.details]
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
[views.repos.details]
load = "selected"
```

| `load` | Details run for |
|---|---|
| `"visible"` (default) | Rows on screen, with more as you scroll |
| `"selected"` | The row under the cursor, once it rests there |
| `"all"` | Every row, those on screen first |

A column element's `loading_value` shows while details are on the way. Sorting
by a field that details provide only orders the items fetched so far, so use
`"all"` for such a view.

## Refreshing

| Key | No filter | Filter on |
|---|---|---|
| `r` | The selected item's details | The same |
| `R` | Reload: list again, then details and sort scores | Details of matching items, without listing again |

Refreshing never fetches more than `load` would. In a `"selected"` view, other
rows keep their old values, dimmed, until the cursor reaches them.

A view without details has nothing to refresh per item, so both keys reload it.
"Reload everything" is also in the `a` menu, for reloading while filtered, and
you can bind a key to `reload`.

A reload keeps the rows and cursor in place until the new list is complete, and
keeps the old list if the source fails. Running actions carry on.

A startup query such as `portal stickr` can skip the list: see
[default action](#default-action).

## Actions

Actions are a view's own commands:

```toml
[views.packages.actions]
upgrade = { run = "npm install -g {{name}}@latest", mode = "foreground", refresh = true }
fetch_all = { run = "git -C {{path}} fetch --quiet", mode = "background", all = true, refresh = "details" }

[views.packages.keybindings]
"u" = "upgrade"
"F" = "fetch_all"
```

A key binding is optional. Press `a` to list every action for the selected item,
type to narrow the list, and press `Enter` to run one. `Shift+Enter` opens the
same menu in terminals that can tell it apart from `Enter`, such as Ghostty,
kitty, and WezTerm; tmux needs `extended-keys` set up for it.

`{{field}}` is replaced with the selected item's field, here and in `details`.
Values arrive already shell-quoted, so don't put quotes around a placeholder,
and a literal `}}` elsewhere in the command is rejected. The variables `ITEM`
(the `path` field, or else the item's ID) and `ITEM_NAME` are also set. Commands
run in the `path` directory when an item has one.

| Option | Meaning |
|---|---|
| `mode` | See [shell modes](#shell-modes) |
| `all = true` | Run once for each visible item (background only) |
| `refresh = true` | Rerun the view's source afterwards (foreground only) |
| `refresh = "details"` | Rerun details for the items it ran on |
| `help` | Label in the action menu and `?` popup |

See [`config/views/npm-global.toml`](config/views/npm-global.toml) for a complete view.

### Default action

A view can name the action that `Enter` runs:

```toml
[views.repos]
default_action = "open"

[views.repos.actions.open]
run = "cd -- {{path}}"      # always cd, even if zoxide is installed
mode = "handoff"
```

In a view without one, `Enter` opens the action menu.

When a startup query matches a single item and the default action is a
`handoff`, Portal runs it straight away, without opening the list or running any
details. Other modes always show the list first.

## Sorting

A view can declare sorts, which `s` cycles through. Each orders by an item
field, or by scores from a command:

```toml
[views.repos]
default_sort = "frecency"   # the first sort if unset

[views.repos.sorts.name]
field = "name"

[views.repos.sorts.frecency]
command = "command -v zoxide >/dev/null || exit 0; zoxide query --list --score"
order = "desc"              # the default is "asc"
```

A score command prints a number, whitespace, and an item ID on each line, which
is the shape `zoxide query --list --score` and `du -sk` print. It runs only
while its sort is in effect: when you first switch to it, and again when the
view reloads. Switching away cancels it. Items with no score or field value go last, in the order
the source listed them. A view without sorts keeps the source's order.

While filtering, the best matches come first and the sort settles ties.

## Columns

Each column holds a list of **elements**; every element renders one field of the
item (or nothing: empty elements compact away and the joiner skips them).

The `repos` view provides these fields:

| Field | Value |
|---|---|
| `name` | Short display name |
| `search_name` | Path relative to home |
| `path` | Full path |
| `is_git` | Boolean: the directory is a repository |
| `branch` | Current branch or detached HEAD hash |
| `upstream` | Upstream ref (e.g. `origin/main`) |
| `ahead` / `behind` | Commit count vs upstream (empty when 0 or no upstream) |
| `even` | Boolean: upstream exists and counts are 0/0 |
| `staged` / `modified` / `untracked` / `conflict` | Booleans from `git status` |
| `stash` | Stash count (empty if 0) |

Elements are a plain field name or a full table:

```toml
{ selector = "branch",       # required: the field
  style = "branch",          # theme key (default: the selector name)
  prefix = "", suffix = "",  # wrap the value
  value = "",                # literal replacement (booleans' glyph; "" = hide)
  empty_value = "",          # shown when known-absent (default: nothing)
  loading_value = "..." }    # shown until details arrive (default: nothing)
```

Boolean fields have no natural text, so give them a `value` glyph or they render
nothing. Column options: `header` (required when `show_header = true`), `joiner`
(default `" "`), `width`, `align`. Widths: `"auto"` (size to content), `"fill"`
(remaining space), `"pct:N"`, `"min:N"`, `"max:N"`, or an exact integer.

Columns are two cells apart. A view changes that with `column_spacing`, which
needs no copy of its columns:

```toml
[views.repos.table]
column_spacing = 1
```

## Theme

Semantic colors make the table scannable at a glance: behind = red,
ahead = yellow, even = dim, conflicts = red bold, stash = blue.
Customize any key in `~/.config/portal/config.toml`:

```toml
[theme]
selected = "black on cyan bold"
header = "cyan bold"
border = "darkgray"
footer = "white"
behind = "red"
ahead = "yellow"
even = "darkgray"
conflict = "red bold"
stash = "blue"
stale = "dim"      # rows showing values from before a refresh
```

Values are `"fg [on bg] [modifiers]"` — colors from ratatui's named,
hex, or indexed set; modifiers: `bold`, `dim`, `italic`, `underline`,
`reversed`, `crossed_out`. Omitted keys keep the built-in default.

## Switching views

If you define more than one view, press `Tab` to cycle between them or `v` to
open the view picker. Only the starting view loads at launch. Another view runs
its commands the first time you show it, and keeps its results while you're
elsewhere. In the picker, use `j`/`k` or the arrow keys, then press
`Enter` to switch or `Esc` to cancel.

Press `/` to filter the active view's search fields. Press `Esc` to clear.

## Keybindings

Press `?` in the TUI to see the keys in effect. A view's keys are listed under
its name.

There are two levels, with the same syntax. A view's `[views.NAME.keybindings]` apply
only while it is on screen and take precedence over the global `[keybindings]`,
which belong in `config.toml`. A view key can name one of the view's actions, a
global command, or a built-in such as `quit`.

Global keys:

```toml
[keybindings]
"j" = "navigate_down"
"<Down>" = "navigate_down"
"v" = "select_view"
"r" = "refresh_selected"
"R" = "refresh"
"s" = "next_sort"
"q" = "quit"
"<Enter>" = "default_action"
"a" = "action_menu"
"l" = { shell = "lazygit", mode = "foreground" }
"n" = { shell = "nvim .", mode = "foreground" }
"o" = { shell = "open .", mode = "background" }
```

Key notation: single chars (`j`, `q`) or angle-bracket names (`<Enter>`,
`<S-Enter>`, `<Esc>`, `<Down>`).

### Shell modes

- `"foreground"` — suspend the TUI, run the command, then return. Good for `lazygit`, `nvim`, `git log`.
- `"background"` — the TUI stays active; a failure is reported against its item. Good for `git fetch`, `open .`.
- `"handoff"` — portal writes a shell script with `ITEM` and `ITEM_NAME` variables plus your command, then quits. The shell wrapper `source`s the script, so the command can change your shell's directory.

## Shell integration

Add to `~/.zshrc`:

```zsh
eval "$(portal --init zsh)"
```

This defines a `p()` wrapper function and sets up fuzzy tab completions for
both `p` and `portal`. Completions run the starting view's source (`portal
--list`) and match the same `search_fields` as filtering, so `p po<TAB>` can
complete to `p code/portal`.

Press `Enter` on a directory and portal writes the `open` command, with the path filled in, to the handoff file and quits. The wrapper `source`s it and you land there. Without the wrapper there is no handoff file, so Portal just quits. Arguments to `p` are forwarded to portal:

```bash
p proto    # launch portal pre-filtered to "proto"
```

## Design

- **Rust** + **Ratatui** TUI, with **tokio** running the view commands (each batch runs
  up to 8 details or 4 actions at once)
- No built-in data sources: listing, status, sorting scores, and actions are
  shell commands
- **TOML** config at `~/.config/portal/config.toml`
- No daemon and no hidden state
- Push and inline diffs deferred to lazygit (`l` key)

## Install

```bash
cargo install --path .
```

The `repos` view requires `git` and `jq` on PATH. Optionally `lazygit` for inline
repo work, and `zoxide` for frecency sorting and jumping with `z`.
