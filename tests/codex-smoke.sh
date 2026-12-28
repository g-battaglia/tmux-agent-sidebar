#!/usr/bin/env bash
# Exercise hook-free discovery on a private server, without an account or API call.
# Usage: bash tests/codex-smoke.sh [absolute-binary-path]
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
binary=${1:-"$root/target/release/tmux-agent-sidebar"}
[[ -x "$binary" && "$binary" == /* ]] || exit 1
sandbox=$(mktemp -d /tmp/sidebar-codex.XXXXXXXX)
export HOME="$sandbox" SHELL=/bin/sh LANG=en_US.UTF-8
unset TMUX TMUX_PANE
cd "$sandbox"
t() { tmux -S "$sandbox/test.sock" -f /dev/null "$@"; }
cleanup() {
    t kill-server 2>/dev/null || true
    rm -rf -- "$sandbox"
}
trap cleanup EXIT
# A symlink still reports 'sleep' on macOS. Build a tiny native foreground job
# so both tmux and ps see 'codex', without copying a platform-signed binary.
cc -x c -o codex - <<'C'
#include <unistd.h>
int main(void) { sleep(60); return 0; }
C
ln -s /usr/bin/false curl
export PATH="$sandbox:$PATH"
t new-session -d -x 140 -y 30 -s smoke 'exec sleep 60'
t set -g @sidebar_bottom_height 0
t set -g @sidebar_agents_frame on
t set -g @sidebar_pulse off
sidebar=$(t split-window -hdP -F '#{pane_id}' -l 37 "$binary")
wait_for_row() {
    local n
    for n in {1..50}; do
        if t capture-pane -pt "$sidebar" | grep -Fq "$1"; then return; fi
        sleep 0.1
    done
    t list-panes -F '#{pane_id} #{pane_current_command} #{alternate_on} #{@pane_agent}' >&2
    t capture-pane -pt "$sidebar" >&2
    exit 1
}
# A plain CLI process without an interactive display must not become an agent.
t respawn-pane -kt %0 'exec "$HOME/codex" 60'
wait_for_row '≡ All   0'
sleep 1.2
wait_for_row '≡ All   0'
# TUI in the alternate screen and in inline mode. A stale shell title or a
# background daemon must not be enough to keep the row alive after exit.
t respawn-pane -kt %0 'printf "\033[?1049h\033]2;First | project\007"; exec "$HOME/codex" 60'
wait_for_row '○ codex · First'
t select-pane -t %0 -T 'Renamed | project'
wait_for_row '○ codex · Renamed'
t respawn-pane -kt %0 'printf "\033]2;Inline | project\007Working (esc to interrupt)"; exec "$HOME/codex" 60'
wait_for_row '● codex · Inline'
t respawn-pane -kt %0 'printf "\033[?1049h\033]2;Approval | project\007Would you like to run the following command?"; exec "$HOME/codex" 60'
wait_for_row '◐ codex · Approval'
[[ -z $(t show -pqt %0 -v @pane_agent) && -z $(t show -pqt %0 -v @pane_status) ]]
t respawn-pane -kt %0 'printf "\033]2;Approval | project\007"; exec sleep 60'
wait_for_row '≡ All   0'
echo 'OK: Codex TUI, inline mode, titles, idle/running/waiting, no persistent metadata, exit'
