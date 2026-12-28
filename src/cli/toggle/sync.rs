//! Reconcile sidebar visibility across a single tmux server, including detached sessions.

use std::collections::BTreeMap;

use crate::tmux;

/// Serialize hooks and explicit toggles so two requests never split the same window twice.
const LOCK: &str = "tmux-agent-sidebar-visibility";
/// Server-local preference; unlike pane presence it survives closing the last visible window.
const VISIBLE: &str = "@sidebar_visible";

/// Release the server lock on every return path, including failed tmux commands.
struct VisibilityLock;

impl Drop for VisibilityLock {
    /// Allow the next visibility change to proceed, even after an early return.
    fn drop(&mut self) {
        let _ = tmux::run_tmux(&["wait-for", "-U", LOCK]);
    }
}

/// Opt in explicitly so existing per-window installations keep their original behavior.
pub(super) fn enabled() -> bool {
    tmux::get_option(tmux::SIDEBAR_SYNC).as_deref() == Some("on")
}

/// A window can be linked into multiple sessions. Only record its panes once.
#[derive(Default)]
struct Window {
    /// An ordinary pane to split from, never a sidebar-only orphan.
    work_pane: Option<String>,
    /// Only panes explicitly tagged by the plugin may be closed.
    sidebars: Vec<String>,
}

/// Parse IDs and roles only. In particular, paths containing delimiters are not shell input.
fn windows(output: &str) -> BTreeMap<&str, Window> {
    let mut windows = BTreeMap::new();
    for line in output.lines() {
        let mut fields = line.splitn(3, '|');
        let (Some(id), Some(pane), Some(role)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let window = windows.entry(id).or_insert_with(Window::default);
        if role == "sidebar" {
            if !window.sidebars.iter().any(|existing| existing == pane) {
                window.sidebars.push(pane.to_owned());
            }
        } else if window.work_pane.is_none() {
            window.work_pane = Some(pane.to_owned());
        }
    }
    windows
}

/// Apply the stored visibility or invert it once for an explicit toggle.
///
/// Re-read the preference *after* taking the lock so a delayed window hook cannot
/// reopen a sidebar after the user has hidden it. Never close a window's last pane.
pub(super) fn reconcile(toggle: bool) -> i32 {
    if tmux::run_tmux(&["wait-for", "-L", LOCK]).is_none() {
        return 1;
    }
    let _lock = VisibilityLock;
    let Some(output) = tmux::run_tmux(&[
        "list-panes",
        "-a",
        "-F",
        "#{window_id}|#{pane_id}|#{@pane_role}",
    ]) else {
        return 1;
    };
    let windows = windows(&output);
    let visible = match tmux::get_option(VISIBLE).as_deref() {
        Some("on") => true,
        Some("off") => false,
        _ => windows.values().any(|window| !window.sidebars.is_empty()),
    };
    let show = visible != toggle;
    if tmux::run_tmux(&["set", "-g", VISIBLE, if show { "on" } else { "off" }]).is_none() {
        return 1;
    }

    let mut result = 0;
    for (id, window) in windows {
        let Some(work_pane) = window.work_pane else {
            continue;
        };
        if show && window.sidebars.is_empty() {
            let path = tmux::get_pane_path(&work_pane).unwrap_or_else(|| "~".into());
            result |= super::toggle_window(id, &path, true);
        } else if !show {
            for pane in window.sidebars {
                if tmux::run_tmux(&["kill-pane", "-t", &pane]).is_none() {
                    result = 1;
                }
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Linked windows should be visited once, even when repeated in `list-panes -a`.
    #[test]
    fn deduplicates_linked_windows_and_marks_orphans() {
        let parsed =
            windows("@1|%2|sidebar\n@1|%3|\n@1|%2|sidebar\n@2|%4|sidebar\n@3|%5|agent\ninvalid");
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed["@1"].sidebars, ["%2"]);
        assert_eq!(parsed["@1"].work_pane.as_deref(), Some("%3"));
        assert!(parsed["@2"].work_pane.is_none());
        assert!(parsed["@3"].sidebars.is_empty());
    }
}
