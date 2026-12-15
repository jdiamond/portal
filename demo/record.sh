#!/usr/bin/env bash
# demo/record.sh — Record an asciinema demo of Portal
#
# Creates a sandbox home with fake repositories, remotes, zoxide history, and a
# config, then drives Portal in tmux while asciinema records it. Nothing of
# yours is shown or changed.
#
# Usage:
#   ./demo/record.sh [output.cast]
#
#   PORTAL_BIN=target/debug/portal ./demo/record.sh  # use a built binary
#   SPEED=1.5 ./demo/record.sh                       # 50% slower
#   SPEED=0.5 ./demo/record.sh                       # twice as fast
#   SIZE=140x40 ./demo/record.sh                     # override terminal size
#
# Dependencies: git, jq, tmux, asciinema, zoxide, and cargo without PORTAL_BIN

set -euo pipefail

REPO_DIR="$(cd "$(dirname "$0")/.." && pwd)"
OUTPUT="${1:-demo.cast}"
SPEED="${SPEED:-1.0}"
SIZE="${SIZE:-110x30}"

for tool in git jq tmux asciinema zoxide; do
    command -v "$tool" >/dev/null 2>&1 || {
        echo "Error: '$tool' not found on PATH" >&2
        exit 1
    }
done

if [ -z "${PORTAL_BIN:-}" ]; then
    cargo build --release --manifest-path "$REPO_DIR/Cargo.toml"
    PORTAL_BIN="$REPO_DIR/target/release/portal"
fi
PORTAL_BIN="$(cd "$(dirname "$PORTAL_BIN")" && pwd)/$(basename "$PORTAL_BIN")"
[ -x "$PORTAL_BIN" ] || {
    echo "Error: portal binary not found at $PORTAL_BIN" >&2
    exit 1
}

DEMO_DIR="$(cd "$(mktemp -d)" && pwd -P)"
# A tmux server of its own, so your sessions and tmux config are left alone.
TMUX_DEMO=(tmux -L portal-demo -f /dev/null)

cleanup() {
    "${TMUX_DEMO[@]}" kill-server 2>/dev/null || true
    rm -rf "$DEMO_DIR"
}
trap cleanup EXIT

# ── Sandbox ──────────────────────────────────────────────────────────

echo "==> Setting up the sandbox..."
export _ZO_DATA_DIR="$DEMO_DIR/zoxide"
# Keep your Git settings (signing, hooks, aliases) out of the fake repositories.
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=Demo GIT_AUTHOR_EMAIL=demo@example.com
export GIT_COMMITTER_NAME=Demo GIT_COMMITTER_EMAIL=demo@example.com

CODE="$DEMO_DIR/code"
WORK="$DEMO_DIR/work"
REMOTES="$DEMO_DIR/remotes"

commit() { # repo file message
    echo "$3" >>"$1/$2"
    git -C "$1" add "$2"
    git -C "$1" commit -qm "$3"
}

# A repository with a remote, so it can be ahead or behind.
new_repo() { # path name
    git init -q --bare --initial-branch=main "$REMOTES/$2.git"
    git clone -q "$REMOTES/$2.git" "$1" 2>/dev/null
    commit "$1" README.md "start $2"
    git -C "$1" push -q origin main
}

# Commits pushed by someone else, which only a fetch reveals.
push_from_elsewhere() { # name count
    git clone -q "$REMOTES/$1.git" "$DEMO_DIR/elsewhere/$1"
    for n in $(seq "$2"); do
        commit "$DEMO_DIR/elsewhere/$1" changes.txt "change $n"
    done
    git -C "$DEMO_DIR/elsewhere/$1" push -q origin main
}

mkdir -p "$CODE" "$WORK/acme"

new_repo "$CODE/api-server" api-server
push_from_elsewhere api-server 3

new_repo "$CODE/frontend-app" frontend-app
echo "// TODO: new sidebar" >"$CODE/frontend-app/App.tsx"
git -C "$CODE/frontend-app" add App.tsx
git -C "$CODE/frontend-app" commit -qm "add app"
git -C "$CODE/frontend-app" checkout -qb feat/redesign
echo "// TODO: dark mode" >>"$CODE/frontend-app/App.tsx"

