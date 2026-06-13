# workspace-browser

A TUI dashboard for local git repositories — think the "fleet view" yazi and lazygit don't give you.

Browse repos, see status at a glance, and launch actions without manual `cd`.

## Quick start

```bash
cargo install --path .
mkdir -p ~/.config/workspace-browser
```

Add roots to `~/.config/workspace-browser/config.toml`:

```toml
[[roots]]
path = "~/code"

# optional: override max scan depth, exclude patterns
[settings]
max_depth = 3
exclude = ["node_modules", ".cache", "vendor", "target"]
```

Then launch with `wb` (see [shell integration](#shell-integration)) or directly:

```bash
workspace-browser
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
wb() {
    local outfile="$(mktemp)"
    workspace-browser --outfile "$outfile"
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
- **TOML** config at `~/.config/workspace-browser/config.toml`
- No daemon, no hidden state, no network calls except on explicit fetch/pull
- Push and inline diffs deferred to lazygit (`l` key)

## Install

```bash
cargo install --path .
```

Requires `git` on PATH. Optionally `lazygit` for inline repo work.
