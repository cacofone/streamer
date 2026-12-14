use super::*;

#[test]
fn the_key_line_is_short_and_fits_80_columns() {
    let short = "Enter :Play  p :Pause  s :Stop  +/- :Volume  h :Help  q :Quit";
    for width in [120, 80] {
        let mut app = app();
        *app.player.playing_mut() = Some(playing_jazz());
        let line = line_of(&render_cells(&mut app, width, 14), 13);
        assert_eq!(line.trim_end(), format!("    {short}"), "{width}");
    }
    let mut app = app();
    let mut paused = playing_jazz();
    paused.state = TransportState::Paused;
    *app.player.playing_mut() = Some(paused);
    let line = line_of(&render_cells(&mut app, 80, 14), 13);
    assert!(
        line.contains("p :Resume") && !line.contains("p :Pause"),
        "{line:?}"
    );
}

const HELP_KEYS: [&str; 17] = [
    "Playback",
    "Stations",
    "Renderer",
    "Enter",
    "Pause / Resume",
    "Stop",
    "+/-",
    "Mute",
    "↑/↓",
    "g/G",
    "Home/End",
    "/",
    "Check station",
    "Check all",
    "Choose device",
    "Search again",
    "Close this help",
];

#[test]
fn the_help_box_has_three_groups_side_by_side() {
    let mut app = app();
    app.overlay = crate::app::Overlay::Help;
    let cells = render_cells(&mut app, 120, 24);
    let lines = lines_of(&cells);
    let text = lines.join("\n");
    for key in HELP_KEYS {
        assert!(text.contains(key), "{key} in\n{text}");
    }
    let top = lines.iter().position(|l| l.contains("Keys")).unwrap();
    // 80 wide and 13 high, in the middle
    let left = column_of(&lines[top], "┌");
    assert_eq!(left, (120 - 80) / 2);
    assert_eq!(column_of(&lines[top], "Keys"), left + 4, "{}", lines[top]);
    assert!(lines[top].contains("┌── Keys ──"));
    let bottom = (top + 1..24).find(|y| lines[*y].contains('└')).unwrap();
    assert_eq!(bottom - top + 1, 13);
    let lines: Vec<String> = lines[top..=bottom].to_vec();
    // the three headings share a row, the content starts three columns in
    let heading = lines.iter().find(|l| l.contains("Playback")).unwrap();
    assert!(heading.contains("Stations") && heading.contains("Renderer"));
    assert_eq!(column_of(heading, "Playback"), left + 3);
    assert_eq!(column_of(heading, "Stations"), left + 3 + 25);
    assert_eq!(column_of(heading, "Renderer"), left + 3 + 50);
    let row = lines.iter().find(|l| l.contains("Enter")).unwrap();
    assert_eq!(column_of(row, "Enter"), left + 3);
    assert_eq!(column_of(row, "Play"), left + 3 + LABEL_WIDTH);
    // the last row
    let last = lines
        .iter()
        .find(|l| l.contains("Close this help"))
        .unwrap();
    assert!(last.contains("q") && last.contains("Quit") && last.contains("h ? Esc"));
}

#[test]
fn the_help_box_fits_80_columns_and_stacks_on_a_narrow_screen() {
    let mut app = app();
    app.overlay = crate::app::Overlay::Help;
    let wide = lines_of(&render_cells(&mut app, 80, 24));
    let heading = wide.iter().find(|l| l.contains("Playback")).unwrap();
    assert!(heading.contains("Renderer"), "{heading}");

    let cells = render_cells(&mut app, 60, 40);
    let lines = lines_of(&cells);
    let text = lines.join("\n");
    for key in HELP_KEYS {
        assert!(text.contains(key), "{key} in\n{text}");
    }
    // stacked: the headings are on rows of their own, and the box is narrower than the screen
    let top = lines.iter().position(|l| l.contains("Keys")).unwrap();
    let rows: Vec<usize> = ["Playback", "Stations", "Renderer"]
        .iter()
        .map(|h| top + lines[top..].iter().position(|l| l.contains(h)).unwrap())
        .collect();
    assert!(rows[0] < rows[1] && rows[1] < rows[2]);
    let left = column_of(&lines[top], "┌── Keys");
    let right = lines[top].chars().position(|c| c == '┐').unwrap();
    assert!(right - left + 1 < 60);
    // every row of the box is closed on the right, in the same column
    let bottom = (top + 1..40).find(|y| lines[*y].contains('└')).unwrap();
    for line in &lines[top..=bottom] {
        let cells: Vec<char> = line.chars().collect();
        assert!(['┌', '│', '└'].contains(&cells[left]), "{line:?}");
        assert!(['┐', '│', '┘'].contains(&cells[right]), "{line:?}");
    }
}

#[test]
fn a_short_screen_keeps_the_last_row_of_the_help_box() {
    let mut app = app();
    app.overlay = crate::app::Overlay::Help;
    let lines = lines_of(&render_cells(&mut app, 60, 12));
    let text = lines.join("\n");
    assert!(
        text.contains("Close this help") && text.contains("Quit"),
        "{text}"
    );
    assert!(text.contains("Playback"));
}
