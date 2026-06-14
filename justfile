# Run all checks: format, lint, test
check: fmt-check clippy test

# Auto-format code
fmt:
    cargo fmt

# Check formatting without modifying files
fmt-check:
    cargo fmt -- --check

# Lint with clippy (treats warnings as errors)
clippy:
    cargo clippy -- -D warnings

# Run all tests
test:
    cargo test

# Auto-fix clippy warnings then format
fix:
    cargo clippy --fix --lib --allow-dirty
    cargo fmt

# Record an asciinema demo (e.g. just demo-record speed=2.0 for 2x slower)
demo-record speed="1.0":
    SPEED={{speed}} ./demo/record.sh demo/portal-demo.cast

# Play the recorded demo back
demo-play:
    asciinema play demo/portal-demo.cast

# Default: run full check
default: check
