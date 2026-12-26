# Run all checks: format, lint, test
check: fmt-check clippy test

# Build and install portal to ~/.cargo/bin
install:
    cargo install --path . --locked

# Auto-format code
fmt:
    cargo fmt

# Check formatting without modifying files
fmt-check:
    cargo fmt -- --check

# Lint with clippy (treats warnings as errors)
clippy:
    cargo clippy --all-targets -- -D warnings

# Run all tests
test:
    cargo test

# Show test coverage (needs cargo-llvm-cov and `rustup component add llvm-tools`)
coverage:
    cargo llvm-cov --summary-only --ignore-filename-regex 'src/app/tests(\.rs|/)'

# Time drawing, searching, and reading rows (release build; compare runs before and after a change)
perf:
    cargo test --release --lib perf -- --ignored --nocapture

# Auto-fix clippy warnings then format
fix:
    cargo clippy --fix --lib --allow-dirty
    cargo fmt

# Record an asciinema demo (SIZE=120x34 SPEED=2.0 just demo-record)
demo-record:
    ./demo/record.sh demo/portal-demo.cast

# Play the recorded demo back
demo-play:
    asciinema play demo/portal-demo.cast

# Default: run full check
default: check
