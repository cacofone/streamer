//! Reading Ogg pages from a byte stream that arrives in pieces.
//!
//! Only what is needed to carry FLAC is here: finding pages, resynchronizing after garbage, and
//! cutting a page's data into packets. Checksums are not verified: the stream comes over TCP.

/// The most data kept while waiting for a page to complete; more means the data is not Ogg.
const MAX_BUFFER: usize = 1024 * 1024;
const MAX_PAGE: usize = 27 + 255 + 255 * 255;

/// One Ogg page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Page {
    /// Bit 0: the first packet continues one from the previous page. Bit 1: first page of a
    /// logical stream. Bit 2: last page of a logical stream.
    pub header_type: u8,
    /// The serial number of the logical stream the page belongs to.
    pub serial: u32,
    /// The lacing values, one per segment.
    pub segments: Vec<u8>,
    /// The data of all segments.
    pub payload: Vec<u8>,
}

impl Page {
    /// The first packet continues one from the previous page.
    pub(crate) fn continued(&self) -> bool {
        self.header_type & 0x01 != 0
    }

    /// The first page of a logical stream.
    pub(crate) fn first(&self) -> bool {
        self.header_type & 0x02 != 0
    }
}

/// Collects bytes and hands out the pages in them.
#[derive(Debug, Default)]
pub(crate) struct PageReader {
    buffer: Vec<u8>,
    /// How many bytes were skipped to find the next page.
    pub skipped: usize,
}

impl PageReader {
    /// A reader with nothing in it.
    pub(crate) fn new() -> PageReader {
        PageReader::default()
    }

    /// Adds received bytes.
    pub(crate) fn push(&mut self, data: &[u8]) {
        self.buffer.extend_from_slice(data);
    }

    /// The next complete page, or `None` when more bytes are needed.
    pub(crate) fn next_page(&mut self) -> Option<Page> {
        loop {
            // find the capture pattern, dropping what comes before it
            let Some(start) = find(&self.buffer, b"OggS") else {
                // keep the last 3 bytes: they may be the start of the pattern
                let keep = self.buffer.len().min(3);
                let drop = self.buffer.len() - keep;
                self.skipped += drop;
                self.buffer.drain(..drop);
                return None;
            };
            if start > 0 {
                self.skipped += start;
                self.buffer.drain(..start);
            }
            if self.buffer.len() < 27 {
                return None;
            }
            // version 0 only; anything else is a false match
            if self.buffer[4] != 0 {
                self.skipped += 1;
                self.buffer.drain(..1);
                continue;
            }
            let segment_count = usize::from(self.buffer[26]);
            if self.buffer.len() < 27 + segment_count {
                return None;
            }
            let segments = self.buffer[27..27 + segment_count].to_vec();
            let payload_len: usize = segments.iter().map(|&s| usize::from(s)).sum();
            let total = 27 + segment_count + payload_len;
            debug_assert!(total <= MAX_PAGE);
            if self.buffer.len() < total {
                if self.buffer.len() > MAX_BUFFER {
                    self.skipped += 1;
                    self.buffer.drain(..1);
                    continue;
                }
                return None;
            }
            let page = Page {
                header_type: self.buffer[5],
                serial: u32::from_le_bytes([
                    self.buffer[14],
                    self.buffer[15],
                    self.buffer[16],
                    self.buffer[17],
                ]),
                segments,
                payload: self.buffer[27 + segment_count..total].to_vec(),
            };
            self.buffer.drain(..total);
            return Some(page);
        }
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Cuts the data of pages into packets. A packet may span pages: it goes on while the lacing
/// values are 255.
#[derive(Debug, Default)]
pub(crate) struct PacketReader {
    partial: Vec<u8>,
    /// Set after a page that ended in the middle of a packet.
    open: bool,
}

impl PacketReader {
    /// A reader with nothing in it.
    pub(crate) fn new() -> PacketReader {
        PacketReader::default()
    }

    /// Forgets a packet that was not finished (a new logical stream begins).
    pub(crate) fn reset(&mut self) {
        self.partial.clear();
        self.open = false;
    }

    /// The packets that `page` completes. The start of a packet whose beginning was missed (the
    /// stream was joined in the middle) is dropped.
    pub(crate) fn packets(&mut self, page: &Page) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        // a continued packet whose start was never seen cannot be used
        let mut skipping = page.continued() && !self.open;
        let mut offset = 0;
        for &lace in &page.segments {
            let end = offset + usize::from(lace);
            if !skipping {
                self.partial.extend_from_slice(&page.payload[offset..end]);
            }
            offset = end;
            if lace < 255 {
                if skipping {
                    skipping = false;
                } else {
                    out.push(std::mem::take(&mut self.partial));
                }
                self.open = false;
            } else {
                self.open = !skipping;
            }
        }
        out
    }
}

#[cfg(test)]
pub(crate) mod testing {
    /// An Ogg page with exactly these lacing values and data.
    pub(crate) fn raw_page(
        header_type: u8,
        serial: u32,
        segments: &[u8],
        payload: &[u8],
    ) -> Vec<u8> {
        let mut out = b"OggS".to_vec();
        out.push(0);
        out.push(header_type);
        out.extend_from_slice(&[0; 8]);
        out.extend_from_slice(&serial.to_le_bytes());
        out.extend_from_slice(&[0; 8]);
        out.push(segments.len() as u8);
        out.extend_from_slice(segments);
        out.extend_from_slice(payload);
        out
    }

