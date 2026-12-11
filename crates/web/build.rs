//! Joins the style sheets of `assets/css` into one file, `$OUT_DIR/all.css`, which the server serves as `/css/all.css`: the
//! page makes one request for its styles. The sheets stay separate files to work on.
//!
//! The order is the order of the cascade: the tokens, the base (font and reset), then the folders `utils`, `parts`,
//! `modules`, `decks` and `frame` (each file in the order of its name). A sheet that is in none of these places stops the build, so that none is forgotten.

// a build script stops the build with a message when something is wrong: that is what unwrap and expect do here
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// The sheets of the top folder, in order: the tokens, then the base. Everything else is in the folders.
const ORDER: &[&str] = &["tokens.css", "base.css"];

/// The folders after them, one for each kind of component.
const FOLDERS: &[&str] = &["utils", "parts", "modules", "decks", "frame"];

fn main() {
    let css = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets/css");
    println!("cargo:rerun-if-changed={}", css.display());
    println!("cargo:rerun-if-changed=build.rs");

    let mut files: Vec<PathBuf> = ORDER.iter().map(|name| css.join(name)).collect();
    for folder in FOLDERS {
        let dir = css.join(folder);
        println!("cargo:rerun-if-changed={}", dir.display());
        if let Ok(entries) = fs::read_dir(&dir) {
            let mut found: Vec<PathBuf> = entries
                .map(|entry| entry.unwrap().path())
                .filter(|path| path.extension().is_some_and(|e| e == "css"))
                .collect();
            found.sort();
            files.extend(found);
        }
    }

    // every sheet that is in the folder has to be one of the joined ones
    let joined: BTreeSet<&PathBuf> = files.iter().collect();
    let mut all_on_disk = Vec::new();
    collect(&css, &mut all_on_disk);
    for path in all_on_disk {
        assert!(
            joined.contains(&path),
            "{} is a style sheet that build.rs does not join: add it to ORDER, or put it in one of {FOLDERS:?}",
            path.display()
        );
    }

    let bodies: Vec<String> = files
        .iter()
        .map(|path| {
            fs::read_to_string(path)
                .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
        })
        .collect();
    let out = Path::new(&env::var("OUT_DIR").unwrap()).join("all.css");
    fs::write(out, bodies.join("\n")).unwrap();
}

/// Every `.css` file under `dir`.
fn collect(dir: &Path, into: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(&path, into);
        } else if path.extension().is_some_and(|e| e == "css") {
            into.push(path);
        }
    }
}
