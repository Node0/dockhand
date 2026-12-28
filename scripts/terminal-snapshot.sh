#!/usr/bin/env bash
# Real terminal snapshots: runs dockhand inside tmux at a fixed size, sends
# keys, and captures the pane as text. Usage:
#   scripts/terminal-snapshot.sh <out.txt> <cols> <rows> "<command>" [keys...]
# Keys are tmux key names (Enter, Escape, Space, Down, w, 3, ...).
set -euo pipefail
out=$1; cols=$2; rows=$3; cmd=$4; shift 4
session="dockhand-snap-$$"
tmux new-session -d -s "$session" -x "$cols" -y "$rows" "$cmd"
sleep 0.8
for key in "$@"; do tmux send-keys -t "$session" "$key"; sleep 0.15; done
sleep 0.4
tmux capture-pane -t "$session" -p > "$out"
tmux send-keys -t "$session" Escape; tmux send-keys -t "$session" q; tmux send-keys -t "$session" Enter
sleep 0.3
tmux kill-session -t "$session" 2>/dev/null || true
