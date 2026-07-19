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

## Columns

Columns are configurable — reorder, rename, or compose them in `~/.config/portal/config.toml`.

| Element | Shows |
|---|---|
| `name` | Shortest unambiguous path suffix |
| `branch` | Current branch or detached HEAD hash |
| `ahead_behind` | Commits behind/ahead of upstream (↓↑) |
| `dirty` | M=modified, S=staged, U=untracked, !=conflicts (clean = empty) |
| `stash` | Stash count (hidden if 0) |

Widths: `"auto"` (size to content), `"fill"` (remaining space), `"pct:N"`,
`"min:N"`, `"max:N"`, or an exact integer. Multiple elements per column are
joined with a space; empty elements disappear. Example:

```toml
[table]
header = true

[[table.columns]]
elements = ["name"]
width = "auto"

[[table.columns]]
elements = ["branch"]
width = "max:25"

[[table.columns]]
elements = ["ahead_behind"]
title = "↑↓"
width = 10

[[table.columns]]
elements = ["dirty", "stash"]
width = "fill"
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
```

Values are `"fg [on bg] [modifiers]"` — colors from ratatui's named,
hex, or indexed set; modifiers: `bold`, `dim`, `italic`, `underline`,
`reversed`, `crossed_out`. Omitted keys keep the built-in default.

## Views

Press `z` to sort the list by zoxide frecency — your most-`z`'d repos rise to the top (requires zoxide on PATH; degrades gracefully if missing).

Press `/` to filter repos by name or path substring. Press `Esc` to clear.

## Keybindings

Press `?` in the TUI to see current bindings. Customize in config:

```toml
[keybindings]
"j" = "navigate_down"
"<Down>" = "navigate_down"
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
