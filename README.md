# Portal

A terminal UI for lists you define with shell commands: browse them, filter
them, and act on what you pick.

Everything Portal lists comes from a **view**, a few lines of TOML that say what
the items are, what to show about them, and what you can do with them. Out of the
box it lists the directories below you. The rest is up to you, with some views
to copy from.

Portal tries to do no work you haven't asked for, on the network or on disk:

- A view runs nothing until you first show it.
- Details are fetched for the rows on screen. A view can fetch only the ones you
  ask for instead, or all of them.
- A sort's score command runs only while you're using that sort.
- Cancelling a command also stops everything it started.
- Actions run only when you invoke them.

## Why

I wanted a customizable view of my repositories. [zoxide](https://github.com/ajeetdsouza/zoxide)
gets me back to places I've been, but not to a repository I cloned a minute ago
or a worktree an agent just created. I also wanted one screen showing the state
of all of them. I tried building that with [fzf](https://github.com/junegunn/fzf)
and [television](https://github.com/alexpasmantier/television). Both are great;
I wanted a slightly different set of features, and Portal is what came out.

## Quick start

Install it with Cargo, from GitHub or from a clone:

```bash
cargo install --locked --git https://github.com/jdiamond/portal
cargo install --locked --path .     # in a clone
```

Then add this to `~/.zshrc`:

```zsh
eval "$(portal --init zsh)"
```

Only your shell can change its own directory, so going to one needs the `p`
function this defines. It runs `portal` and passes its arguments on. See
[shell integration](docs/using-portal.md#shell-integration) for what else you get.

```bash
p              # your default view
p stickr       # one match jumps straight there; several open the list
p -v git-repos # another view, by name
```

Portal never guesses where you meant to go: it jumps only when a single row
matches, and with more than one, how often you go to each only orders the list.

With no config, Portal shows the [`dirs`](config/views/dirs.toml) view: every
directory below the one you're in, leaving out hidden ones (until `.` shows
them), `node_modules`, `target`, and `~/Library`. `Enter` goes to the directory
under the cursor, `s` sorts by frecency (with zoxide) or by name, `S` opens a
picker of the sorts, and `v` opens another view. It is the
[`file-system`](docs/built-in-views.md#file-system) view listing directories.

To leave out other directories, set them in `~/.config/portal/config.toml`:

```toml
[views.dirs.vars]
skip = [".git", "node_modules", "target", "~/Library", "vendor"]
```

## A view of your own

A view needs a command that lists things. Give it an action and you have
something useful. Save this as `~/.config/portal/views/hosts.toml`, then run
`p -v hosts` ([shell integration](docs/using-portal.md#shell-integration)) to connect to the hosts
in your SSH config:

```toml
default_action = "connect"

[list]
command = '''awk '$1 == "Host" && $2 !~ /[*?]/ { print $2 }' "$HOME/.ssh/config"'''

[actions]
connect = { run = "ssh {{name}}", mode = "handoff" }
```

Views can also have columns filled in by a second command, sorts, and keys of
their own, all described in the [documentation](#documentation). For a fuller
view of SSH hosts, see the built-in
[`ssh`](config/views/ssh.toml) view.

## Built-in views

These views are built in, so `portal -v git-repos` works as it is. To change one,
copy its file from [`config/views/`](config/views/) to
`~/.config/portal/views/`, where your copy replaces the built-in one and doesn't
change when Portal is updated. For example:

```sh
mkdir -p ~/.config/portal/views
curl -fsSL https://raw.githubusercontent.com/jdiamond/portal/main/config/views/git-repos.toml \
  -o ~/.config/portal/views/git-repos.toml
```

Read a view before you use it: it's a shell script with a few columns around it.

| View | Lists | Needs |
|---|---|---|
| [`dirs`](config/views/dirs.toml) | Directories below the current one, and `l` goes into one. It is `file-system` with other settings | Optional: `zoxide`, without which there's no frecency order |
| [`file-system`](config/views/file-system.toml) | The files and directories in the current one: `l` goes into a directory, `Enter` edits a file | Optional: `zoxide`'s `z` for `c`, and `trash` or `gio` for `d` |
| [`git-repos`](config/views/git-repos.toml) | Repositories and their Git status, `w` goes to a repository's worktrees, `b` to its branches, and `c` to its commits | `git`, `jq`. Optional: `zoxide` for frecency order, `lazygit` for `l`, `yazi` for `y` |
| [`git-worktrees`](config/views/git-worktrees.toml), [`git-branches`](config/views/git-branches.toml), [`git-commits`](config/views/git-commits.toml) | A repository's worktrees, branches, and history, reached from `git-repos`. Hidden from the view picker | `git` |
| [`npm-global`](config/views/npm-global.toml) | Outdated global npm packages, upgraded with `u` | `npm`, `jq` |
| [`brew`](config/views/brew.toml) | Outdated Homebrew formulae and casks: `u` upgrades the selected or current ones, `U` all, `o` opens release notes | `brew`, `jq` |
| [`ssh`](config/views/ssh.toml) | Hosts named in your SSH config and the files it includes: `Enter` connects, `y` copies the name. No host is contacted before that | `ssh`, `jq` |

## Documentation

- [Built-in views](docs/built-in-views.md): the keys and columns of
  `git-repos`, `file-system`, `dirs`, and the views reached from `git-repos`.
- [Using Portal](docs/using-portal.md): switching views, searching, selecting
  rows, the bars, and shell integration.
- [Writing views](docs/writing-views.md): view files, list commands, details,
  refreshing, sorting, and columns.
- [Actions](docs/actions.md): running commands, copying values, going to other
  views, and setting a view's vars.
- [Configuration](docs/config.md): tweaking views, keybindings, themes, and the
  frame.

## Design

- **Rust** + **Ratatui** TUI, with **tokio** running the view commands (each
  batch runs up to 8 details at once)
- The core has no data sources of its own: listing, status, sorting scores, and
  actions are shell commands in [view files](docs/writing-views.md#view-files), the built-in views'
  included
- **TOML** config at `~/.config/portal/config.toml`
- No daemon and no hidden state
- `git-repos` leaves pushing and diffing changes to lazygit (`l` key)
