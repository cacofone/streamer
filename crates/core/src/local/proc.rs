//! The cards of a Linux computer, read from `/proc/asound`.

use std::fs;
use std::path::{Path, PathBuf};

use super::probe::parse_cards;
use super::{CardSource, RawCard};

/// `/proc/asound`, or a copy of it (for tests).
#[derive(Debug, Clone)]
pub struct ProcAsound {
    root: PathBuf,
}

impl ProcAsound {
    /// Reads the real `/proc/asound`.
    pub fn new() -> ProcAsound {
        ProcAsound::at("/proc/asound")
    }

    /// Reads a tree of the same shape at `root`.
    pub fn at(root: impl AsRef<Path>) -> ProcAsound {
        ProcAsound {
            root: root.as_ref().to_path_buf(),
        }
    }

    fn read(&self, number: u32, file: &str) -> Option<String> {
        fs::read_to_string(self.root.join(format!("card{number}")).join(file))
            .ok()
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
    }
}

impl Default for ProcAsound {
    fn default() -> ProcAsound {
        ProcAsound::new()
    }
}

impl CardSource for ProcAsound {
    fn cards(&self) -> Vec<RawCard> {
        let Ok(list) = fs::read_to_string(self.root.join("cards")) else {
            return Vec::new();
        };
        parse_cards(&list)
            .into_iter()
            .map(|(number, id, name)| RawCard {
                number,
                id,
                name,
                usb_id: self.read(number, "usbid"),
                usb_bus: self.read(number, "usbbus"),
                streams: self.read(number, "stream0"),
            })
            .collect()
    }
}
