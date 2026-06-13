# Test Coverage Strategy

## Unit tests (highest ROI, easiest)

The pure functions are the most underserved right now and the cheapest to test:
- **Git status parsing** — feed it raw `--porcelain` strings, assert the parsed struct. This is critical path and completely side-effect-free.
- **Keybinding parsing** — table-driven tests covering edge cases (`<Enter>`, `<C-r>`, unknown keys, etc.)
- **Filter logic** — `filtered_indices()` with various query strings
- **Config loading** — temp files with valid/invalid TOML

These don't touch the filesystem or TUI at all. They'd catch most real bugs.

## Integration tests with real local repos

Real git repos with no GitHub required. The `tempfile` crate gives you a self-cleaning temp directory. From there:

- `git init` → test discovery
- `git commit` → test status parsing with real output
- `git stash` → test stash count
- For **fetch/remote tests**: `git init --bare /tmp/some-remote` then `git remote add origin /tmp/some-remote` and `git fetch` works against it locally. This updates `.git/FETCH_HEAD` exactly the same way a network fetch would, so last-fetch-time testing is fully testable without network access.
- For ahead/behind: push commits to the bare remote, then check counts

This approach gives you real git subprocess output, which is what the code actually parses. It's more trustworthy than mocking.

## TUI / tmux testing

Skip it, or treat it as a last resort. The problems:
- **Fragile** — any layout change breaks tests
- **Slow** — tmux session setup/teardown per test
- **Low signal** — ratatui handles the hard rendering work; your code is mostly data transformation

The only case to consider tmux tests is catching regressions in rendered output (column alignment, color, keybinding display). Even then, snapshot testing via ratatui's built-in `TestBackend` is cleaner — it renders to a buffer you can assert against without a real terminal.

## Recommended order

1. Unit tests for parsing and filtering first — probably 80% of the bug risk, near-zero setup cost
2. A small set of integration tests using `tempfile` + bare repo for the discovery/status/fetch path
3. Skip tmux entirely unless rendering regressions become a problem

The `TestBackend` approach for UI snapshots is worth knowing about if you go that direction — ratatui has first-class support for it.
