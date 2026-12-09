//! The style sheets keep their numbers in `base.css`: a size, a space, a tone or a time is a token there, and the rest
//! of the sheets use the token. This reads every sheet and fails on a number with a unit that is not one of the few that
//! need no name (0, the whole of the parent, the whole of the page), or on a decimal without a unit (an opacity or a
//! line height). Whole numbers without a unit are grid lines, counts and z-indexes, and stay.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::Path;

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
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/css");
    let mut loose = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "css") {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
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
        "numbers outside the tokens of base.css:\n{}",
        loose.join("\n")
    );
}
