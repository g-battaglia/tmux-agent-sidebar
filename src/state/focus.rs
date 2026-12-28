use super::AppState;
use crate::tmux;

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Focus {
    Filter,
    #[default]
    Panes,
    ActivityLog,
}

#[derive(Debug, Clone)]
pub struct FocusState {
    /// Whether a client is currently looking at this window, not merely its session.
    pub(crate) window_visible: bool,
    pub sidebar_focused: bool,
    /// True only after an explicit navigation key, never from a tmux focus notification.
    pub(crate) keyboard_navigation: bool,
    pub focus: Focus,
    pub focused_pane_id: Option<String>,
    pub prev_focused_pane_id: Option<String>,
}

impl FocusState {
    /// Keyboard input can arrive before the next tmux focus poll.
    pub fn begin_keyboard_navigation(&mut self) {
        self.sidebar_focused = true;
        self.keyboard_navigation = true;
        self.focus = Focus::Panes;
    }

    /// Drop the transient cursor and any stale filter or activity focus.
    pub(crate) fn end_keyboard_navigation(&mut self) {
        self.keyboard_navigation = false;
        self.focus = Focus::Panes;
    }

    /// Route subsequent keys to the clicked or scrolled panel without selecting a row.
    pub(crate) fn focus_pointer_panel(&mut self, bottom: bool) {
        self.keyboard_navigation = false;
        self.focus = if bottom {
            Focus::ActivityLog
        } else {
            Focus::Panes
        };
    }

    /// A mouse press also focuses a pane in tmux. Focus alone never shows a cursor.
    pub(crate) fn set_sidebar_focused(&mut self, focused: bool) {
        self.sidebar_focused = focused;
        if !focused {
            self.end_keyboard_navigation();
        }
    }

    /// Whether the list owns an explicit, visible keyboard cursor.
    pub(crate) fn pane_cursor_visible(&self) -> bool {
        self.sidebar_focused && self.keyboard_navigation && self.focus == Focus::Panes
    }

    pub fn new() -> Self {
        Self {
            window_visible: false,
            sidebar_focused: false,
            keyboard_navigation: false,
            focus: Focus::Panes,
            focused_pane_id: None,
            prev_focused_pane_id: None,
        }
    }
}

