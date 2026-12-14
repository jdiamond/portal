# Portal

Browse local directories, check git status, update them, and jump in.

## Quick start

```bash
cargo install --path .
mkdir -p ~/.config/portal
```

Add includes to `~/.config/portal/config.toml`:

```toml
[dirs]
includes = [
    "~/code/*",        # top-level projects and monorepo roots
    "~/code/*/*",      # org/repo pairs
    "~/notes/current/*",
]
```

Each include is a glob where single-segment `*` expands one path level.
Non-git directories are included too — they're enterable but show empty
git columns. Multiple includes can surface the same directory; duplicates
are deduplicated.

Then launch with `p` (see [shell integration](#shell-integration)) or directly:

```bash
portal
```

Optionally pass a substring to pre-filter repos on startup:

```bash
portal portal    # only repos matching "portal"
```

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
name replaces the earlier definition. If `--config PATH` selects a different
base config file, Portal looks for its automatic `views/` directory beside
that file.

## Columns

Columns are configurable — reorder, rename, or compose them in `~/.config/portal/config.toml`.
Each column holds a list of **elements**; every element renders one value (or
nothing — empty elements compact away and the joiner skips them).

| Selector | Natural value |
|---|---|
| `name` | Display name (prefix-stripped) |
| `path` | Full path |
| `branch` | Current branch or detached HEAD hash |
| `upstream` | Upstream ref (e.g. `origin/main`) |
| `ahead` / `behind` | Commit count vs upstream (empty when 0 or no upstream) |
| `even` | Boolean: upstream exists and counts are 0/0 |
| `staged` / `modified` / `untracked` / `conflict` | Booleans from `git status` |
| `stash` | Stash count (hidden if 0) |

Elements are a plain selector string or a full table:

```toml
{ selector = "branch",       # required
  style = "branch",          # theme key (default: the selector name)
  prefix = "", suffix = "",  # wrap the value
  value = "",                # literal replacement (booleans' glyph; "" = hide)
  empty_value = "",          # shown when known-absent (default: nothing)
  loading_value = "..." }    # shown until the worker reports (default: nothing)
```

Boolean selectors (`even`, `staged`, ...) have no natural value — give them a
`value` glyph or they render nothing. Column options: `header` (required when
`show_header = true`), `joiner` (default `" "`; the dirty cluster needs `""`),
`width`, `align`. Widths: `"auto"` (size to content), `"fill"` (remaining
space), `"pct:N"`, `"min:N"`, `"max:N"`, or an exact integer. Example:

```toml
[[views]]
name = "repos"

[views.source]
kind = "repos"

[views.table]
show_header = true

[[views.table.columns]]
header = "Name"
elements = ["name"]
width = "auto"

[[views.table.columns]]
header = "Branch"
elements = [{ selector = "branch", loading_value = "..." }]
width = "max:25"

[[views.table.columns]]
header = "↑↓"
elements = [
  { selector = "ahead",  prefix = "↑" },
  { selector = "behind", prefix = "↓" },
  { selector = "even",   value = "—" },
]
width = 10

[[views.table.columns]]
header = "Dirty"
joiner = ""
elements = [
  { selector = "staged",    value = "S" },
  { selector = "modified",  value = "M" },
  { selector = "untracked", value = "U" },
  { selector = "conflict",  value = "!" },
]
width = "fill"
```

`kind = "repos"` selects Portal's in-process repository source. You can define
multiple repository views with different tables and press `Tab` to cycle
between them. Alternatively, put a shell command directly in the view source;
each non-empty stdout line becomes an item's ID and displayed name. For
example:

```toml
[[views]]
name = "Git directories"

[views.source]
command = '''
find "$HOME" -maxdepth 4 \
  \( -path "$HOME/Library" \
     -o -path "$HOME/.Trash" \
     -o -path "$HOME/.local/share/Trash" \
     -o -path "$HOME/.cache" \
     -o -name '*.photoslibrary' \
     -o -name node_modules \
     -o -name target \
     -o -name .venv \
     -o -name venv \
     -o -name .tox \) -prune -o \
  \( -name .git \( -type d -o -type f \) -prune -print \) |
  sed 's#/.git$##'
'''

[views.table]
show_header = false

[[views.table.columns]]
elements = ["name"]
width = "fill"
```

Portal runs source commands through `/bin/sh -c`; roots, exclusions, and other
command-specific choices stay in the command rather than becoming Portal
options. Each view has its own item state. Command stdout is read and rendered
line by line; a non-zero exit is reported with its stderr.

`lines` is the default format. For structured output, declare its schema in the
inline source: TSV needs column names and an identity field, while JSONL carries
field names in each object and needs only the identity field. A view can set
`search_fields` to choose which item fields fuzzy filtering searches; otherwise
it searches the source's name (preserving the repo view's current behavior).

```toml
[[views]]
name = "packages"
search_fields = ["name", "current", "latest"]

[views.source]
command = "my-package-query"
format = "tsv"
fields = ["id", "name", "current", "latest"]
key_field = "id"
# delimiter defaults to a tab
```

JSONL records with the same key update the same item; a `null` value clears that
field.

### Item details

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
field, and printing nothing adds none. `{{field}}` works as it does in actions.
Values arrive already shell-quoted, so don't put quotes around a placeholder,
and a literal `}}` elsewhere in the command is rejected.

Details run several at a time, only while the view is on screen. A column
element's `loading_value` shows until the item's details arrive. In a view with
details, `r` and `R` rerun them for the selected item or all visible items.

A query such as `portal stickr` waits for the source to finish and, on a single
match, runs the Enter action without opening the list or running any details.

[`examples/repos-command-prototype.toml`](examples/repos-command-prototype.toml)
uses this to rebuild the repository view from shell commands.

View actions can interpolate selected-item fields with `{{field}}`; values are
shell-quoted before the command runs. For example:

```toml
[views.actions]
upgrade = { run = "npm install {{name}}@{{latest}}", mode = "foreground", refresh = true }

[keybindings]
"u" = "upgrade"
```

The handoff variables `REPO` and `REPO_NAME` remain available to commands.
Foreground actions can set `refresh = true` to rerun their view's source when
they finish.

For example, [`examples/npm-global-outdated.toml`](examples/npm-global-outdated.toml)
shows outdated global npm packages. It parses `npm outdated --global --json`
with `jq`; its `u` action installs the selected package's latest version and
refreshes the list.

User `[[views]]` entries merge with embedded defaults by name: a new name adds
a view, while `name = "repos"` replaces the default repo view.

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

Press `z` to sort the list by zoxide frecency — your most-`z`'d repos rise to the top (requires zoxide on PATH; degrades gracefully if missing).

If you define more than one view, press `Tab` to cycle between them or `v` to
open the built-in view picker. In the picker, use `j`/`k` or the arrow keys,
then press `Enter` to switch or `Esc` to cancel.

Press `/` to filter the active view's configured search fields. Press `Esc` to
clear.

## Keybindings

Press `?` in the TUI to see current bindings. Customize in config:

```toml
[keybindings]
"j" = "navigate_down"
"<Down>" = "navigate_down"
"v" = "select_view"
"q" = "quit"
"l" = { shell = "lazygit", mode = "foreground" }
"e" = { shell = "nvim .", mode = "foreground" }
"o" = { shell = "open .", mode = "background" }
"<Enter>" = { shell = 'z "$REPO"', mode = "handoff" }
```

Key notation: single chars (`j`, `q`) or angle-bracket names (`<Enter>`, `<Esc>`, `<Down>`).

### Shell modes

- `"foreground"` — suspend the TUI, run the command, then return. Good for `lazygit`, `nvim`, `git log`.
- `"background"` — fire and forget. The TUI stays active. Good for `code .`, `open .`.
- `"handoff"` — portal writes a shell script with `REPO` and `REPO_NAME` variables plus your command, then quits. The shell wrapper `source`s the script. Default Enter binding: `z "$REPO"`.

## Shell integration

Add to `~/.zshrc`:

```zsh
eval "$(portal --init zsh)"
```

This defines a `p()` wrapper function and sets up fuzzy tab completions for
both `p` and `portal`. Completions dynamically discover repo names from your
config and use nucleo fuzzy matching, so `p po<TAB>` can complete to
`p code/portal`.

Press `Enter` on a repo and portal writes `REPO='/path/to/repo'` plus `z "$REPO"` to the handoff file, then quits. The wrapper `source`s it — the shell `z`'s there and you land in the repo. Arguments to `p` are forwarded to portal:

```bash
p proto    # launch portal pre-filtered to "proto"
```

## Design

- **Rust** + **Ratatui** TUI
- **tokio** worker pool for async git commands (concurrency cap: 8)
- **TOML** config at `~/.config/portal/config.toml`
- No daemon, no hidden state, no network calls except on explicit fetch/pull
- Push and inline diffs deferred to lazygit (`l` key)

## Install

```bash
cargo install --path .
```

Requires `git` on PATH. Optionally `lazygit` for inline repo work and `zoxide` for frecency sorting.
