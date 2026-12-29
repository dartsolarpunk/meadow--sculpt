//! A small server-sent-events reader (the Messages API's streaming format).

use std::io::BufRead;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    /// The `event:` name (`message_start`, `content_block_delta`, …).
    pub event: String,
    /// The joined `data:` lines (JSON for this API).
    pub data: String,
}

/// Reads events one at a time from a byte stream.
pub struct SseReader<R> {
    reader: R,
    line: String,
}

/// Longest line accepted; the API's lines are a few kilobytes at most.
const MAX_LINE: usize = 16 * 1024 * 1024;

impl<R: BufRead> SseReader<R> {
    pub fn new(reader: R) -> Self {
        Self { reader, line: String::new() }
    }

    /// The next event, or `None` at the end of the stream.
    pub fn next_event(&mut self) -> std::io::Result<Option<SseEvent>> {
        let mut event = String::new();
        let mut data = String::new();
        let mut has_data = false;
        loop {
            self.line.clear();
            let n = self.reader.read_line(&mut self.line)?;
            if n == 0 {
                return Ok(has_data.then_some(SseEvent { event, data }));
            }
            if self.line.len() > MAX_LINE {
                return Err(std::io::Error::other("event stream line too long"));
            }
            let line = self.line.trim_end_matches(['\n', '\r']);
            if line.is_empty() {
                if has_data {
                    return Ok(Some(SseEvent { event, data }));
                }
                event.clear();
                continue;
            }
            if line.starts_with(':') {
                continue;
            }
            let (field, value) =
                line.split_once(':').map_or((line, ""), |(f, v)| (f, v.strip_prefix(' ').unwrap_or(v)));
            match field {
                "event" => event = value.to_owned(),
                "data" => {
                    if has_data {
                        data.push('\n');
                    }
                    data.push_str(value);
                    has_data = true;
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_events_comments_and_multiline_data() {
        let raw =
            ": keep-alive\n\nevent: ping\ndata: {\"type\":\"ping\"}\n\r\nevent: a\ndata: one\ndata: two\n\ndata: tail";
        let mut r = SseReader::new(raw.as_bytes());
        assert_eq!(
            r.next_event().unwrap(),
            Some(SseEvent { event: "ping".into(), data: "{\"type\":\"ping\"}".into() })
        );
        assert_eq!(r.next_event().unwrap(), Some(SseEvent { event: "a".into(), data: "one\ntwo".into() }));
        assert_eq!(r.next_event().unwrap(), Some(SseEvent { event: String::new(), data: "tail".into() }));
        assert_eq!(r.next_event().unwrap(), None);
    }
}