impl Default for FocusState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    pub fn pane_by_id(&self, pane_id: &str) -> Option<&tmux::PaneInfo> {
        for group in &self.repo_groups {
            for (pane, _) in &group.panes {
                if pane.pane_id == pane_id {
                    return Some(pane);
                }
            }
        }
        None
    }

    pub fn selected_pane(&self) -> Option<&tmux::PaneInfo> {
        let target = self
            .layout
            .pane_row_targets
            .get(self.global.selected_pane_row)?;
        self.pane_by_id(&target.pane_id)
    }

    /// Track this sidebar's work pane, even when it is not running an agent.
    pub fn find_focused_pane(&mut self) {
        if let Some((id, _)) = tmux::find_active_pane(&self.tmux_pane) {
            self.focus_state.focused_pane_id = Some(id);
        }
    }

    /// Start from the active title when visible. After a manual scroll, choose
    /// the first (Down) or last (Up) visible title instead of a saved row from
    /// another window. Metadata lines are not separate keyboard stops.
    fn initial_arrow_row(&self, down: bool) -> (usize, bool) {
        let scroll = &self.scrolls.panes;
        let lines = &self.layout.line_to_row;
        if lines.is_empty() {
            // A first key can arrive before the first frame has been laid out.
            return (self.global.selected_pane_row, true);
        }
        let mut edge = None;
        for (line, &row) in lines
            .iter()
            .enumerate()
            .skip(scroll.offset)
            .take(scroll.visible_height)
        {
            let Some(index) = row else { continue };
            if line > 0 && lines[line - 1] == row {
                continue;
            }
            let Some(target) = self.layout.pane_row_targets.get(index) else {
                continue;
            };
            if self.focus_state.focused_pane_id.as_ref() == Some(&target.pane_id) {
                return (index, true);
            }
            if edge.is_none() || !down {
                edge = Some(index);
            }
        }
        // A tiny viewport can contain only metadata or a group heading.
        let nearby = lines.iter().skip(scroll.offset).flatten().next().copied();
        (edge.or(nearby).unwrap_or(0), false)
    }

    /// Do not let Enter, spawn or remove act on a hidden cursor from another window.
    /// Without a visible work pane, show the proposed target before acting on it.
    pub(crate) fn prepare_pane_action(&mut self) -> bool {
        if self.focus_state.focus != Focus::Panes || self.layout.pane_row_targets.is_empty() {
            return false;
        }
        if self.focus_state.pane_cursor_visible() {
            return true;
        }
        let (index, _) = self.initial_arrow_row(true);
        let Some(target) = self.layout.pane_row_targets.get(index) else {
            return false;
        };
        let active = self.focus_state.focused_pane_id.as_ref() == Some(&target.pane_id);
        self.focus_state.begin_keyboard_navigation();
        self.select_keyboard_row(index);
        active
    }

    /// Move from a visible title, never into an invisible filter or bottom panel.
    /// With no bottom panel, wrap at both ends. Otherwise Down after the last
    /// title enters Activity/Git and Up returns to that title without skipping it.
    pub(crate) fn navigate_arrow(&mut self, down: bool) {
        let len = self.layout.pane_row_targets.len();
        let bottom = self.bottom_panel_height > 0;
        if len == 0 {
            self.focus_state.end_keyboard_navigation();
            if bottom && down {
                self.focus_state.focus = Focus::ActivityLog;
            }
            return;
        }
        let (row, advance) = if self.focus_state.keyboard_navigation {
            (self.global.selected_pane_row, true)
        } else {
            self.initial_arrow_row(down)
        };
        let row = row.min(len - 1);
        let returning = self.focus_state.focus == Focus::ActivityLog;
        self.focus_state.begin_keyboard_navigation();
        self.global.selected_pane_row = row;
        if returning || !advance {
            self.select_keyboard_row(row);
        } else if !self.move_pane_selection(if down { 1 } else { -1 }) {
            if bottom && down {
                self.focus_state.focus = Focus::ActivityLog;
            } else if bottom {
                self.select_keyboard_row(0);
            } else {
                self.select_keyboard_row(if down { 0 } else { len - 1 });
            }
        }
        self.global.queue_cursor_save();
    }

    /// Move agent selection. Returns true if moved, false if at boundary.
    pub fn move_pane_selection(&mut self, delta: isize) -> bool {
        if self.layout.pane_row_targets.is_empty() {
            return false;
        }
        let len = self.layout.pane_row_targets.len() as isize;
        let next = self.global.selected_pane_row as isize + delta;
        if next >= 0 && next < len {
            self.select_keyboard_row(next as usize);
            true
        } else {
            false
        }
    }

    /// In shared mode only explicit keyboard navigation may reveal a title.
    fn select_keyboard_row(&mut self, index: usize) {
        self.global.selected_pane_row = index;
        if self.global.sync_enabled
            && let Some(line) = self
                .layout
                .line_to_row
                .iter()
                .position(|row| *row == Some(index))
        {
            self.scrolls.panes.reveal_line(line);
        }
    }

    /// Jump to the selected agent without leaving a cursor in the source window.
    pub fn activate_selected_pane(&mut self) {
        if let Some(target_pane_id) = self
            .layout
            .pane_row_targets
            .get(self.global.selected_pane_row)
            .map(|target| target.pane_id.clone())
        {
            if !tmux::select_pane(&target_pane_id) {
                return;
            }
            // tmux caches the last frame of each window. Clear the keyboard
            // cursor now, and never paint a remote agent as the local work pane.
            self.focus_state.set_sidebar_focused(false);
            self.find_focused_pane();

            // Synchronized windows already follow the server's visibility hooks.
            // Don't block this repaint on a server-wide reconciliation per click.
            if self.global.sync_enabled {
                return;
            }

            // The jump may land on a window that has no sidebar of its own
            // (e.g. with @sidebar_auto_create off). Summon one there so the
            // sidebar "follows" the jump instead of disappearing. create-only
            // is a no-op when that window already has a sidebar.
            let window_id = tmux::display_message(&target_pane_id, "#{window_id}");
            if !window_id.is_empty() {
                let pane_path = tmux::display_message(&target_pane_id, "#{pane_current_path}");
                let pane_path = if pane_path.is_empty() {
                    "~".to_string()
                } else {
                    pane_path
                };
                crate::cli::toggle::cmd_toggle(&[
                    "--create-only".to_string(),
                    window_id,
                    pane_path,
                ]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_default_is_panes() {
        assert_eq!(Focus::default(), Focus::Panes);
    }

    #[test]
    fn focus_state_new_has_expected_initial_values() {
        let state = FocusState::new();
        assert!(!state.sidebar_focused);
        assert_eq!(state.focus, Focus::Panes);
        assert!(state.focused_pane_id.is_none());
        assert!(state.prev_focused_pane_id.is_none());
    }

    #[test]
    fn focus_state_default_delegates_to_new() {
        let state = FocusState::default();
        assert!(!state.sidebar_focused);
        assert_eq!(state.focus, Focus::Panes);
        assert!(state.focused_pane_id.is_none());
        assert!(state.prev_focused_pane_id.is_none());
    }

    // ─── AppState focus accessors ────────────────────────────────────

    use crate::group::{PaneGitInfo, RepoGroup};
    use crate::state::layout::RowTarget;
    use crate::tmux::{AgentType, PaneInfo, PaneStatus, PermissionMode, WorktreeMetadata};

    fn test_pane(id: &str) -> PaneInfo {
        PaneInfo {
            pane_id: id.into(),
            pane_active: false,
            status: PaneStatus::Running,
            attention: false,
            agent: AgentType::Claude,
            path: "/tmp".into(),
            current_command: String::new(),
            prompt: String::new(),
            prompt_is_response: false,
            started_at: None,
            wait_reason: String::new(),
            permission_mode: PermissionMode::Default,
            subagents: vec![],
            pane_pid: None,
            worktree: WorktreeMetadata::default(),
            session_id: None,
            session_name: String::new(),
            sidebar_spawned: false,
            bg_shell_cmd: None,
        }
    }

    #[test]
    fn pane_by_id_searches_all_groups() {
        let mut state = AppState::new("%99".into());
        state.repo_groups = vec![
            RepoGroup {
                name: "alpha".into(),
                has_focus: true,
                panes: vec![(test_pane("%1"), PaneGitInfo::default())],
            },
            RepoGroup {
                name: "beta".into(),
                has_focus: false,
                panes: vec![(test_pane("%42"), PaneGitInfo::default())],
            },
        ];

        assert!(state.pane_by_id("%1").is_some());
        assert!(state.pane_by_id("%42").is_some());
        assert!(state.pane_by_id("%does-not-exist").is_none());
    }

    #[test]
    fn selected_pane_tracks_pane_row_targets() {
        let mut state = AppState::new("%99".into());
        state.repo_groups = vec![RepoGroup {
            name: "alpha".into(),
            has_focus: true,
            panes: vec![
                (test_pane("%1"), PaneGitInfo::default()),
                (test_pane("%2"), PaneGitInfo::default()),
            ],
        }];
        state.layout.pane_row_targets = vec![
            RowTarget {
                pane_id: "%1".into(),
            },
            RowTarget {
                pane_id: "%2".into(),
            },
        ];

        state.global.selected_pane_row = 0;
        assert_eq!(
            state.selected_pane().map(|p| p.pane_id.as_str()),
            Some("%1")
        );
        state.global.selected_pane_row = 1;
        assert_eq!(
            state.selected_pane().map(|p| p.pane_id.as_str()),
            Some("%2")
        );
        // Out-of-range cursor → None (not a panic).
        state.global.selected_pane_row = 99;
        assert!(state.selected_pane().is_none());
    }

    #[test]
    fn move_pane_selection_stays_within_bounds() {
        let mut state = AppState::new("%99".into());
        state.layout.pane_row_targets = vec![
            RowTarget {
                pane_id: "%1".into(),
            },
            RowTarget {
                pane_id: "%2".into(),
            },
        ];
        state.global.selected_pane_row = 0;
        assert!(!state.move_pane_selection(-1));
        assert!(state.move_pane_selection(1));
        assert_eq!(state.global.selected_pane_row, 1);
        assert!(!state.move_pane_selection(5));
    }
}