new_repo "$CODE/docs-site" docs-site
echo "TODO: rewrite the intro" >"$CODE/docs-site/draft.md"

new_repo "$WORK/acme/infra" infra
commit "$WORK/acme/infra" main.tf "add region"
echo "# TODO: check region counts" >>"$WORK/acme/infra/main.tf"
echo "stash me" >>"$WORK/acme/infra/README.md"
git -C "$WORK/acme/infra" stash push -q -- README.md

new_repo "$CODE/lib-core" lib-core
commit "$CODE/lib-core" lib.rs "validate input"
git -C "$CODE/lib-core" checkout -q HEAD~1

# A worktree an agent just made: zoxide has never seen it.
git -C "$CODE/api-server" worktree add -q -b fix/timeouts \
    "$DEMO_DIR/worktrees/api-server/fix-timeouts"

# ── Frecency ─────────────────────────────────────────────────────────

# Least visited first; then visit one a few more times.
for repo in "$CODE/docs-site" "$CODE/lib-core" "$WORK/acme/infra" "$CODE/api-server"; do
    zoxide add "$repo"
done
for _ in 1 2 3 4 5; do zoxide add "$CODE/frontend-app"; done

# ── Config ───────────────────────────────────────────────────────────

cat >"$DEMO_DIR/config.toml" <<'EOF'
default_view = "repos"
view_files = ["todos.toml"]

[views.repos.vars]
dirs = ["~/code/*", "~/work/*/*", "~/worktrees/*/*"]
EOF

# A second view, to show that a view is only a few lines of TOML.
cat >"$DEMO_DIR/todos.toml" <<'EOF'
[views.todos]
search_fields = ["id", "text"]

[views.todos.source]
format = "tsv"
fields = ["id", "text"]
key_field = "id"
command = '''
cd "$HOME" && grep -rn --exclude-dir=.git TODO code work |
  while IFS=: read -r file line text; do
    printf '%s:%s\t%s\n' "$file" "$line" "$text"
  done
'''

[views.todos.table]
show_header = true

[[views.todos.table.columns]]
header = "Where"
elements = ["id"]
width = "auto"

[[views.todos.table.columns]]
header = "What"
elements = ["text"]
width = "fill"
EOF

# ── Record ───────────────────────────────────────────────────────────

echo "==> Recording to $OUTPUT..."
mkdir -p "$(dirname "$OUTPUT")"
OUTPUT="$(cd "$(dirname "$OUTPUT")" && pwd)/$(basename "$OUTPUT")"

pace() {
    sleep "$(echo "$1 * $SPEED" | bc)"
}

key() { # key pause
    "${TMUX_DEMO[@]}" send-keys -t demo "$1"
    pace "$2"
}

# asciinema runs Portal itself, so only Portal's output is recorded.
"${TMUX_DEMO[@]}" new-session -d -s demo -x "${SIZE%x*}" -y "${SIZE#*x}" \
    "asciinema rec -q --overwrite --window-size '$SIZE' '$OUTPUT' \
     -c 'env HOME=$DEMO_DIR _ZO_DATA_DIR=$_ZO_DATA_DIR $PORTAL_BIN --config $DEMO_DIR/config.toml'"
"${TMUX_DEMO[@]}" set-option -sg escape-time 10
pace 3

# The list, most visited first.
key j 0.4
key j 0.4
key k 0.8

# Fetch everything shown: the commits pushed elsewhere appear.
key F 2.5

# Sort by name, and back.
key s 1.5
key s 1

# Find the new worktree.
key / 0.4
key t 0.15
key i 0.15
key m 0.15
key e 1.5
key Escape 0.8

# Everything you can do with an item.
key a 2
key Escape 0.8

# Another view, and back.
key v 1
for letter in t o d o; do
    key "$letter" 0.15
done
key Enter 2.5
key v 1
for letter in r e p o; do
    key "$letter" 0.15
done
key Enter 1.5

key '?' 2.5
key '?' 0.8
key q 1

# Wait for asciinema to finish writing.
for _ in $(seq 50); do
    "${TMUX_DEMO[@]}" has-session -t demo 2>/dev/null || break
    sleep 0.1
done

echo "==> Done. Play it back with:"
echo "    asciinema play $OUTPUT"
