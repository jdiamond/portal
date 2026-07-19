# Portal Roadmap

Ideas captured from a UI/UX brainstorming session. Each work item is written to be
implemented independently — pick one up without needing the rest. Items have
**stable slugs** — reference them by slug, never by position (items come and
go; slugs don't change). Items reference the code as it existed when written;
re-verify before starting.

## Principles (decided)

- **No unrequested network traffic.** By default portal never fetches on its
  own. `f`/`F` are the only things that touch remotes. (Contrast: lazygit
  auto-fetches, which is fine because opening lazygit implies intent; opening
  portal does not.) An opt-in `auto_fetch` setting (`auto-fetch`) counts as
  requested-by-configuration.
- **Configurable over hardcoded**: keybindings, hints, labels, columns, colors,
  borders, bar contents.
- **Never hardcode keys in UI text.** Hints/labels resolve from the live keymap,
  so rebinding a key can never make the UI lie.
- **Prefer local, cheap signals.** Ahead/behind is computed from remote-tracking
  refs (`@{u}...HEAD`) — recomputing it needs no network.

## Facts discovered (reference)

- **lazygit fetches with `git fetch --all --no-write-fetch-head`** (hardcoded in
  `pkg/commands/git_commands/sync.go`, *not* configurable). Reason from the
  source comment: "avoid writing to .git/FETCH_HEAD; this allows running a pull
  concurrently without getting errors." jj also doesn't write FETCH_HEAD.
  Semantically, FETCH_HEAD is "what *the user* fetched, for merging" — background
  display-fetchers deliberately skip it. Portal must not rely on it existing.
- **lazygit config**: `git.autoFetch` (default true), `refresher.fetchInterval`
  (60s), `git.fetchAll` (default true), and — important gotcha —
  `git.autoForwardBranches: onlyMainBranches` (default on) silently fast-forwards
  local branches that are strictly behind their upstream (except the checked-out
  one). After opening lazygit, a repo's ↓ count can drop to 0 with no pull.
- **Portal's model is in-memory only.** Rows update only from portal's own worker
  messages. No filesystem watcher, no timer. External fetches (lazygit, jj,
  terminal) are invisible until something re-reads the refs.
- **ratatui `Color` implements `FromStr` + `Deserialize`**: named colors,
  `bright-*`, `#rrggbb`, and indexed (`"42"`) all parse from plain strings.
- **Worktrees**: a worktree's `.git` is a *file* (`gitdir: <path>`). Per-worktree
  gitdir (`git rev-parse --git-dir`) holds HEAD/FETCH_HEAD; the shared common
  gitdir (`--git-common-dir`) holds `refs/remotes/`. All worktrees + the main
  clone share remote-tracking state — one fetch anywhere freshens them all.
- **herdr** creates worktrees as `<repo>/<branch-slug>` under
  `worktrees.directory` (configurable, default `~/.herdr/worktrees`) and manages
  their lifecycle properly (`git worktree` machinery, prunable detection).

---

## Bugs

### [done] fetch-pull-errors — Honest fetch/pull errors + stop writing FETCH_HEAD

`RepoEntry::fetch` (src/git.rs) returns `Ok(output.status.success())`, but
`spawn_fetch_workers` (src/workers.rs) matches `Ok(_)` and ignores the bool —
a failed fetch (no network, auth) is reported as success, no error surfaces.
`pull` has the same problem: `pull --ff-only` failing on a diverged branch
reports `Ok`.

**Fix**: propagate non-zero exit status as an error; surface pull's stderr.

**Also here** (same function, one line): portal's fetch should pass
`--no-write-fetch-head`, same as lazygit/jj. Portal's fetches are display
syncs, not user merge intent — writing FETCH_HEAD can clobber a deliberate
`git fetch <refspec>` → `git merge FETCH_HEAD` workflow and can race a
concurrent `git pull` (the exact reason lazygit's source cites). No downside
once the fetch column is dead (see `kill-fetch-column`).

---

## Refactor (enabler)

### [done] structured-ahead-behind — Structured ahead/behind counts

`RepoEntry.ahead_behind` stores a pre-formatted string (`"↑4 ↓2"`). Coloring,
summary counts, and configurable columns all need the raw numbers.

**Change**: store `Option<(i32, i32)>` (behind, ahead); format at render time
(`format_ahead_behind` moves to the UI layer). Unblocks `columns`, `theme`,
`count-elements`.

---

## Deletions

### [done] kill-fetch-column — Delete the fetch / "last sync" column

**Task**: remove the column and its whole evidence-gathering subsystem.

**Code to delete**: `last_fetch_time()` + its discovery call,
`RepoEntry.last_fetch`, `StatusUpdate::FetchComplete` + handler + worker sends
(fetch and pull), the fetch cells in list/tree, the `Fetch` header,
`format_relative`/`format_duration` (+ tests) if nothing else uses them.

**Why killed**: it couldn't answer its only question ("should I press `f`?"
needs the network); its semantics needed a legal defense (a column requiring a
"lower bound on best available evidence of view freshness" caveat is guilty);
it nagged toward wasteful fetches, against the user's own personality; the ↑↓
numbers themselves are fresher evidence than any timestamp; and
`refresh-on-exit` / `periodic-refresh` / `auto-fetch` solve "I forget to
fetch" directly. Process feedback ("fetch just ran") belongs in the transient
footer (spinner / "✓ Done"), not a 42-row timesheet.

**Cascade**: killing it also killed the mtime fallback chain, worktree gitdir
resolution, staleness thresholds, and three theme keys — the biggest deletion
on this roadmap. Companion change: `--no-write-fetch-head`
(in `fetch-pull-errors`).

### [done] kill-tree-view — Delete tree view

**Task**: remove the tree view; `ViewState` collapses to a plain selected index.

**Code to delete**: src/ui/tree.rs, src/view_state.rs, list/tree match arms in
app.rs (move_selection, clamp_selection, jump_*, current_indices,
visible_repo_indices, current_repo_index, draw, handle_key arms),
`toggle_view`/`rebuild_tree`/`tree_flat`/`tree_selected_idx`,
`ToggleView`/`TreeExpand`/`TreeCollapse` actions + keymap arms,
`DefaultView`/`default_view` config, `tree_dir_style`, tree keybindings in
defaults.toml (`t`, `+`, `=`, `-`), tree tests (incl. two in app.rs).

**Why killed**: never used; frecency + filter cover the need; the `ViewState`
enum taxed every selection/draw path and would have doubled the work in
`columns` and `bars`.

**Freed keys**: `t` → filter (see `search`); `+`/`=`/`-` unassigned. History
has the implementation if grouping is ever missed.

---

## UI / rendering

### [done] columns — Configurable columns (row elements)

Columns are containers of **row elements** — the same element concept as the
bars (`bars`), evaluated per repo instead of app-wide. One element registry,
two contexts; don't share names across contexts for now. (Fixes the original
complaint: hardcoded percentage widths in `TABLE_WIDTHS` push status columns
absurdly far from the name at full screen — and the composite layout below
makes name/status association structurally unbreakable.)

