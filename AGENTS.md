# Portal

Rust + Ratatui terminal UI for views defined in TOML: shell commands say what the
items are, what to show about them, and what you can do with them. The built-in
views are in `config/`, and `git-repos` (local repositories and their Git
status) is just one of them.

- Portal runs a command only for something the user is looking at or asked to
  refresh.
- Opinions go in the default config, where they can be overridden. Nothing in
  `src/` should know about Git, repositories, or any other view's subject.
- Documentation is `README.md` and the reference pages in `docs/`.
- Backwards compatibility isn't a concern yet.
- Portal has no `unsafe` code, and `Cargo.toml` forbids it. If something seems to
  need it, stop and tell the owner what and why, with the safe crate that could
  do it. Don't change the lint.
- Tests stay at the bottom of the file they test until they are worth dividing
  into several files; then they go to `src/NAME/tests.rs` and
  `src/NAME/tests/*.rs`.
- `BACKLOG.md` lists what's open and what was rejected.
- Reviewers may build, run tests, and exercise the built binary to verify
  behavior. Launching Portal in a disposable tmux session and creating temporary
  scripts under the temporary directory are fine; leave tracked files and git
  history untouched.
- Portal targets terminals at least 40 columns wide (half of an 80-column
  terminal, such as a tmux split). Below 40 columns, layout is best-effort and
  tracked by `narrow-terminals`; don't block changes on clipping that only
  happens below 40 columns. At 40+ columns, popups and pickers should wrap or
  ellipsize rather than clip silently.

Before committing after code changes, run `just` to check formatting, linting,
and tests. `just install` updates the installed binary, which embeds `config/`.
