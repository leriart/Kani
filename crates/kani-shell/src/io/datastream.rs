//! Pure stream parser state shared by `DataStream`, `SplitParser` and
//! `StdioCollector`.
//!
//! The models mirror Quickshell's `DataStreamParser` contract: bytes are fed
//! incrementally, delimiters may span arbitrary chunk boundaries, and the
//! stream end flushes trailing data where appropriate.

/// Incremental delimiter splitter.
#[derive(Debug, Clone)]
pub struct SplitBuffer {
    marker: Vec<u8>,
    pending: Vec<u8>,
}

impl Default for SplitBuffer {
    fn default() -> Self {
        Self::new(b"\n")
    }
}

impl SplitBuffer {
    pub fn new(marker: impl AsRef<[u8]>) -> Self {
        Self {
            marker: marker.as_ref().to_vec(),
            pending: Vec::new(),
        }
    }

    pub fn marker(&self) -> &[u8] {
        &self.marker
    }

    pub fn set_marker(&mut self, marker: impl AsRef<[u8]>) {
        self.marker = marker.as_ref().to_vec();
    }

    /// Bytes waiting for a delimiter or stream end.
    pub fn pending(&self) -> &[u8] {
        &self.pending
    }

    /// Discard any buffered partial chunk.
    pub fn clear(&mut self) {
        self.pending.clear();
    }

    /// Feed a chunk and return every complete delimited piece.
    ///
    /// An empty marker behaves like Quickshell: the previous buffered chunk
    /// (if any) is emitted first, then the incoming chunk itself.
    pub fn push(&mut self, incoming: &[u8]) -> Vec<Vec<u8>> {
        if self.marker.is_empty() {
            let mut out = Vec::new();
            if !self.pending.is_empty() {
                out.push(std::mem::take(&mut self.pending));
            }
            out.push(incoming.to_vec());
            return out;
        }
        self.pending.extend_from_slice(incoming);
        let mut out = Vec::new();
        let marker_len = self.marker.len();
        let mut start = 0usize;
        // Scan the combined buffer once and slice completed lines instead of
        // draining from the front on every delimiter: front-draining is O(n^2)
        // for large single chunks (e.g. a multi-megabyte icon-index dump).
        while let Some(relative) = find_subslice(&self.pending[start..], &self.marker) {
            let position = start + relative;
            out.push(self.pending[start..position].to_vec());
            start = position + marker_len;
        }
        if start > 0 {
            self.pending.drain(..start);
        }
        out
    }

    /// Reparse buffered bytes after a delimiter change, returning completed
    /// pieces under the new delimiter (the remaining partial stays buffered).
    pub fn reparse(&mut self) -> Vec<Vec<u8>> {
        let buffered = std::mem::take(&mut self.pending);
        self.push(&buffered)
    }

    /// Flush a remaining partial chunk at stream end.
    pub fn finish(&mut self) -> Option<Vec<u8>> {
        let remaining = std::mem::take(&mut self.pending);
        (!remaining.is_empty()).then_some(remaining)
    }
}

/// Incremental byte collector used by `StdioCollector`.
#[derive(Debug, Clone)]
pub struct CollectorBuffer {
    data: Vec<u8>,
    wait_for_end: bool,
}

impl Default for CollectorBuffer {
    fn default() -> Self {
        Self {
            data: Vec::new(),
            wait_for_end: true,
        }
    }
}

impl CollectorBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn wait_for_end(&self) -> bool {
        self.wait_for_end
    }

    pub fn set_wait_for_end(&mut self, wait: bool) {
        self.wait_for_end = wait;
    }

    /// Append bytes. Returns true when the exposed `data`/`text` properties
    /// changed (i.e. `wait_for_end` is false).
    pub fn push(&mut self, incoming: &[u8]) -> bool {
        self.data.extend_from_slice(incoming);
        !self.wait_for_end
    }

    /// Finish the stream. Returns true when `data`/`text` changed at end.
    pub fn finish(&mut self) -> bool {
        self.wait_for_end
    }

    pub fn clear(&mut self) {
        self.data.clear();
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_handles_markers_across_chunks_and_empty_lines() {
        let mut split = SplitBuffer::new("\n");
        assert_eq!(split.push(b"one\ntw"), vec![b"one".to_vec()]);
        assert_eq!(split.pending(), b"tw");
        let out = split.push(b"o\n\nthree");
        assert_eq!(out, vec![b"two".to_vec(), Vec::new()]);
        assert_eq!(split.pending(), b"three");
        assert_eq!(split.finish(), Some(b"three".to_vec()));
        assert_eq!(split.finish(), None);
    }

    #[test]
    fn split_supports_multibyte_markers_and_reparse() {
        let mut split = SplitBuffer::new("::");
        let out = split.push(b"a:b::c:d");
        assert_eq!(out, vec![b"a:b".to_vec()]);
        assert_eq!(split.pending(), b"c:d");
        split.set_marker(":");
        assert_eq!(split.reparse(), vec![b"c".to_vec()]);
        assert_eq!(split.pending(), b"d");
    }

    #[test]
    fn split_empty_marker_emits_chunks() {
        let mut split = SplitBuffer::new("");
        assert_eq!(split.push(b"abc"), vec![b"abc".to_vec()]);
        assert_eq!(split.push(b"def"), vec![b"def".to_vec()]);
        assert_eq!(split.finish(), None);
    }

    #[test]
    fn collector_respects_wait_for_end() {
        let mut collector = CollectorBuffer::new();
        assert!(!collector.push(b"a"));
        assert_eq!(collector.data(), b"a");
        assert!(collector.finish());
        assert_eq!(collector.data(), b"a");

        let mut streaming = CollectorBuffer::new();
        streaming.set_wait_for_end(false);
        assert!(streaming.push(b"a"));
        assert!(streaming.push(b"b"));
        assert_eq!(streaming.data(), b"ab");
        assert!(!streaming.finish());
    }
}

#[cfg(test)]
mod large_chunk_tests {
    use super::*;

    #[test]
    fn split_large_single_chunk_returns_every_line_once() {
        let mut input = Vec::new();
        for i in 0..20000 {
            input.extend_from_slice(format!("line-{i}\n").as_bytes());
        }
        let mut split = SplitBuffer::new("\n");
        let lines = split.push(&input);
        assert_eq!(lines.len(), 20000);
        assert_eq!(lines[0], b"line-0");
        assert_eq!(lines[19999], b"line-19999");
        assert!(split.pending().is_empty());
        assert!(split.finish().is_none());
    }
}
