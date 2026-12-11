//! The style sheets keep their numbers in `tokens.css`: a size, a space, a tone or a time is a token there, and the rest
//! of the sheets use the token. This reads every sheet and fails on a number with a unit that is not one of the few that
//! need no name (0, the whole of the parent, the whole of the page), or on a decimal without a unit (an opacity or a
//! line height). Whole numbers without a unit are grid lines, counts and z-indexes, and stay.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::Path;

/// Every style sheet of `assets/css` and its folders, with a name to show: `tokens.css`, `parts/part_chip.css`.
fn sheets() -> Vec<(String, std::path::PathBuf)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/css");
    let mut found = Vec::new();
    let mut folders = vec![root.clone()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e == "css") {
                let name = path
                    .strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                found.push((name, path));
            }
        }
    }
    found.sort();
    found
}

/// Numbers that say what they are: nothing, one of a unit, all of the parent, all of the page, a half.
const PLAIN: [&str; 11] = [
    "0", "0px", "1em", "1ch", "100%", "50%", "100vw", "100vh", "100dvh", "-50%", "-100%",
];

/// A line whose numbers are its own: a media query cannot read a variable, a gradient and the equaliser bars are drawn
/// with their numbers, a font file is described by its weight.
fn exempt(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("--")
        || t.starts_with("@media")
        || t.starts_with("@supports")
        || t.starts_with("@keyframes")
        || t.starts_with("font-weight: 600")
        || t.starts_with("src:")
        || line.contains("gradient")
        || line.contains(":nth-child")
}

/// The line without what may hold numbers: the names of tokens (`var(--x)`), `env(...)` and strings.
fn without_names(line: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let rest: String = chars[i..].iter().take(4).collect();
        if rest == "var(" || rest == "env(" {
            let mut depth = 0;
            while i < chars.len() {
                match chars[i] {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
        } else if chars[i] == '"' {
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                i += 1;
            }
        } else {
            out.push(chars[i]);
        }
        i += 1;
    }
    out
}

/// The numbers of a line that need a name.
fn loose_numbers(line: &str) -> Vec<String> {
    let chars: Vec<char> = without_names(line).chars().collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let starts = chars[i].is_ascii_digit()
            || (chars[i] == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit));
        // a digit inside a word (`h2`, `sp-4`, `#e48a5c`) is part of a name
        let in_name =
            i > 0 && (chars[i - 1].is_alphanumeric() || chars[i - 1] == '_' || chars[i - 1] == '#');
        let in_name = in_name || (i > 1 && chars[i - 1] == '-' && chars[i - 2].is_alphabetic());
        if !starts || in_name {
            i += 1;
            continue;
        }
        let mut end = i;
        while end < chars.len() && (chars[end].is_ascii_digit() || chars[end] == '.') {
            end += 1;
        }
        let mut unit_end = end;
        while unit_end < chars.len()
            && (chars[unit_end].is_ascii_alphabetic() || chars[unit_end] == '%')
        {
            unit_end += 1;
        }
        let number: String = chars[i..end].iter().collect();
        let unit: String = chars[end..unit_end].iter().collect();
        let sign = if i > 0 && chars[i - 1] == '-' {
            "-"
        } else {
            ""
        };
        let full = format!("{sign}{number}{unit}");
        let has_unit = !unit.is_empty() && unit != "fr";
        let bare_decimal = unit.is_empty() && number.contains('.');
        if (has_unit || bare_decimal) && !PLAIN.contains(&full.as_str()) {
            found.push(full);
        }
        i = unit_end;
    }
    found
}

