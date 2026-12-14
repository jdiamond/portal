# Portal

Jump into local directories, with their git status at a glance.

Everything Portal lists comes from a **view**: shell commands that say what the
items are, what to show about them, and what you can do with them. The built-in
`repos` view is an ordinary one, defined in
[`src/defaults.toml`](src/defaults.toml).

## Quick start

```bash
cargo install --path .
portal            # or `p`, see shell integration
portal stickr     # one match jumps straight there; several open the list
```

The `repos` view lists `~/code/*`, `~/code/GitHub/*/*`, and `~/dotfiles`, git
repositories or not. It needs `git` and `jq`.

| Key | Action in `repos` |
|---|---|
| `Enter` | `z` into the directory |
| `f` / `F` | Fetch the selected repo / all visible repos |
| `p` / `P` | Pull (fast-forward only) the selected repo / all visible repos |
| `r` / `R` | Refresh status for the selected / all visible repos |
| `l` | Open Lazygit |

To list different directories, define your own view named `repos` (see
[adding views](#adding-views)). It replaces the whole built-in view, so start
from a copy of the one in `src/defaults.toml`.

## Adding views

Put a TOML file in `~/.config/portal/views/` and Portal automatically loads its
views. Files are read in filename order, so prefixes like `10-` and `20-` can
make the order explicit. A file can contain one or more `[[views]]` entries;
you don't need to add them to `config.toml`.

For a quick one-off test, pass a TOML file directly:

```bash
portal --view-file examples/npm-global-outdated.toml
```

Portal keeps your normal config and adds that file's views for this run,
starting on its first view. Repeat `--view-file` to add more files, or use
`--view NAME` to choose the starting view. Files passed this way are temporary;
they won't appear on normal launches unless also stored in the `views/`
directory.

For a rarely used view, store its file outside `views/` and make an alias:

```bash
mkdir -p ~/.config/portal/adhoc
# Save the view as ~/.config/portal/adhoc/npm-global.toml
alias npm-outdated='portal --view-file "$HOME/.config/portal/adhoc/npm-global.toml"'
```

View files are layered after `config.toml`; a later file with the same view
name replaces the earlier definition, including the built-in `repos`. If `--config PATH` selects a different
base config file, Portal looks for its automatic `views/` directory beside
that file.

## Sources

A view's source is a shell command that lists its items. In the default `lines`
format, each non-empty stdout line becomes an item's ID and name:

```toml
[[views]]
name = "Git directories"

[views.source]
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

[views.table]
show_header = false

[[views.table.columns]]
elements = ["name"]
width = "fill"
```

Commands run through `/bin/sh -c`, so roots, exclusions, and other choices stay
in the command rather than becoming Portal options. Output is read and rendered
line by line, and a non-zero exit is reported with its stderr.

For structured output, declare the format: TSV needs column names and an
identity field, while JSONL carries field names in each object and needs only
the identity field.

```toml
[views.source]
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
[views.source]
command = 'ls -d "$HOME"/code/*'

[views.details]
command = '''
branch=$(git -C {{id}} branch --show-current 2>/dev/null)
jq -cn --arg branch "$branch" '{branch: $branch}'
'''
```

Each run prints one JSON object, which is merged into that item; `null` clears a
field, and printing nothing adds none.

Details run several at a time, only while the view is on screen. A column
element's `loading_value` shows until the item's details arrive. In a view with
details, `r` and `R` rerun them for the selected item or all visible items;
without details they rerun the source.

A startup query such as `portal stickr` waits for the source to finish and, on a
single match, runs the Enter action without opening the list or running any
details.

## Actions

Actions are a view's own commands, bound to keys:

```toml
[views.actions]
upgrade = { run = "npm install -g {{name}}@latest", mode = "foreground", refresh = true }
fetch_all = { run = "git -C {{path}} fetch --quiet", mode = "background", all = true, refresh = "details" }

[views.keybindings]
"u" = "upgrade"
"F" = "fetch_all"
```

`{{field}}` is replaced with the selected item's field, here and in `details`.
Values arrive already shell-quoted, so don't put quotes around a placeholder,
and a literal `}}` elsewhere in the command is rejected. The variables `REPO`
and `REPO_NAME` are also set.

| Option | Meaning |
|---|---|
| `mode` | See [shell modes](#shell-modes) |
| `all = true` | Run once for each visible item (background only) |
| `refresh = true` | Rerun the view's source afterwards (foreground only) |
| `refresh = "details"` | Rerun details for the items it ran on |
| `help` | Text for the `?` popup |

For example, [`examples/npm-global-outdated.toml`](examples/npm-global-outdated.toml)
shows outdated global npm packages, and its `u` action upgrades the selected one.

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
```

Values are `"fg [on bg] [modifiers]"` — colors from ratatui's named,
hex, or indexed set; modifiers: `bold`, `dim`, `italic`, `underline`,
`reversed`, `crossed_out`. Omitted keys keep the built-in default.

## Views

Press `z` to sort the list by zoxide frecency — your most-`z`'d directories rise
to the top (requires zoxide on PATH; degrades gracefully if missing).

If you define more than one view, press `Tab` to cycle between them or `v` to
open the view picker. In the picker, use `j`/`k` or the arrow keys, then press
`Enter` to switch or `Esc` to cancel.

Press `/` to filter the active view's search fields. Press `Esc` to clear.

## Keybindings

Press `?` in the TUI to see the keys in effect. A view's keys are listed under
its name.

There are two levels, with the same syntax. A view's `[views.keybindings]` apply
only while it is on screen and take precedence over the global `[keybindings]`,
which belong in `config.toml`. A view key can name one of the view's actions, a
global command, or a built-in such as `quit`.

Global keys:

```toml
[keybindings]
"j" = "navigate_down"
"<Down>" = "navigate_down"
"v" = "select_view"
"q" = "quit"
"l" = { shell = "lazygit", mode = "foreground" }
"n" = { shell = "nvim .", mode = "foreground" }
"o" = { shell = "open .", mode = "background" }
"<Enter>" = { shell = 'z "$REPO"', mode = "handoff" }
```

Key notation: single chars (`j`, `q`) or angle-bracket names (`<Enter>`, `<Esc>`, `<Down>`).

### Shell modes

- `"foreground"` — suspend the TUI, run the command, then return. Good for `lazygit`, `nvim`, `git log`.
- `"background"` — the TUI stays active; a failure is reported against its item. Good for `git fetch`, `open .`.
- `"handoff"` — portal writes a shell script with `REPO` and `REPO_NAME` variables plus your command, then quits. The shell wrapper `source`s the script. Default Enter binding: `z "$REPO"`.

## Shell integration

Add to `~/.zshrc`:

```zsh
eval "$(portal --init zsh)"
```

This defines a `p()` wrapper function and sets up fuzzy tab completions for
both `p` and `portal`. Completions run the starting view's source (`portal
--list`) and use nucleo fuzzy matching, so `p po<TAB>` can complete to
`p code/portal`.

Press `Enter` on a repo and portal writes `REPO='/path/to/repo'` plus `z "$REPO"` to the handoff file, then quits. The wrapper `source`s it — the shell `z`'s there and you land in the repo. Arguments to `p` are forwarded to portal:

```bash
p proto    # launch portal pre-filtered to "proto"
```

## Design

- **Rust** + **Ratatui** TUI, with **tokio** running the view commands (each batch runs
  up to 8 details or 4 actions at once)
- No built-in data sources: listing, status, and actions are shell commands
- **TOML** config at `~/.config/portal/config.toml`
- No daemon, no hidden state, no network calls except on explicit fetch/pull
- Push and inline diffs deferred to lazygit (`l` key)

## Install

```bash
cargo install --path .
```

The `repos` view requires `git` and `jq` on PATH. Optionally `lazygit` for inline
repo work and `zoxide` for frecency sorting.
