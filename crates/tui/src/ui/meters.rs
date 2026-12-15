use super::*;

/// The cells of a meter: its bar is always ten cells wide.
pub(super) const METER_CELLS: usize = 10;

/// The width of the value after a meter's bar: `  35`, `100`, `mute`, ` 60%`, `100%`. Every meter
/// has the same width, so that the bars of meters under each other have the same size and end
/// at the same place.
pub(super) const METER_VALUE_WIDTH: usize = 4;

/// The three parts of a meter, ` Volume `, the bar and ` 35 `, so that the bar can have a colour.
pub(super) fn meter(
    label: &str,
    filled: usize,
    value: &str,
    glyphs: &Glyphs,
) -> (String, String, String) {
    let filled = filled.min(METER_CELLS);
    let bar = format!(
        "{}{}",
        glyphs.bar_full.repeat(filled),
        glyphs.bar_empty.repeat(METER_CELLS - filled)
    );
    (
        format!(" {label} "),
        bar,
        format!(" {value:>METER_VALUE_WIDTH$} "),
    )
}

/// `Volume ████████░░ 80`: the volume of the renderer. Muted, the value reads `mute`.
pub(super) fn volume_parts(volume: u8, muted: bool, glyphs: &Glyphs) -> (String, String, String) {
    let value = if muted {
        "mute".to_string()
    } else {
        volume.to_string()
    };
    meter(
        "Volume",
        usize::from(volume.min(100)).div_ceil(10),
        &value,
        glyphs,
    )
}

/// `Buffer ██████░░░░ 60%`: how full the buffer of the relay is.
pub(super) fn buffer_parts(status: &LiveStatus, glyphs: &Glyphs) -> (String, String, String) {
    let percent = status.percent();
    meter(
        "Buffer",
        (usize::from(percent) + 5) / 10,
        &format!("{percent}%"),
        glyphs,
    )
}

/// The colour of the buffer's bar: green while it is well filled, red when it is nearly empty.
pub(super) fn buffer_colour(status: &LiveStatus) -> Color {
    match status.percent() {
        60..=100 => Color::Green,
        30..=59 => Color::Yellow,
        _ => Color::Red,
    }
}

/// A meter as one string.
pub(super) fn meter_text(parts: &(String, String, String)) -> String {
    format!("{}{}{}", parts.0, parts.1, parts.2)
}

/// `color` at `strength` (1.0 is the colour itself, 0.0 is gone): while it fades the text moves
/// towards black, which is the background of a dark terminal.
pub(super) fn faded(color: Color, strength: f32) -> Color {
    if strength >= 1.0 {
        return color;
    }
    let (r, g, b) = match color {
        Color::Red => (205.0, 49.0, 49.0),
        _ => (13.0, 188.0, 121.0),
    };
    let mix = |c: f32| (c * strength.clamp(0.0, 1.0)).round() as u8;
    Color::Rgb(mix(r), mix(g), mix(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_fades_towards_black_and_full_strength_leaves_it_alone() {
        assert_eq!(faded(Color::Red, 1.0), Color::Red);
        assert_eq!(faded(Color::Red, 0.5), Color::Rgb(103, 25, 25));
        assert_eq!(faded(Color::Green, 0.0), Color::Rgb(0, 0, 0));
        // more than full or less than none is held to the ends
        assert_eq!(faded(Color::Green, -1.0), Color::Rgb(0, 0, 0));
    }
}
