#!/usr/bin/env bash
# Exercise real hooks, split focus and filters without connecting to the user's tmux.
# Usage: cargo build --release && bash tests/sync-smoke.sh [absolute-binary-path]
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
binary=${1:-"$root/target/release/tmux-agent-sidebar"}
[[ -x "$binary" && "$binary" == /* ]] || { echo 'Expected an absolute path to the built binary' >&2; exit 1; }
sandbox=$(mktemp -d /tmp/sidebar-sync.XXXXXXXX)
export HOME="$sandbox"
unset TMUX TMUX_PANE
export SHELL=/bin/sh
cd "$HOME"
t() { tmux -S "$HOME/test.sock" -f /dev/null "$@"; }
cleanup() {
    t kill-server 2>/dev/null || true
    rm -rf -- "$sandbox"
}
trap cleanup EXIT
# No real agent, network lookup or personal session registry is needed.
ln -s /bin/sleep claude
ln -s /usr/bin/false curl
export PATH="$HOME:$PATH"
mkdir alpha beta

t new-session -d -s one -x 240 -y 40 -c "$HOME/alpha" "exec $HOME/claude 90"
t new-window -dt one -c "$HOME/beta" "exec $HOME/claude 90"
for pane in %0 %1; do
    t set -pt "$pane" @pane_agent claude
    t set -pt "$pane" @pane_status running
done
t set -pt %1 @pane_status idle
t set -g @agent_sidebar_bin "$binary"
t set -g @sidebar_sync on
t set -g @sidebar_visible on
t set -g @sidebar_pulse off
t set -g @sidebar_bottom_height 8
t set -g @sidebar_key_all C-e
t source-file "$root/agent-sidebar.conf"

sidebars() { t list-panes -a -F '#{pane_id}' -f '#{==:#{@pane_role},sidebar}' | sort -u; }
# Wait for background hooks, not for an arbitrary fixed startup delay.
wait_for() {
    local n
    for n in {1..50}; do
        if "$@"; then return; fi
        sleep 0.1
    done
    echo "Timed out: $*" >&2
    t list-panes -a -F '#{session_name}:#{window_id} #{pane_id} #{@pane_role} #{pane_current_command} #{pane_active}' >&2
    t show-hooks -g window-linked >&2
    t show -g | grep '@sidebar_' >&2
    exit 1
}
# A shared window may be listed multiple times. Check individual window counts.
counts() {
    t list-panes -a -F '#{window_id} #{pane_id} #{@pane_role}' | sort -u | awk -v expected="$1" '
        { windows[$1]=1; if ($3=="sidebar") count[$1]++ }
        END { for (w in windows) if (count[w]+0 != expected) exit 1 }'
}
filtered() {
    local pane text
    for pane in $(sidebars); do
        text=$(t capture-pane -pt "$pane")
        [[ "$text" == *alpha* && "$text" != *beta* ]] || return 1
    done
}
# The accent in the tab header is the selected tab, even in a detached session.
all_tabs() {
    local pane text
    for pane in $(sidebars); do
        text=$(t capture-pane -ept "$pane")
        [[ "$text" == *"38;5;153m$1"* ]] || return 1
    done
}
toggle() { t run-shell '"#{@agent_sidebar_bin}" toggle-all'; }
wait_for counts 1
wait_for all_tabs Activity
# Click Git on row 33 (40 rows minus an eight-line bottom panel, 1-based).
t send-keys -t "$(sidebars | head -1)" -l $'\033[<0;14;33M\033[<0;14;33m'
wait_for all_tabs Git
[[ $(t show -gv @sidebar_bottom_tab) == git ]]
t new-session -d -s two -x 240 -y 40 'sleep 90'
t new-window -dt two 'sleep 90'
wait_for counts 1
wait_for all_tabs Git
# Focus bottom content and send Shift-Tab in one batch: detached windows
# clear their local keyboard focus on the next tmux refresh.
previous_bottom_tab() { t send-keys -t "$1" -l $'\033[<0;5;34M\033[<0;5;34m\033[Z'; }
previous_bottom_tab "$(sidebars | tail -1)"
wait_for all_tabs Activity
[[ $(t show -gv @sidebar_bottom_tab) == activity ]]
previous_bottom_tab "$(sidebars | head -1)"
wait_for all_tabs Git
# Verify that a local kill is repaired without toggling other sidebars off.
t kill-pane -t "$(sidebars | head -1)"
wait_for counts 1
[[ -z $(t list-panes -a -F '#{pane_id}' -f '#{&&:#{pane_active},#{==:#{@pane_role},sidebar}}') ]]
[[ $(t list-keys -T prefix | grep -c ' toggle-all') == 2 ]]
# Tab in one live instance switches to Running. All hidden windows follow.
first=$(sidebars | head -1)
ready() { t capture-pane -pt "$first" | grep -q beta; }
wait_for ready
t send-keys -t "$first" Tab
wait_for filtered
[[ $(t show -gv @sidebar_filter) == running ]]
# The repo filter is independently shared and survives reopening.
t set -g @sidebar_repo_filter alpha
t set -g @sidebar_filter all
sleep 1.3
wait_for filtered
toggle
wait_for counts 0
t new-session -d -s three -x 240 -y 40 'sleep 90'
t source-file "$root/agent-sidebar.conf"
t run-shell '"#{@agent_sidebar_bin}" sync'
counts 0
[[ $(t show-hooks -g window-linked | grep -c '@agent_sidebar_bin') == 1 ]]
[[ $(t show-hooks -g after-kill-pane | grep -c '@agent_sidebar_bin') == 1 ]]
toggle
wait_for counts 1
wait_for filtered
wait_for all_tabs Git
[[ $(t show -gv @sidebar_repo_filter) == alpha ]]
[[ $(t list-panes -a -F '#{pane_id}' -f '#{!=:#{@pane_role},sidebar}' | wc -l) -eq 5 ]]
echo 'OK: visibility, new sessions/windows, focus, filters, shared Activity/Git, reopen and reload'
