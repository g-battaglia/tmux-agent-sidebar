<h1 align="center">tmux-agent-sidebar</h1>

<p align="center">One tmux sidebar that tracks every Claude Code, Codex, and OpenCode pane across every session and window. See status, background shells, prompts, Git state, activity, and worktrees without switching windows.</p>

<p align="center"><img src="website/src/assets/captures/hero.png" alt="tmux-agent-sidebar hero" /></p>

<p align="center">
  <a href="https://hiroppy.github.io/tmux-agent-sidebar/">Documentation</a> ·
  <a href="https://hiroppy.github.io/tmux-agent-sidebar/getting-started/installation/">Getting Started</a> ·
  <a href="https://hiroppy.github.io/tmux-agent-sidebar/features/agent-pane/">Features</a>
</p>

## Fork: synchronized sidebars

This fork of [hiroppy/tmux-agent-sidebar](https://github.com/hiroppy/tmux-agent-sidebar) adds read-only Pi and Codex discovery, synchronized rendering, and optional server-wide sidebar visibility. It includes the liveness and session-label fixes from [#141](https://github.com/hiroppy/tmux-agent-sidebar/pull/141) and [#159](https://github.com/hiroppy/tmux-agent-sidebar/pull/159). The original project documentation follows below.

The `▸` pointer marks the active agent in this window. The dot shows its status. The accent border shows which panel receives keys. In the framed Agents panel, the background normally follows `▸`. Use `↑` and `↓` to preview another agent without moving the pointer. `Enter` activates it; `Esc`, a wheel scroll or leaving the list returns the highlight to the active agent without recentering the list. Arrows wrap at both ends of the agent list. Press `Space` to switch focus between Agents and Activity/Git; `↑` at the top of Activity/Git also returns to Agents. `Tab` / `Shift+Tab` cycle filters forward / backward in Agents. They switch tabs only when Activity/Git has focus. A Git branch (such as `main`) is metadata, not another selection. Prompts and replies are one-line previews; `↳` marks a reply and `…` means the preview is truncated. Pi's status dot replaces the variable-height idle hint.

For this fork, use the following TPM entry **instead** of the upstream entry. Choose **Build from source** in the installer (Rust required); upstream binaries do not contain these changes.

```tmux
set -g @sidebar_sync on
set -go @sidebar_visible on
set -g @sidebar_pulse off
set -g @sidebar_agents_frame on
set -g @sidebar_key_all C-e
set -g @plugin 'g-battaglia/tmux-agent-sidebar'
```

With `@sidebar_agents_frame on`, a rounded **Agents** panel matches Activity/Git. Below the repository picker, six clickable filters show counts in fixed columns: All, Running, Background, Waiting, Idle and Error. The selected filter has a solid background, even at zero. At less than 34 columns or seven panel rows, the filters collapse to one line. Below 25 columns or four panel rows, the frame is omitted.

Both prefix + `e` and prefix + `Ctrl-e` now toggle every window on the same tmux server. New windows and sessions inherit visibility. `set -go` seeds a fresh server without overriding the current choice on reload.

Status and repository filters, the **Activity / Git** tab and the agent list's scroll position propagate on the next refresh (normally within a second), including to detached sessions. Click a tab or press `Tab` / `Shift+Tab` in the bottom panel to change it everywhere. The content and scroll position inside Activity and Git stay local. Clicking an agent or changing focus does not recenter the shared list; the wheel moves it, and keyboard navigation scrolls only enough to reveal an offscreen title. Clear a repository filter manually if its last agent exits. Run `tmux-agent-sidebar sync` to reconcile visibility without toggling it. `@sidebar_sync` defaults to `off`; when enabled it supersedes `@sidebar_auto_create`.

For a steady running indicator, set `@sidebar_pulse off` and reopen the sidebar. Pi and unregistered interactive Codex panes are detected from the foreground command, terminal UI and process tree without writing tmux metadata. Codex titles and status hints work for already-open sessions. Hooks take precedence and are still required for prompt previews and the activity log. To test a local release build on a private tmux socket, run `bash tests/sync-smoke.sh`.

## Features

- **Every pane, one view** 
  — tracks Claude Code, Codex, and OpenCode panes across all tmux sessions and windows
- **Live metadata** 
  — prompts, tool calls, response previews, background shell state, wait reasons, task progress, and subagent trees refresh as the agents work
- **Worktrees, included** 
  — spawn a fresh worktree + agent from the sidebar and tear it down — window, worktree, and branch — in one keystroke
- **Desktop notifications** 
  — native alerts when an agent finishes, needs permission, or errors out

OpenCode uses a small local plugin bridge instead of per-event hook config. The plugin lives at `.opencode/plugins/tmux-agent-sidebar.js` and can be symlinked as a single file into `~/.config/opencode/plugins/` so it coexists with any existing plugins.

## Requirements

- tmux 3.0+
- [TPM](https://github.com/tmux-plugins/tpm) (or the manual install in [Installation](https://hiroppy.github.io/tmux-agent-sidebar/getting-started/installation/))
- [GitHub CLI](https://cli.github.com/) (optional — required only for PR numbers in the Git tab)

## Quick Start

### 1. Install the plugin

Using [TPM](https://github.com/tmux-plugins/tpm):

```tmux
set -g @plugin 'hiroppy/tmux-agent-sidebar'
```

Reload tmux (`tmux source ~/.tmux.conf`), then press `prefix + I`. The install wizard downloads a pre-built binary or builds from source.

### 2. Wire up the agent hooks

- **Claude Code** — register the plugin inside Claude Code:

  ```sh
  /plugin marketplace add ~/.tmux/plugins/tmux-agent-sidebar
  /plugin install tmux-agent-sidebar@hiroppy
  ```

- **Codex** — open a Codex pane, press `prefix + e`, click the yellow `ⓘ` badge, copy the setup snippet, paste it into the Codex pane.
- **OpenCode** — symlink just the plugin file so your existing `~/.config/opencode/plugins/` contents stay untouched:

  ```sh
  mkdir -p ~/.config/opencode/plugins
  ln -sf ~/.tmux/plugins/tmux-agent-sidebar/.opencode/plugins/tmux-agent-sidebar.js \
    ~/.config/opencode/plugins/tmux-agent-sidebar.js
  ```

Full walkthroughs: [Claude Code setup](https://hiroppy.github.io/tmux-agent-sidebar/getting-started/claude-code/) · [Codex setup](https://hiroppy.github.io/tmux-agent-sidebar/getting-started/codex/) · [OpenCode setup](https://hiroppy.github.io/tmux-agent-sidebar/getting-started/opencode/)

### 3. Toggle the sidebar

`prefix + e` toggles the sidebar in the current window, `prefix + E` toggles it everywhere.

## Documentation

The [documentation site](https://hiroppy.github.io/tmux-agent-sidebar/) covers every feature and option:

- [Agent pane breakdown](https://hiroppy.github.io/tmux-agent-sidebar/features/agent-pane/)
- [Worktree lifecycle](https://hiroppy.github.io/tmux-agent-sidebar/features/worktree/)
- [Activity log](https://hiroppy.github.io/tmux-agent-sidebar/features/activity-log/) · [Git tab](https://hiroppy.github.io/tmux-agent-sidebar/features/git-status/) · [Notifications](https://hiroppy.github.io/tmux-agent-sidebar/features/notifications/)
- [Agent support matrix](https://hiroppy.github.io/tmux-agent-sidebar/agents/)
- [Keybindings](https://hiroppy.github.io/tmux-agent-sidebar/reference/keybindings/) · [tmux options](https://hiroppy.github.io/tmux-agent-sidebar/reference/tmux-options/) · [Scripting](https://hiroppy.github.io/tmux-agent-sidebar/reference/scripting/)

## Development

Symlink the plugin directory to your working copy so builds are picked up without copying:

```sh
rm -rf ~/.tmux/plugins/tmux-agent-sidebar
ln -s <path-to-this-repo> ~/.tmux/plugins/tmux-agent-sidebar
cargo build --release
```

Toggle the sidebar off → on to pick up the new binary.

### Picking up local builds for the Claude Code plugin

If you also installed this as a Claude Code plugin (`/plugin`), its install path
holds a copy of the released binary that hooks resolve before falling back to
`target/release/`. To make local builds flow through Claude Code hooks too,
replace that copy with a symlink to your working copy:

```sh
# Replace the cached plugin install with a symlink to your repo
PLUGIN_CACHE=~/.claude/plugins/cache/<owner>/tmux-agent-sidebar/<version>
rm -rf "$PLUGIN_CACHE"
ln -s <path-to-this-repo> "$PLUGIN_CACHE"
```

Also remove the stale release binary at `bin/tmux-agent-sidebar` in your repo
if present — both the tmux launcher and `hook.sh` prefer `bin/` over
`target/release/`, so a leftover binary there will mask `cargo build --release`
output:

```sh
rm -f bin/tmux-agent-sidebar
```

Note: Claude Code's plugin updater may overwrite the symlink on a future
update; re-run the symlink step if that happens.

## License

[MIT](./LICENSE)
