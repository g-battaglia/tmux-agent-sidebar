use std::io;
use std::sync::atomic::{AtomicBool, Ordering};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::{Terminal, backend::CrosstermBackend};

use crate::state::{AppState, BottomTab, Focus};
use crate::worktree::RemoveMode;

/// Dispatch a single crossterm [`Event`] into the [`AppState`], returning
/// `true` when a redraw should be scheduled.
///
/// The terminal handle is only borrowed to query its size for mouse
/// coordinate conversion; it is never written to from here.
pub(super) fn handle_event(
    ev: Event,
    state: &mut AppState,
    git_tab_active: &AtomicBool,
    terminal: &Terminal<CrosstermBackend<io::Stdout>>,
) -> bool {
    match ev {
        Event::Key(key) => handle_key_event(key, state, git_tab_active),
        // tmux can switch away and back between two periodic focus polls.
        Event::FocusLost | Event::FocusGained => {
            state
                .focus_state
                .set_sidebar_focused(ev == Event::FocusGained);
            true
        }
        // Don't wait for an animation tick to repaint an idle, resized pane.
        Event::Resize(..) => true,
        Event::Mouse(mouse) => {
            let term_height = terminal.size().map(|s| s.height).unwrap_or(0);
            let bottom_h = state.bottom_panel_height;
            let bottom_start = term_height.saturating_sub(bottom_h);
            let bottom = mouse.row >= bottom_start;
            match mouse.kind {
                MouseEventKind::Down(MouseButton::Left) => {
                    state.focus_state.set_sidebar_focused(true);
                    state.focus_state.focus_pointer_panel(bottom);
                    if !bottom {
                        state.handle_mouse_click(mouse.row, mouse.column);
                    } else if mouse.row == bottom_start {
                        state.handle_bottom_tab_click(mouse.column);
                        // Keep the background git poller in sync immediately — the
                        // keyboard `BackTab` path does the same update. Without this,
                        // clicking into Git Status leaves polling disabled until the
                        // next refresh tick and the tab renders stale data.
                        git_tab_active.store(state.git_poll_enabled(), Ordering::Relaxed);
                    }
                }
                MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                    state.focus_state.focus_pointer_panel(bottom);
                    let delta = if mouse.kind == MouseEventKind::ScrollDown {
                        3
                    } else {
                        -3
                    };
                    state.handle_mouse_scroll(mouse.row, term_height, bottom_h, delta);
                }
                // Mouse motion and button release don't change the sidebar.
                _ => return false,
            }
            true
        }
        _ => false,
    }
}

