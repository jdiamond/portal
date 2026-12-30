# Built-in views

The keys and columns of `git-repos`, `file-system`, `dirs`, and the views
reached from `git-repos`.
The [README](../README.md#built-in-views) lists every built-in view and says how to change
one.

## `git-repos`

It searches `~` (up to `max_depth = 4`, skipping common non-repo and macOS user
folders) for Git repositories. To start on it every time, set
`default_view = "git-repos"` in `~/.config/portal/config.toml`.

| Key | Action in `git-repos` |
|---|---|
| `Enter` | Go to the directory (with zoxide's `z` if your shell has it) |
| `a` | Choose an action from the picker |
| `x` / `Space`, `X` | [Select or unselect](using-portal.md#selecting-rows) a repo, or select a range of repos |
| `f` / `F` | Fetch the selected repos, or this one / all visible repos |
| `p` / `P` | Pull (fast-forward only) the selected repos, or this one / all visible repos |
| `r` | Refresh the current repo's status |
| `R` | Refresh the status of all repos, or only matching repos while filtering |
| `l` | Open Lazygit |
| `y` | Open Yazi |
| `w` | Go to the repository's [worktrees](#git-worktrees) |
| `b` | Go to the repository's [branches](#git-branches) |
| `c` | Go to the repository's [commits](#git-commits) |
| `s` / `S` | Sort by frecency or by name / choose a sort |

The `Trees` column counts a repository's worktrees besides the repository
itself, and is blank when it has none.

The `git-repos` view provides these fields:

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

To narrow where it searches (and shorten row names to paths relative to those
roots), configure `roots`, `max_depth`, or `skip` in
`~/.config/portal/config.toml`:

```toml
[views.git-repos.vars]
roots = ["~/code", "~/work", "~/dotfiles"]
```

`~` is expanded, and a row's name is its path relative to the root it was found
under.

A second set of repositories can be a view of its own, which
[extends](writing-views.md#basing-a-view-on-another) this one. Save this as
`~/.config/portal/views/work-repos.toml`:

```toml
extends = "git-repos"
label = "Work repositories"

[vars]
roots = ["~/work"]
```

It has the keys and columns of `git-repos`, and `h` in the worktrees, branches, or
commits of one of its repositories comes back to it.

## `file-system`

`p -v file-system` lists the directory you're in: directories first, then the
rest, each by name, with sizes and the dates they were last changed. `s` sorts by
name, newest first, or largest first. A symlink to a directory counts as a
directory, and anything else that isn't one, a broken link included, as a file.
Names with a line break in them are left out.

| Key | Action in `file-system` |
|---|---|
| `Enter` | Go into the directory, or edit the file in `$VISUAL`, else `$EDITOR`, else `vi` |
| `l` / `h` | Go into the directory / go to the one above, with the cursor on the one you left |
| `c` | Leave Portal and go to the directory, or to the one the file is in (with zoxide's `z` if your shell has it) |
| `.` | Show or hide hidden entries, those whose names start with a dot |
| `L` | List everything below, or one level |
| `f` | List everything, only files, or only directories, in turn |
| `d` | Move the [selected entries](using-portal.md#selecting-rows), or this one, to the trash, after asking. Unselects what it moves |

`d` runs `trash`, which recent macOS has, or else `gio trash`, as on many Linux
desktops. Without either it fails; nothing is ever deleted.

The title bar says what is listed and the full path, as
`Files: /home/ada/code (with hidden)`. `[` comes back, and `]` goes forward
again. What `.`, `L`, and `f` set is passed on by `l` and `h`.

These vars can be set, and are what the keys change:

| Var | Value |
|---|---|
| `root` | The directory to list. `.` is where Portal started |
| `hidden` | `true` lists hidden entries too |
| `deep` | `true` lists everything below `root`, the shallowest levels first. It doesn't go into symlinked directories |
| `show` | `all`, `files`, or `directories` |
| `skip` | Directories a deep list leaves out, with everything in them: `.git`, `node_modules`, `target`, and `~/Library` unless you give your own. A name leaves out every directory called that; `~/name` only that one. One level lists them like anything else |
| `links` | `false` leaves out symlinks to directories |

A view of your own can [extend](writing-views.md#basing-a-view-on-another) it, as
`dirs` does. This one, saved as `~/.config/portal/views/recent.toml`, lists the
files below the one you're in, newest first:

```toml
extends = "file-system"
label = "Recent files"
default_sort = "newest"

[vars]
deep = true
show = "files"
```

Its rows have `id` (the full path), `name` (the path below `root`), `kind`
(`directory` or `file`), `size` in bytes, `modified` in seconds since 1970, and
`date`.

## `dirs`

The view Portal starts on: [`file-system`](#file-system) with `deep = true` and
`show = "directories"`, so it has that view's keys and vars. It differs in that:

- `Enter` goes to the directory, as `c` does.
- Only names are shown, sorted by frecency (with zoxide) or by name.
- Symlinks to directories are left out (`links = false`).

`l` goes into the directory under the cursor, and `h` goes to the one above the
current root, as in Yazi, with the cursor on the one you left. Each is the same
view again, with `root` set by the [`view` action](actions.md#going-to-another-view).
The title bar shows the full path of the root, as `Directories: /home/ada/code`.
`[` comes back, and `]` goes forward again.

Hidden directories, those whose names start with a dot, are left out. `.` shows
them and leaves them out again, and the title then ends with `(with hidden)`.
That sets the `hidden` var, which `l` and `h` pass on. To start with them shown:

```toml
[views.dirs.vars]
hidden = true
```

The `skip` var names other directories to leave out, with everything in them. It
starts as `.git`, `node_modules`, `target`, and `~/Library`, and a list of your
own replaces it, so keep `.git` in it to leave the inside of each repository's
out while hidden directories are showing.

What you set in `[views.file-system]` reaches `dirs` too, unless `dirs` says
otherwise, as it does for the vars above.

## `git-worktrees`

`w` on a repository in `git-repos` goes here, to look over its worktrees and
remove the ones left behind. Nothing is fetched, so press `f` first to learn
which branches were deleted on the remote.

| Column | Says |
|---|---|
| Remote | `gone`: it tracked a remote branch that has since been deleted, as after a merged pull request. `local`: it exists on no remote, so it was never pushed. `pushed`: a branch of that name is on a remote, but isn't tracked. `tracking`: it tracks one that is still there. Tracking another local branch doesn't count |
| Unpushed | Commits on no remote branch at all. After a squash merge these still count, so `gone` is the surer sign |
| Merged | Its commit is already part of the default branch |
| Last commit | How long ago the tip commit was made; `s` sorts oldest first or by name |
| Dirty | `S`taged, `M`odified, and `U`ntracked changes, filled in for the rows on screen |
| Note | `main` is the repository itself, `locked` and `missing` are what Git says |

| Key | Action in `git-worktrees` |
|---|---|
| `Enter` | Go to the worktree's directory |
| `h` | Go up to the list of repositories, listed afresh, with the cursor on this one |
| `d` | Remove the worktree, after asking. Git refuses one with changes in it, and the branch stays. The repository's own worktree is left out |
| `D` | Remove the worktree and delete its branch, after asking. The repository's own worktree is left out. A branch whose remote is `gone` is deleted with `-D` when it is still gone at deletion time, since a squash merge never looks merged to `-d`; if merging it into the default branch would change anything or conflict, the question says its work will be lost, and if that cannot be checked it says the work may be lost. If its upstream is no longer gone, it refuses and removes nothing. Any other branch is deleted with `-d`, which refuses an unmerged one |
| `f` | Fetch, dropping the branches that were deleted on the remote |
| `b` | Go to the [branches](#git-branches), as seen from this worktree |
| `c` | Go to the worktree's [commits](#git-commits), from its own `HEAD` |

Before removing, `d` and `D` check that the worktree is still at the path,
branch, and commit that were listed, and `D` also checks that its branch still
exists at that commit and, if its remote was `gone`, that it still is. If not,
they refuse and change nothing. Because the `gone` check merges the branch into
the default branch, a branch already squash-merged there can still warn if
later edits to the default branch make that merge conflict.

The repository is the `repo` var, which `.` makes the one Portal started in. The
title bar shows its full path.

`h` goes back to the list you came from. `git-repos` hands its own name to the
views it opens, in their `repos_view` var, and `git-worktrees`, `git-branches`,
and `git-commits` pass it on, so a copy of `git-repos` under another name is
gone back to as well. Opened on their own, they go to `git-repos`. A view of
yours that replaces one of the three has to declare `repos_view`.

## `git-branches`

`b` on a repository in `git-repos`, or on a worktree in `git-worktrees`, goes
here: its local branches, newest first, to see which can go and to switch to one. A `*`
marks the one checked out where you came from. As in `git-worktrees`, nothing is
fetched, so press `f` first to learn which branches were deleted on the remote.

| Column | Says |
|---|---|
| Remote | `gone`, `local`, `pushed`, or `tracking`, as in [`git-worktrees`](#git-worktrees) |
| Ahead/Behind | Commits ahead of and behind its upstream, or `—` when even with it; blank without one |
| Merged | Its commit is already part of the default branch |
| Last commit | How long ago the tip commit was made; `s` sorts newest first, by name, or oldest first |
| Worktree | The directory of another worktree that has it checked out |

A narrow terminal leaves out the columns on the right.

| Key | Action in `git-branches` |
|---|---|
| `Enter` | Switch to the branch. Git refuses if changes would be lost or another worktree has it; `e` shows what it said |
| `d` | Delete the [selected branches](using-portal.md#selecting-rows), or this one, after asking, one at a time. One that Git refuses doesn't stop the others. Unselects what it deletes. A branch whose remote is `gone` is deleted with `-D` when it is still gone at deletion time; if merging it into the default branch would change anything or conflict, the question says its work will be lost, and if that cannot be checked it says the work may be lost. If its upstream is no longer gone, `-d` is used instead. Any other branch is deleted with `-d`, which refuses one that isn't merged into its upstream, or into `HEAD` if it has none, whatever the Merged column says. With several selected, the question names the branches that would lose work and any whose merge could not be checked. Before deleting, each branch is checked to still exist at the commit that was listed; one that moved or is gone is refused and stays |
| `f` | Fetch, dropping the branches that were deleted on the remote |
| `c` | Go to the branch's [commits](#git-commits) |
| `w` | Go to the [worktrees](#git-worktrees) |
| `y` | Copy the branch's name |
| `h` | Go up to the list of repositories, listed afresh, with the cursor on this one |

Deleting a `gone` branch uses the same merge check as
[`git-worktrees`](#git-worktrees): a branch already squash-merged into the
default branch can still warn if later edits to the default branch make that
merge conflict.

The repository is the `repo` var, which `.` makes the one Portal started in. The
title bar shows its full path.

## `git-commits`

`c` on a repository in `git-repos`, or on a worktree in `git-worktrees`, goes
here: the history of its `HEAD`, newest first. From
[`git-branches`](#git-branches) it is the history of that branch; the `rev` var
says what to list, `HEAD` unless set. It is a
[lazy list](writing-views.md#reading-a-long-list-as-you-scroll), so it opens at once however
long the history is. Branch and tag names come before the subject. A narrow
terminal leaves out the author and age. The title bar shows the repository's full
path, and after it the branch, or the `rev` unless that is `HEAD`.

| Key | Action in `git-commits` |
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
