//! Joins the files of `assets/css` into one style sheet, `$OUT_DIR/all.css`, and the files of `assets/js` into one
//! script, `$OUT_DIR/all.js`. The server serves them as `/css/all.css` and `/js/all.js`: the page makes one request for
//! each. The files stay separate to work on, one for each component.
//!
//! The order is the order of the cascade for the styles: the tokens, the base (font and reset), then the folders `utils`,
//! `parts`, `modules`, `decks` and `frame`. For the script it is: the state (shared by all), then the folders `parts`,
//! `modules`, `decks` and `frame`, then `start.js`, which starts the page and so loads last. In a folder the files are
//! in the order of their names. A file that is in none of these places stops the build, so that none is forgotten.

// a build script stops the build with a message when something is wrong: that is what unwrap and expect do here
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// What to join: the files of one kind, from one folder of `assets`.
struct Kind {
    /// The folder of `assets`, which is also the extension of its files.
    name: &'static str,
    /// The files of the top folder that come first, in order.
    first: &'static [&'static str],
    /// The folders after them, one for each kind of component.
    folders: &'static [&'static str],
    /// The files of the top folder that come last, in order.
    last: &'static [&'static str],
}

const KINDS: &[Kind] = &[
    Kind {
        name: "css",
        first: &["tokens.css", "base.css"],
        folders: &["utils", "parts", "modules", "decks", "frame"],
        last: &[],
    },
    Kind {
        name: "js",
        first: &["state.js"],
        folders: &["parts", "modules", "decks", "frame"],
        last: &["start.js"],
    },
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let assets = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets");
    for kind in KINDS {
        join(&assets, kind);
    }
}

/// Writes `$OUT_DIR/all.<name>`.
fn join(assets: &Path, kind: &Kind) {
    let root = assets.join(kind.name);
    println!("cargo:rerun-if-changed={}", root.display());

    let mut files: Vec<PathBuf> = kind.first.iter().map(|name| root.join(name)).collect();
    for folder in kind.folders {
        let dir = root.join(folder);
        println!("cargo:rerun-if-changed={}", dir.display());
        if let Ok(entries) = fs::read_dir(&dir) {
            let mut found: Vec<PathBuf> = entries
                .map(|entry| entry.unwrap().path())
                .filter(|path| path.extension().is_some_and(|e| e == kind.name))
                .collect();
            found.sort();
            files.extend(found);
        }
    }
    files.extend(kind.last.iter().map(|name| root.join(name)));

    // every file that is in the folder has to be one of the joined ones
    let joined: BTreeSet<&PathBuf> = files.iter().collect();
    let mut all_on_disk = Vec::new();
    collect(&root, kind.name, &mut all_on_disk);
    for path in all_on_disk {
        assert!(
            joined.contains(&path),
            "{} is not joined by build.rs: add it to `first` or `last`, or put it in one of {:?}",
            path.display(),
            kind.folders
        );
    }

    let bodies: Vec<String> = files
        .iter()
        .map(|path| {
            fs::read_to_string(path)
                .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
        })
        .collect();
    let out = Path::new(&env::var("OUT_DIR").unwrap()).join(format!("all.{}", kind.name));
    fs::write(out, bodies.join("\n")).unwrap();
}

/// Every file with this extension under `dir`.
fn collect(dir: &Path, extension: &str, into: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(&path, extension, into);
        } else if path.extension().is_some_and(|e| e == extension) {
            into.push(path);
        }
    }
}