    /// An Ogg page with the given packets, each complete in this page (up to 255 segments).
    pub(crate) fn page(header_type: u8, serial: u32, packets: &[&[u8]]) -> Vec<u8> {
        let mut segments = Vec::new();
        let mut payload = Vec::new();
        for packet in packets {
            let mut left = packet.len();
            loop {
                let lace = left.min(255);
                segments.push(lace as u8);
                left -= lace;
                if lace < 255 {
                    break;
                }
            }
            payload.extend_from_slice(packet);
        }
        let mut out = b"OggS".to_vec();
        out.push(0);
        out.push(header_type);
        out.extend_from_slice(&[0; 8]);
        out.extend_from_slice(&serial.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&[0; 4]);
        out.push(segments.len() as u8);
        out.extend_from_slice(&segments);
        out.extend_from_slice(&payload);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{page, raw_page};
    use super::*;

    #[test]
    fn pages_are_found_across_pieces_of_data() {
        let bytes = [page(2, 7, &[b"abc"]), page(0, 7, &[b"de", b"f"])].concat();
        let mut reader = PageReader::new();
        let mut pages = Vec::new();
        for piece in bytes.chunks(5) {
            reader.push(piece);
            while let Some(p) = reader.next_page() {
                pages.push(p);
            }
        }
        assert_eq!(pages.len(), 2);
        assert!(pages[0].first() && pages[0].serial == 7);
        assert_eq!(pages[1].segments, [2, 1]);
        assert_eq!(pages[1].payload, b"def");
    }

    #[test]
    fn garbage_before_a_page_is_skipped() {
        let mut reader = PageReader::new();
        reader.push(b"junkjunk");
        reader.push(&page(0, 1, &[b"x"]));
        assert_eq!(reader.next_page().unwrap().payload, b"x");
        assert_eq!(reader.skipped, 8);
    }

    #[test]
    fn a_packet_can_span_pages() {
        let long = vec![9u8; 300];
        // 255 means "the packet goes on", so the first page ends without finishing it
        let first = raw_page(0, 1, &[255], &long[..255]);
        let second = raw_page(1, 1, &[45], &long[255..]);
        let mut reader = PageReader::new();
        reader.push(&first);
        reader.push(&second);
        let mut packets = PacketReader::new();
        let mut all = Vec::new();
        while let Some(p) = reader.next_page() {
            all.extend(packets.packets(&p));
        }
        assert_eq!(all, [long]);
    }

    #[test]
    fn the_start_of_a_packet_that_was_missed_is_dropped() {
        // joined in the middle: the page continues a packet whose start we never saw
        let continued = page(1, 1, &[b"tail", b"whole"]);
        let mut reader = PageReader::new();
        reader.push(&continued);
        let mut packets = PacketReader::new();
        let page = reader.next_page().unwrap();
        assert_eq!(packets.packets(&page), [b"whole".to_vec()]);
    }
}
