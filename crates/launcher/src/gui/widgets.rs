//! Drawing helpers shared by the panes: list rows with columns and
//! drag-and-drop, and the run log.

use eframe::egui;
use egui::{Align2, Color32, FontId, Rect, Response, Sense, Stroke, Ui, vec2};

use super::model::{drop_moves, drop_slot};
use crate::launch::{RunLog, Stream};

/// Height of a list row.
pub const ROW_H: f32 = 22.0;

/// Splits `rect` into columns of the given widths; one width of `0.0`
/// takes what the others leave.
pub fn columns(rect: Rect, widths: &[f32]) -> Vec<Rect> {
    let fixed: f32 = widths.iter().sum();
    let fill = (rect.width() - fixed).max(0.0);
    let mut x = rect.left();
    widths
        .iter()
        .map(|&w| {
            let w = if w == 0.0 { fill } else { w };
            let r = Rect::from_min_max(egui::pos2(x, rect.top()), egui::pos2(x + w, rect.bottom()));
            x += w;
            r
        })
        .collect()
}

/// Paints `text` in a cell, clipped to it.
pub fn cell(ui: &Ui, rect: Rect, text: &str, color: Color32, right: bool) {
    let inner = rect.shrink2(vec2(4.0, 0.0));
    let (pos, align) = if right {
        (inner.right_center(), Align2::RIGHT_CENTER)
    } else {
        (inner.left_center(), Align2::LEFT_CENTER)
    };
    ui.painter()
        .with_clip_rect(inner.intersect(ui.clip_rect()))
        .text(pos, align, text, FontId::proportional(14.0), color);
}

/// Paints a header row with these column titles.
pub fn header(ui: &mut Ui, widths: &[f32], titles: &[&str]) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
    let color = ui.visuals().strong_text_color();
    for (r, t) in columns(rect, widths).into_iter().zip(titles) {
        cell(ui, r, t, color, false);
    }
    ui.painter().hline(
        rect.x_range(),
        rect.bottom(),
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
}

/// What happened to a list row.
pub struct Row {
    /// The row's area.
    pub rect: Rect,
    /// Its response (click, context menu).
    pub response: Response,
    /// A row dragged from this index was dropped in this gap.
    pub dropped: Option<(usize, usize)>,
}

/// Allocates list row `index` (named `label` for accessibility), paints its background (selected, hovered,
/// striped, or `tint`), and handles drag-and-drop of rows carrying
/// payload `P`: `payload` makes this row draggable, and a `P` dropped on
/// it is reported with the gap it landed in (`index_of` reads the row
/// index a payload carries).
pub fn row<P: Send + Sync + 'static>(
    ui: &mut Ui,
    label: &str,
    index: usize,
    selected: bool,
    tint: Option<Color32>,
    payload: Option<P>,
    index_of: impl Fn(&P) -> usize,
) -> Row {
    let sense = if payload.is_some() {
        Sense::click_and_drag()
    } else {
        Sense::click()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), sense);
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, label));
    let v = ui.visuals();
    let bg = if selected {
        Some(v.selection.bg_fill)
    } else if let Some(t) = tint {
        Some(t)
    } else if response.hovered() {
        Some(v.widgets.hovered.weak_bg_fill)
    } else if index % 2 == 1 {
        Some(v.faint_bg_color)
    } else {
        None
    };
    if let Some(bg) = bg {
        ui.painter().rect_filled(rect, 0.0, bg);
    }
    if let Some(p) = payload {
        response.dnd_set_drag_payload(p);
    }
    let mut dropped = None;
    if let Some(p) = response.dnd_hover_payload::<P>() {
        let from = index_of(&p);
        let lower = ui
            .ctx()
            .pointer_interact_pos()
            .is_some_and(|pos| pos.y > rect.center().y);
        let slot = drop_slot(index, lower);
        if drop_moves(from, slot) {
            let y = if lower { rect.bottom() } else { rect.top() };
            ui.painter().hline(
                rect.x_range(),
                y,
                Stroke::new(2.0, ui.visuals().selection.stroke.color),
            );
        }
        if response.dnd_release_payload::<P>().is_some() && drop_moves(from, slot) {
            dropped = Some((from, slot));
        }
    }
    Row {
        rect,
        response,
        dropped,
    }
}

