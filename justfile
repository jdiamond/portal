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

# Default: run full check
default: check