/// Dispatch a single [`KeyEvent`]. Split out from [`handle_event`] so that
/// unit tests can drive the keyboard path without constructing a real
/// terminal handle (the [`Terminal`] argument is only needed for mouse
/// coordinate conversion).
pub(super) fn handle_key_event(
    key: KeyEvent,
    state: &mut AppState,
    git_tab_active: &AtomicBool,
) -> bool {
    if state.is_notices_popup_open() {
        if key.code == KeyCode::Esc {
            state.close_notices_popup();
        }
        return true;
    }
    if state.is_spawn_input_open() {
        match key.code {
            KeyCode::Esc => state.close_spawn_input(),
            KeyCode::Enter => state.confirm_spawn_input(),
            KeyCode::Tab | KeyCode::Down => state.spawn_input_next_field(),
            KeyCode::BackTab | KeyCode::Up => state.spawn_input_prev_field(),
            KeyCode::Left => state.spawn_input_cycle(-1),
            KeyCode::Right => state.spawn_input_cycle(1),
            KeyCode::Backspace => state.spawn_input_pop_char(),
            KeyCode::Char(c) => state.spawn_input_push_char(c),
            _ => {}
        }
        return true;
    }
    if state.is_remove_confirm_open() {
        match key.code {
            KeyCode::Esc | KeyCode::Char('n') => state.close_remove_confirm(),
            KeyCode::Char('c') => state.confirm_remove(RemoveMode::WindowOnly),
            KeyCode::Enter | KeyCode::Char('y') => {
                state.confirm_remove(RemoveMode::WindowAndWorktree)
            }
            _ => {}
        }
        return true;
    }
    if state.is_repo_popup_open() {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => state.close_repo_popup(),
            KeyCode::Char('j') | KeyCode::Down => repo_popup_nav_down(state),
            KeyCode::Char('n') if ctrl => repo_popup_nav_down(state),
            KeyCode::Char('k') | KeyCode::Up => repo_popup_nav_up(state),
            KeyCode::Char('p') if ctrl => repo_popup_nav_up(state),
            KeyCode::Enter => state.confirm_repo_popup(),
            _ => {}
        }
        return true;
    }
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Esc => state.focus_state.end_keyboard_navigation(),
        KeyCode::Char(' ') => state.toggle_panel_focus(),
        KeyCode::Char('j') | KeyCode::Down => navigate_vertical(state, true),
        KeyCode::Char('n') if ctrl => navigate_vertical(state, true),
        KeyCode::Char('k') | KeyCode::Up => navigate_vertical(state, false),
        KeyCode::Char('p') if ctrl => navigate_vertical(state, false),
        // Both directions belong to the focused panel. With only two bottom
        // tabs, going backwards and forwards amounts to the same toggle.
        KeyCode::Tab | KeyCode::BackTab if state.focus_state.focus == Focus::ActivityLog => {
            switch_bottom_tab(state, git_tab_active);
        }
        KeyCode::Tab | KeyCode::BackTab => {
            state.focus_state.end_keyboard_navigation();
            state.global.status_filter =
                if key.code == KeyCode::BackTab || key.modifiers.contains(KeyModifiers::SHIFT) {
                    state.global.status_filter.prev()
                } else {
                    state.global.status_filter.next()
                };
            state.global.save_filter();
            state.rebuild_row_targets();
        }
        KeyCode::Char('r') if state.focus_state.focus != Focus::ActivityLog => {
            state.toggle_repo_popup()
        }
        KeyCode::Char('n') if state.prepare_pane_action() => {
            state.open_spawn_input_from_selection()
        }
        KeyCode::Char('x') if state.prepare_pane_action() => state.open_remove_confirm(),
        KeyCode::Enter if state.prepare_pane_action() => state.activate_selected_pane(),
        KeyCode::Left | KeyCode::Right | KeyCode::Char('h' | 'l') => return false,
        _ => {}
    }
    true
}

/// Both tab shortcuts update the Git worker immediately, without waiting for a poll.
fn switch_bottom_tab(state: &mut AppState, git_tab_active: &AtomicBool) {
    state.next_bottom_tab();
    git_tab_active.store(state.git_poll_enabled(), Ordering::Relaxed);
}

/// Scroll the focused bottom panel, returning to the list at its top edge.
fn navigate_vertical(state: &mut AppState, down: bool) {
    if state.focus_state.focus == Focus::ActivityLog {
        let at_top = match state.bottom_tab {
            BottomTab::Activity => state.activity.scroll.offset == 0,
            BottomTab::GitStatus => state.scrolls.git.offset == 0,
        };
        if down || !at_top {
            state.scroll_bottom(if down { 1 } else { -1 });
            return;
        }
    }
    state.navigate_arrow(down);
}

fn repo_popup_nav_down(state: &mut AppState) {
    let count = state.repo_names().len();
    let current = state.repo_popup_selected();
    if current + 1 < count {
        state.set_repo_popup_selected(current + 1);
    }
}

