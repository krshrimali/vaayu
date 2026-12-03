#!/bin/bash
# Run a command in a private mount namespace where $WORK/home appears as
# /home/asha, so paths in the recordings read /home/asha/code/breeze rather
# than a temporary directory. Nothing outside the namespace changes.
# NS_CWD is the directory to start in.
set -e
WORK=${VAAYU_REC_WORK:-/tmp/vaayu-record}
mkdir -p "$WORK/ns-hold"
exec unshare -rm bash -c '
  set -e
  WORK=$1; shift
  mount --rbind /home "$WORK/ns-hold"
  mount -t tmpfs none /home
  for d in $(ls "$WORK/ns-hold"); do mkdir -p "/home/$d"; mount --rbind "$WORK/ns-hold/$d" "/home/$d"; done
  mkdir -p /home/asha
  mount --bind "$WORK/home" /home/asha
  cd "$NS_CWD"
  exec "$@"' bash "$WORK" "$@"
