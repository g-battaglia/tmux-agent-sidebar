use super::commands::{display_message, run_tmux};

/// Server-wide choices sampled together so a refresh never mixes two views.
pub(crate) struct SharedView {
    /// Status and repository filters, in that order.
    pub(crate) filters: (String, String),
    /// `git` selects Git; an unset or unknown value means Activity.
    pub(crate) bottom_tab: String,
    /// Top line of the agent list, before clamping to this window's height.
    pub(crate) offset: usize,
}

/// Pane geometry and shared view sampled in one tmux round trip.
pub(crate) struct SidebarContext {
    /// Active pane, active window, width and height in terminal cells.
    pub(crate) pane: (bool, bool, u16, u16),
    /// Whether any client is looking at this window, including via a linked session.
    pub(crate) visible: bool,
    /// Only synchronized installations override per-pane preferences.
    pub(crate) shared: Option<SharedView>,
}

/// Keep the public geometry query compatible with existing callers.
pub fn get_sidebar_pane_info(tmux_pane: &str) -> (bool, bool, u16, u16) {
    sidebar_context(tmux_pane).map_or((false, false, 28, 24), |context| context.pane)
}

/// Include shared filters in the existing focus poll, even in detached sessions.
pub(crate) fn sidebar_context(tmux_pane: &str) -> Option<SidebarContext> {
    let out = run_tmux(&[
        "display-message",
        "-t",
        tmux_pane,
        "-p",
        concat!(
            "#{pane_active}|#{window_active}|#{pane_width}|#{pane_height}|",
            "#{window_active_clients}|#{session_attached}|",
            "#{@sidebar_sync}|#{@sidebar_bottom_tab}|#{@sidebar_scroll}|",
            "#{@sidebar_filter}|#{@sidebar_repo_filter}"
        ),
    ])?;
    parse_context(out.trim_end_matches('\n'))
}

/// The repository name is the last field so spaces and pipes survive verbatim.
fn parse_context(output: &str) -> Option<SidebarContext> {
    let mut fields = output.splitn(11, '|');
    let pane = (
        fields.next()? == "1",
        fields.next()? == "1",
        fields.next()?.parse().ok()?,
        fields.next()?.parse().ok()?,
    );
    // Each detached session still has an active window. Older tmux versions
    // lack `window_active_clients`, so also sample the session's client count.
    let clients = fields.next()?;
    let attached = fields.next()?.parse::<u32>().ok()?;
    let visible = if clients.is_empty() {
        pane.1 && attached > 0
    } else {
        clients.parse::<u32>().ok()? > 0
    };
    let sync = fields.next()? == "on";
    let bottom_tab = fields.next()?;
    let offset = fields.next()?.parse().unwrap_or_default();
    let status = fields.next()?;
    let repo = fields.next()?;
    Some(SidebarContext {
        pane,
        visible,
        shared: sync.then(|| SharedView {
            filters: (status.to_owned(), repo.to_owned()),
            bottom_tab: bottom_tab.to_owned(),
            offset,
        }),
    })
}

pub fn get_pane_path(pane_id: &str) -> Option<String> {
    Some(display_message(pane_id, "#{pane_current_path}")).filter(|s| !s.is_empty())
}

/// Query tmux for all panes in the active window, returning (pane_id, pane_active, path).
/// This queries tmux directly and is NOT filtered by agent type, so it includes
/// all panes (shell, editor, etc.) — not just agent panes.
pub fn query_active_window_panes() -> Vec<(String, bool, String)> {
    window_panes(None)
}

/// Target the sidebar's own window instead of following the most recent client.
fn window_panes(sidebar: Option<&str>) -> Vec<(String, bool, String)> {
    let mut args = vec!["list-panes"];
    if let Some(id) = sidebar {
        args.extend(["-t", id]);
    }
    args.extend([
        "-F",
        "#{pane_id}|#{pane_active}|#{pane_last}|#{pane_current_path}",
    ]);
    let output = run_tmux(&args).unwrap_or_default();
    parse_window_panes(&output, sidebar)
}

