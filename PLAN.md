# workspace-browser — plan

A TUI dashboard for local git repositories. Think: the "fleet view" yazi and lazygit don't give you. Browse repos, see status at a glance, and launch actions (pull, push, lazygit, shell) without manual `cd` + check.

## Core workflow

1. User invokes a shell function (e.g. `wr`) that launches the TUI.
2. TUI discovers repos from configured roots, shows a list/tree with git status.
3. User navigates, filters, and triggers actions via hotkeys.
4. "Entering" a repo writes its path to a temp file and exits; the shell wrapper reads it, `cd`s there, and adds it to zoxide history.

## Config

TOML file at `~/.config/workspace-browser/config.toml`:

```toml
[settings]
max_depth = 3             # max depth to scan for git repos
exclude = [               # dirs/patterns to skip during scan
  "node_modules",
  ".cache",
  "vendor",
  "target",
  ".direnv",
]

[[roots]]
path = "~/code"           # scan this dir for repos (up to max_depth)
# "repo = true" is implicit: if path is itself a git repo, list it directly.

[[roots]]
path = "~/work"
max_depth = 2             # override global max_depth per root (optional)
```

### Discovery rules

- If `root.path` is a git repo → list it as a single entry.
- Otherwise → walk children up to `max_depth`, collecting paths that contain `.git`.
- Skip directories matching `exclude` patterns.
- Resolve `~` and env vars in paths.

## Git status model

Each repo entry displays:

| Field | Source | Format |
|---|---|---|
| Display name | Derived from path, shortest unambiguous suffix after root | e.g. `org/repo` |
| Full path | Filesystem | `~/code/github/org/repo` |
| Branch | `git branch --show-current` | `main` or `(HEAD detached at abc1234)` |
| Ahead/behind | `git rev-list --left-right --count @{u}...HEAD` | `+2 -1` or `—` if no upstream |
| Dirty | `git status --porcelain` | Dot indicator: `M`=modified, `S`=staged, `U`=untracked, `?`=conflicts |
| Stash count | `git stash list` | `3` (hidden if 0) |
| Last fetch | Cached timestamp | `2m ago` / `3d ago` |

## I/O strategy

Start lazy, stay fast:

1. **Immediate render**: repos with cached/empty status appear instantly.
2. **Background worker pool**: tokio tasks run `git` commands with a concurrency cap (e.g. 8). Results stream in as they arrive, updating the UI.
3. **Cache**: JSON file keyed by `path + HEAD hash`. On startup, load cache, render stale data immediately, then refresh.
4. **On-demand remote**: `git fetch` and remote-ahead/behind run only for visible repos, or on explicit `f`/`r` trigger. Stale indicators show when data is old.

Later optimization: consider `gix` (gitoxide) for local reads (branch, dirty) to avoid process spawn overhead. Stick with `git` CLI for fetch/push/pull.

## Views

### Flat view (default)
All repos in a single filterable/sortable list. Columns: name, branch, ahead/behind, dirty, stash, last fetch.

### Tree view
Mirrors filesystem hierarchy. Root paths become top-level nodes; repos are leaves. Collapsible intermediate directories.

Toggle with `t`.

## Keybindings

```
Enter       → "enter" repo: write path to outfile & exit
g           → launch lazygit in that repo (spawn, don't block)
s           → launch $SHELL in that repo (spawn, don't block)
p           → git pull (show progress in a popup/footer)
P           → git push
f           → git fetch (refresh remote state for this repo)
F           → git fetch --all (all repos, or a batch)
r           → refresh status for this repo
R           → refresh all
/           → fuzzy filter repos by name/path
Esc         → clear filter
j / k       → down / up
t           → toggle tree/flat view
y           → yank repo path to clipboard (or to tmux buffer)
?           → help popup
q           → quit without "entering" (wrapper will not cd)
```

## Shell integration

```bash
# In .zshrc / .bashrc
wr() {
    local outfile="$(mktemp)"
    workspace-browser --outfile "$outfile"
    local dir
    dir="$(cat "$outfile")"
    rm -f "$outfile"
    if [ -n "$dir" ] && [ "$dir" != "$PWD" ]; then
        zoxide add "$dir"
        cd "$dir"
    fi
}
```

## Tech stack

- **Rust** + **Ratatui** for the TUI
- **tokio** for async I/O and process management
- **toml** for config parsing
- **serde** + **serde_json** for cache serialization
- No external services, no daemon, no hidden state beyond the cache file

## Non-goals

- Inline diff viewing, staging, or committing — launch lazygit for that.
- File browsing — use yazi.
- Replacing zoxide — integrate with it, don't clone it.
- General-purpose TUI toolkit — stay narrow to repo dashboard.

## Project structure (sketch)

```
workspace-browser/
├── Cargo.toml
├── PLAN.md
├── src/
│   ├── main.rs          # entry point, arg parsing, shell integration
│   ├── app.rs            # top-level App struct, event loop
│   ├── config.rs         # config loading
│   ├── discovery.rs      # repo scanning from roots
│   ├── repo.rs           # Repo struct, git command wrappers
│   ├── cache.rs          # status cache read/write
│   ├── ui/
│   │   ├── mod.rs
│   │   ├── list.rs       # flat list view
│   │   ├── tree.rs       # tree view
│   │   ├── popup.rs      # help, progress, etc.
│   │   └── theme.rs      # colors & styling
│   └── git.rs            # git subprocess helpers (fetch, status, etc.)
```

## Build & install

- `cargo build --release` → single binary
- Install to `~/.local/bin/` (or anywhere on PATH)
- No runtime dependencies beyond `git` on PATH (and optionally `lazygit`)

## Resolved questions

1. **Startup**: render immediately with empty/loading placeholders; data streams in asynchronously as git commands complete. Cache as a later optimization if needed.
2. **Sort order**: alphabetical by default for MVP. Toggleable sort (name/branch/staleness/dirtiness) as a follow-up.
3. **Batch operations**: one-at-a-time for MVP. Multi-select pull/push deferred to later.
4. **Name collisions**: disambiguate with automatic parent path segments (e.g. `work/repo` vs `personal/repo`). No config override needed yet.
5. **Binary name**: `workspace-browser`. Shell function will be something short like `wb` (user's choice, may change).
