# Portal Roadmap

Ideas captured from a UI/UX brainstorming session. Each work item is written to be
implemented independently — pick one up without needing the rest. Items have
**stable slugs** — reference them by slug, never by position (items come and
go; slugs don't change). Items reference the code as it existed when written;
re-verify before starting.

## Principles (decided)

- **No unrequested work.** Portal runs a command only for something you are
  looking at or asked to refresh, whether or not it touches the network. A view
  says how eagerly its details load; refreshing never fetches more than that.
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
show_header = true      # false hides the header row (nice with one column)

# classic multi-column (the default; status clustered near the name):
[[columns]]
elements = ["name"]
width = "fill"          # fill | min:N | max:N | pct:N | integer (exact chars)

[[columns]]
elements = ["branch"]
width = "max:25"

[[columns]]
elements = ["ahead_behind"]
header = "↑↓"           # optional; default = element name(s)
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
- One alignment per column; `header` applies to the column regardless of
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

### [done] flat-elements — Split compound elements into tri-state single-value elements

Every element renders exactly one value (or nothing). Compound elements split
into their constituents; all glyphs, theme-key wiring, and state handling move
to config — nothing presentational hardcoded in the renderer.

**Extractors are functions.** The registry maps a selector to
`fn(&RepoContext) -> TriState` (`RepoContext` = repo entry + strip_prefix +
base_prefixes):

```rust
enum TriState { Loading, Empty, Value(String) }
```

- `Loading` = worker hasn't reported; `Empty` = known-absent (no upstream,
  clean, non-git); `Value` = the natural value (branch name, count, upstream
  name).
- Worker-sourced selectors are `Loading` until the first status update: add
  `status_loaded: bool` to `RepoEntry`, flipped by the existing `StatusUpdate`
  handler (branch/upstream/dirty/stash all arrive in one message). Ahead/behind
  arrives via the remote-check worker — own bit, or shares the status bit and
  lags slightly. Discovery-known selectors (name, path) are never `Loading`.
  This kills the startup-flash: `empty_value` can never render before data
  exists.
- Bars reuse the same pipeline over `fn(&AppContext)` — one registry shape,
  two contexts. Extending = add a function, register it.

**Element config**: shorthand (plain string = selector; kept as the common
case, not a compat shim) or full inline table. All fields optional except
`selector`:

- `style` — theme key lookup only (never inline style strings); defaults to
  the selector name. Applies to the whole span (prefix + value + suffix).
- `prefix` / `suffix` — wrap the value. "↑4 commits" = `prefix = "↑"` +
  `suffix = " commits"` — no format strings needed.
- `value` — literal replacement for the natural value (default: the natural
  value). Boolean selectors use it for their glyph; `value = ""` suppresses
  the present state.
- `empty_value` — render this when Empty (default: nothing).
- `loading_value` — render this when Loading (default: nothing). The hardcoded
  `"..."` in branch dies → `loading_value = "..."` in defaults.toml.

**Column config**: add `joiner` (default `" "`) — the dirty cluster needs
`joiner = ""` or `SMU!` becomes `S M U`. `header` becomes required when
`show_header = true` (auto-derived headers die; a hard config error beats silent
empty header cells). Compaction checks final rendered text, not extractor
presence — `value = ""` must compact away or joiners leave stray spaces.

**The splits** — `ahead_behind_spans`' 4-arm match and `dirty_spans` both die:

- `ahead_behind` → `ahead`, `behind`, `even`. Requires a small git-layer fix
  first: today `git::ahead_behind` returns `(0,0)` for no-upstream and app.rs
  stores it unconditionally, so `Some((0,0))` conflates even with no-upstream
  (the `glyphs` complaint is literal). The fix is ~free: `ahead_behind`
  already runs `git rev-parse --abbrev-ref @{u}` and discards stdout — that
  stdout IS the upstream name. Return it; the worker message gains
  `upstream: Option<String>` → `RepoEntry.upstream`. Then `even`'s extractor
  is `upstream.is_some() && ahead_behind == Some((0,0))`. The `even` theme
  key does NOT die — it becomes config-driven like everything else.
  (`RepoEntry.upstream` also unblocks `count_no_upstream` in
  `count-elements`, which has no data source today.)