/// How a log line reads: an error, a warning, or neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// `ERROR`/`FATAL` as a word, a line starting `error:`, or a panic.
    Error,
    /// `WARN`/`WARNING` as a word, or a line starting `warning:`.
    Warning,
    /// Anything else.
    Plain,
}

/// Classifies a log line the way loggers mark them: an upper-case level
/// word (`[... ERROR target]`), a line starting `error:` or `warning:`, or a
/// Rust panic. Prose such as "0 errors" is plain.
pub fn severity(text: &str) -> Severity {
    let t = text.trim_start();
    let lower = t.to_ascii_lowercase();
    let word = |w: &str| {
        t.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|x| x == w)
    };
    let starts =
        |p: &str| lower.starts_with(&format!("{p}:")) || lower.starts_with(&format!("{p}["));
    if word("ERROR") || word("FATAL") || starts("error") || t.contains("panicked at") {
        Severity::Error
    } else if word("WARN") || word("WARNING") || starts("warning") {
        Severity::Warning
    } else {
        Severity::Plain
    }
}

/// A text color for a log line: errors and warnings stand out, the
/// launcher's own lines are muted.
pub fn log_color(ui: &Ui, stream: Stream, text: &str) -> Color32 {
    let v = ui.visuals();
    if stream == Stream::Launcher {
        return v.hyperlink_color;
    }
    match severity(text) {
        Severity::Error => v.error_fg_color,
        Severity::Warning => v.warn_fg_color,
        Severity::Plain => v.text_color(),
    }
}

/// The lines of a run log, newest at the bottom, following new output
/// while scrolled to the end.
pub fn log_lines(ui: &mut Ui, log: &RunLog) {
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let h = ui.fonts_mut(|f| f.row_height(&font));
    let lines = log.lines();
    egui::ScrollArea::both()
        .id_salt("run-log")
        .stick_to_bottom(true)
        .auto_shrink([false, false])
        .show_rows(ui, h, lines.len(), |ui, range| {
            for i in range {
                let l = &lines[i];
                let color = log_color(ui, l.stream, &l.text);
                ui.add(
                    egui::Label::new(egui::RichText::new(&l.text).monospace().color(color))
                        .extend(),
                );
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_lines_are_classified_by_their_level_not_their_prose() {
        for (line, want) in [
            (
                "[2026-12-10T22:00:00Z ERROR sky_game] no such cell",
                Severity::Error,
            ),
            ("Error: indexing plugins", Severity::Error),
            ("error: could not open", Severity::Error),
            (
                "thread 'main' panicked at src/main.rs:3:5:",
                Severity::Error,
            ),
            (" WARN sky_render: slow frame", Severity::Warning),
            (
                "warning: TestMod.esp needs master Missing.esm",
                Severity::Warning,
            ),
            (
                "papyrus log: 0 errors (0 unbound-native calls), 0 warnings",
                Severity::Plain,
            ),
            ("Errorless startup", Severity::Plain),
            ("loaded 12 cells", Severity::Plain),
        ] {
            assert_eq!(severity(line), want, "{line}");
        }
    }

    #[test]
    fn columns_share_the_leftover_width() {
        let r = Rect::from_min_size(egui::pos2(10.0, 0.0), vec2(300.0, 20.0));
        let c = columns(r, &[30.0, 0.0, 70.0]);
        assert_eq!(c.len(), 3);
        assert_eq!((c[0].left(), c[0].right()), (10.0, 40.0));
        assert_eq!((c[1].left(), c[1].right()), (40.0, 240.0));
        assert_eq!((c[2].left(), c[2].right()), (240.0, 310.0));
    }
}
