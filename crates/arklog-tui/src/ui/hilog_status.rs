use ratatui::{
    layout::{Constraint, Layout, Rect},
    widgets::Paragraph,
    Frame,
};

use crate::{theme, AppView, WindowDecorations};

pub(super) fn render_hilog_status(
    frame: &mut Frame,
    area: Rect,
    view: &AppView<'_>,
    decorations: &WindowDecorations,
) {
    let compact = area.width < theme::NARROW_CONTROLS_BREAKPOINT;
    let (scroll_width, count_width) = if compact {
        (
            theme::COMPACT_HILOG_SCROLL_STATUS_WIDTH,
            theme::COMPACT_HILOG_COUNT_WIDTH,
        )
    } else {
        (theme::HILOG_SCROLL_STATUS_WIDTH, theme::HILOG_COUNT_WIDTH)
    };
    let [scroll, wrap, activity, visible, find] = Layout::horizontal([
        Constraint::Length(scroll_width),
        Constraint::Length(theme::HILOG_WRAP_STATUS_WIDTH),
        Constraint::Fill(1),
        Constraint::Length(count_width),
        Constraint::Length(theme::HILOG_FIND_STATUS_WIDTH),
    ])
    .areas(theme::panel_top_border(area));

    let scroll_label = match (view.following_latest, compact) {
        (true, _) => "FOLLOWING LATEST",
        (false, true) => "SCROLL PAUSED",
        (false, false) => "SCROLL PAUSED · Ctrl+G TO LATEST",
    };
    render_label(frame, scroll, scroll_label);
    if view.soft_wrap {
        render_label(frame, wrap, "WRAP ON");
    }
    render_activity(frame, activity, decorations);

    let visible_text = visible_label(view.visible_count, view.raw_count, visible.width);
    let visible_text = theme::panel_title(theme::padded_panel_label(&visible_text)).right_aligned();
    frame.render_widget(Paragraph::new(visible_text), visible);

    let (position, matches) = view.find_status;
    let exact = format!("FIND {position}/{matches}");
    let find_label = if fits_label(&exact, find.width) {
        exact
    } else {
        format!(
            "FIND {}/{}",
            compact_count(position),
            compact_count(matches)
        )
    };
    render_label(frame, find, &find_label);
}

fn render_label(frame: &mut Frame, area: Rect, label: &str) {
    let line = if fits_label(label, area.width) {
        theme::panel_title(theme::padded_panel_label(label))
    } else {
        theme::panel_title(label)
    };
    frame.render_widget(Paragraph::new(line), area);
}

fn render_activity(frame: &mut Frame, area: Rect, decorations: &WindowDecorations) {
    let decoration = if decorations.deferred {
        Some("DEFERRED")
    } else if decorations.pending {
        Some("DECORATING")
    } else {
        None
    };
    if area.width >= theme::HILOG_INDEXING_WIDTH + theme::HILOG_DECORATION_WIDTH {
        let [indexing, decoration_slot] = Layout::horizontal([
            Constraint::Length(theme::HILOG_INDEXING_WIDTH),
            Constraint::Fill(1),
        ])
        .areas(area);
        if decorations.indexing {
            render_label(frame, indexing, "INDEXING");
        }
        if let Some(label) = decoration {
            render_label(frame, decoration_slot, label);
        }
    } else if decorations.indexing {
        render_label(frame, area, "INDEXING");
    } else if let Some(label) = decoration {
        let label = if label == "DECORATING" && !fits_label(label, area.width) {
            "STYLING"
        } else {
            label
        };
        render_label(frame, area, label);
    }
}

fn visible_label(visible: u64, raw: u64, width: u16) -> String {
    let spaced = format!("{visible} / {raw} VISIBLE");
    if fits_label(&spaced, width) {
        return spaced;
    }
    let exact = format!("{visible}/{raw} VISIBLE");
    if fits_label(&exact, width) {
        return exact;
    }
    format!("{}/{} VISIBLE", compact_count(visible), compact_count(raw))
}

fn fits_label(label: &str, width: u16) -> bool {
    theme::padded_panel_label_width(label) <= usize::from(width)
}

fn compact_count(mut count: u64) -> String {
    let mut suffix = "";
    for unit in ["K", "M", "G", "T", "P", "E"] {
        if count < 1000 {
            break;
        }
        count /= 1000;
        suffix = unit;
    }
    format!("{count}{suffix}")
}