fn repo_popup_nav_up(state: &mut AppState) {
    let current = state.repo_popup_selected();
    if current > 0 {
        state.set_repo_popup_selected(current - 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::group::RepoGroup;
    use crate::state::RowTarget;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ctrl_key(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    /// Build an AppState with three navigable pane rows and Panes focus,
    /// which is the precondition the navigation arms operate against.
    fn state_with_three_panes() -> AppState {
        let mut state = AppState::new("%99".into());
        state.layout.pane_row_targets = vec![
            RowTarget {
                pane_id: "%1".into(),
            },
            RowTarget {
                pane_id: "%2".into(),
            },
            RowTarget {
                pane_id: "%3".into(),
            },
        ];
        state.global.selected_pane_row = 0;
        state.focus_state.focus = Focus::Panes;
        state
    }

    fn state_with_repo_popup_open() -> AppState {
        let mut state = AppState::new("%99".into());
        // toggle_repo_popup uses repo_names(), which always includes the
        // "All" sentinel — pad with two named groups so the selection has
        // somewhere to move.
        state.repo_groups = vec![
            RepoGroup {
                name: "repo-a".into(),
                has_focus: false,
                panes: vec![],
            },
            RepoGroup {
                name: "repo-b".into(),
                has_focus: false,
                panes: vec![],
            },
        ];
        state.toggle_repo_popup();
        state.set_repo_popup_selected(0);
        state
    }

    /// A focus notification is not keyboard input, and a saved row is not a selection.
    #[test]
    fn passive_focus_does_not_restore_a_stale_selection() {
        let mut state = state_with_three_panes();
        state.global.selected_pane_row = 2;
        state.layout.line_to_row = vec![None, Some(0), Some(1), Some(2)];
        state.scrolls.panes.visible_height = 4;
        state.focus_state.focused_pane_id = Some("%1".into());
        state.focus_state.set_sidebar_focused(true);
        assert!(!state.focus_state.pane_cursor_visible());
        state.navigate_arrow(true);
        assert_eq!(state.global.selected_pane_row, 1);
        assert!(state.focus_state.pane_cursor_visible());
        state.focus_state.set_sidebar_focused(false);
        state.focus_state.set_sidebar_focused(true);
        assert!(!state.focus_state.pane_cursor_visible());
        assert!(state.prepare_pane_action());
        assert_eq!(state.global.selected_pane_row, 0);
    }

    /// Horizontal shortcuts must not change either panel or cancel the preview.
    #[test]
    fn horizontal_keys_leave_filters_and_selection_alone() {
        let mut state = state_with_three_panes();
        state.focus_state.begin_keyboard_navigation();
        let flag = AtomicBool::new(false);
        let filter = state.global.status_filter;
        let tab = state.bottom_tab.clone();
        for code in [
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::Char('h'),
            KeyCode::Char('l'),
        ] {
            assert!(!handle_key_event(key(code), &mut state, &flag));
            assert_eq!(state.global.status_filter, filter);
            assert_eq!(state.bottom_tab, tab);
            assert!(state.focus_state.pane_cursor_visible());
        }
    }

    /// The first and last threads remain reachable even with a scrollable Git panel.
    #[test]
    fn arrows_wrap_without_transferring_focus() {
        let mut state = state_with_three_panes();
        state.bottom_panel_height = 14;
        state.bottom_tab = BottomTab::GitStatus;
        state.scrolls.git.total_lines = 50;
        state.scrolls.git.offset = 7;
        state.layout.line_to_row = vec![None, Some(0), Some(0), Some(1), Some(2)];
        state.scrolls.panes.visible_height = 5;
        state.focus_state.focused_pane_id = Some("%3".into());
        let flag = AtomicBool::new(false);
        for (code, expected) in [(KeyCode::Down, 0), (KeyCode::Up, 2), (KeyCode::Up, 1)] {
            handle_key_event(key(code), &mut state, &flag);
            assert!(state.focus_state.pane_cursor_visible());
            assert!(state.prepare_pane_action());
            assert_eq!(state.global.selected_pane_row, expected);
            assert_eq!(state.scrolls.git.offset, 7);
        }
        handle_key_event(key(KeyCode::Char(' ')), &mut state, &flag);
        assert!(!state.prepare_pane_action());
        handle_key_event(key(KeyCode::Char(' ')), &mut state, &flag);
        assert!(state.prepare_pane_action());
        assert_eq!(state.global.selected_pane_row, 1);
    }

    /// Switching tabs below must not alter agent filters or steal panel focus.
    #[test]
    fn bottom_tab_preserves_filter_and_returns_to_last_agent() {
        let mut state = state_with_three_panes();
        state.bottom_panel_height = 8;
        state.global.selected_pane_row = 2;
        let flag = AtomicBool::new(false);
        let filter = state.global.status_filter;
        let tab = state.bottom_tab.clone();
        handle_key_event(key(KeyCode::Char(' ')), &mut state, &flag);
        assert_eq!(state.focus_state.focus, Focus::ActivityLog);
        handle_key_event(key(KeyCode::Tab), &mut state, &flag);
        assert_ne!(state.bottom_tab, tab);
        handle_key_event(key(KeyCode::BackTab), &mut state, &flag);
        assert_eq!(state.bottom_tab, tab);
        assert_eq!(state.global.status_filter, filter);
        assert_eq!(state.focus_state.focus, Focus::ActivityLog);
        handle_key_event(key(KeyCode::Up), &mut state, &flag);
        assert!(state.focus_state.pane_cursor_visible());
        assert_eq!(state.global.selected_pane_row, 2);
    }

    #[test]
    fn ctrl_n_moves_pane_selection_down() {
        let mut state = state_with_three_panes();
        let flag = AtomicBool::new(false);
        handle_key_event(ctrl_key('n'), &mut state, &flag);
        assert_eq!(state.global.selected_pane_row, 1);
        handle_key_event(ctrl_key('n'), &mut state, &flag);
        assert_eq!(state.global.selected_pane_row, 2);
    }

    #[test]
    fn ctrl_p_moves_pane_selection_up() {
        let mut state = state_with_three_panes();
        state.global.selected_pane_row = 2;
        let flag = AtomicBool::new(false);
        handle_key_event(ctrl_key('p'), &mut state, &flag);
        assert_eq!(state.global.selected_pane_row, 1);
        handle_key_event(ctrl_key('p'), &mut state, &flag);
        assert_eq!(state.global.selected_pane_row, 0);
    }

    #[test]
    fn bare_j_and_k_still_navigate_panes() {
        let mut state = state_with_three_panes();
        let flag = AtomicBool::new(false);
        handle_key_event(key(KeyCode::Char('j')), &mut state, &flag);
        assert_eq!(state.global.selected_pane_row, 1);
        handle_key_event(key(KeyCode::Char('k')), &mut state, &flag);
        assert_eq!(state.global.selected_pane_row, 0);
    }

    #[test]
    fn bare_n_does_not_move_selection() {
        // The bare `n` arm is wired to the spawn input flow, not navigation.
        // We don't assert the popup opens (that requires repo_groups +
        // git metadata, exercised elsewhere) — only that it does NOT
        // shadow the Ctrl-N navigation arm.
        let mut state = state_with_three_panes();
        let flag = AtomicBool::new(false);
        handle_key_event(key(KeyCode::Char('n')), &mut state, &flag);
        assert_eq!(state.global.selected_pane_row, 0);
    }

    #[test]
    fn bare_p_is_unbound_in_panes_focus() {
        let mut state = state_with_three_panes();
        state.global.selected_pane_row = 1;
        let flag = AtomicBool::new(false);
        handle_key_event(key(KeyCode::Char('p')), &mut state, &flag);
        assert_eq!(state.global.selected_pane_row, 1);
    }

    #[test]
    fn ctrl_n_navigates_repo_popup_down() {
        let mut state = state_with_repo_popup_open();
        let flag = AtomicBool::new(false);
        handle_key_event(ctrl_key('n'), &mut state, &flag);
        assert_eq!(state.repo_popup_selected(), 1);
        handle_key_event(ctrl_key('n'), &mut state, &flag);
        assert_eq!(state.repo_popup_selected(), 2);
        // Past the last entry the popup nav helper is a no-op.
        handle_key_event(ctrl_key('n'), &mut state, &flag);
        assert_eq!(state.repo_popup_selected(), 2);
    }

    #[test]
    fn ctrl_p_navigates_repo_popup_up() {
        let mut state = state_with_repo_popup_open();
        state.set_repo_popup_selected(2);
        let flag = AtomicBool::new(false);
        handle_key_event(ctrl_key('p'), &mut state, &flag);
        assert_eq!(state.repo_popup_selected(), 1);
        handle_key_event(ctrl_key('p'), &mut state, &flag);
        assert_eq!(state.repo_popup_selected(), 0);
        // Below 0 the popup nav helper is a no-op.
        handle_key_event(ctrl_key('p'), &mut state, &flag);
        assert_eq!(state.repo_popup_selected(), 0);
    }
}
