# Code Review: workspace-browser

## Feature Set

A TUI git repository dashboard — think of it as a "fleet view" across all your local repos. It discovers repos recursively, shows branch status (ahead/behind, dirty flags, stash count, last fetch), and lets you trigger fetch/pull/refresh asynchronously without leaving the TUI. Shell integration lets you `cd` into a selected repo, and there's configurable keybindings. The tree view is stubbed but not implemented.

**Verdict**: The implemented features are genuinely useful and cohesive. The feature set is focused, not bloated.

---

## Code Quality

**The good:**
- Clean modular structure (~1,440 LOC across 11 files, clear separation of concerns)
- Zero compiler warnings
- Solid async architecture — tokio semaphores cap concurrency per operation type (8 general, 4 fetches), status updates flow through MPSC channels drained each frame
- `anyhow::Result` used consistently throughout
- Config/keybinding system is well-designed

**The concerning:**

1. **Test coverage is almost nonexistent** — one unit test in `discovery.rs`. No tests for git status parsing, filter logic, keybinding parsing, or config loading. This is the biggest quality gap.

2. **`unwrap()` on semaphore acquisition** in three places in `app.rs` (lines ~53, 219, 272). Semaphore closure would panic the app. Low probability but wrong pattern for async code.

3. **Silent error suppression** — `discover()` uses `unwrap_or_default()` on failure, and `.ok()` swallows spawn errors. If repos aren't showing up, there's no way to know why.

4. **No progress feedback** — no spinner or loading indicator during initial discovery or fetch operations. App looks frozen to a new user.

5. **Tree view is a stub** — just a placeholder message. If someone enables it expecting functionality, it's a dead end.

6. **Filtering is O(n) per frame** — recomputes `filtered_indices()` on every render. Fine under 100 repos, worth watching beyond that.

---

## Bottom Line

This is solid personal-tool quality code. The architecture is clean, the async patterns are correct, and the implemented feature set works well. But it's short of "shareable open source tool" quality because of near-zero test coverage and the silent error handling. The semaphore `unwrap` calls are a latent crash waiting for an unusual edge case. If you're planning to keep this for yourself with a known set of repos, it's fine as-is. If you want others to use it or to extend it confidently, the test coverage and error handling are where I'd invest first.
