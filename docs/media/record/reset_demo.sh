#!/bin/bash
# Recreate a pristine demo home ($WORK/home, seen as /home/asha inside
# nsrun.sh): the breeze project with an agent's change waiting for review,
# and a shallow clone of this repository for the file-finding clip.
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
REPO=$(git -C "$HERE" rev-parse --show-toplevel)
WORK=${VAAYU_REC_WORK:-/tmp/vaayu-record}
for _ in 1 2 3 4 5; do rm -rf "$WORK/home" 2>/dev/null && break; sleep 1; done
[ ! -e "$WORK/home" ]
mkdir -p "$WORK/home/code" "$WORK/home/.config/vaayu" "$WORK/home/.local/share" "$WORK/home/.local/state"
cp -r "$HERE/demo/breeze" "$WORK/home/code/breeze"
git clone -q --depth 1 "file://$REPO" "$WORK/home/code/vaayu"
cp "$HERE/bashrc" "$WORK/home/.bashrc"
cp "$HERE/config.toml" "$WORK/home/.config/vaayu/config.toml"
NS_CWD=/home/asha/code/breeze HOME=/home/asha "$HERE/nsrun.sh" bash "$HERE/make_worktree.sh" "$HERE"
