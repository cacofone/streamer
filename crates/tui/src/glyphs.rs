//! The few symbols the screen draws, in one place so that they stay consistent.
//!
//! States (playing, paused, stopped, loading) have no symbols: they are words, coloured. What is
//! left is the volume bar and the mark on the selected row. All are one cell wide, come from the
//! plain text blocks of Unicode and have no emoji form, so a terminal never draws them in colour
//! or at double width. `--ascii` switches to characters every terminal and font has.

/// The symbols of the volume bar and of the selected row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Glyphs {
    /// A filled cell of the volume bar.
    pub bar_full: &'static str,
    /// An empty cell of the volume bar.
    pub bar_empty: &'static str,
    /// A cell of the thin bar that shows a station loading behind the one that plays: a line at
    /// the top of the cell, so that it stays quiet next to the real buffer bar. Filled and empty
    /// cells differ by colour.
    pub thin_bar: &'static str,
    /// Marks the selected row.
    pub cursor: &'static str,
    /// Between what the station is and what is sent to the renderer.
    pub flow: &'static str,
    /// Up and down, as the help box names the keys that move the selection.
    pub arrows: &'static str,
    /// The frames of the spinner shown while a station is starting, one cell wide each.
    pub spinner: &'static [&'static str],
}

impl Glyphs {
    /// Unicode symbols.
    pub(crate) const UNICODE: Glyphs = Glyphs {
        bar_full: "█",
        bar_empty: "░",
        // the upper quarter block (Symbols for Legacy Computing, U+1FB82): not in every font
        thin_bar: "\u{1FB82}",
        cursor: "›",
        flow: "⮕",
        arrows: "↑/↓",
        // a ring of braille dots that turns once in ten steps
        spinner: &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"],
    };

    /// Plain ASCII.
    pub(crate) const ASCII: Glyphs = Glyphs {
        bar_full: "#",
        bar_empty: "-",
        thin_bar: "-",
        cursor: ">",
        flow: "->",
        arrows: "<>",
        spinner: &["|", "/", "-", "\\"],
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(glyphs: &Glyphs) -> [&'static str; 4] {
        [
            glyphs.bar_full,
            glyphs.bar_empty,
            glyphs.thin_bar,
            glyphs.cursor,
        ]
    }

    #[test]
    fn every_glyph_is_one_character() {
        for glyphs in [Glyphs::UNICODE, Glyphs::ASCII] {
            for glyph in all(&glyphs) {
                assert_eq!(glyph.chars().count(), 1, "{glyph:?}");
            }
        }
    }

    #[test]
    fn every_frame_of_the_spinner_is_one_character_and_they_differ() {
        for glyphs in [Glyphs::UNICODE, Glyphs::ASCII] {
            assert!(glyphs.spinner.len() >= 4);
            for frame in glyphs.spinner {
                assert_eq!(frame.chars().count(), 1, "{frame:?}");
            }
            let mut unique: Vec<_> = glyphs.spinner.to_vec();
            unique.sort_unstable();
            unique.dedup();
            assert_eq!(unique.len(), glyphs.spinner.len());
        }
        assert!(Glyphs::ASCII.spinner.iter().all(|f| f.is_ascii()));
    }

    #[test]
    fn the_bar_cells_differ() {
        for glyphs in [Glyphs::UNICODE, Glyphs::ASCII] {
            assert_ne!(glyphs.bar_full, glyphs.bar_empty);
        }
    }

    #[test]
    fn ascii_is_ascii() {
        assert!(all(&Glyphs::ASCII).iter().all(|g| g.is_ascii()));
    }
}
