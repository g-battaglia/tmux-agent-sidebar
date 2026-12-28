use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};

use super::ctx::RowCtx;
use crate::tmux::PaneStatus;
use crate::ui::text::{display_width, truncate_to_width, wait_reason_label};

pub(super) fn task_progress_row(
    task_progress: Option<&crate::activity::TaskProgress>,
    ctx: &RowCtx,
) -> Option<Line<'static>> {
    use crate::activity::TaskStatus;
    let progress = task_progress?;
    if progress.is_empty() {
        return None;
    }

    let mut icons = String::with_capacity(progress.tasks.len() * 3);
    for (_, status) in &progress.tasks {
        let ch = match status {
            TaskStatus::Completed => "✔",
            TaskStatus::InProgress => "◼",
            TaskStatus::Pending => "◻",
        };
        icons.push_str(ch);
    }
    let summary = format!(
        "  {} {}/{}",
        icons,
        progress.completed_count(),
        progress.total()
    );
    let summary_dw = display_width(&summary);
    let task_color = ctx.theme.task_progress;
    Some(ctx.row_line(
        vec![Span::styled(
            summary,
            ctx.apply_bg(Style::default().fg(task_color)),
        )],
        summary_dw,
    ))
}

pub(super) fn subagent_rows(subagents: &[String], ctx: &RowCtx) -> Vec<Line<'static>> {
    if subagents.is_empty() {
        return Vec::new();
    }
    let theme = ctx.theme;
    let subagent_color = theme.subagent;
    let tree_color = theme.text_muted;
    let last_idx = subagents.len() - 1;
    let mut out = Vec::with_capacity(subagents.len());
    for (i, sa) in subagents.iter().enumerate() {
        let connector = if i == last_idx { "└ " } else { "├ " };
        let numbered = if sa.contains('#') {
            sa.clone()
        } else {
            format!("{} #{}", sa, i + 1)
        };
        let prefix = format!("  {}", connector);
        let prefix_dw = display_width(&prefix);
        let max_sa_w = ctx.inner_width.saturating_sub(prefix_dw);
        let truncated_sa = truncate_to_width(&numbered, max_sa_w);
        let text_dw = prefix_dw + display_width(&truncated_sa);
        out.push(ctx.row_line(
            vec![
                Span::styled(prefix, ctx.apply_bg(Style::default().fg(tree_color))),
                Span::styled(
                    truncated_sa,
                    ctx.apply_bg(Style::default().fg(subagent_color)),
                ),
            ],
            text_dw,
        ));
    }
    out
}

pub(super) fn wait_reason_row(
    wait_reason: &str,
    status: &PaneStatus,
    ctx: &RowCtx,
) -> Option<Line<'static>> {
    if wait_reason.is_empty() {
        return None;
    }
    let reason = wait_reason_label(wait_reason);
    let text = format!("  {}", reason);
    let text_dw = display_width(&text);
    let reason_color = if matches!(status, PaneStatus::Error) {
        ctx.theme.status_error
    } else {
        ctx.theme.wait_reason
    };
    Some(ctx.row_line(
        vec![Span::styled(
            text,
            ctx.apply_bg(Style::default().fg(reason_color)),
        )],
        text_dw,
    ))
}

pub(super) fn background_hint_row(ctx: &RowCtx, cmd: &str) -> Line<'static> {
    const PREFIX: &str = "  $ ";
    let room = ctx.inner_width.saturating_sub(display_width(PREFIX));
    let shown = truncate_to_width(cmd.trim(), room);
    let text = format!("{PREFIX}{shown}");
    let text_dw = display_width(&text);
    ctx.row_line(
        vec![Span::styled(
            text,
            ctx.apply_bg(Style::default().fg(ctx.theme.status_running)),
        )],
        text_dw,
    )
}