fn without_comments(source: &str) -> String {
    let mut out = String::new();
    let mut rest = source;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        let end = rest[start..]
            .find("*/")
            .map_or(rest.len(), |e| start + e + 2);
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

#[test]
fn the_style_sheets_have_their_numbers_in_tokens() {
    let mut loose = Vec::new();
    for (name, path) in sheets() {
        let text = without_comments(&fs::read_to_string(&path).unwrap());
        for (n, line) in text.lines().enumerate() {
            // a rule that only sets tokens (`:root { --side: 0px; }`) is a definition
            let t = line.trim_start();
            let definition = t.starts_with(":root") && t.contains("--");
            if exempt(line) || definition {
                continue;
            }
            for number in loose_numbers(line) {
                loose.push(format!("{name}:{} {number}  {}", n + 1, t));
            }
        }
    }
    assert!(
        loose.is_empty(),
        "numbers outside the tokens of tokens.css:\n{}",
        loose.join("\n")
    );
}

/// The colour names of CSS that name a colour of their own. `transparent`, `currentColor` and the other keywords that
/// take a colour from somewhere else are fine.
const COLOUR_NAMES: [&str; 28] = [
    "black", "white", "red", "green", "blue", "gray", "grey", "silver", "orange", "yellow",
    "purple", "pink", "brown", "cyan", "magenta", "lime", "navy", "teal", "olive", "maroon",
    "aqua", "fuchsia", "gold", "beige", "ivory", "tomato", "salmon", "crimson",
];

/// The functions that write a colour out.
const COLOUR_FUNCTIONS: [&str; 10] = [
    "rgb(", "rgba(", "hsl(", "hsla(", "hwb(", "lab(", "lch(", "oklab(", "oklch(", "color(",
];

/// The colours that a line writes out instead of naming a token: hex colours, colour functions and colour names. A
/// station's tile is drawn from the station's own hue (`hsl(var(--hue) ...)`), which is a variable and not a colour of
/// the theme, so a function that starts from `--hue` is fine.
fn loose_colours(line: &str) -> Vec<String> {
    // only what is after the last `{` is a value (`.a { color: red; }`); a selector has none
    let value = line.rsplit('{').next().unwrap_or(line);
    // the station's hue is kept by name, since `without_names` takes every variable out
    let text = without_names(&value.replace("var(--hue)", "HUE"));
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'#' {
            let digits = text[i + 1..]
                .chars()
                .take_while(char::is_ascii_hexdigit)
                .count();
            let next = text[i + 1 + digits..].chars().next();
            if [3, 4, 6, 8].contains(&digits) && next.is_none_or(|c| !c.is_alphanumeric()) {
                found.push(text[i..=i + digits].to_string());
            }
        }
        i += 1;
    }
    let lower = text.to_ascii_lowercase();
    for function in COLOUR_FUNCTIONS {
        let mut from = 0;
        while let Some(at) = lower[from..].find(function) {
            let start = from + at;
            let before = lower[..start].chars().next_back();
            let after = &lower[start + function.len()..];
            // `color-mix(` is not `color(`: the name has to start here, and the colour has to be written out
            let own = before.is_none_or(|c| !(c.is_alphanumeric() || c == '-'));
            let from_hue =
                after.trim_start().starts_with("hue") || after.trim_start().starts_with("calc(hue");
            if own && !from_hue {
                found.push(text[start..start + function.len()].to_string());
            }
            from = start + function.len();
        }
    }
    for name in COLOUR_NAMES {
        let mut from = 0;
        while let Some(at) = lower[from..].find(name) {
            let start = from + at;
            let end = start + name.len();
            let before = lower[..start].chars().next_back();
            let after = lower[end..].chars().next();
            let word = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
            if before.is_none_or(|c| !word(c)) && after.is_none_or(|c| !word(c)) {
                found.push(name.to_string());
            }
            from = end;
        }
    }
    found
}

#[test]
fn the_style_sheets_have_their_colours_in_tokens() {
    let mut loose = Vec::new();
    for (name, path) in sheets() {
        let text = without_comments(&fs::read_to_string(&path).unwrap());
        for (n, line) in text.lines().enumerate() {
            let t = line.trim_start();
            // a colour is written out on a line that defines a token of tokens.css, and nowhere else
            if name == "tokens.css" && t.starts_with("--") {
                continue;
            }
            for colour in loose_colours(line) {
                loose.push(format!("{name}:{} {colour}  {}", n + 1, t));
            }
        }
    }
    assert!(
        loose.is_empty(),
        "colours outside the tokens of tokens.css:\n{}",
        loose.join("\n")
    );
}

/// The colour that the dark theme of tokens.css gives `--bg`.
fn dark_background() -> String {
    let base =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/css/tokens.css"))
            .unwrap();
    let line = base
        .lines()
        .find(|l| l.trim_start().starts_with("--bg:"))
        .expect("the dark theme sets --bg");
    line.split(':')
        .nth(1)
        .unwrap()
        .trim()
        .trim_end_matches(';')
        .to_string()
}

/// The browser's bar and the installed app's splash screen are coloured by the head of the page and the manifest, which
/// cannot read a token. They carry the colour of the dark theme, and this keeps them the same as `--bg`.
#[test]
fn the_colours_outside_the_style_sheets_are_the_background_of_the_dark_theme() {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    let bg = dark_background();
    let page = fs::read_to_string(assets.join("index.html")).unwrap();
    assert!(
        page.contains(&format!("<meta name=\"theme-color\" content=\"{bg}\">")),
        "theme-color of index.html is not {bg}"
    );
    let manifest = fs::read_to_string(assets.join("site.webmanifest")).unwrap();
    for key in ["background_color", "theme_color"] {
        assert!(
            manifest.contains(&format!("\"{key}\": \"{bg}\"")),
            "{key} of site.webmanifest is not {bg}"
        );
    }
}

#[test]
fn the_colour_check_sees_colours_and_leaves_tokens_alone() {
    assert_eq!(loose_colours("a { color: #e48a5c; }"), ["#e48a5c"]);
    assert_eq!(loose_colours("color: #fff;"), ["#fff"]);
    assert_eq!(loose_colours("background: rgb(0 0 0 / .4);"), ["rgb("]);
    assert_eq!(loose_colours("border-color: white;"), ["white"]);
    assert_eq!(loose_colours("color: var(--accent);"), Vec::<String>::new());
    assert_eq!(
        loose_colours("background: color-mix(in srgb, var(--accent) var(--tone-2), transparent);"),
        Vec::<String>::new()
    );
    assert_eq!(
        loose_colours(
            "background: linear-gradient(135deg, hsl(var(--hue) 62% 42%), hsl(calc(var(--hue) + 40) 66% 28%));"
        ),
        Vec::<String>::new()
    );
    assert_eq!(
        loose_colours("a.part_button_orange:hover {"),
        Vec::<String>::new()
    );
    assert_eq!(loose_colours("a { height: 12px; }"), Vec::<String>::new());
}