- `dirty` → `staged`, `modified`, `untracked`, `conflict` booleans; defaults
  carry `value = "S" / "M" / "U" / "!"`.
- New selector `upstream`: natural value = `RepoEntry.upstream` (captured
  above). Boolean use: `value = ""`, `empty_value = "no upstream"`.

```toml
[[table.columns]]
header = "Repo"
joiner = " "
elements = [
  "name",                                                  # shorthand
  { selector = "branch",   loading_value = "..." },
  { selector = "ahead",    prefix = "↑" },                 # style defaults to
  { selector = "behind",   prefix = "↓" },                 # the selector name
  { selector = "even",     value = "—" },
  { selector = "upstream", value = "", empty_value = "no upstream" },
  "stash",
]
```

Every hardcoded glyph in the current renderer (`—`, `...`, `S`, `M`, `U`,
`!`, `↑`, `↓`) becomes defaults.toml content.

**Deferred / never** (settled):

- `empty_style` / `loading_style` — legitimate (states may want their own
  styles; they mirror the state family, falling back to `style`), but add only
  when a styled selector's placeholder actually needs dimming.
- `prefix_style` / `suffix_style` — additive, deferred.
  The pipeline already handles multi-span elements; these emit
  [prefix, value, suffix] as separate spans with per-part theme keys falling
  back to `style`. Safe because prefix/suffix are config literals — config
  never addresses positions *inside* the extractor's computed value (that door
  stays closed). Add when a dim `↑` next to a bright `4` is actually wanted.
- Conditional per-element styles (`style_if_behind = ...`) — never; styling by
  repo state is a row concern → `row-styles`.

### row-styles — Conditional row base styles (deferred)

Table-level rules: if the repo is in state X, set the row's base style to
theme key Y. Colors unstyled surfaces (name, branch) by repo state without
touching styled elements — the answer to "make the name red when behind",
which per-element conditional styles would do badly (M elements × N conditions
= ternaries in TOML).

```toml
[[table.row_styles]]
when  = "conflict"    # bounded enum: conflict | behind | ahead | dirty | no_upstream
style = "conflict"    # theme key

[[table.row_styles]]
when  = "behind"
style = "behind"
```

- Mechanism is plain ratatui: `Row::style(...)` when a rule matches. First
  match wins; config order = priority (`conflict` above `behind` — a
  conflicted repo is usually also behind).
- Inheritance is per-attribute (ratatui patch semantics): spans that set fg
  keep it; spans that set nothing show the row color; a span setting only bold
  shows the row fg too. Stacking, top wins: selected highlight → element spans
  → row base → default. The renderer never thinks about row styles.
- Loading is correct for free: before workers report, no rule matches → plain
  row. Never paints a color that might be a lie.
- Tunable selection: `selected = "on cyan"` (bg only) preserves element colors
  on the selected row — patch semantics, not a new feature.
- **Deferred**: try composite-column adjacency first
  (`elements = ["name", "behind"]` puts a red `↓2` next to the name — zero
  machinery). Build this only if adjacency proves insufficient.
- Upgrade path if the enum proves limiting: `when = "{ ahead > 5 }"`
  expressions. Predicate position is the ONLY sanctioned expression slot —
  booleans need no tri-state, spans, or compaction semantics.
- Never: `override = true` punching through styled spans — conditional
  overrides are the ternary swamp.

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

Mostly absorbed by `flat-elements`: the tri-state distinguishes
loading/absent/present, and `loading_value` / `empty_value` make every marker
config — `...` becomes branch's `loading_value`, "not a repo" becomes branch's
`empty_value` (plain dirs never load, so Empty is permanent for them), and
no-upstream becomes `upstream`'s `empty_value`. What remains is choosing the
default texts and dim styling:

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
  textarea UI). Incremental: matches highlight and the selection jumps *while
  typing* (vim incsearch); Enter commits, Esc cancels and restores the
  pre-search selection.
- List does NOT narrow — all rows stay; matching name chars are highlighted
  (`AtomKind::Substring` + smart-case semantics — fuzzy highlights scattered
  chars, noisy for search. Substring matches are contiguous, so plain
  `str::find` + a smart-case check suffices; nucleo optional.)

Highlighting mechanism (settled — an overlay on the `flat-elements` pipeline):

