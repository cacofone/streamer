//! What a station says about the song that is playing: artist, title, album and so on.
//!
//! Ogg FLAC streams carry it as a Vorbis comment block at the start of every song (a live Ogg
//! stream starts a new logical stream at each song). Converting a stream to plain FLAC for a
//! renderer drops those blocks, so the relay reads them first and keeps what they say.
//!
//! Everything in a comment block comes from the network and is treated as hostile: the number of
//! comments, their length and the total are bounded, and control characters are removed.

use serde::Serialize;

/// The most comments read from one block.
const MAX_COMMENTS: usize = 128;
/// The longest value kept; longer ones are cut.
const MAX_VALUE_CHARS: usize = 300;
/// The largest comment block looked at.
const MAX_BLOCK_BYTES: usize = 64 * 1024;

/// Whether this is a quotation mark of some kind.
fn is_quote(c: char) -> bool {
    matches!(
        c,
        '"' | '\'' | '`' | '´' | '“' | '”' | '„' | '‘' | '’' | '«' | '»'
    )
}

/// A tag value as it should be shown, or `None` when it says nothing.
///
/// Some stations send an empty tag as two quotation marks (`ARTIST=""`), or as a dash; that is
/// no artist, and showing it makes the display look broken. Quotation marks that wrap a real
/// value (`"Hold Me Now"`) are taken off, and a value that has nothing but blanks, quotation
/// marks and dashes in it is none.
pub(crate) fn clean_value(value: &str) -> Option<String> {
    let mut text = value.trim();
    // quotes that wrap the whole value: `"x"`, `""x""`, `“x”`
    while let (Some(first), Some(last)) = (text.chars().next(), text.chars().next_back()) {
        if text.chars().count() >= 2 && is_quote(first) && is_quote(last) {
            text = text[first.len_utf8()..text.len() - last.len_utf8()].trim();
        } else {
            break;
        }
    }
    let says_nothing = text
        .chars()
        .all(|c| c.is_whitespace() || is_quote(c) || matches!(c, '-' | '–' | '—' | '_' | '.'));
    (!says_nothing).then(|| text.to_string())
}

/// The song that is playing.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct TrackInfo {
    /// The artist (`ARTIST`, or `PERFORMER`).
    pub artist: Option<String>,
    /// The title (`TITLE`). Some stations put "Artist - Song" in here and nothing else.
    pub title: Option<String>,
    /// The album (`ALBUM`).
    pub album: Option<String>,
    /// The date or year (`DATE`).
    pub date: Option<String>,
    /// The genre (`GENRE`).
    pub genre: Option<String>,
}

impl TrackInfo {
    /// Reads the fields that are known from `(key, value)` comments. Keys are compared without
    /// regard to case, as the Vorbis comment format says.
    pub fn from_comments(comments: &[(String, String)]) -> TrackInfo {
        // the first comment with one of these keys that says something
        let find = |names: &[&str]| {
            comments
                .iter()
                .filter(|(key, _)| names.iter().any(|n| key.eq_ignore_ascii_case(n)))
                .find_map(|(_, value)| clean_value(value))
        };
        TrackInfo {
            artist: find(&["artist", "performer"]),
            title: find(&["title"]),
            album: find(&["album"]),
            date: find(&["date", "year"]),
            genre: find(&["genre"]),
        }
    }

    /// The same song with every field cleaned (see [`clean_value`]): for a song that did not come
    /// from comments, such as what a renderer reports.
    pub(crate) fn cleaned(self) -> TrackInfo {
        let clean = |field: Option<String>| field.as_deref().and_then(clean_value);
        TrackInfo {
            artist: clean(self.artist),
            title: clean(self.title),
            album: clean(self.album),
            date: clean(self.date),
            genre: clean(self.genre),
        }
    }

    /// Whether nothing at all is known.
    pub fn is_empty(&self) -> bool {
        self == &TrackInfo::default()
    }

    /// The song as one line: `Artist – Title`, or just the title when the artist is not known
    /// (a station that puts both in the title leaves the artist out, and the title says it all).
    pub fn headline(&self) -> Option<String> {
        match (&self.artist, &self.title) {
            (Some(artist), Some(title)) => Some(format!("{artist} – {title}")),
            (None, Some(title)) => Some(title.clone()),
            (Some(artist), None) => Some(artist.clone()),
            (None, None) => None,
        }
    }