```toml
[table]
header = true           # false hides the header row (nice with one column)

# classic multi-column (the default; status clustered near the name):
[[columns]]
elements = ["name"]
width = "fill"          # fill | min:N | max:N | pct:N | integer (exact chars)

[[columns]]
elements = ["branch"]
width = "max:25"

[[columns]]
elements = ["ahead_behind"]
title = "↑↓"            # optional; default = element name(s)
width = 10

# ultra-simple alternative: ONE composite column, header off:
[[columns]]
elements = ["name", "branch", "ahead_behind", "dirty", "stash"]
width = "fill"
```

- Multiple elements in one column: joined with a space in order; empty
  elements compact away (same rule as bar slots). Clean repo renders
  `portal main ↑2` — no gaps. (`dirty`'s `·` clean-placeholder dies;
  clean = empty.)
- One alignment per column; `title` applies to the column regardless of
  element count.
- Config order = display order; omit an element → its data never renders.
- Cells upgrade from String to styled spans (Line) — required anyway by
  `theme` (per-element colors) and `search` (match-char highlighting);
  composite columns just use it more.
- `list.rs` maps element id → span instead of hardcoding 5 cells.
- Defaults in `defaults.toml` preserve the current look (header on, 5
  single-element columns with fixed/max widths).

### [done] theme — Colors + theme support

