#!/bin/bash
# Inside the namespace, in /home/asha/code/breeze: make it a Git repository
# and add an agent's worktree with the record :worktrees reads.
set -e
HERE=$1
export GIT_AUTHOR_NAME="Asha Rao" GIT_AUTHOR_EMAIL=asha@example.com
export GIT_COMMITTER_NAME="Asha Rao" GIT_COMMITTER_EMAIL=asha@example.com
export GIT_AUTHOR_DATE="2026-12-01T09:30:00Z" GIT_COMMITTER_DATE="2026-12-01T09:30:00Z"
git init -q -b main
git config user.name "Asha Rao"; git config user.email asha@example.com
git add -A
git commit -qm "Parse readings and print a daily report"
BASE=$(git rev-parse HEAD)
mkdir -p code-reviews
echo "/code-reviews/" >> .git/info/exclude
git worktree add -q -b gust-window code-reviews/gust-window
cp "$HERE/demo/agent-report.rs" code-reviews/gust-window/src/report.rs
NOW=$(date -u +%Y-%m-%dT%H:%M:%SZ)
cat > code-reviews/gust-window.json <<JSON
{
  "version": 1,
  "slug": "gust-window",
  "title": "Report the strongest 10-minute gust, not a single spike",
  "description": "The gust was the single highest reading, so one noisy sample could double it. Average each 10-minute window and report the strongest window instead, with a test for a lone spike.",
  "request": "Make the gust figure robust to a single noisy reading",
  "worktree": "code-reviews/gust-window",
  "branch": "gust-window",
  "base": "$BASE",
  "base_ref": "main",
  "status": "ready-for-review",
  "created_at": "$NOW",
  "updated_at": "$NOW",
  "agent": "claude",
  "notes": "Behaviour change: gust_kmh is now a 10-minute mean, so it is lower than before on spiky data.",
  "test_command": "cargo test",
  "focus": ["src/report.rs"],
  "revisions": []
}
JSON
# Build now so `cargo run` in the clips prints at once.
cargo build -q 2>/dev/null || true
