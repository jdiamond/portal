#!/usr/bin/env bash
# demo/record.sh — Record an asciinema demo of Portal
#
# Creates a sandbox with fake git repos, zoxide history, and a temp config,
# then uses tmux + asciinema to record a choreographed walkthrough.
#
# Usage:
#   ./demo/record.sh [output.cast]
#
#   PORTAL_BIN=target/debug/portal ./demo/record.sh  # override binary
#   SPEED=1.5 ./demo/record.sh                        # 50% slower
#   SPEED=0.5 ./demo/record.sh                        # twice as fast
#   SIZE=120x34 ./demo/record.sh                      # override terminal size
#
# Dependencies: git, tmux, asciinema, zoxide, cargo

set -euo pipefail

OUTPUT="${1:-demo.cast}"
PORTAL_BIN="${PORTAL_BIN:-target/release/portal}"
SPEED="${SPEED:-1.0}"
SIZE="${SIZE:-100x30}"
DEMO_DIR="$(mktemp -d)"
# The demo runs with HOME set to the sandbox, so the repos view scans only it.
ROOT="$DEMO_DIR/code"
CONFIG="$DEMO_DIR/config.toml"
ZO_DATA="$DEMO_DIR/zoxide"

cleanup() {
    tmux kill-session -t portal-demo 2>/dev/null || true
    rm -rf "$DEMO_DIR"
}
trap cleanup EXIT

# ── Preflight ────────────────────────────────────────────────────────

for tool in git tmux asciinema zoxide; do
    command -v "$tool" >/dev/null 2>&1 || {
        echo "Error: '$tool' not found on PATH" >&2
        exit 1
    }
done

if [ ! -x "$PORTAL_BIN" ]; then
    echo "==> Building portal ($PORTAL_BIN)..."
    cargo build --release
    if [ ! -x "$PORTAL_BIN" ]; then
        echo "Error: portal binary not found at $PORTAL_BIN after build" >&2
        exit 1
    fi
fi

# ── Sandbox setup ────────────────────────────────────────────────────

echo "==> Setting up demo sandbox..."
export _ZO_DATA_DIR="$ZO_DATA"

# Helper: init a git repo at a path and return the resolved dir
git_init() {
    local dir="$1"
    local branch="${2:-main}"
    mkdir -p "$dir"
    git -C "$dir" init -q --initial-branch="$branch"
    git -C "$dir" config user.email "demo@example.com"
    git -C "$dir" config user.name "Demo"
}

# Multiply all sleep durations by SPEED for easy pacing tweaks.
pace() {
    sleep "$(echo "$1 * $SPEED" | bc)"
}

# Helper: create FETCH_HEAD with a relative age (macOS date -v syntax)
# Linux: install GNU coreutils or swap to `touch -d` equivalents.
set_fetch_age() {
    local dir="$1"
    local age="$2"  # e.g. "-5M" = 5 minutes ago
    local ts
    ts="$(date -v"$age" '+%Y%m%d%H%M.%S')"
    touch -t "$ts" "$dir/.git/FETCH_HEAD"
}

# ── Repos ─────────────────────────────────────────────────────────────
#
# Seven repos with varied git state so the demo shows all columns:
#   Name           Branch          Dirty  Stash  Fetch    Tree depth
#   ─────────────  ──────────────  ─────  ─────  ───────  ──────────
#   api-server     main            ·      0      5m ago   1
#   frontend-app   feat/redesign   M      1      2h ago   1
#   docs-site      main            U      0      1d ago   1
#   infra/tools    feat/multi-rgn  MS     2      3d ago   2
#   lib-core       detached HEAD   ·      0      30s ago  1
#   server/monolith main           ·      0      now      2
#   org/project    main            ·      0      now      2

echo "==> Creating fake repos..."

# api-server — clean, main, fetch 5m ago
d="$ROOT/api-server"
git_init "$d"
git -C "$d" commit --allow-empty -m "init: api server" -q
touch "$d/.git/FETCH_HEAD" && set_fetch_age "$d" -5M

# frontend-app — modified (M), stash 1, feature branch, fetch 2h ago
d="$ROOT/frontend-app"
mkdir -p "$d/src"
git_init "$d"
cat > "$d/src/App.tsx" <<'EOF'
export default function App() {
  return <Dashboard />;
}
EOF
git -C "$d" add src/App.tsx
git -C "$d" commit -m "add App component" -q
git -C "$d" checkout -b feat/redesign -q
echo "// TODO: new sidebar" >> "$d/src/App.tsx"
git -C "$d" stash push -m "redesign WIP" -q
touch "$d/.git/FETCH_HEAD" && set_fetch_age "$d" -2H

# docs-site — untracked (U), main, fetch 1d ago
d="$ROOT/docs-site"
git_init "$d"
git -C "$d" commit --allow-empty -m "init docs" -q
echo "# Draft v2 documentation" > "$d/v2-draft.md"
touch "$d/.git/FETCH_HEAD" && set_fetch_age "$d" -1d

# infra/tools — staged+modified (MS), stash 2, feature branch, fetch 3d ago
d="$ROOT/infra/tools"
mkdir -p "$d"
git_init "$d"
cat > "$d/main.tf" <<'EOF'
resource "aws_instance" "web" {
  ami = "ami-12345"
}
EOF
git -C "$d" add main.tf
git -C "$d" commit -m "terraform: web instance" -q
git -C "$d" checkout -b feat/multi-region -q
cat >> "$d/main.tf" <<'EOF'

