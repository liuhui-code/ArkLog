use std::{borrow::Cow, cell::RefCell};

use ratatui::buffer::CellWidth;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, Default)]
enum AmbiguousWidth {
    #[default]
    Narrow,
    Wide,
    Mixed,
}

/// Column rules for one terminal session. Non-interactive callers use Unicode's narrow profile.
#[derive(Default)]
pub struct DisplayColumns {
    ambiguous: AmbiguousWidth,
    measured: Vec<(&'static str, u16)>,
}

thread_local! {
    static COLUMNS: RefCell<DisplayColumns> = RefCell::new(DisplayColumns::default());
}

impl DisplayColumns {
    /// Test multiple ambiguous groups, the structural border, and common multi-scalar glyphs.
    pub const TERMINAL_SAMPLES: &[&str] = &[
        "·",
        "●",
        "Ω",
        "…",
        "↑",
        "↓",
        "→",
        "▶",
        "─",
        "│",
        "╭",
        "╮",
        "╰",
        "╯",
        "‹",
        "›",
        "↪",
        "👩‍💻",
        "e\u{301}",
        "ｶﾞ",
    ];

    pub fn for_terminal(measured: Vec<(&'static str, u16)>) -> Self {
        let mut narrow = false;
        let mut wide = false;
        for &(glyph, columns) in &measured {
            if glyph.width() != glyph.width_cjk() {
                narrow |= usize::from(columns) == glyph.width();
                wide |= usize::from(columns) == glyph.width_cjk();
            }
        }
        let ambiguous = match (narrow, wide) {
            (true, false) => AmbiguousWidth::Narrow,
            (false, true) => AmbiguousWidth::Wide,
            _ => AmbiguousWidth::Mixed,
        };
        Self {
            ambiguous,
            measured,
        }
    }

    /// Keep layout, viewport state, and drawing on the same rules on the UI thread.
    pub fn run<T>(self, draw: impl FnOnce() -> T) -> T {
        struct Restore(Option<DisplayColumns>);
        impl Drop for Restore {
            fn drop(&mut self) {
                if let Some(previous) = self.0.take() {
                    COLUMNS.with(|columns| columns.replace(previous));
                }
            }
        }
        let _restore = Restore(Some(COLUMNS.with(|columns| columns.replace(self))));
        draw()
    }

    fn glyph<'a>(&self, text: &'a str) -> DisplayGlyph<'a> {
        if let Some(&(_, width)) = self.measured.iter().find(|(glyph, _)| *glyph == text) {
            return DisplayGlyph::literal(text, width);
        }
        let narrow = text.cell_width();
        let width = match self.ambiguous {
            AmbiguousWidth::Narrow => narrow,
            AmbiguousWidth::Wide => {
                narrow.saturating_add(text.width_cjk().saturating_sub(text.width()) as u16)
            }
            AmbiguousWidth::Mixed if text.width_cjk() != text.width() => {
                // This terminal did not report a consistent ambiguous width. Use a reversible
                // display spelling for unmeasured glyphs without changing the stored text.
                let length = text.chars().flat_map(char::escape_unicode).count();
                return match u16::try_from(length) {
                    Ok(width) => DisplayGlyph {
                        width,
                        text,
                        escape: true,
                    },
                    Err(_) => DisplayGlyph::literal("?", 1),
                };
            }
            AmbiguousWidth::Mixed => narrow,
        };
        DisplayGlyph::literal(text, width)
    }
}

pub(crate) struct DisplayGlyph<'a> {
    text: &'a str,
    escape: bool,
    pub(crate) width: u16,
}

impl<'a> DisplayGlyph<'a> {
    fn literal(text: &'a str, width: u16) -> Self {
        Self {
            text,
            width,
            escape: false,
        }
    }

    pub(crate) fn symbol(&self) -> Cow<'a, str> {
        if self.escape {
            Cow::Owned(self.text.chars().flat_map(char::escape_unicode).collect())
        } else {
            Cow::Borrowed(self.text)
        }
    }
}

pub(crate) fn display_glyph(grapheme: &str) -> DisplayGlyph<'_> {
    if grapheme.len() == 1 && matches!(grapheme.as_bytes()[0], b' '..=b'~') {
        return DisplayGlyph::literal(grapheme, 1);
    }
    if grapheme.is_empty() || grapheme.contains(char::is_control) {
        return DisplayGlyph::literal("", 0);
    }
    COLUMNS.with(|columns| columns.borrow().glyph(grapheme))
}
