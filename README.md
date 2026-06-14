# Portal

Browse local repos, check status, update them, and jump in.

## Quick start

```bash
cargo install --path .
mkdir -p ~/.config/portal
```

Add roots to `~/.config/portal/config.toml`:

```toml
[[roots]]
path = "~/code"

# optional: override max scan depth, exclude patterns
[settings]
max_depth = 3
exclude = ["node_modules", ".cache", "vendor", "target"]
```

Then launch with `p` (see [shell integration](#shell-integration)) or directly:

```bash
portal
```

## Columns

| Column | Shows |
|---|---|
| Name | Shortest unambiguous path suffix |
| Branch | Current branch or detached HEAD hash |
| Ahead/Behind | Commits ahead/behind upstream (↑↓) |
| Dirty | M=modified, S=staged, U=untracked, !=conflicts, ·=clean |
| Stash | Stash count (hidden if 0) |
| Fetch | Time since last `git fetch` |

## Views

Press `t` to toggle between a flat list and a directory tree. Press `z` to sort the list by zoxide frecency — your most-`z`'d repos rise to the top (requires zoxide on PATH; degrades gracefully if missing).

Press `/` to filter repos by name or path substring. Press `Esc` to clear.

## Keybindings

Press `?` in the TUI to see current bindings. Customize in config:

```toml
[keybindings]
"j" = "navigate_down"
"<Down>" = "navigate_down"
"q" = "quit"
"l" = { shell = "lazygit", blocking = true }
"e" = { shell = "nvim .", blocking = true }
"o" = { shell = "open .", blocking = false }
```

Key notation: single chars (`j`, `q`) or angle-bracket names (`<Enter>`, `<Esc>`, `<Down>`).

Shell commands use `shellexpand` for `~` and `$ENV` expansion. `blocking = true` suspends the TUI until the command exits; `false` fires and forgets.

## Shell integration

Add to `~/.zshrc` or `~/.bashrc`:

```bash
p() {
    local outfile="$(mktemp)"
    portal --outfile "$outfile"
    local dir
    dir="$(cat "$outfile" 2>/dev/null)"
    rm -f "$outfile"
    if [ -n "$dir" ] && [ "$dir" != "$PWD" ]; then
        command -v zoxide &>/dev/null && zoxide add "$dir"
        cd "$dir" || return
    fi
}
```

Press `Enter` on a repo in the TUI and the shell `cd`s there, adding it to zoxide history.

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

Requires `git` on PATH. Optionally `lazygit` for inline repo work.