resource "aws_instance" "web_eu" {
  ami      = "ami-67890"
  provider = aws.eu-west-1
}
EOF
git -C "$d" add main.tf
git -C "$d" commit -m "add EU region" -q
# Create dirty state: staged + working-tree modified
echo 'resource "aws_instance" "web_us" {' >> "$d/main.tf"
echo '  ami = "ami-11111"' >> "$d/main.tf"
echo '}' >> "$d/main.tf"
git -C "$d" add main.tf               # staged
echo '# FIXME: check region counts' >> "$d/main.tf"  # working-tree modified (unstaged)
# Stashes
for i in 1 2; do
    echo "stash $i" > "$d/notes$i.txt"
    git -C "$d" add "notes$i.txt"
    git -C "$d" stash push -m "notes-$i" -q
done
touch "$d/.git/FETCH_HEAD" && set_fetch_age "$d" -3d

# lib-core — detached HEAD, fetch 30s ago
d="$ROOT/lib-core"
git_init "$d"
echo "pub fn init() { /* ... */ }" > "$d/lib.rs"
git -C "$d" add lib.rs
git -C "$d" commit -m "core: init" -q
echo "pub fn validate() { /* ... */ }" > "$d/validate.rs"
git -C "$d" add validate.rs
git -C "$d" commit -m "core: validate" -q
git -C "$d" checkout "$(git -C "$d" rev-parse HEAD~1)" -q  # detach HEAD
touch "$d/.git/FETCH_HEAD" && set_fetch_age "$d" -30S

# server/monolith — clean, main, fetch now
d="$ROOT/server/monolith"
mkdir -p "$d"
git_init "$d"
git -C "$d" commit --allow-empty -m "init monolith" -q
touch "$d/.git/FETCH_HEAD"

# org/project — clean, main, fetch now
d="$ROOT/org/project"
mkdir -p "$d"
git_init "$d"
git -C "$d" commit --allow-empty -m "init project" -q
touch "$d/.git/FETCH_HEAD"

# ── Zoxide ────────────────────────────────────────────────────────────

echo "==> Building zoxide database..."

# Build frecency order: frontend-app (most) > api-server > infra/tools >
# lib-core > server/monolith > org/project > docs-site (least).
# Add them in reverse order, then boost frontend-app with repeated visits.
zoxide add "$ROOT/docs-site"
zoxide add "$ROOT/org/project"
zoxide add "$ROOT/server/monolith"
zoxide add "$ROOT/lib-core"
zoxide add "$ROOT/infra/tools"
zoxide add "$ROOT/api-server"
for _ in $(seq 5); do zoxide add "$ROOT/frontend-app"; done

# ── Config ────────────────────────────────────────────────────────────

cat > "$CONFIG" <<TOML
[settings]
default_sort = "frecency"
TOML

echo "==> Repo listing:"
find "$ROOT" -name ".git" -maxdepth 4 | sed 's|/\.git||' | sed "s|$ROOT/|  |" | sort

# ── Record ────────────────────────────────────────────────────────────

echo "==> Recording demo to $OUTPUT..."

tmux new-session -d -s portal-demo

# Launch asciinema recording portal.  The -c flag runs portal directly
# (not inside a shell), so the recording captures only portal's TUI output.
tmux send-keys -t portal-demo \
    "asciinema rec -q --overwrite --window-size '${SIZE}' '${OUTPUT}' -c 'env HOME=${DEMO_DIR} _ZO_DATA_DIR=${ZO_DATA} ${PORTAL_BIN} --config ${CONFIG}'" \
    Enter

# Wait for portal to render (scanning 7 repos is fast, but let it settle).
pace 3

# ── Demo sequence ─────────────────────────────────────────────────────
#
# 1. Navigate down the tree
# 2. Filter for "api"
# 3. Clear filter, switch to list view
# 4. Navigate list, toggle zoxide sort
# 5. Switch back to tree, show help
# 6. Quit

echo "==> Running demo sequence..."

# --- Tree navigation ---
tmux send-keys -t portal-demo j; pace 0.35
tmux send-keys -t portal-demo j; pace 0.35
tmux send-keys -t portal-demo j; pace 0.35
tmux send-keys -t portal-demo k; pace 0.35
tmux send-keys -t portal-demo k; pace 0.6

# --- Filter ---
tmux send-keys -t portal-demo /
pace 0.3
tmux send-keys -t portal-demo a; pace 0.12
tmux send-keys -t portal-demo p; pace 0.12
tmux send-keys -t portal-demo i; pace 1

# --- Clear filter ---
tmux send-keys -t portal-demo Escape; pace 0.5

# --- List view ---
tmux send-keys -t portal-demo t; pace 0.8

# --- Navigate list ---
tmux send-keys -t portal-demo j; pace 0.35
tmux send-keys -t portal-demo j; pace 0.35
tmux send-keys -t portal-demo j; pace 0.35
tmux send-keys -t portal-demo j; pace 0.7

# --- Zoxide frecency sort ---
tmux send-keys -t portal-demo z; pace 1.2

# --- Back to alpha ---
tmux send-keys -t portal-demo z; pace 0.7

# --- Switch back to tree ---
tmux send-keys -t portal-demo t; pace 0.8

# --- Help popup ---
tmux send-keys -t portal-demo '?'; pace 2

# Dismiss help
tmux send-keys -t portal-demo '?'; pace 0.5

# --- Quit ---
tmux send-keys -t portal-demo q

# Let asciinema flush the recording.
pace 1

tmux kill-session -t portal-demo 2>/dev/null || true

echo ""
echo "==> Done!  Play it back:"
echo "    asciinema play $OUTPUT"
echo ""
echo "    Upload to share:"
echo "    asciinema upload $OUTPUT"