Semantic color classes so the table is scannable ("spot the red"):

- behind = red, ahead = yellow, even `—` = dim, conflicts `!` = red

```toml
[theme]
selected    = "black on cyan bold"
header      = "cyan bold"
border      = "darkgray"
footer      = "white"
behind      = "red"
ahead       = "yellow"
even        = "darkgray"
conflict    = "red bold"
stash       = "blue"
```

- Parser: split on whitespace; colors via ratatui's built-in `FromStr`;
  match modifiers (bold, dim, italic…) against a small list.
- Current hardcoded styles live in src/ui/theme.rs — they become the default theme.
- Later: named preset themes (`theme = "..."`) that pre-fill the same table.

### bars — Configurable bars (top/bottom status bars)

Bars are just `top` and `bottom` — what they show is entirely configured.
Named **elements** (starship-style modules) in left/right slots:

```toml
[ui]
border = "rounded"        # none | plain | rounded | double | thick
input_bar = "bottom"      # which bar modal inputs commandeer (top | bottom)

[bars.top]
position = "border"       # border = on the border line | docked = own row
left  = ["repo_count", "filter", "view_mode"]
right = ["count_behind", "count_dirty", "count_no_upstream"]

[bars.bottom]
position = "docked"
left  = ["hints"]
right = ["status"]
```

Three kinds of content:

1. **Static elements** — `repo_count`, `view_mode`, `sort_mode`, `hints`,
   `selected_path` (full path of the highlighted repo — useful because
   display names are prefix-stripped), and the `count_*` family
   (`count-elements`).
2. **Transient elements** — `status` (spinner / "✓ Done" / last error),
   `filter` (committed filter text), `search` (active pattern / "3 of 17").
   Placed like any element; they render EMPTY when inactive and the bar
   compacts. This is how the user chooses where transient and error messages
   live: put `status` in whichever bar/slot they want.
