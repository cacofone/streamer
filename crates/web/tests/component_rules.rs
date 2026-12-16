//! The rules of the parts, modules, decks and frames (docs/web-component-rules.md): a component uses only what is below it,
//! and only a deck knows the page. A part names no module, deck or frame; a module names no deck or frame and no id; and
//! the script of a part or a module looks up no element by its id, reads no state of the page and sends nothing: it gets
//! its element, its data and what a click does from the one that uses it.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::Path;

/// The files of one folder of `assets`, with their comments taken out (a comment may name what uses the component).
fn files(folder: &str) -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join(folder);
    let mut found: Vec<(String, String)> = fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .map(|path| {
            (
                format!("{folder}/{}", path.file_name().unwrap().to_string_lossy()),
                without_comments(&fs::read_to_string(&path).unwrap()),
            )
        })
        .collect();
    found.sort();
    found
}

fn without_comments(source: &str) -> String {
    let mut out = String::new();
    let mut rest = source;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = rest[start..]
            .find("*/")
            .map_or("", |end| &rest[start + end + 2..]);
    }
    out.push_str(rest);
    out.lines()
        .map(|line| line.split(" // ").next().unwrap())
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `word` stands alone in `text`: no letter, digit or `_` right before or after it.
fn has_word(text: &str, word: &str) -> bool {
    let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    text.match_indices(word).any(|(at, _)| {
        !part(text[..at].chars().next_back()) && !part(text[at + word.len()..].chars().next())
    })
}

/// What a file of `folders` may not hold, and why, for every file that holds it.
fn breaks(folders: &[&str], forbidden: &[(&str, &str)]) -> Vec<String> {
    let mut found = Vec::new();
    for folder in folders {
        for (name, text) in files(folder) {
            for (what, why) in forbidden {
                if text.contains(what)
                    && (!what.chars().all(char::is_alphanumeric) || has_word(&text, what))
                {
                    found.push(format!("{name}: {what} ({why})"));
                }
            }
        }
    }
    found
}

#[test]
fn a_part_names_no_module_deck_or_frame() {
    let found = breaks(
        &["css/parts", "js/parts"],
        &[
            ("module_", "a module"),
            ("deck_", "a deck"),
            ("frame_", "a frame"),
        ],
    );
    assert!(
        found.is_empty(),
        "a part uses what is above it:\n{}",
        found.join("\n")
    );
}

#[test]
fn a_module_names_no_deck_frame_or_id() {
    let mut found = breaks(
        &["css/modules", "js/modules"],
        &[("deck_", "a deck"), ("frame_", "a frame")],
    );
    for (name, text) in files("css/modules") {
        if text
            .match_indices('#')
            .any(|(at, _)| text[at + 1..].starts_with(|c: char| c.is_ascii_lowercase()))
        {
            found.push(format!("{name}: an #id (an id is a deck's)"));
        }
    }
    assert!(
        found.is_empty(),
        "a module uses what is above it:\n{}",
        found.join("\n")
    );
}

#[test]
fn a_part_or_module_script_reads_no_page_and_sends_nothing() {
    let forbidden = [
        ("byId(", "looks up an element by its id"),
        ("view", "reads the state of the page"),
        ("selectedUrl", "reads the state of the page"),
        ("selectedSpeaker", "reads the state of the page"),
        ("send(", "sends a request"),
        ("fetch(", "sends a request"),
    ];
    let found = breaks(&["js/parts", "js/modules"], &forbidden);
    assert!(
        found.is_empty(),
        "a part or a module knows the page:\n{}",
        found.join("\n")
    );
}

#[test]
fn the_check_sees_a_name_and_leaves_longer_words_alone() {
    assert!(has_word("if (view.now)", "view"));
    assert!(!has_word("const preview = 1; reviewed", "view"));
    assert_eq!(
        without_comments("a /* deck_x */ b\n// frame_y\nc // module_z"),
        "a  b\nc"
    );
}
