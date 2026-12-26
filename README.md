# Portal

A terminal UI for lists you define with shell commands: browse them, filter
them, and act on what you pick.

Everything Portal lists comes from a **view**, a few lines of TOML that say what
the items are, what to show about them, and what you can do with them. Out of the
box it lists the directories below you. The rest is up to you, with some views
to copy from.

Portal tries to do no work you haven't asked for, on the network or on disk:

- A view runs nothing until you first show it.
- Details are fetched for the rows on screen. A view can fetch only the current
  one instead, or all of them.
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

```bash
cargo install --locked --git https://github.com/jdiamond/portal
portal            # your default view; or `p`, see shell integration
portal stickr     # one match jumps straight there; several open the list
portal -v repos   # another view, by name
```

With no config, Portal shows the [`dirs`](config/views/dirs.toml) view: every
directory below the one you're in, leaving out hidden ones, `node_modules`,
`target`, and `~/Library`. `Enter` goes to the directory under the cursor (which
needs [shell integration](#shell-integration)), `s` sorts by frecency (with
zoxide) or by name, `S` opens a picker of the sorts, and `v` opens another view.

To leave out other directories, set them in `~/.config/portal/config.toml`:

```toml
[views.dirs.vars]
skip = ["node_modules", "target", "~/Library", "vendor"]
```

## A view of your own

A view needs a command that lists things. Give it an action and you have
something useful. Save this as `~/.config/portal/views/hosts.toml`, then run
`p -v hosts` ([shell integration](#shell-integration)) to connect to the hosts
in your SSH config:

```toml
[views.hosts]
default_action = "connect"

[views.hosts.list]
command = '''awk '$1 == "Host" && $2 !~ /[*?]/ { print $2 }' "$HOME/.ssh/config"'''

[views.hosts.actions]
connect = { run = "ssh {{name}}", mode = "handoff" }
```

Views can also have columns filled in by a second command, sorts, and keys of
their own, all described below. For a fuller view of SSH hosts, see the built-in
[`ssh`](config/views/ssh.toml) view.

## Built-in views

These views are built in, so `portal -v repos` works as it is. To change one,
copy its file from [`config/views/`](config/views/) to
`~/.config/portal/views/`, where your copy replaces the built-in one and doesn't
change when Portal is updated. For example:

```sh
mkdir -p ~/.config/portal/views
curl -fsSL https://raw.githubusercontent.com/jdiamond/portal/main/config/views/repos.toml \
  -o ~/.config/portal/views/repos.toml
```

Read a view before you use it: it's a shell script with a few columns around it.

| View | Lists | Needs |
|---|---|---|
| [`dirs`](config/views/dirs.toml) | Directories below the current one, and `l` goes into one | Optional: `zoxide`, without which there's no frecency order |
| [`repos`](config/views/repos.toml) | Repositories and their Git status, `w` goes to a repository's worktrees, `b` to its branches, and `c` to its commits | `git`, `jq`. Optional: `zoxide` for frecency order, `lazygit` for `l`, `yazi` for `y` |
| [`npm-global`](config/views/npm-global.toml) | Outdated global npm packages, upgraded with `u` | `npm`, `jq` |
| [`brew`](config/views/brew.toml) | Outdated Homebrew formulae and casks: `u` upgrades the selected ones, `U` all, `o` opens release notes | `brew`, `jq` |
| [`ssh`](config/views/ssh.toml) | Hosts named in your SSH config and the files it includes: `Enter` connects, `y` copies the name. No host is contacted before that | `ssh`, `jq` |

### `repos`

It searches `~` (up to `max_depth = 4`, skipping common non-repo and macOS user
folders) for Git repositories. To start on it every time, set
`default_view = "repos"` in `~/.config/portal/config.toml`.

| Key | Action in `repos` |
|---|---|
| `Enter` | Go to the directory (with zoxide's `z` if your shell has it) |
| `a` | Choose an action from the picker |
| `Space` / `X` | [Select](#selecting-rows) a repo / a range of repos |
| `f` / `F` | Fetch the selected repos / all visible repos |
| `p` / `P` | Pull (fast-forward only) the selected repos / all visible repos |
| `r` | Refresh the current repo's status |
| `R` | Refresh the status of all repos, or only matching repos while filtering |
| `l` | Open Lazygit |
| `y` | Open Yazi |
| `w` | Go to the repository's [worktrees](#worktrees) |
| `b` | Go to the repository's [branches](#branches) |
| `c` | Go to the repository's [commits](#commits) |
| `s` / `S` | Sort by frecency or by name / choose a sort |

The `Trees` column counts a repository's worktrees besides the repository
itself, and is blank when it has none.

To narrow where it searches (and shorten row names to paths relative to those
roots), configure `roots`, `max_depth`, or `skip` in
`~/.config/portal/config.toml`:

```toml
[views.repos.vars]
roots = ["~/code", "~/work", "~/dotfiles"]
```

`~` is expanded, and a row's name is its path relative to the root it was found
under.

### `dirs`

`l` goes into the directory under the cursor, and `h` goes to the one above the
current root, as in Yazi, with the cursor on the one you left. Each is the same
view again, with `root` set by the [`view` action](#going-to-another-view), and
the title bar says where you are.
`[` comes back, and `]` goes forward again.

### `worktrees`

`w` on a repository in `repos` goes here, to look over its worktrees and remove
the ones left behind. The same file holds `repos`, `worktrees`,
[`branches`](#branches), and [`commits`](#commits). Nothing is fetched, so press `f` first to learn which
branches were deleted on the remote.

| Column | Says |
|---|---|
| Remote | `gone`: it tracked a remote branch that has since been deleted, as after a merged pull request. `local`: it exists on no remote, so it was never pushed. `pushed`: a branch of that name is on a remote, but isn't tracked. `tracking`: it tracks one that is still there. Tracking another local branch doesn't count |
| Unpushed | Commits on no remote branch at all. After a squash merge these still count, so `gone` is the surer sign |
| Merged | Its commit is already part of the default branch |
| Last commit | How long ago the tip commit was made; `s` sorts oldest first or by name |
| Dirty | `S`taged, `M`odified, and `U`ntracked changes, filled in for the rows on screen |
| Note | `main` is the repository itself, `locked` and `missing` are what Git says |

| Key | Action in `worktrees` |
|---|---|
| `Enter` | Go to the worktree's directory |
| `h` | Go up to the list of repositories, listed afresh, with the cursor on this one |
| `d` | Remove the worktree, after asking. Git refuses one with changes in it, and the branch stays |
| `D` | Remove the worktree and delete its branch, after asking. A branch whose remote is `gone` is deleted with `-D`, since a squash merge never looks merged to `-d`; any other with `-d`, which refuses an unmerged one |
| `f` | Fetch, dropping the branches that were deleted on the remote |
| `b` | Go to the [branches](#branches), as seen from this worktree |
| `c` | Go to the worktree's [commits](#commits), from its own `HEAD` |

The repository is the `repo` var, which `.` makes the one Portal started in.

### `branches`

`b` on a repository in `repos`, or on a worktree in `worktrees`, goes here: its
local branches, newest first, to see which can go and to switch to one. A `*`
marks the one checked out where you came from. As in `worktrees`, nothing is
fetched, so press `f` first to learn which branches were deleted on the remote.

| Column | Says |
|---|---|
| Remote | `gone`, `local`, `pushed`, or `tracking`, as in [`worktrees`](#worktrees) |
| Ahead/Behind | Commits ahead of and behind its upstream, or `—` when even with it; blank without one |
| Merged | Its commit is already part of the default branch |
| Last commit | How long ago the tip commit was made; `s` sorts newest first, by name, or oldest first |
| Worktree | The directory of another worktree that has it checked out |

A narrow terminal leaves out the columns on the right.

| Key | Action in `branches` |
|---|---|
| `Enter` | Switch to the branch. Git refuses if changes would be lost or another worktree has it; `e` shows what it said |
| `d` | Delete the [selected branches](#selecting-rows), or this one, after asking, one at a time. One that Git refuses doesn't stop the others. A branch whose remote is `gone` is deleted with `-D`; any other with `-d`, which refuses one that isn't merged into its upstream, or into `HEAD` if it has none, whatever the Merged column says |
| `f` | Fetch, dropping the branches that were deleted on the remote |
| `c` | Go to the branch's [commits](#commits) |
| `w` | Go to the [worktrees](#worktrees) |
| `y` | Copy the branch's name |
| `h` | Go up to the list of repositories, listed afresh, with the cursor on this one |

The repository is the `repo` var, which `.` makes the one Portal started in.

### `commits`

`c` on a repository in `repos`, or on a worktree in `worktrees`, goes here: the
history of its `HEAD`, newest first. From [`branches`](#branches) it is the
history of that branch; the `rev` var says what to list, `HEAD` unless set. It is a
[lazy list](#reading-a-long-list-as-you-scroll), so it opens at once however
long the history is. Branch and tag names come before the subject. A narrow
terminal leaves out the author and age.

| Key | Action in `commits` |
|---|---|
| `Enter` | Show the commit (`git show`) in your pager |
| `y` | Copy the commit's full hash |
| `h` | Go up to the list of repositories, with the cursor on this one. `[` goes back to where you came from |
| `=` | Filter by commit message |
| `s` / `S` | Sort newest or oldest first / choose a sort |

The filter is matched by Git against the whole commit message, ignoring case,
as plain text and not as a pattern, so `[` or `(` is just a character. It
doesn't look at authors, hashes, or branch names. `/` searches what's on the
rows read so far.

Oldest first makes Git read the whole history before it prints anything, and
hold on to it for as long as the view is open or in the history behind `[` and
`]`. In a very large repository that is seconds, and over a gigabyte. The old
rows stay meanwhile, marked `outdated`, and `Esc` gives up and keeps them.

A filter that matches few commits makes Git search the whole history, but each
match shows as soon as Git finds it. After `Enter` keeps the filter, `Esc` gives
up: before the first match it keeps the old rows, and after it, what has been
found. Once a screenful is in, the status bar no longer says it is loading, and
`Esc` clears the filter.

`Enter` tells `less` not to quit when a commit fits on one screen. A pager
command of your own that passes `less` that option, such as `less -F`, still
does.

## View files

A view file is TOML holding one or more `[views.NAME]` tables, plus an optional
top-level `label` for the file. Its file name is what you open it by:
`views/git.toml` in your config folder is `portal -v git`. Portal reads one view
file at a time. The view picker shows the file's top-level `label`, else its
first view's `label`, else its file name; a blank label counts as unset.

A file with several views is a set of related ones, such as a list of
repositories and the worktrees of one. Portal shows the first visible one, and
the others are reached by an action that
[goes to a view](#going-to-another-view). A view can be hidden with
`hidden = true`, false by default. Hidden views stay out of the view picker and
normal opening, while an action that goes to a view can still reach one. When
every view in a file is hidden, the file is hidden too; a partly hidden file
opens on its first visible view, and opening an all-hidden file reports that
every view in it is hidden. Quote a name that has spaces:
`[views."git dirs".list]`.

```toml
# ~/.config/portal/config.toml
default_view = "git"                          # without it, `dirs`
view_files = ["views/*.toml", "~/work/portal/*.toml"]
```

`view_files` says where to look, and is `["views/*.toml"]` if you don't set it.
Paths are relative to the config file, and a `*` matches within one file or
directory name. When two files have the same name, the first one found wins, and
any of them wins over a built-in view.

A path opens a file that isn't in those places:

```bash
portal -v path/to/view.toml
alias deploys='portal -v "$HOME/.config/portal/adhoc/deploys.toml"'
```

`--config PATH` uses another config file. The global keys are in
[`config/defaults.toml`](config/defaults.toml). Those, the built-in views, and
the built-in [themes](#theme) are embedded in the binary, so editing them in
this repository takes effect after `just install`.

Portal doesn't start with a setting it doesn't understand: it says which one and
where. A view file opened later is checked then, and its mistakes go to the
[error log](#the-error-log).

## Customizing views

To change a view without editing its file, say only what differs. In
`config.toml`:

```toml
[views.repos.vars]
roots = ["~/src"]

[views.repos.actions]
lazygit = false             # remove an action and its keys

[views.repos.actions.pull]
help = "Fast-forward"       # change one setting of an action

[views.repos.keybindings]
"g" = "fetch"               # add a key
"P" = false                 # turn one off here
```

These apply when the file you open has a view of that name. Otherwise they are
neither used nor checked, since the view may be in another file, so check the
spelling if a change seems to do nothing.

- Tables merge key by key. Other values, including lists (such as
  `table.columns`) and scripts, are replaced whole.
- `false` removes an action, a sort, `default_action`, `default_sort`, or
  `details`, and turns off a view's `startup_single_match_action`. Removing an
  action or a sort the view doesn't have is an error.
- A key set to `false` does nothing: in a view's `keybindings`, in that view,
  even if it is bound globally; in the global `[keybindings]`, anywhere a view
  doesn't bind it. A key of a removed action is only no longer the view's, so a
  global binding of it applies.
- A tweak can set the vars a view declares, and can't add one.
- `hidden = true` hides a view; `hidden = false` unhides a hidden view through
  an overlay. To hide a built-in, set it in `config.toml`:

  ```toml
  [views.npm-global]
  hidden = true
  ```

The view file applies first, then `config.toml`.

A [sort](#sorting) orders by one of `field`, `score`, or `vars`, and since tables
merge, setting a second one is an error. To change which one a sort has, remove
it with `false` and add a sort under another name, naming that in `default_sort`
if it was the default.

### Variables

A view's `vars` become environment variables for its list, details, and score
commands, and for its foreground and background actions. A var that is a list
arrives as one entry per line:

```toml
[views.hello.vars]
names = ["ada", "grace"]

[views.hello.list]
command = 'printf "%s\n" "$names"'
```

Values are single-line strings, numbers, booleans, or lists of them. `PATH`,
`HOME`, `IFS`, `ITEM`, `ITEM_NAME`, `PORTAL`, and `PORTAL_CONFIG_DIR` can't be
used as names.

Portal sets the last two for every view: the path of the running `portal`, and
the folder of its config file.

## List commands

A view's list command is a shell command that prints its items. In the default
`lines` format, each non-empty stdout line becomes an item's ID and name:

```toml
[views.git-dirs]
default_action = "open"

[views.git-dirs.actions]
open = { run = "cd -- {{name}}", mode = "handoff" }

[views.git-dirs.list]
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
everything it started. Actions that have started are never cancelled. Those
still waiting for a turn are dropped if you quit, so Portal warns you first and
leaves on the second try.

For structured output, declare the format: TSV needs column names and an
identity field, while JSONL carries field names in each object and needs only
the identity field.

```toml
[views.packages.list]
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
[views.log.vars]
grep = ""
direction = ""

[views.log.list]
lazy = true
filter_var = "grep"
command = 'git log $direction ${grep:+--grep="$grep"} --format=%h%x09%s'
format = "tsv"
fields = ["id", "subject"]
key_field = "id"

[views.log.sorts.oldest]
vars = { direction = "--reverse" }
```

The filter and the sort look different because you type a filter's value, while
the view's author writes a sort's: [`filter_var`](#letting-the-list-command-filter)
names the var that gets whatever you type, and a
[sort's `vars`](#letting-the-list-command-sort) says what each var gets. A lazy
view without `filter_var`, or with a `field` or `score` sort, is an error.

The built-in [`commits`](#commits) view is one, in full.

Nothing is sent to the command, which needs no paging of its own. When Portal
stops reading, the pipe between them fills and the command waits, as with
`git log | less`. A script that pages through an API works the same way: print a
page, then get the next. The title counts the rows read so far, as `200+`, and
loses the `+` once the list has ended.

Only moving through the list reads more of it:

- Scrolling down reads on, and `jump_bottom` (`G`) goes to the last row read,
  which reads a few screens more. That isn't the end of the list, and `G` again
  goes on.
- A [search](#searching-and-filtering) looks only through the rows read.
- A reload reads as far as the cursor and any selected rows were, and a few
  screens more.

The one exception is the [`select`](#going-to-another-view) of an action that
opened the view, which reads until its row turns up. Moving the cursor or `Esc`
gives up on it.

An action with `run_on = "matching"` needs the whole list, so it runs only on
one short enough to have been read to its end.

A lazy list has its costs. The command stays, waiting, for as long as its view is
open or in the history behind `[` and `]`. It also runs ahead of what is shown by
what fits in the pipe, often 64 KB, so a script may get several pages before you
scroll to any. And the whole list is kept in memory once read.

### Stopping a list that's loading

While the status bar says Portal is loading, `Esc` (`clear`) stops it, and does
nothing else. This is so in any view, lazy or not: think of a `git log --grep`
that has found three matches and keeps looking. What happens to the rows depends
on whether the new ones have taken their place yet:

- If the old rows are still on screen, the new list is dropped, its command and
  all, and they stay as they were, `outdated` if they were.
- Otherwise the rows read stay, and the title keeps its `+`.

A stopped list stays stopped, however far you scroll, until you ask for more
with `G`, a reload, or a new filter or `vars` sort. Its command isn't killed, so
it may keep working until it next has something to print, and that row still
turns up. After that it waits, as a lazy one does, once it has filled the pipe
to Portal. A dropped list's command is killed, so where the rows are only part of
a list, or `outdated`, `G` runs the list command again.

### Letting the list command filter

For a list too big to filter in memory, or a source that searches better than a
fuzzy match, `filter_var` names a var the filter text is written to:

```toml
[views.log.vars]
grep = ""

[views.log.list]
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
order listed or sorted, and the title shows one count. `/` still searches the
rows listed. The var must be declared with a string as its default, which is the
filter the view opens with, as is a value given by `with`; a
[startup filter](#default-action) wins over both, and `Esc` empties it. In an
expression, `vars.grep` reads the filter in effect.

The old rows stay until the new list has a row, and the rest stream in after it.
So until then, or for good if the command fails or you
[stop it](#stopping-a-list-thats-loading) before that, they are another filter's.
The title then says `outdated`, and an action with `run_on = "matching"` doesn't
run. The current row and selected rows can still be acted on. Applying the filter
those rows were listed for makes them current again.

The cursor stays on its row if that is among the first new ones. Otherwise it
goes to the top, and returns to its row if that turns up later, unless by then
you have moved it, or copied from or run an action on the row it's on. Portal
reads no further to find it. As on a reload, rows no longer listed leave the
selection, so a new filter can drop selected rows, and
the status bar says how many. A
[sort that sets vars](#letting-the-list-command-sort) lists again in the same
way, and leaves rows outdated in the same way.

A row listed again keeps what it had for any field the new list leaves out,
which here may be from another filter. For a field that no longer applies,
print `null` in a JSONL record, or leave the TSV column empty.

A startup filter is set before the list command first runs, and so is the query
of `portal --list`, which [shell completion](#shell-integration) uses. Completion
offers each row's first search field, so it only finds rows again if the command
matches that field.

## Item details

When listing items is quick but describing them is slow, split the two. The
list command prints the items, and an optional `details` command then runs once
per item to add fields:

```toml
[views.branches.list]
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
load = "current"
```

| `load` | Details run for |
|---|---|
| `"visible"` (default) | Rows on screen, with more as you scroll |
| `"current"` | The row under the cursor, once it rests there |
| `"all"` | Every row, those on screen first |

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

Refreshing never fetches more than `load` would. In a `"current"` view, other
rows keep their old values, dimmed, until the cursor reaches them.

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

Until a list has ended without failing, its rows may be only part of it. The
title says so with a `+`, as `12+`, and an action with `run_on = "matching"`
doesn't run. This is so while a view is first being listed or a new filter or
sort is streaming in, after such a listing failed or a reload cut it short, and
for a list you [stopped](#stopping-a-list-thats-loading).

While a picker or a [question](#asking-first) is open, the list holds still:
commands carry on, and what they send is taken in when it closes, so an action
runs on what you were looking at. A long list still loading gets no more than
a few thousand rows further.

A failed list command opens the error log, except while you're typing a filter
or search, where the popup would take your next key. The error is logged all the
same, and the [status bar](#the-title-and-status-bars) counts it beside the
prompt, as `⚠ 1`.

A startup filter such as `portal stickr` can skip the list: see
[default action](#default-action).

## Actions

Actions are a view's own commands, or values to copy to the clipboard:

```toml
[views.packages.actions]
upgrade = { run = "npm install -g {{name}}@latest", mode = "foreground", foreground_pause = true, refresh = "list" }
fetch_all = { run = "git -C {{path}} fetch --quiet", mode = "background", run_on = "matching", background_limit = 4, refresh = "details" }

[views.packages.keybindings]
"u" = "upgrade"
"F" = "fetch_all"
```

A key binding is optional. Press `a` to open the action picker, which holds
everything you can do here, with the keys for each: type to narrow the list, and
press `Enter` to run one. The picker has tabs by scope:

| Tab | Shows |
|---|---|
| **Item** | The view's actions for the current item, with the view's default action first, then the commands [bound straight to a key](#keybindings) |
| **View** | Actions for the current view or session: reload, refresh details, refresh the current item's details, next sort, choose sort, clear the sort, toggle the current row's selection, and select a range; then searching, filtering, clearing, and moving. Refresh entries are hidden when the view has no details |
| **Global** | App-wide actions: choose view, back, forward, choose theme, toggle filtering on Enter, toggle help, show error log, and quit |
| **All** | Item, then View, then Global |

The picker always opens on **All**, so with a `default_action`, `a` then `Enter`
runs it on the current item. `Tab` goes to the next tab and `Shift+Tab` to the
previous one, wrapping around. Switching tabs keeps the typed query and resets
the selection to the top match. Keys shown beside actions come from your keymap,
and unbound actions such as `unsort` appear with no key hint. Choosing an action
does what its key does. With no current item, such as in an empty list, the
**Item** tab holds only the [`view` actions](#going-to-another-view) that read
none, such as the one that goes up from a directory. The keys that open the
picker aren't listed in it, and nor is `default_action`'s `Enter` in a view with
no default, where it opens the picker too. `Shift+Enter` opens the same picker
in terminals that can tell it apart from `Enter`, such as Ghostty, kitty, and
WezTerm; tmux needs `extended-keys` set up for it.

Actions belong to their view. If several views need the same command, define it
in each view's `[views.NAME.actions]`, or add it to each view through a
`[views.NAME]` overlay in `config.toml`.

`{{field}}` is replaced with the current item's field, here and in `details`.
Values arrive already shell-quoted, so don't put quotes around a placeholder,
and a literal `}}` elsewhere in the command is rejected. Actions also get the
variables `ITEM` (the `path` field, or else the item's ID) and `ITEM_NAME`.
Details and actions run in the `path` directory when an item has one, except a
handoff, which runs where your shell is.

| Option | Meaning |
|---|---|
| `mode` | See [shell modes](#shell-modes) |
| `foreground_pause = true` | Wait for `Enter` before returning, so what a foreground command printed can be read (default `false`; no effect in the other modes) |
| `background_limit` | How many of the action's commands run at once in the background (default `1`, as with `xargs`, which is safe whatever the command does; no effect in the other modes, and never `0`). The limit holds however many times the action is run, for as long as Portal runs. With `1`, one run's rows go in the order listed |
| `run_on` | Which rows to run on: `"current"` (default), the row under the cursor; `"selected"`, the [selected rows](#selecting-rows); or `"matching"`, every row the filter leaves, once [the whole list](#refreshing) is there. A handoff takes only `"current"` |
| `refresh = "list"` | Run the view's list command again afterwards (not for a handoff), once, after the last item it ran on |
| `refresh = "details"` | Rerun details for the items it ran on |
| `refresh = false` | Refresh nothing (default) |
| `invalidates` | Make rows of another view stale; see [below](#invalidating-another-view) |
| `confirm` | Ask first; see [below](#asking-first) |
| `view`, `with`, `select` | Go to another view instead of running a command; see [below](#going-to-another-view) |
| `copy` | Copy a literal or expression to the clipboard instead of running a command; see [below](#copying-a-field) |
| `help` | Label in the action picker |

A setting for one mode is named after it, and has no effect in the others, so a
tweak can change an action's `mode` alone.

See [`config/views/npm-global.toml`](config/views/npm-global.toml) for a complete view.

### Selecting rows

`Space` selects the current row, or unselects it, without moving. `X` selects
everything from the row you last toggled to the cursor, in the order on screen;
`Shift+Space` does the same in terminals that can tell it apart from `Space`,
which many can't. A selected row has a `✓` beside it, and the title bar counts
them.

An action with `run_on = "selected"` runs once for each selected row, in the
order shown, or on the current row when none are selected:

```toml
[views.brew.actions]
upgrade = { run = "brew upgrade {{name}}", run_on = "selected", refresh = "list" }
```

Of the built-in views' actions, fetch and pull in `repos` (`f` and `p`),
deleting in `branches`, and upgrading in `brew` and `npm-global` (`u`) work this
way. `F` and `P` in `repos` are `"matching"` actions. The rest, and `copy` and
`view` actions, use the current row.

- The selection stays through sorting, filtering, reloading, and running an
  action. A row that is no longer listed is dropped from it, and the status bar
  says so, as `3 selected rows no longer listed`, since with none left a
  `"selected"` action runs on the current row. Rows that an action with
  `refresh = "list"` ran on aren't counted: removing them may be what it's for.
- An action runs only on the selected rows the filter shows. The title counts
  the others, as `5 selected, 2 hidden`, and clearing the filter brings them
  back. Selected rows that a [lazy](#reading-a-long-list-as-you-scroll),
  [stopped](#stopping-a-list-thats-loading), or still loading list hasn't come to
  count as hidden too, until they turn up or the list ends without them. With all
  of them hidden, the action does nothing.
- `clear` (`Esc` or `Ctrl+C`) clears the selection once there is no filter or
  search left to clear, and nothing [loading](#stopping-a-list-thats-loading) to
  stop.
- Each view has its own selection, which `[` and `]` bring back with it.

In the foreground, Portal leaves the screen once, runs the command for one row
after another, and returns after the last, refreshing once. A failure is
reported in the status bar and `e`, and the rest still run. `Ctrl+C` stops the
command running and the rows after it; Portal stays open. This is so for any
foreground action, on one row or many. A command that ends with status 130, as
programs that read `Ctrl+C` themselves do, stops the rest too.

A command ended by `SIGPIPE`, or with status 141, hasn't failed: what was reading
its output quit first, as a pager does when you leave it before the end. Nothing
is reported, the rest still run, and what the action refreshes is refreshed.

### Copying a field

An action with `copy` copies a value for the current item to the system
clipboard instead of running a shell command. The value is literal text or one
CEL expression in curlies, like a `with` value, seeing `item` and the view's
`vars` as a `with` value does:

```toml
[views.worktrees.actions]
copy_branch = { copy = '{item.branch}', help = "Copy branch" }
copy_head = { copy = '{item.head}' }

[views.worktrees.keybindings]
"y" = "copy_branch"
```

`copy` is exclusive with `run` and `view`, and doesn't take their options
(`mode`, `refresh`, `run_on`, `confirm`, `invalidates`, `with`, or `select`). A
`copy` expression is compiled when the config loads, with mistakes reported at
the action's path. Copying applies only to the current item: it does nothing
when there is none, never runs for every item, and doesn't ask for
confirmation. On success a short `Copied` notice appears in the status bar; a
value that fails to evaluate, such as one that comes to `null` or a list, or a
clipboard that can't be opened (for example without a display) is reported in
the error log. `help` is its label in the action picker; bind it with a key like
any view action, use it as `default_action`, or choose it from the action
picker's **Item** tab. There is no default key.

### Asking first

An action with `confirm` puts a question over the list before it runs, and runs
only if you press `Enter` or `y`. Any other key, `Esc` included, declines, so
the question is the last thing between a keystroke and something you can't
undo. The exception is the keys that [scroll](#popups-that-scroll): they never
answer, and do nothing where the whole question fits.

```toml
remove = { run = 'git worktree remove {{path}}', confirm = '{"Remove worktree " + item.name + "?"}' }
```

The question is literal text or one expression in curlies, like an element's
fields. It sees `item`, `vars` as a `with` value does, and `count`,
how many rows the action will run on. It asks once, however many that is, so say
what the action will do, such as `'{"Delete " + string(count) + " files?"}'`.
`item` is the current item if the action will run on it, and otherwise the first
row it will run on. Those rows are fixed when the question is asked: the list
[holds still](#refreshing) until you answer. Nothing is asked when
there is nothing to run on. A question that fails, such as one that comes to `null`, is
reported and the action doesn't run.

A tweak in `config.toml` turns a question off for an action that has one:

```toml
[views.worktrees.actions.remove]
confirm = false
```

### Going to another view

An action with a `view` and no `run` opens another view of the same file, and
`with` hands it values from the current item:

```toml
[views.repos.actions]
branches = { view = "branches", with = { repo = '{item.path}' }, help = "List its branches" }

[views.repos.keybindings]
"b" = "branches"

[views.branches.vars]
repo = "."      # what it lists when opened on its own

[views.branches.list]
command = 'git -C "$repo" branch --format "%(refname:short)"'
```

Each name in `with` is a [var](#variables) of the view, and each value is what
to set it to, written like an [element's](#columns) fields: literal text, or one
expression in curlies. Here `$repo` is the current item's `path`. An expression
sees `item`, the current item's fields, and `vars`, the vars of the view you're
leaving, as it was opened and with what its filter or
[sort](#letting-the-list-command-sort) has set since. A `with` that reads `item`
needs a current one, and that needs nothing else does not:

```toml
# Above the directory the view lists, even where it lists nothing.
up = { view = "dirs", with = { root = '{vars.root + "/.."}' } }
# The same text each time.
log = { view = "commits", with = { rev = "main" } }
```

The result must be a single value: a `null`, such as `item.path` for an item
without one, or a list or map, is an error, and you stay where you are.

`select` puts the cursor on an item of the view you go to, once it's listed: the
ID of the item, as text or an expression like a `with` value. Going up from a
directory lands on the directory you left:

```toml
up = { view = "dirs", with = { root = '{absolute(vars.root + "/..")}' }, select = '{absolute(vars.root)}' }
```

An item the view doesn't list, or a `select` that comes to `null`, only leaves
the cursor at the top. Moving the cursor before the item arrives keeps it where
you put it. The view's own
`vars` are its parameters, with defaults for when nothing is passed. Loading
checks that `view` is in the same file, that `with` sets only vars it declares,
and that the expressions compile. Values come only from these, never from a
prompt.

- The view is listed afresh each time. `[` goes back to where you were, with
  your filter, search, and cursor, and `]` forward again, and neither runs
  anything.
- The title bar says what the view was opened with, as `Branches: ~/code/portal`,
  shortening the start of it when there isn't room.
- A view opened this way passes the values it has on to the views it goes to
  that declare the same vars, so a `commits` view reached from `branches` is
  still about the same repository. `with` replaces any of them.
- An action without `with` needs no current item, so it can go to a view that
  isn't about one.

Nothing comes back from the view you go to. Put the verb there: a view of a
package's versions gets the package as a var, and its action installs the one
chosen. The view you left isn't refreshed when you return, unless the action that
changed something says what it changed with `invalidates`; see below.

### Invalidating another view

An action that changes something shown in another view of the file says which
rows with `invalidates`:

```toml
remove = { run = 'git worktree remove {{path}}', mode = "background", refresh = "list",
           invalidates = { view = "repos", item = '{absolute(vars.repo)}' } }
```

When it finishes, the rows of that view with those IDs have their details run
again the next time they're on screen, in every instance of the view that is
open, however it was reached. Here the `Trees` count of a repository is right
when you go back after removing one of its worktrees. `view` is a view of the
same file, checked when the config loads. `item` is literal text or an
expression like a `with` value, over `item`, the item the action ran on, and
`vars`, the vars of the view it ran in, and gives one ID or a list of them. A
background action on several items names the rows of all of them, and it
invalidates once, after the last. Without `item`, the whole view is listed again
the next time it's shown. A handoff can't use it.

`refresh` says what an action changes in its own view; `invalidates` says what it
changes in another.

### Default action

A view can set `default_action`, the semantic default that the built-in
`default_action` key binding runs (`<Enter>` by default):

```toml
[views.repos]
default_action = "open"

[views.repos.actions.open]
run = "cd -- {{path}}"      # always cd, even if zoxide is installed
mode = "handoff"
```

In a view with actions but no `default_action`, `Enter` opens the action picker;
a view with no actions does nothing.

A view can also name the action a single startup filter match runs:

```toml
[views.repos]
startup_single_match_action = "open"   # optional; false disables
```

The positional argument, such as `portal stickr`, is a startup filter: it
narrows the list, best fuzzy match first, or is handed to a
[list command that filters](#letting-the-list-command-filter). When it leaves
exactly one item, the list command finished without errors, and the effective
startup action is a `handoff` action without `confirm`, Portal runs it straight
away, without opening the list or running any details. Like any handoff, that
needs [shell integration](#shell-integration). Zero or several matches open the
TUI with the filter applied and the cursor on the first match, and no filter
prompt unless [`default_mode`](#searching-and-filtering) is `"filter"`. The
shortcut happens only at startup; filtering later never runs an action.

`startup_single_match_action` names an action of the view, and is validated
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

Where the startup action has `confirm` or another mode, Portal opens the list
with the single match as the current item instead. Precedence is CLI flag,
global veto, per-view `startup_single_match_action` (view file then config
overlay), global default, then `default_action`.

## Sorting

A view can declare sorts, which `s` cycles through and `S` chooses from a
picker. Each orders by one thing: a `field` the list command returns, the scores
a `score` command prints, or `vars` for a
[list command that sorts](#letting-the-list-command-sort):

```toml
[views.repos]
default_sort = "frecency"   # without it, the view starts unsorted

[views.repos.sorts.name]
field = "name"

[views.repos.sorts.frecency]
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

While filtering, the best matches come first and the sort settles ties. Where
the [list command filters](#letting-the-list-command-filter), the sort alone
orders the rows.

### Letting the list command sort

For a list too long to sort in memory, or an order only its source knows, a sort
can set `vars` and run the list command again:

```toml
[views.log.vars]
direction = ""

[views.log.list]
command = 'git log $direction --format=%h%x09%s'
format = "tsv"
fields = ["id", "subject"]
key_field = "id"

[views.log.sorts.oldest]
vars = { direction = "--reverse" }
```

Rows keep the order they are printed in, so such a sort takes no `order`. Each
name in `vars` is a [var](#variables) the view declares, other than its
`filter_var`, and each value is text. The vars arrive in the environment like
any others: `$direction` is left unquoted here so that when empty it is no
argument at all.

While the sort is in effect its values stand in for the vars, for every command
of the view and for `vars` in an action's
[expressions](#going-to-another-view). Leaving it, for another
sort or with `unsort`, puts back what each var held: its default, or what the
view was [opened with](#going-to-another-view). What a sort sets doesn't go on
to other views.

The list command runs only when a var's value changes, so switching between two
`field` sorts runs nothing, while leaving a `vars` sort for one lists again. A
view whose `default_sort` has `vars` uses them from its first listing, as does
`portal --list`. Switching stops a run still going, and rows, cursor, and
selection behave as with a
[list command that filters](#letting-the-list-command-filter): the title says
`outdated` until the rows are the ones listed for the sort in effect.

## Columns

A column shows either one element, written in the column itself, or several in
`elements`. An element has a `selector` that finds a raw value, a `format` that
turns it into text, and a `class` that styles it:

```toml
[[views.repos.table.columns]]
header = "Branch"
selector = "branch"
format = '{value != null ? value : "..."}'
class = '{value == "main" ? "success" : ""}'
width = "pct:20"

[[views.repos.table.columns]]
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
- `class` is one of the [theme classes](#theme), or an expression that gives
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
them freely. JSON whole numbers are ints. Portal adds two functions, since CEL has no
`printf`:

| Function | Result |
|---|---|
| `fixed(number, digits)` | The number with that many decimals: `fixed(1.5, 2)` is `"1.50"` |
| `truncate(text, max)` | The text cut to `max` characters, ending in `…` if it was cut |
| `absolute(path)` | The path from the root, with `.` and `..` worked out as text, without looking at the disk. A relative one starts where Portal did: `absolute("./..")` is the directory above |

Expressions are checked when the view loads, and a mistake is reported with its
place, such as `views.repos.table.columns[1].elements[0].format`. One that fails
when a row is prepared shows `⚠` in the cell and is listed once in the errors
(`e`), and the rest of the screen carries on.

A column is one element or `elements`, not both. `joiner` is for `elements`
only.

The `repos` view provides these fields:

| Field | Value |
|---|---|
| `name` | Short display name |
| `search_name` | Path relative to home |
| `path` | Full path |
| `branch` | Current branch or detached HEAD hash |
| `upstream` | Upstream ref (e.g. `origin/main`) |
| `ahead` / `behind` | Commit count vs upstream (empty when 0 or no upstream) |
| `even` | Boolean: upstream exists and counts are 0/0 |
| `staged` / `modified` / `untracked` / `conflict` | Booleans from `git status` |
| `stash` | Stash count (empty if 0) |
| `worktrees` | Worktrees besides the repository itself (empty if 0) |

Column options: `width` (required), `header` (required when `show_header` is
on, as it is by default), `joiner` (default `" "`), and `align` (`"left"`, the
default, `"center"`, or `"right"`). Widths: `"auto"` (as wide as the widest content shown so far, so it grows as you scroll to wider rows and doesn't shrink back until the rows change), `"fill"`
(remaining space), `"pct:N"` with N up to 100, `"min:N"`, `"max:N"`, or an exact integer.

Columns are two cells apart. A view changes that with `column_spacing`, which
needs no copy of its columns:

```toml
[views.repos.table]
column_spacing = 1
```

## Frame

The title bar, the top line, says what the view is and how many items it
shows (`Repositories · 3 / 40` while filtering), with the sort in use on the
right, or nothing there when unsorted. A view sets its own words with `label`,
and a sort with its own `label`. Without one, the name is shown:

```toml
[views.repos]
label = "Repositories"
```

`border` in
`~/.config/portal/config.toml` changes the frame for every view, and a view
changes its own in its `[table]`:

```toml
border = "rounded"          # "full", "rounded", "top" (the default) or "none"

[views.repos.table]
border = "none"
```

A view with no rows to show keeps its title and column headers, and says why
where the rows would be: it is loading, its listing failed or was stopped,
`Nothing matches "text"` the filter, or there is nothing to list. A view says
what that last one means with `empty`, in plain text:

```toml
[views.brew]
empty = "Everything is up to date"
```

It never stands in for the others, so a list that failed or was filtered isn't
taken for good news. Without it, or with a blank one, Portal says
`No items found for view 'brew'.`

### The title and status bars

The title bar has the title on the left and the sort on the right. The title
counts the rows, or those the filter leaves, as `12 / 5000`, with a `+` for as
long as there may be [more of the list](#refreshing) to come. The status
bar, the bottom line, has on its left the filter, the search, messages, and what
Portal is doing, and on its right the last error, as
`⚠ portal: exited with 1 (2 total) · e to show`, where it stays. At the right
end is where you are in the list, as `168 of 257`: the current row's place among
the rows shown, which with a filter are those it leaves, and how many those are.
It has the title's `+` for as long as that has one, and there's none without
rows.

A dim line of hints shows what you can press, in whatever room the status bar
has left. It reads your keys, so a rebound key shows as rebound. Hints that don't
fit are left out, from the end, so the one for help, which leads to the rest,
comes first. There are none while you're typing.

When not everything fits, what matters least gives way first, shortening with
`…` where it can. From what matters most:

1. The filter or search being typed, which keeps at least 22 columns and takes
   what the rest leave.
2. Warnings and messages. Quitting with actions still queued drops them, so the
   first press only says so, and the second, within five seconds, quits. Opening
   a prompt takes the warning back.
3. The error. Its message shortens and then goes, leaving the item's name,
   which shortens too; then `⚠ 2 · e to show`, then `⚠ 2`. While you're typing a
   filter or search it is only `⚠ 2`, since `e` is text there.
4. The filter and search in effect. A long one keeps 20 columns before what is
   below takes any.
5. Loading, operations in progress, `✓ Done`, and sorting.
6. The title and the sort. The title loses the start of what the view was opened
   with, then the end of its label, and keeps its counts, for which the sort
   shortens or goes.
7. The position, which is never cut: it shows whole or not at all.
8. Hints.

`✓ Done` follows the background actions and details commands that ran together,
from when the view had none running until it has none again, and only if all of
them succeeded. After a failure, only the error shows.

A message, such as `Copied`, and `✓ Done` show for three seconds.
`notice_duration` in `config.toml` sets that in milliseconds, and 0 shows none
of them:

```toml
notice_duration = 5000
```

### The error log

`e` opens the errors, newest first, as far back as the last 100. It
[scrolls](#popups-that-scroll), and opens at the top, to which a new error
brings it back. `c` clears it and closes it. `Esc`, `Ctrl+C`, `e`, and `q` close
it and keep the errors. Other keys do nothing.

### Popups that scroll

The error log, a [question](#asking-first), and the `?` help scroll when they
don't fit: with the keys that move through the list (`j`, `k`, `g`, and `G` as
shipped), and always with `Up`, `Down`, `PageUp`, `PageDown`, `Home`, and `End`.
The wheel works too in terminals that send it as arrow keys. The bottom border
then says at its right end how far you've read, as `30 of 80`: the last line
showing, of all of them.

A picker with more entries than fit says there where the highlighted one is, as
`12 of 100`, among those the typed text leaves. Letters are text in a picker, so
it moves with `Up`, `Down`, `PageUp`, `PageDown`, `Home`, and `End` (and
`Ctrl+P` or `Ctrl+K` up, `Ctrl+N` or `Ctrl+J` down).

## Theme

A theme says how Portal looks: a style for each *class*. A view doesn't pick
colors. It gives an element a class, as in `{ selector = "behind", class =
"error" }`, and whichever theme is in use says what `error` looks like. Every
theme styles the same classes, so every theme works with every view. These are
all there are, and any other written in a theme or a view is an error:

| Class | What it styles |
|---|---|
| `current`, `header`, `title`, `border`, `search`, `stale` | The row under the cursor (in the list and in pickers), the table header, the title, borders, search matches, and rows showing values from before a refresh |
| `popup`, `status` | The help popup's border, and the status bar and its prompts |
| `body` | The whole screen. Unset, it is your terminal's own colors |
| `muted`, `accent` | Quiet and standout text; `muted` also styles the key hints, and `accent` the mark beside a selected row |
| `success`, `info`, `warning`, `error`, `critical` | What a value means, from good to bad |

Press `t` to choose a theme. The picker shows each theme's label, with
`default` first, shows each as you move through the list, and narrows by label
or theme name as you type. `Enter` keeps it and saves its name as `theme` in
`~/.config/portal/config.toml` (keeping the file's comments and layout), and
`Esc` goes back to the one you had. `--theme NAME` uses a theme by name for one
run without changing the config; while it is in use, the picker marks it
`from --theme`:

```toml
theme = "catppuccin-mocha"
```

`default` uses only your terminal's named colors, so it follows your terminal's
palette and works anywhere. The `catppuccin-latte`, `catppuccin-frappe`,
`catppuccin-macchiato`, and `catppuccin-mocha` themes ship too. They use hex
colors. When the terminal advertises 24-bit color (`COLORTERM=truecolor` or
`24bit`), as modern terminals including Terminal.app on macOS 26 and later do,
they are shown as written; elsewhere, including older Terminal.app, each hex
color is rounded to the nearest fixed 256-color palette entry (16–255, the color
cube and grayscale ramp) so the colors stay close. They also paint the screen's
background, which `body = ""` turns off.

A theme is a `[themes.NAME]` table with a `label` to show in the picker and a
`classes` table of `class = "style"` (the label falls back to the name, and a
blank label counts as unset). A style
is `"fg on bg modifiers"`: colors are names like `red` or `lightblue`, hex like
`#ff0000`, or 256-color numbers, and the modifiers are `bold`, `dim`, `italic`,
`underline`, `reversed`, `crossed_out`, `hidden`, `slow_blink`, and
`rapid_blink`. A class a theme leaves out is styled
the way the `default` theme styles it, and an empty style leaves a class
unstyled. A style has at most one color of its own and one after `on`.

A theme can also have a `palette` of its own color names, which its styles use:

```toml
[themes.mine]
label = "Mine"

[themes.mine.classes]
current = "base on mauve bold"
error = "red"
body = "text on base"

[themes.mine.palette]
base = "#1e1e2e"
mauve = "#cba6f7"
red = "#f38ba8"
text = "#cdd6f4"
```

Themes can be in `config.toml`, or in files in `~/.config/portal/themes/` that
hold any number of them. A theme with the name of one that ships with Portal, or
of one defined earlier, changes it instead of replacing it. This makes
`[themes.catppuccin-mocha.classes]` with `critical = "red bold underline"` in
your config a small tweak. A tweak sets `label` the same way. The built-in themes
are in [`config/themes/`](config/themes/).

## Switching views

Press `v` to open another view: type to narrow the list by label or file name,
move with the arrow keys, and press `Enter`. It lists every view file found and
the built-in ones by label, and opens the file by its name. The picker's tabs
split them into **Yours**, **Built-in**, and **All** (the default). `Tab` goes
to the next tab and `Shift+Tab` to the previous one, wrapping around. Switching
tabs keeps the typed query, narrows the new tab's entries by it, and resets the
selection to the top match. Each entry says whether it is yours or built in,
and shows the file name when that differs from the label. A file of yours with
a built-in's name replaces the built-in: it appears under **Yours** and
**All**, and the built-in no longer appears under **Built-in**. Hidden files
stay out of all three tabs until you press `Ctrl+H` to show hidden; with it on,
they appear in the tabs that apply to them with a `hidden` note beside the
label. The toggle starts off each time the picker opens and keeps its state
while you switch tabs. Another view of the file you're in is reached by an
action that [goes to it](#going-to-another-view).

A view runs its commands the first time you show it, and keeps its results while
you're elsewhere.

`[` goes back to the view you came from, and `]` forward again, counting each
way of getting somewhere: `v`, or an action that goes to a view. Each view keeps
your filter, search, and cursor until you return to it. A view that was opened
with values is let go once going somewhere else drops it from `]`, and Portal
remembers the last hundred places.

## Searching and filtering

Press `/` to search forward incrementally. Backward search is the `search_backward`
action, with no key until you bind one, such as `"?" = "search_backward"`. Search
matches substrings with smart case (case-insensitive unless the query contains
an uppercase letter), keeps the whole list, moves the cursor to the first match
as you type, and highlights matched characters. `n` repeats the search in the
direction it ran (up after a backward search), and `N` reverses it. `Enter` keeps the search;
`Enter` on an empty prompt clears the search and its highlights, and `Esc`
cancels the prompt without changing the active search. The status bar shows the
active search with `↓` for forward or `↑` for backward.

A search looks through the rows there are, and never waits for more. While the
title has a `+`, as with a [lazy list](#reading-a-long-list-as-you-scroll) or
one still loading, a search doesn't wrap around: with no match in its direction
the cursor stays, and after `Enter`, `n`, or `N` the status bar says where it
looked, as `No match below in 200 loaded rows`. So to look further, press `G`,
then `n` again. `n` looks below the cursor, so after `G` loads more rows, press
`n` before pressing `G` again, or use `N` for the rows passed over. Without a
`+`, a search wraps around.

Press `=` to filter the active view's search fields, and `Enter` to keep the
filter; it runs nothing. While the prompt is open, `Up` and `Down` move through
the list, as do `Ctrl+P` or `Ctrl+K` up and `Ctrl+N` or `Ctrl+J` down. With no
prompt open, `Esc` or `Ctrl+C` clears the filter and any active search, and with
neither left, the
[selection](#selecting-rows), but while a list is
[loading](#stopping-a-list-thats-loading), it stops that instead. `clear_filter`
and `clear_search` are also bindable if you want them cleared separately. `q`
quits.

Pasted text goes into the filter or search prompt, or a picker's query, as one
line, and never acts as keys, so press `Enter` yourself. Anywhere else a paste
does nothing. This needs a terminal with bracketed paste.

To type first, as in fzf, set this at the top of `config.toml`:

```toml
default_mode = "filter"   # "normal" (the default) leaves the keys on the list
```

The filter prompt then opens whenever a view is opened, at startup included,
holding the filter the view was opened with. It works as it does after `=`:
`Enter` keeps the filter and gives the action keys back, and `Esc` clears it.
Going [back or forward](#switching-views) returns to a view as you left it, so it
opens no prompt there. It is one setting for every view.

### When the filter applies

The filter applies as you type. Two settings change that, at the top of
`config.toml` for every view, or in a `[views.NAME]` table for one:

```toml
filter_on = "enter"      # "change" (the default) applies it as you type
filter_debounce = 250    # with "change": milliseconds typing must pause
```

`Enter` always applies the filter at once, and unset, `filter_debounce` is 0, or
250 where the [list command filters](#letting-the-list-command-filter), so that
it doesn't run for every key. A 0 that is set is followed there too.
Until typed text is applied, the rows, counts, and actions, including
`run_on = "matching"`, follow the filter already in effect. `Esc` clears at once
either way, and a [startup filter](#default-action) applies from the start.

Each setting comes from the strongest of these that has it: the global setting,
the view file, the view's table in `config.toml`. The `toggle_filter_on` action
switches `filter_on` for every view until Portal exits. It has no default key;
bind one, such as `"F" = "toggle_filter_on"`, or choose **Toggle filtering on
Enter** from the `a` picker's **Global** tab.

## Keybindings

Press `?` in the TUI for a few lines on getting around, with the keys in effect,
and `a` for [everything there is to do](#actions) and its keys.

Every action shown there works from it, except moving, which only
[scrolls](#popups-that-scroll) the help where it doesn't fit, so scrolling
leaves it open: a key for one closes it and does that, `Enter` for the default
action included. `Esc`, `Ctrl+C`, and `?` close it. Keys for anything not
shown do nothing, even a key bound straight to the default action.

There are two levels, with the same syntax. A view's `[views.NAME.keybindings]` apply
only while it is on screen and take precedence over the global `[keybindings]`,
which belong in `config.toml`. A global key can name a built-in action such as
`quit`, an inline shell command, or an action of the view on screen; a view key
can name its view's actions or built-ins, or hold an inline command too.
`false` in place of any of these turns a key off: in a view, a global key
too.

Global keys:

```toml
[keybindings]
"j" = "navigate_down"
"<Down>" = "navigate_down"
"v" = "select_view"
"t" = "select_theme"
"[" = "back"
"]" = "forward"
"<Esc>" = "clear"
"<C-c>" = "clear"
"<Space>" = "toggle_select"
"X" = "select_range"
"<S-Space>" = "select_range"
"r" = "refresh_current"
"R" = "refresh"
# "L" = "reload"             # reload has no default key
"s" = "next_sort"
"S" = "select_sort"
"/" = "search"
"n" = "search_next"
"N" = "search_previous"
"=" = "filter"
"?" = "help"
"q" = "quit"
"<Enter>" = "default_action"
"a" = "action_menu"
"l" = { shell = "lazygit", mode = "foreground" }
"m" = { shell = "nvim .", mode = "foreground" }
"o" = { shell = "open .", mode = "background" }
```

Key notation: a character (`j`, `q`, `[`) or a name in angle brackets (`<Enter>`,
`<Esc>`, `<Left>`, `<Right>`, `<Up>`, `<Down>`, `<Backspace>`, `<Tab>`,
`<Space>`). `C-` adds Ctrl and `A-` adds Alt, as in `<C-u>` and `<A-x>`, and
`S-` adds Shift to a name. Terminals don't deliver every combination: many send
`Ctrl+I` as `Tab` and `Ctrl+M` as `Enter`, some need a setting to send Alt, and
only some can tell `<S-Enter>` from `<Enter>`, or `<S-Space>` from `<Space>`.

While you're typing a filter or search query, characters are text. In the
filter prompt, a key bound to `clear` or `clear_filter` still works if it isn't a
character, such as `<Esc>` or `<C-u>`, and [some keys
move](#searching-and-filtering) through the list. In the search prompt, `Esc`
cancels the prompt and restores the active search, while `Enter` commits it. The
pickers have fixed keys: `Esc` or `Ctrl+C` closes them, `Tab`/`Shift+Tab` cycles tabs
when there are tabs, and [these move](#popups-that-scroll).

### Shell modes

- `"foreground"` — suspend the TUI, run the command (for [each selected row](#selecting-rows), if it says to), then return. `Ctrl+C` stops the command without quitting Portal. Good for `lazygit`, `nvim`, `git log`.

  With `foreground_pause = true`, on an action or an inline keybinding, Portal returns only after `Press Enter to go back to Portal` is answered, so the output can be read. It asks once, after the last row, whether the commands succeeded or failed, but not after `Ctrl+C` stopped them. `Ctrl+C` at the question goes back too. Upgrading in `brew` and `npm-global` does this.
- `"background"` — the TUI stays active; a failure is reported against its item, with what the command printed to stderr, in the status bar, with a hint for the errors log (`e`). Good for `git fetch`, `open .`.
- `"handoff"` — portal writes a shell script with `ITEM` and `ITEM_NAME` variables plus your command, then quits. The shell wrapper `source`s the script, so the command can change your shell's directory.

## Shell integration

Add to `~/.zshrc`:

```zsh
eval "$(portal --init zsh)"
```

This defines a `p()` wrapper function and sets up fuzzy tab completions for
both `p` and `portal`. Completions run the starting view's list command (`portal
--list`) and match the same `search_fields` as filtering, unless the
[list command filters](#letting-the-list-command-filter), so `p po<TAB>` can
complete to `p code/portal`. After `-v` they complete view names, or files once
what you've typed looks like a path.

Press `Enter` on a directory and portal writes the `open` command, with the path filled in, to the handoff file and quits. The wrapper `source`s it and you land there. Without the wrapper there is no handoff file, so Portal stays open and says in the [error log](#the-error-log) that the handoff needs shell integration. Arguments to `p` are forwarded to portal:

```bash
p proto    # launch portal pre-filtered to "proto"
```

## Design

- **Rust** + **Ratatui** TUI, with **tokio** running the view commands (each batch runs
  up to 8 details at once, and one command of each background action unless its
  `background_limit` says more)
- The core has no data sources of its own: listing, status, sorting scores, and
  actions are shell commands in [view files](#view-files), the built-in views'
  included
- **TOML** config at `~/.config/portal/config.toml`
- No daemon and no hidden state
- `repos` leaves pushing and diffing changes to lazygit (`l` key)

## Install

```bash
cargo install --path .
```

The `repos` view requires `git` and `jq` on PATH. Optionally `lazygit` for inline
repo work, and `zoxide` for frecency sorting and jumping with `z`.