/// When the sidebar has focus, keep the marker on the work pane we came from.
/// A plain window query without a sidebar reports the unmodified tmux flags.
fn parse_window_panes(output: &str, sidebar: Option<&str>) -> Vec<(String, bool, String)> {
    let mut panes = Vec::new();
    let mut last = None;
    let mut sidebar_active = false;
    for line in output.lines() {
        let mut fields = line.splitn(4, '|');
        let (Some(id), Some(active), Some(previous), Some(path)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if previous == "1" {
            last = Some(panes.len());
        }
        let is_sidebar = Some(id) == sidebar;
        sidebar_active |= is_sidebar && active == "1";
        panes.push((id.to_owned(), !is_sidebar && active == "1", path.to_owned()));
    }
    if sidebar_active && let Some(index) = last {
        panes[index].1 = true;
    }
    panes
}

/// Find the current or last work pane in this sidebar's window, including non-agents.
pub fn find_active_pane(sidebar_pane: &str) -> Option<(String, String)> {
    pick_active_pane(sidebar_pane, &window_panes(Some(sidebar_pane)))
}

/// Pure logic: pick the active non-sidebar pane from a list.
/// Returns the pane with pane_active=true (excluding sidebar) if one exists.
/// Returns None when the sidebar itself is active or no valid pane is found,
/// so callers can preserve the previously focused pane.
pub(crate) fn pick_active_pane(
    sidebar_pane: &str,
    panes: &[(String, bool, String)],
) -> Option<(String, String)> {
    let valid = |p: &&(String, bool, String)| p.0 != sidebar_pane && !p.2.is_empty();
    panes
        .iter()
        .find(|p| p.1 && valid(p))
        .map(|p| (p.0.clone(), p.2.clone()))
}

/// Find the focused pane's working directory by querying tmux directly.
/// Used by the background git thread which doesn't have access to AppState.
/// Queries all panes (not just agent panes) so git info is available
/// even when the focused pane has no agent running.
pub fn focused_pane_path(sidebar_pane: &str) -> Option<String> {
    find_active_pane(sidebar_pane).map(|(_, path)| path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hidden window still receives both filters, without truncating repository names.
    #[test]
    fn parses_shared_filters_in_background_windows() {
        let context = parse_context("0|0|37|52|0|1|on|git|3|running|alpha | beta").unwrap();
        assert!(!context.visible);
        assert_eq!(context.pane, (false, false, 37, 52));
        let view = context.shared.unwrap();
        assert_eq!(view.filters, ("running".into(), "alpha | beta".into()));
        assert_eq!(view.bottom_tab, "git");
        assert_eq!(view.offset, 3);
        assert!(
            parse_context("1|1|37|52|1|1|off|git|2|idle|other")
                .unwrap()
                .shared
                .is_none()
        );
        assert!(parse_context("").is_none());
    }

    /// An active pane is not necessarily visible, even in a session's active window.
    #[test]
    fn counts_clients_viewing_the_window_before_showing_the_cursor() {
        for (active, clients, attached, visible) in [
            (1, "0", 0, false), // Detached session.
            (0, "0", 1, false), // Background window.
            (0, "1", 0, true),  // Visible through another linked session.
            (1, "", 0, false),  // Older tmux, detached.
            (1, "", 2, true),   // Older tmux, two clients.
        ] {
            let output = format!("1|{active}|37|52|{clients}|{attached}|on|||all|all");
            assert_eq!(parse_context(&output).unwrap().visible, visible, "{output}");
        }
    }

    /// A sidebar must not borrow the active marker from another window.
    #[test]
    fn uses_last_work_pane_only_when_sidebar_is_active() {
        let output = "%1|0|1|/a|b\n%2|1|0|/sidebar\n%3|0|0|/c";
        let panes = parse_window_panes(output, Some("%2"));
        assert_eq!(
            pick_active_pane("%2", &panes),
            Some(("%1".into(), "/a|b".into()))
        );
        let panes = parse_window_panes(output, Some("%3"));
        assert_eq!(
            pick_active_pane("%3", &panes),
            Some(("%2".into(), "/sidebar".into()))
        );
    }

    #[test]
    fn pick_active_pane_returns_active_non_sidebar() {
        let panes = vec![
            ("%1".into(), false, "/home".into()),
            ("%2".into(), true, "/work".into()),
            ("%3".into(), false, "/tmp".into()),
        ];
        assert_eq!(
            pick_active_pane("%99", &panes),
            Some(("%2".into(), "/work".into()))
        );
    }

    #[test]
    fn pick_active_pane_skips_sidebar_even_when_marked_active() {
        let panes = vec![("%99".into(), true, "/a".into())];
        assert!(pick_active_pane("%99", &panes).is_none());
    }

    #[test]
    fn pick_active_pane_skips_panes_with_empty_path() {
        let panes = vec![
            ("%1".into(), true, "".into()),
            ("%2".into(), true, "/ok".into()),
        ];
        assert_eq!(
            pick_active_pane("%99", &panes),
            Some(("%2".into(), "/ok".into()))
        );
    }

    #[test]
    fn pick_active_pane_returns_none_for_empty_list() {
        assert!(pick_active_pane("%99", &[]).is_none());
    }

    #[test]
    fn pick_active_pane_returns_none_when_no_active() {
        let panes = vec![
            ("%1".into(), false, "/x".into()),
            ("%2".into(), false, "/y".into()),
        ];
        assert!(pick_active_pane("%99", &panes).is_none());
    }
}
