# Portal Roadmap

Work items have **stable slugs**: refer to them by slug, never by position.
Nothing under "Open" is promised or ordered. Finished items' original designs are
in this file's Git history.

## Principles

- **No unrequested work.** Portal runs a command only for something you are
  looking at or asked to refresh, whether or not it touches the network. A view
  says how eagerly its details load; refreshing never fetches more than that.
- **Opinions live in the default config**, where they can be overridden, not in
  the code.
- **The core doesn't know what a view is about.** Git, npm, and zoxide appear
  only in view files.
- **Never hardcode keys in UI text.** Hints and labels come from the live keymap.

## Open

### row-styles — Color by value

Let a view color things by what they say: in `npm-global`, a major version bump
red and a minor one green; in `repos`, a conflicted row.

An element's color can't vary with its value today. A source can get close by
printing a different field per case (`latest_major`, `latest_minor`) and giving
each element its own `style`. A row-level rule would set a base style when a
field is set, first match winning, without overriding element colors:

```toml
[[views.repos.table.row_styles]]
when = "conflict"     # a field name
style = "conflict"    # a theme key
```

Never general expressions in element config.

### view-themes — Per-view colors

`[theme]` is global, so a view file can't bring the colors its elements refer
to, and the colors `repos` uses sit in the global defaults. Let a view carry
theme keys that override the global ones, merging the way keybindings do.
`row-styles` is more useful with this.

### jump — Go to an item without narrowing the list

Filtering hides what doesn't match. A jump would keep the whole list and move
the cursor to the first match as you type, highlighting the matched characters,
with next and previous keys. Substring matching with smart case. No on-screen
jump labels to type, in the manner of EasyMotion.

### view-output — Show a command's output

An action mode that captures stdout and shows it in a scrollable popup, for
things like `git log` or `npm view`. A foreground action piped to a pager does
much of this today.

### view-cookbook — More example views

Ones where a row has a status to show or something to do to it: Git worktrees,
SSH hosts, and outdated Homebrew packages first; then Git branches, containers,
and `just` recipes. Not plain searches, such as shell history, where fzf and
television are better.

### view-downloads — Views from the network (next)

The `examples` view reads an index from the repository with `curl`: a JSON
object per line with each view's file name, title, description, and the programs
it needs. It shows whether your copy is installed or differs, and can read,
install, or diff one. The address is a setting, so a `file://` one works before
the repository is published. Then only `dirs` and `examples` stay built in.

Later: trying a view without installing it, and fetching the version that
matches the running Portal.

### views-view — The list of views as a view

The `v` popup, `examples`, and the download list are all lists of views. One
view could replace them, with actions to open, read, copy, and edit. It needs a
view setting to start typing a filter, the cursor to move while typing, and `v`
not to touch the network.

### view-keys — Keys that open a view

Bind a key to a view, such as `1` for `repos`, for the few used most.

### subviews — Moving between views with a selection

A key on an item opens another view that takes something from it:

- the versions of an outdated npm package, to install a chosen one;
- the branches of a repository, to check one out;
- a directory's files, then a view of one file through `bat` or a hex dump.

This amounts to views that take parameters, plus a way back. Decide how values
are passed in and returned before building any of it. Views that only sit side
by side, without passing anything, can share a file today.

### hints — Key hints along the bottom

In the style of Zellij: what you can press here, read from the live keymap so a
rebound key is never wrong. Includes relabeling built-in actions; view actions
already have `help`.

### bars — Configurable top and bottom lines

Today the top line is the title (item count, view, sort) and the bottom line is
the filter and status. A bar would be a list of named pieces chosen in config,
including counts over the items, such as "3 behind" or "5 dirty": the number of
items with a given field set.

### glyphs — Say what a blank means

A plain directory and a repository without an upstream both show blank cells.
Choose default `empty_value` texts for them.

### worktrees — Worktree awareness

Worktrees can be listed today by adding their directory to `dirs`. Later, maybe
mark a repository whose branch is checked out in a worktree elsewhere. A
worktree's `.git` is a file, and worktrees share remote-tracking refs with their
main clone, so one fetch freshens them all.

### sort-detail-fields — Sorting by a field that details provide

A `field` sort only orders the rows whose details have been fetched. With the
default `load = "visible"` the list looks sorted but isn't, and nothing says so.
Choosing such a sort could count as asking for every item's details. A `command`
sort doesn't have this problem.

### source-prompts — A source that asks for input

Source, details, and sort commands have no terminal, so they can't prompt. If a
view ever needs to, let its source use the terminal before the interface opens,
which is when a prompt can be answered.

## Done

- `views` — items are fields from shell commands, described in TOML
- `bundled-views` — `dirs` is the default view; the others are built in, and the
  `examples` view reads and copies them
- `one-view-file` — Portal opens one view file at a time, by name; `Tab` goes
  through the views in it
- `back-forward` — return to the files you came from, with cursor and filter;
  `Esc` only clears the filter; Ctrl and Alt keys can be bound
- `view-overlays` — `[views.NAME]` definitions merge; `false` removes
- `view-keybindings` — per-view keys, listed by view in `?`
- `default-action` — views own `Enter`, with an action menu on `a`
- `view-sorts` — sorts by field or score command, run only while in use
- `retire-git-core` — `repos` is an ordinary view
- `refresh-on-exit` — an action's `refresh` reloads the view or its items'
  details when it finishes, such as after you quit Lazygit
- `columns`, `theme`, `flat-elements` — configurable tables and colors
- `fetch-pull-errors`, `structured-ahead-behind`, `kill-fetch-column`,
  `kill-tree-view`

## Rejected (don't re-litigate)

- **`jj` support** — agents fall back to Git in a `jj` repository, so it isn't
  worth it.
- **Timed refresh and auto-fetch** — both do work nobody asked for.
- **Filesystem watcher** — the same objection.
- **Preview panes** — action modes cover the need.
- **A source registry separate from views** — a view's columns and actions
  depend on its source's fields.
- **Merging sources inside Portal, or reshaping their output** — do it in the
  source command.
- **A long-lived source that Portal sends requests to** — stateless commands are
  enough.
- **Expressions or format strings in element config** — compose elements
  instead.
- **Dimming rows by frecency** — old repositories don't warrant a gradient.

## Facts worth keeping

- Portal fetches with `--no-write-fetch-head`, as Lazygit does: `FETCH_HEAD` is
  what you fetched in order to merge, and writing it can collide with a
  concurrent pull.
- Lazygit's `git.autoForwardBranches` fast-forwards branches that are only
  behind, so a repository's behind count can drop without a pull.