3. **Modal inputs** (filter typing, search typing) — NOT elements. Entering
   filter/search mode commandeers the `input_bar`, replacing its contents
   with the prompt + textarea until the mode exits (vim cmdline semantics;
   full width for typing; matches today's filter-takes-over-the-bar
   behavior). If the input bar is `position = "border"`, render the textarea
   over that border row's inner span (block titles are text-only).
   (Rejected alternative: input-as-element — tiny slot widths, and no
   defined home when the element isn't placed.)

Placement renderers: ratatui blocks support top AND bottom titles
(`title_bottom`) with left/center/right segments — `position = "border"`
renders a bar as title segments on that border line; `docked` renders it as
its own 1-row strip. Fallback: `position = "border"` + `border = "none"` →
docked, so borders off makes both bars plain rows — fully symmetric. Bonus:
a bar on the bottom border reclaims the row today's layout wastes below the
block.

Element niceties: unknown names → skip + startup warning in the error ring.
Elements render left-to-right; overflow truncates. Whether `hints` should
auto-hide while `status` is non-empty is polish — start with always-show.
Defaults preserve the current look (top border w/ repo count, bottom docked
w/ status). The same element machinery powers `columns` (row context) — one
registry, two evaluation contexts.

### count-elements — Summary count elements

Not one compound `summary` element — that would hardcode membership, order,
and separator, exactly what the bar system exists to make configurable.
Instead a family of small count elements, each rendering `{n} {label}` when
n > 0 and empty at zero (transient compaction gives "only non-zero counts
render" for free, per element):

- `count_behind` — repos behind upstream ("3 behind")
- `count_ahead` — repos ahead ("2 ahead")
- `count_dirty` — repos with any dirty flag ("5 dirty")
- `count_no_upstream` — repos with no upstream ("2 no upstream")
- natural extensions later: `count_stash`, `count_conflict`

Compose in slots like any element:
`right = ["count_behind", "count_dirty", "count_no_upstream"]` renders
`3 behind │ 5 dirty │ 2 no upstream`; empty counts vanish and the slot joiner
skips them (no `│ │` gaps). No compound `summary` alias — one way to do it.
Each count can borrow its semantic theme key (`theme`): `count_behind` in
`behind` red, etc. Requires `structured-ahead-behind`.

### glyphs — Glyph cleanup

Today `...` (branch) conflates "still loading" with "not a git repo" (permanent
for plain dirs matched by includes), and `—` (ahead/behind) conflates "even with
upstream" with "no upstream / never pushed". Give each state its own marker:

- `...` = loading only
- non-git dir: dim `(not a repo)` or blank
- no upstream: distinct glyph (e.g. `⌀` or `local`) — also feeds
  `count_no_upstream` (`count-elements`)

---

## Hints & labels

### hints — Configurable hints

```toml
[hints]
items = ["fetch_selected", "fetch_all", "pull_selected", "filter", "lazygit", "help"]
```

- Items name builtin actions *or* `[commands]` entries (same namespace
  `parse_action` uses).
- Reverse key lookup from the live keymap at startup. Multiple keys per action
  (`j`, `<Down>`): prefer single-char keys, then config order.
- Unbound actions are skipped (optionally logged) — unbind `f`, the fetch hint
  disappears.
- Default `items` ships in defaults.toml; user config replaces wholesale.
- Rendered as a bar element (`bars`). Modal inputs commandeer the input bar,
  so precedence during filtering/searching is automatic.
- **Deferred (design accommodates)**: rotating lines. Add `lines = [[...], ...]`
  + `rotate_seconds` later; rotation is the same wall-clock epoch trick as the
  spinner (`spinner_char` in src/app.rs) — no timers needed.

### labels — Unified commands model

One namespace: builtins are pre-seeded commands. Hints, keybindings, and the `?`
help popup all read from it, so one override relabels everywhere.

```toml
[commands.fetch_selected]
help = "fetch"        # relabel builtin everywhere; no `run` → behavior kept

[commands.quit]
run = "..."           # `run` on a builtin name REPLACES its behavior (warn at startup)
```

- `CommandConfig.run` → `Option<String>`.
- Validation: a command with no `run` matching no builtin → error-ring message
  ("has no `run` and matches no builtin") — catches typos.
- `Action::desc()` reads from the resolved map instead of a hardcoded match.

---

## Behavior

### refresh-on-exit — `refresh = true` option on commands

```toml
[commands.lazygit]
run = "lazygit"
mode = "foreground"
refresh = true        # default false
```

After a **foreground** command exits, re-run status workers for that repo
(local + remote). Only meaningful for foreground mode: background commands are
still running at return, handoff quits portal. Fixes the "opened lazygit,
fetched, quit, portal shows nothing" flow.

### periodic-refresh — Periodic local refresh (timer)

Every ~30s, re-run remote-check only (ahead/behind from remote-tracking refs) —
no fetch, no network. External fetches (lazygit/jj/terminal) then "just show
up". Cheap complement to `refresh-on-exit`; config: `refresh_interval_seconds`
(0 = off).

### auto-fetch — `auto_fetch` option (idea — may never implement)

```toml
[settings]
auto_fetch = "off"              # off | all | selected
auto_fetch_min_interval = 300   # per-repo throttle, seconds
```

- `all`: fetch every repo at startup.
- `selected`: fetch the highlighted repo as the selection moves — the first row
  (top of frecency = most-visited) gets fetched naturally at startup.
- `selected` needs both: **debounce** (~300ms after selection rests, so holding
  `j` doesn't queue a fetch per row) and a **session-wide per-repo throttle**
  (never refetch a repo fetched < N sec ago) — otherwise j/k spam becomes a
  network storm. With the throttle, cost is bounded: each repo at most once
  per interval.
- Default `off` preserves the no-unrequested-traffic principle; setting it is
  itself the request.

---

## Worktrees (integration)

### worktrees — Worktree support

- Status quo: works fully by accident. `is_git` check (`.git` exists) passes
  for worktree `.git` files, and all `git -C` subprocess calls work in
  worktrees. (The one thing that used to break — `last_fetch_time` — died
  with `kill-fetch-column`.)
- Discovery: portal's includes don't see `~/.herdr/worktrees`. Add
  `~/.herdr/worktrees/*/*` to includes → they appear as `repo/branch-slug`
  (after strip_prefix). (Tree-view grouping died with `kill-tree-view`.)
- Trap if moving herdr's directory under `~/code`: the `~/code/*` include would
  match the worktrees *root* as a non-git dir → permanent "not a repo" row.
- Bonus property: shared remote-tracking state means one `f` freshens the main
  clone and all its worktrees.
- **Deferred until herdr workflow settles**: real worktree awareness via
  `git worktree list` — e.g. mark rows whose branch is checked out in a
  worktree elsewhere.

---

## Interaction

### search — Vim-style search (`/`, `n`/`N`, match highlighting)

Today `/` = filter (narrows the list — yazi's `f`), clashing with vim/yazi
muscle memory where `/` = find-in-place. **Decided**: `/` becomes search;
filter moves to `t` (freed by `kill-tree-view`).

- `/` opens a search prompt in the `input_bar` (`bars`; reuse the filter
  textarea UI); Enter commits, Esc cancels.
- List does NOT narrow — all rows stay; matching name chars are highlighted
  (nucleo `Atom::indices`; prefer `AtomKind::Substring` + smart case for
  vim-like semantics — fuzzy highlights scattered chars, noisy for search).
- Selection jumps to the first match at/after cursor; `n` next, `N` previous,
  wrap-around. Optional: "match 3 of 17" in the status bar.
- Highlights persist while the search is active; Esc clears an active search
  before quitting — mirrors the existing "quit clears filter first" behavior
  (`Action::Quit`).
- Operates on the currently visible set — composes with an active filter and
  either sort mode.
- `?` stays help; `N` covers backward search.
- The CLI fast path (initial filter arg, single match → open) is unaffected —
  search is TUI-only.

---

## Future ideas

### jj-support — jj (Jujutsu) support

Portal is git-only today; the user runs jj sometimes (colocated, so far).

Repo shapes and current behavior (verified 2026-07-17):

- **Colocated** (`.git` + `.jj`) — e.g. `~/code/httpster`: discovered via
  `.git`, but git's view is misleading — HEAD is detached (jj manages it), so
  portal shows "(HEAD detached at …)" for branch and "—" for ahead/behind,
  even though the jj state is meaningful (bookmark `main`, working copy `@`).
- **Native** (`.jj` only): none exist in the includes today. Would show as
  plain non-git rows.

What real support would need (re-verify jj CLI details before starting):

- Discovery: detect `.jj` dirs; distinguish colocated vs native.
  `Destination`'s `is_git: bool` becomes a repo-kind enum
  (git / jj-colocated / jj-native / none) — it already gates the workers.
- Branch column → bookmarks (`jj bookmark list`, bookmarks near `@`),
  change-id based identity.
- Ahead/behind → distance between local bookmarks and tracked remote
  bookmarks (`jj log` revsets), not `@{u}...HEAD`.
- Dirty: jj has no staging area (working copy is always a commit) —
  `jj status` maps loosely to "working copy has changes".
- Fetch: `jj git fetch`. Never writes FETCH_HEAD — irrelevant after
  `kill-fetch-column`.

Trigger for doing it: a native `.jj` repo appears in the includes, or the
"(HEAD detached at …)" row on colocated repos starts to annoy.

---

## Rejected / deferred (don't re-litigate)

- **Dim rows by frecency** — rejected; bottom-of-list repos being old/cold
  doesn't warrant a visual gradient.
- **Filesystem watcher** (notify crate on `.git/`) — overkill; `periodic-refresh`
  gets the same result cheaper.
- **Auto-fetch enabled by default** — the default stays `off`; the opt-in
  option is `auto-fetch`.
- **Rotating hint lines** — deferred; config shape leaves room (`hints`).
- **Named preset themes** — later; `[theme]` table comes first (`theme`).
- **Format-string bar DSL** (starship-style `"$repo_count $view_mode"`) —
  slot arrays are enough; format strings only if slots prove limiting.
  Same for composite columns: space-joined elements, no `{name} ({branch})`
  templates.

## Suggested order

1. `structured-ahead-behind` — enables the visual work
2. `fetch-pull-errors` (includes `--no-write-fetch-head`)
3. `kill-fetch-column`, `kill-tree-view` — anytime; doing them early
   simplifies `columns` and `bars`
4. `columns` → `theme` → `bars` + `count-elements`
5. `hints` + `labels`
6. `refresh-on-exit` + `periodic-refresh` (`auto-fetch` only if the idea sticks)
7. `glyphs`, `worktrees`, `search` whenever
