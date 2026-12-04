//! The symbols the screen uses, all in one place so that they stay consistent.
//!
//! Every symbol is one cell wide, comes from the plain text blocks of Unicode (Geometric Shapes
//! and General Punctuation) and has no emoji form, so a terminal never draws it in colour or at
//! double width. `--ascii` switches to characters every terminal and font has.

/// The symbols for the states of a renderer and for the volume bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Glyphs {
    /// Playing.
    pub play: &'static str,
    /// Paused.
    pub pause: &'static str,
    /// Stopped.
    pub stop: &'static str,
    /// Loading a stream.
    pub loading: &'static str,
    /// Nothing is loaded.
    pub empty: &'static str,
    /// A state this program does not know.
    pub unknown: &'static str,
    /// A filled cell of the volume bar.
    pub bar_full: &'static str,
    /// An empty cell of the volume bar.
    pub bar_empty: &'static str,
    /// Marks the selected row.
    pub cursor: &'static str,
}

impl Glyphs {
    /// Unicode symbols: `►` play, `‖` pause, `■` stop, `…` loading, `○` nothing loaded.
    pub const UNICODE: Glyphs = Glyphs {
        // U+25BA, not U+25B6: that one has an emoji form that many terminals draw in colour
        play: "►",
        pause: "‖",
        stop: "■",
        loading: "…",
        empty: "○",
        unknown: "?",
        bar_full: "█",
        bar_empty: "░",
        cursor: "›",
    };

    /// Plain ASCII.
    pub const ASCII: Glyphs = Glyphs {
        play: ">",
        pause: "|",
        stop: "#",
        loading: "~",
        empty: "o",
        unknown: "?",
        bar_full: "#",
        bar_empty: "-",
        cursor: ">",
    };

    /// The symbol, the word and the meaning for a `TransportState` of a renderer.
    pub fn state(&self, state: &str) -> (&'static str, Option<&'static str>) {
        match state {
            "PLAYING" => (self.play, Some("Playing")),
            "PAUSED_PLAYBACK" | "PAUSED_RECORDING" => (self.pause, Some("Paused")),
            "STOPPED" => (self.stop, Some("Stopped")),
            "TRANSITIONING" => (self.loading, Some("Loading")),
            "NO_MEDIA_PRESENT" => (self.empty, Some("Nothing loaded")),
            _ => (self.unknown, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn all(glyphs: &Glyphs) -> Vec<&'static str> {
        vec![
            glyphs.play,
            glyphs.pause,
            glyphs.stop,
            glyphs.loading,
            glyphs.empty,
            glyphs.unknown,
            glyphs.bar_full,
            glyphs.bar_empty,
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
    fn the_states_have_different_symbols() {
        for glyphs in [Glyphs::UNICODE, Glyphs::ASCII] {
            let states = [
                glyphs.play,
                glyphs.pause,
                glyphs.stop,
                glyphs.loading,
                glyphs.empty,
            ];
            assert_eq!(states.iter().collect::<HashSet<_>>().len(), states.len());
        }
    }

    #[test]
    fn ascii_is_ascii() {
        assert!(all(&Glyphs::ASCII).iter().all(|g| g.is_ascii()));
    }

    #[test]
    fn states_are_named() {
        let glyphs = Glyphs::UNICODE;
        assert_eq!(glyphs.state("PLAYING"), ("►", Some("Playing")));
        assert_eq!(glyphs.state("PAUSED_PLAYBACK").1, Some("Paused"));
        assert_eq!(glyphs.state("WHATEVER"), ("?", None));
    }
}
