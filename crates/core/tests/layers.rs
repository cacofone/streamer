//! The layers of the core: what may use what.
//!
//! The rule is in `ARCHITECTURE.md` at the root of the repository. A module uses only modules of
//! a layer below its own, so that what is low (the audio, the network) can be understood and
//! tested without what is high (the player), and a new feature has one obvious place.
//! Comments are not uses: a doc link to a higher module does not count.
#![allow(clippy::unwrap_used)] // an integration test fails by panicking

use std::fs;
use std::path::{Path, PathBuf};

/// The modules of the core, from the lowest layer to the highest. A module may use the ones in
/// the layers before its own, and itself.
const LAYERS: &[&[&str]] = &[
    &["budget", "limits", "logos", "playlist", "ssdp", "stream"],
    &["upnp", "check", "formats"],
    &["local"],
    &["renderer"],
    &["session", "config"],
    &["player"],
];

fn layer_of(module: &str) -> Option<usize> {
    LAYERS.iter().position(|layer| layer.contains(&module))
}

fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
}

/// The module a file belongs to: `src/upnp/control.rs` is `upnp`, `src/session.rs` is `session`.
fn module_of(src: &Path, file: &Path) -> String {
    let first = file.strip_prefix(src).unwrap().components().next().unwrap();
    first
        .as_os_str()
        .to_string_lossy()
        .trim_end_matches(".rs")
        .to_string()
}

#[test]
fn every_module_is_in_a_layer() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    for file in files {
        let module = module_of(&src, &file);
        if module == "lib" {
            continue;
        }
        assert!(
            layer_of(&module).is_some(),
            "`{module}` is not in a layer: add it to LAYERS in tests/layers.rs"
        );
    }
}

#[test]
fn a_module_uses_only_the_layers_below_it() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    let mut wrong = Vec::new();
    for file in files {
        let module = module_of(&src, &file);
        let Some(own) = layer_of(&module) else {
            continue;
        };
        for (number, line) in fs::read_to_string(&file).unwrap().lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for used in line.split("crate::").skip(1) {
                let name: String = used
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                let Some(layer) = layer_of(&name) else {
                    continue;
                };
                if name != module && layer >= own {
                    wrong.push(format!(
                        "{}:{}: `{module}` uses `{name}`",
                        file.strip_prefix(&src).unwrap().display(),
                        number + 1
                    ));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "a module uses one that is not below it:\n{}",
        wrong.join("\n")
    );
}