- Render-time overlay, not an extractor concern — extractors stay pure:
  extract → pick state text → segment value text on the match range → wrap
  prefix/suffix → apply style. Indices only ever address the value text, so
  prefix/suffix spans are never split.
- Contiguous match ⇒ value span splits into ≤3 spans (before / match /
  after). Match span = element style patched with a new `search_match` theme
  key (e.g. `"black on yellow"`; optional `search_current` for the match
  under the cursor — vim's Search vs IncSearch).
- Match against the *rendered* name text (post-strip_prefix) so indices map
  1:1 to the screen. Search target = the `name` selector.
- Compute in the render path per visible row — ~40 rows × substring find per
  frame is nothing; no cache, no invalidation. Pattern changes only on
  keystroke.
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

## Views (generalized sources)

### views — Everything is a source; a view = source + presentation + actions

Born from frustration with television; the realization that the existing
column/keybinding config already IS view config — only `RepoEntry` and its
field producers (discovery.rs, git.rs, workers.rs) are hardcoded. This is
portal's architectural north star. Not a television replacement; the
differentiators to hold onto: structured fields + columnar layout (the
element system), the upsert stream (tv can't revisit a printed line), and
action modes (handoff). Skip preview panes entirely.

**Core model**: portal has exactly one kind of thing — a command that emits
a stream of item updates. Loading, refreshing, acting, fan-out are just
*when* and *why* such a command gets spawned.

**Items are field maps.** `RepoEntry` dies → `Map<String, Value>`
(string/number/bool/null). Column `selector`s become arbitrary field
lookups; the whole element/column/theme/width/joiner machinery works
unchanged. `key_field` names the id field per view.

**The line protocol** (the entire contract — keep it this tiny): stdout
of any spawned command is interpreted line by line; the first grammar that
claims a line wins:

1. **JSON object** → partial *field patch*: merges into the item with the
   matching id (unknown id creates it); `null` clears a field. For blind
   patches — the author knows one field changed, not the whole row (an
   action emitting `{"id": ..., "fetching": true}` without clobbering
   branch/dirty).
2. **Delimited fields** (only when the view declares `fields = [...]`,
   `delimiter` default tab) → split, zip with names, **complete-row
   upsert**: replaces all declared fields; absent/empty = cleared. The id
   column is whichever position `key_field` names — no new config. For
   row-at-a-time authors: bash `printf` with tabs, no escaping discipline,
   no jq. Sources accumulate row state and re-emit the full line per pass.
3. **Plain line** → `{ "id": line, "name": line }`. fzf/tv parity: zero
   protocol awareness; a single-column view (`elements = ["name"]`) needs
   nothing else — the simplest repos view is pre-formatted strings.

Each rung = the granularity of what the author knows: item, row, field.
All three produce an object that merges by id — ONE merge path — and the
rungs compose in a single stream (portal-repos: plain path lines at
discovery, TSV rows as enrichment completes). Rows appear on first line,
fields fill in as later lines arrive: the loading UX is a wire property,
not portal-side state.

- concurrent writers are safe: one `printf` per line, lines < PIPE_BUF
  (4096) are atomic pipe writes
- stderr → error ring on non-zero exit, ALWAYS. Git chatters progress on
  stderr during success — never route stderr anywhere user-facing
- refresh = re-run the load command: clear + re-stream (no generation
  diffing)
- TSV/plain values are untyped strings: booleans travel as glyphs (empty
  compacts away via existing element rules); `sort_by` coerces
  numeric-looking strings so "10" doesn't sort before "9"

**View config shape** (names not fully settled):

```toml
[[views]]
name = "repos"
key_field = "path"
sort_by = "frecency"     # generic; zoxide becomes a field the source emits

[views.source]
command = "portal-repos"                    # load / refresh-everything
refresh_command = "portal-repos --one $id"  # single-item refresh

[[views.table.columns]]   # exactly as today
elements = ["name", { selector = "branch", loading_value = "..." }]

[views.actions]
fetch   = { shell = "git -C $path fetch -q && portal-repos --one $path" }
upgrade = { shell = "npm install $name@latest", refresh = true }

[views.keybindings]        # per-view overrides over global keymap
"F"     = { action = "fetch" }                 # selected item
"<C-F>" = { action = "fetch", scope = "all" } # fan-out
```

**Action shape — three orthogonal flags, no implicit interactions:**

| key | question it answers |
|---|---|
| `mode` | tty ownership: foreground / background / handoff |
| `stdout` | `"ignore"` (default) / `"parse"` (JSONL updates) / `"show"` (popup) |
| `refresh` | run a refresh command afterward |

- `mode = "foreground"` does NOT imply no-parse — legal, just unusual
  (portal pipes stdout; stdin/stderr stay on the tty). No asterisks.
- `stdout = "parse"` is the unification: actions self-refresh by emitting
  updates (fetch-then-report is what portal does internally today, moved
  into the action where it's visible). `refresh = true` remains the lazy
  path — e.g. lazygit mutates but can't emit.
- `stdout = "show"`: capture stdout, open scrollable popup on completion
  (popup.rs exists). `git log`, `npm view $name`. No live streaming
  initially.

**Scope lives on the invocation (binding), not the action** — fetch is one
command; only the fan-out differs:

- `selected` (default) — run once, interpolate from selected item
- `all` — portal fans out, one spawn per *visible* (filtered) item,
  concurrency-capped. What you see is what you act on.
- `view` — run once, no item context (`npm update` — genuinely one process;
  explicit key, never inferred from "command has no $fields")
- one global concurrency cap covers action fan-out + refresh fan-out
- in-flight spinners stay portal-side: pure bookkeeping on children portal
  itself spawned. Source-initiated async reports via the stream instead
- refresh resolution after an action: per-item completion triggers
  `refresh_command` if it exists; else load command once at end; else
  nothing
- guardrail: actions grow no features beyond `shell`/`mode`/`stdout`/
  `refresh`/`confirm` — `shell` can already invoke any script

**No builtin sources — repos is an external script.** The criteria for
builtin status (portal-managed per-item concurrency, streaming upserts,
fs walking/dedup) admit only repos — so repos gets externalized too, as
`sources/portal-repos` shipped in-repo (television's `cable/` model),
referenced as `command = "portal-repos"`. **Pure bash first:**

- `wait -n` semaphore loop for the concurrency cap (bash 4.3+)
- associative array + `realpath` for canonical-path dedup
- unquoted `$pat` in a for-loop: glob expands, matches with spaces survive;
  tildes expanded manually (`${pat/#\~/$HOME}`)
- whole-row TSV via `printf`: an assoc array accumulates each repo's row,
  re-emitted per enrichment pass — **no JSON, no escaping, no jq**
  (JSON is reserved for blind partial patches, which repos never needs)
- bottleneck was always git itself, never portal's code
- VCS detection per dir (git / jj-colocated / jj-native) lives in the
  script — `jj-support` folds into this

If bash hurts (escaping, testability), rewrite that one file in Rust — the
interface doesn't change; portal can't tell the difference. That
indistinguishability is the proof the abstraction is honest.

**What dies in portal core**: git.rs, workers.rs, discovery.rs, the
`StatusUpdate` enum, zoxide.rs. Core shrinks to: spawn → read stdout →
merge by id → render. Fetch/pull/fetch-all become configured actions in the
repos view, not builtins.

**Existing items that change meaning:**

- `refresh-on-exit` — already matches: `refresh = true` on a foreground
  action
- `periodic-refresh` — becomes view-level re-run of the load command on an
  interval
- `bars` / `hints` / `labels` / `search` — still apply; keybindings become
  per-view overrides over a global keymap
- `jj-support` — detection moves into the portal-repos script
- No back-compat: unreleased; `[dirs]` is replaced by `[[views]]`

**Cookbook**: `examples/` porting popular television channels (docker, k8s
contexts, env vars) — validates the protocol and hands users configs to
steal. Flagship external view: npm outdated (current / latest /
age-of-latest columns; upgrade / upgrade-all actions). If a popular channel
can't be expressed, that's signal about the protocol. No JSON transformation
in portal — jq belongs in source commands; ship recipes instead.

**Rejected / deferred (this design):**

- **Separate source registry + view↔source mapping** — columns and actions
  are semantically coupled to the source's fields; a mapping layer is the
  view config wearing a trench coat. One source per view.
- **`merge` builtin / cross-source aggregation** — composition happens in
  shell wrapper commands, not in portal.
- **Bidirectional control channel** (portal writes "refresh id=X" to a
  long-lived source's stdin) — stateless commands + `refresh_command`
  achieve the same.
- **Generation diffing on refresh** — clear + re-stream until it hurts.
- **Deep config validation** — unknown fields render empty; forgiving beats
  safe when the config is already a small program.
- **Live-streaming `stdout = "show"` popups** — capture-then-show first.
- **In-portal JSON shaping** (`transform`, `items_path`) — rebuilds a worse
  jq.
- **Preview panes** — television's complexity; action modes cover the need.

**Sequencing** (each step keeps the abstraction honest):

1. Items become field maps internally; the repos view is expressed in the
   `[[views]]` config shape with an in-process source — pure refactor, zero
   user-visible change. If the repos view can't be expressed in the general
   config, the abstraction is lying; find out here.
2. View cycling key + view name in the border/bar.
3. Extract the repos source to `sources/portal-repos` (bash); delete
   git/workers/discovery from core.
4. First external view: npm outdated — exercises jq recipes,
   `refresh_command`, scopes, `stdout = "show"`.
5. Cookbook.

---

## Future ideas

### view-overlays — Customize shared views without forking them

**Status: done.** Definitions of the same `[views.NAME]` merge: view files, then
`*.local.toml` files, then `config.toml`. `false` removes an action, key, or
`details`, and a view's `vars` reach its commands as environment variables.

Still open: nothing reports when an upstream change stops a patch from applying,
for example a renamed action that a `.local.toml` file still configures.

### view-themes — Per-view colors

**Status: wanted, not started.** `[theme]` is global, but element styles are
really a view's business (`behind`, `conflict`, and `stash` only mean something
in `repos`). Let a view carry its own theme keys that override the global ones,
merging the way keybindings do.

### default-action — Views own `Enter`, and an action menu

**Status: done.** A view names its `default_action`; `a` (or Shift+Enter) lists
every action for the selected item. Nothing in Portal itself assumes an item is
a directory or that zoxide exists.

### view-sorts — Orderings declared by the view

**Status: done.** `[views.NAME.sorts.SORT]` orders by a `field` or by a score
`command`; `s` cycles them. A score command runs only while its sort is in
effect. The repos view gets frecency from a zoxide command, so no zoxide code
remains in Portal.

### subviews — Nested pickers launched from an item action

**Status: far-future idea; intentionally not part of the current view model.**

A selected item could open a temporary, focused picker whose result becomes the
next step in an action:

- In an npm outdated view, show available versions for the selected package,
  then install a chosen version (including a deliberate downgrade).
- In a repository view, show branches for the selected repository, then check
  out the chosen branch.

Keep the goal narrower than replacing Lazygit or building a general-purpose
multi-page TUI framework: this is about a small number of useful
select-a-value-then-act workflows. Before implementing, decide how a subview
receives the parent item's fields, returns the selected value, handles Back or
Cancel, and refreshes the parent view.

### retire-git-core — Remove the built-in Git code

**Status: done.** The `repos` view is an ordinary command view in
`config/views/repos.toml`; there is no built-in repository source. Dropped along the
way: the `[dirs]` config (scan roots now live in the source command), the `s`
prefix toggle, and de-duplication of directories reached through symlinks.
Earlier entries here that describe git workers or discovery are historical.

### view-keybindings — Per-view bindings and contextual help

**Status: done.** `[views.keybindings]` applies while its view is on screen and
takes precedence over the global `[keybindings]`; `?` lists the view's keys
under its name and marks overrides. View files hold only `[views.NAME]`.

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
- **CEL / expression fields in element config** — selectors stay static (the
  tri-state and startup validation depend on it); span composition is the
  element list's job; a `format` field just rebuilds the joiner worse, with
  ternaries. If expressions are ever wanted, `row-styles`' `when` predicate is
  the only sanctioned slot.

## Suggested order

1. `structured-ahead-behind` — enables the visual work
2. `fetch-pull-errors` (includes `--no-write-fetch-head`)
3. `kill-fetch-column`, `kill-tree-view` — anytime; doing them early
   simplifies `columns` and `bars`
4. `columns` → `theme` → `flat-elements` → `bars` + `count-elements`
5. `hints` + `labels`
6. `refresh-on-exit` + `periodic-refresh` (`auto-fetch` only if the idea sticks)
7. `glyphs`, `worktrees`, `search` whenever
