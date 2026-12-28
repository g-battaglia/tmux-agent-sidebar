use super::commands::{display_message, run_tmux};

/// Pane geometry and shared filters sampled in one tmux round trip.
pub(crate) struct SidebarContext {
    /// Active pane, active window, width and height in terminal cells.
    pub(crate) pane: (bool, bool, u16, u16),
    /// Server-wide status and repo labels, only present in synchronized mode.
    pub(crate) filters: Option<(String, String)>,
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
        "#{pane_active}|#{window_active}|#{pane_width}|#{pane_height}|#{@sidebar_sync}|#{@sidebar_filter}|#{@sidebar_repo_filter}",
    ])?;
    parse_context(out.trim_end_matches('\n'))
}

/// The repository name is the last field so spaces and pipes survive verbatim.
fn parse_context(output: &str) -> Option<SidebarContext> {
    let mut fields = output.splitn(7, '|');
    let pane = (
        fields.next()? == "1",
        fields.next()? == "1",
        fields.next()?.parse().ok()?,
        fields.next()?.parse().ok()?,
    );
    let sync = fields.next()? == "on";
    let status = fields.next()?;
    let repo = fields.next()?;
    Some(SidebarContext {
        pane,
        filters: sync.then(|| (status.to_owned(), repo.to_owned())),
    })
}

pub fn get_pane_path(pane_id: &str) -> Option<String> {
    Some(display_message(pane_id, "#{pane_current_path}")).filter(|s| !s.is_empty())
}

/// Query tmux for all panes in the active window, returning (pane_id, pane_active, path).
/// This queries tmux directly and is NOT filtered by agent type, so it includes
/// all panes (shell, editor, etc.) — not just agent panes.
pub fn query_active_window_panes() -> Vec<(String, bool, String)> {
    // List panes in the current (active) window across all sessions
    let output = match run_tmux(&[
        "list-panes",
        "-F",
        "#{pane_id}|#{pane_active}|#{pane_current_path}",
    ]) {
        Some(s) => s,
        None => return vec![],
    };
    output
        .lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.splitn(3, '|').collect();
            if parts.len() < 3 {
                return None;
            }
            Some((parts[0].to_string(), parts[1] == "1", parts[2].to_string()))
        })
        .collect()
}

/// Find the focused (non-sidebar) pane ID and path by querying tmux directly.
/// Returns all panes regardless of agent type, so activity/git info can be shown
/// even for non-agent panes.
pub fn find_active_pane(sidebar_pane: &str) -> Option<(String, String)> {
    pick_active_pane(sidebar_pane, &query_active_window_panes())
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
        let context = parse_context("0|0|37|52|on|running|alpha | beta").unwrap();
        assert_eq!(context.pane, (false, false, 37, 52));
        assert_eq!(
            context.filters,
            Some(("running".into(), "alpha | beta".into()))
        );
        assert!(
            parse_context("1|1|37|52|off|idle|other")
                .unwrap()
                .filters
                .is_none()
        );
        assert!(parse_context("").is_none());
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