/// Remove paired Markdown emphasis without stripping literal operators or glob patterns.
fn plain_preview(text: &str) -> String {
    let mut plain = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("**") {
        plain.push_str(before);
        if let Some((bold, tail)) = after.split_once("**")
            && !bold.is_empty()
            && !bold.starts_with(char::is_whitespace)
            && !bold.ends_with(char::is_whitespace)
            && !bold.starts_with('/')
        {
            plain.push_str(bold);
            rest = tail;
        } else {
            plain.push_str("**");
            rest = after;
        }
    }
    plain.push_str(rest);
    plain.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Fit one preview in terminal cells, breaking only an oversized first word.
fn preview_text(text: &str, width: usize) -> String {
    let plain = plain_preview(text);
    if display_width(&plain) <= width {
        return plain;
    }
    let mut used = 0;
    let mut end = 0;
    for word in plain.split_whitespace() {
        let gap = usize::from(end > 0);
        used += gap + display_width(word);
        if used >= width {
            break; // Reserve one cell for the ellipsis.
        }
        end += gap + word.len();
    }
    if end == 0 {
        // Also covers unspaced scripts, e.g. Japanese, and very narrow panes.
        return truncate_to_width(&plain, width);
    }
    format!("{}…", &plain[..end])
}

/// Keep prompts and replies to one line so a long reply cannot move later agents.
pub(super) fn prompt_row(pane: &crate::tmux::PaneInfo, ctx: &RowCtx) -> Option<Line<'static>> {
    let preview = preview_text(&pane.prompt, ctx.inner_width.saturating_sub(2));
    if preview.is_empty() {
        return None;
    }
    let text_color = if ctx.active {
        ctx.theme.text_active
    } else {
        ctx.theme.text_inactive
    };
    // Distinguish a reply from the active agent's right-pointing cursor.
    let prefix = if pane.prompt_is_response {
        Span::styled(
            "↳ ",
            Style::default()
                .fg(ctx.theme.response_arrow)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::raw("  ")
    };
    let width = 2 + display_width(&preview);
    let text = Span::styled(preview, ctx.apply_bg(Style::default().fg(text_color)));
    Some(ctx.row_line(vec![prefix, text], width))
}

pub(super) fn idle_hint_row(ctx: &RowCtx) -> Line<'static> {
    let text = "  Waiting for prompt…";
    let text_dw = display_width(text);
    let idle_color = if ctx.active {
        ctx.theme.text_active
    } else {
        ctx.theme.text_inactive
    };
    ctx.row_line(
        vec![Span::styled(
            text.to_string(),
            ctx.apply_bg(Style::default().fg(idle_color)),
        )],
        text_dw,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The 37-column sidebar reserves four cells for the marker and reply indent.
    #[test]
    fn previews_italian_replies_without_broken_words() {
        let text = "Il problema residuo nel progetto è risolto. **Tutti i test** sono superati.";
        assert_eq!(preview_text(text, 33), "Il problema residuo nel progetto…");
        assert_eq!(
            preview_text("  **Già fatto**\n\tcon cura ", 18),
            "Già fatto con cura"
        );
        assert_eq!(preview_text("**Già fatto** con cura", 12), "Già fatto…");
    }

    /// Preserve literal syntax in prompts rather than interpreting it as emphasis.
    #[test]
    fn previews_keep_globs_and_operators() {
        for text in ["src/**/*.rs", "2 ** 3 ** 4", "**/*.py **/*.rs", "a < b"] {
            assert_eq!(preview_text(text, 33), text);
        }
    }

    /// Paths and unspaced text must still fit, even in a one-cell preview.
    #[test]
    fn previews_respect_terminal_cell_width() {
        for (width, expected) in [(0, ""), (1, "…"), (5, "東京…"), (6, "東京都")] {
            assert_eq!(preview_text("東京都", width), expected);
        }
        assert_eq!(preview_text("/long/path/item", 7), "/long/…");
        assert_eq!(preview_text("a b c", 4), "a b…");
        assert_eq!(preview_text("a b c", 5), "a b c");
    }
}