    /// The rest, as one line: `Album (1996) · Genre`. `None` when none of it is known.
    pub fn details(&self) -> Option<String> {
        let mut parts = Vec::new();
        match (&self.album, &self.date) {
            (Some(album), Some(date)) => parts.push(format!("{album} ({date})")),
            (Some(album), None) => parts.push(album.clone()),
            (None, Some(date)) => parts.push(date.clone()),
            (None, None) => {}
        }
        if let Some(genre) = &self.genre {
            parts.push(genre.clone());
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

/// Reads the comments of a FLAC `VORBIS_COMMENT` block body (what follows its 4-byte header):
/// the vendor, then a count and that many `key=value` strings, all with little-endian lengths.
/// Keys are returned in lowercase. `None` when the block is not well formed.
pub(crate) fn parse_vorbis_comment(block: &[u8]) -> Option<Vec<(String, String)>> {
    if block.len() > MAX_BLOCK_BYTES {
        return None;
    }
    let mut at = 0usize;
    let read_u32 = |at: &mut usize| -> Option<usize> {
        let bytes = block.get(*at..*at + 4)?;
        *at += 4;
        usize::try_from(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])).ok()
    };
    let vendor = read_u32(&mut at)?;
    at = at.checked_add(vendor)?;
    let count = read_u32(&mut at)?;
    let mut comments = Vec::new();
    for _ in 0..count.min(MAX_COMMENTS) {
        let length = read_u32(&mut at)?;
        let end = at.checked_add(length)?;
        let text = String::from_utf8_lossy(block.get(at..end)?).into_owned();
        at = end;
        let Some((key, value)) = text.split_once('=') else {
            continue;
        };
        // a key is printable ASCII without `=`; anything else is not a key
        if key.is_empty() || !key.bytes().all(|b| (0x20..=0x7D).contains(&b)) {
            continue;
        }
        let value: String = value
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(MAX_VALUE_CHARS)
            .collect();
        comments.push((key.to_ascii_lowercase(), value.trim().to_string()));
    }
    Some(comments)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A comment block body with this vendor and these comments.
    pub(crate) fn block(vendor: &str, comments: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
        out.extend_from_slice(vendor.as_bytes());
        out.extend_from_slice(&(comments.len() as u32).to_le_bytes());
        for comment in comments {
            out.extend_from_slice(&(comment.len() as u32).to_le_bytes());
            out.extend_from_slice(comment.as_bytes());
        }
        out
    }

    fn track(comments: &[&str]) -> TrackInfo {
        TrackInfo::from_comments(&parse_vorbis_comment(&block("v", comments)).unwrap())
    }

    #[test]
    fn the_song_is_read_whatever_the_case_of_the_keys() {
        let t = track(&[
            "ARTIST=Thompson Twins",
            "Title=Hold Me Now",
            "album=Greatest Hits",
            "DATE=1996",
            "genre=Pop Rock",
            "tracknumber=6",
        ]);
        assert_eq!(t.artist.as_deref(), Some("Thompson Twins"));
        assert_eq!(t.title.as_deref(), Some("Hold Me Now"));
        assert_eq!(t.album.as_deref(), Some("Greatest Hits"));
        assert_eq!(t.date.as_deref(), Some("1996"));
        assert_eq!(t.genre.as_deref(), Some("Pop Rock"));
    }

    #[test]
    fn a_station_that_puts_everything_in_the_title_is_shown_as_it_is() {
        // seen on a real station: TITLE=Three Days Grace - Break
        let t = track(&["TITLE=Three Days Grace - Break"]);
        assert_eq!(t.artist, None);
        assert_eq!(t.headline().as_deref(), Some("Three Days Grace - Break"));
        assert_eq!(t.details(), None);
    }

    #[test]
    fn the_headline_and_the_details_are_lines_of_text() {
        let t = track(&[
            "artist=Thompson Twins",
            "title=Hold Me Now",
            "album=Greatest Hits",
            "date=1996",
            "genre=Pop Rock",
        ]);
        assert_eq!(
            t.headline().as_deref(),
            Some("Thompson Twins – Hold Me Now")
        );
        assert_eq!(
            t.details().as_deref(),
            Some("Greatest Hits (1996) · Pop Rock")
        );
        let t = track(&["artist=Someone", "genre=Jazz"]);
        assert_eq!(t.headline().as_deref(), Some("Someone"));
        assert_eq!(t.details().as_deref(), Some("Jazz"));
        assert!(TrackInfo::default().is_empty());
        assert_eq!(TrackInfo::default().headline(), None);
    }

    #[test]
    fn empty_values_and_other_keys_are_ignored() {
        let t = track(&[
            "title=",
            "encoder=Lavc59",
            "performer=A Band",
            "comment=Interprètes : ...",
        ]);
        assert_eq!(t.title, None, "an empty title is no title");
        assert_eq!(
            t.artist.as_deref(),
            Some("A Band"),
            "performer stands in for artist"
        );
        assert!(!t.is_empty());
    }

    #[test]
    fn a_tag_that_is_only_quotation_marks_or_dashes_says_nothing() {
        // as seen: a station that sends an empty tag as two quotation marks
        for empty in [
            "\"\"", "\"", "''", "“”", "„“", "«»", "\" \"", "-", "--", "—", " . ", "  ", "_",
        ] {
            assert_eq!(clean_value(empty), None, "{empty:?}");
        }
        let t = track(&["ARTIST=\"\"", "TITLE=\"\""]);
        assert!(t.is_empty(), "{t:?}");
        assert_eq!(t.headline(), None);
    }

    #[test]
    fn quotation_marks_around_a_real_value_are_taken_off() {
        assert_eq!(
            clean_value("\"Hold Me Now\"").as_deref(),
            Some("Hold Me Now")
        );
        assert_eq!(clean_value("“Hold Me Now”").as_deref(), Some("Hold Me Now"));
        assert_eq!(clean_value("\"\"x\"\"").as_deref(), Some("x"));
        assert_eq!(clean_value("  « Un titre »  ").as_deref(), Some("Un titre"));
    }

    #[test]
    fn real_text_is_not_touched() {
        for text in [
            "It's Raining Men",
            "'Til Tuesday",
            "Rock 'n' Roll",
            "A - B",
            "5\" Single",
            "Mr. Blue Sky",
            "\"Heroes\" (Remastered)",
        ] {
            let expected = text.trim();
            let cleaned = clean_value(text).unwrap();
            // only the whole-value quotes would be touched, and none of these is wrapped
            assert_eq!(cleaned, expected, "{text:?}");
        }
    }

    #[test]
    fn a_value_that_says_nothing_does_not_hide_the_one_after_it() {
        // two artist tags, the first empty: the second is the artist
        let t = track(&["ARTIST=\"\"", "PERFORMER=Thompson Twins", "title=\"\""]);
        assert_eq!(t.artist.as_deref(), Some("Thompson Twins"));
        assert_eq!(t.title, None);
    }

    #[test]
    fn a_song_from_somewhere_else_is_cleaned_the_same_way() {
        let song = TrackInfo {
            artist: Some("\"\"".to_string()),
            title: Some("\"Hold Me Now\"".to_string()),
            album: Some(" - ".to_string()),
            date: None,
            genre: Some("Pop".to_string()),
        }
        .cleaned();
        assert_eq!(song.artist, None);
        assert_eq!(song.title.as_deref(), Some("Hold Me Now"));
        assert_eq!(song.album, None);
        assert_eq!(song.genre.as_deref(), Some("Pop"));
        assert!(
            TrackInfo {
                artist: Some("''".into()),
                ..Default::default()
            }
            .cleaned()
            .is_empty()
        );
    }

    #[test]
    fn hostile_blocks_are_bounded_and_cleaned() {
        // a count far larger than the data: not enough bytes, so not well formed
        let mut bad = block("v", &["title=x"]);
        bad[4 + 1..4 + 1 + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse_vorbis_comment(&bad).is_none());
        // lengths that run past the end
        assert!(parse_vorbis_comment(&[0xFF, 0xFF, 0xFF, 0xFF]).is_none());
        assert!(parse_vorbis_comment(&[]).is_none());
        // control characters become spaces and a long value is cut
        let long = format!("title={}", "x".repeat(5000));
        let comments = parse_vorbis_comment(&block("v", &["title=a\u{7}b\nc", &long])).unwrap();
        assert_eq!(comments[0].1, "a b c");
        assert_eq!(comments[1].1.chars().count(), 300);
        // a block that is too large is not looked at
        assert!(parse_vorbis_comment(&vec![0u8; 100_000]).is_none());
        // text that is not a key=value, and keys that are not keys, are skipped
        let comments = parse_vorbis_comment(&block(
            "v",
            &["no equals sign", "=novalue", "bad\u{1}key=v", "ok=v"],
        ))
        .unwrap();
        assert_eq!(comments, [("ok".to_string(), "v".to_string())]);
    }
}
