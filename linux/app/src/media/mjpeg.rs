//! Camera pictures that keep coming over one web request, which is how Home Assistant passes on a camera entity.

use bytes::{Buf, Bytes, BytesMut};

/// Takes the pictures out of a `multipart/x-mixed-replace` answer.
pub struct Parts {
    boundary: Vec<u8>,
    waiting: BytesMut,
}

const MAX_PART: usize = 16 * 1024 * 1024;

impl Parts {
    /// None when the answer is something else.
    pub fn of(content_type: &str) -> Option<Self> {
        let (kind, details) = content_type.split_once(';')?;
        if !kind.trim().eq_ignore_ascii_case("multipart/x-mixed-replace") {
            return None;
        }
        let boundary = details.split(';').find_map(|d| {
            let (key, value) = d.split_once('=')?;
            key.trim().eq_ignore_ascii_case("boundary").then(|| value.trim().trim_matches('"'))
        })?;
        // many cameras already put the dashes in the name
        Some(Self { boundary: format!("--{}", boundary.trim_start_matches("--")).into(), waiting: BytesMut::new() })
    }

    /// The pictures that are complete now, or None when this is no longer a stream of pictures.
    pub fn push(&mut self, data: &[u8]) -> Option<Vec<Bytes>> {
        self.waiting.extend_from_slice(data);
        let mut whole = vec![];
        while let Some(part) = self.next() {
            whole.push(part);
        }
        (self.waiting.len() <= MAX_PART).then_some(whole)
    }

    fn next(&mut self) -> Option<Bytes> {
        let start = find(&self.waiting, &self.boundary)?;
        let headers_start = start + self.boundary.len();
        let headers_end = headers_start + find(&self.waiting[headers_start..], b"\r\n\r\n")?;
        let headers = String::from_utf8_lossy(&self.waiting[headers_start..headers_end]).into_owned();
        let body = headers_end + 4;
        let length = headers.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim().eq_ignore_ascii_case("content-length").then(|| value.trim().parse::<usize>().ok())?
        });
        let end = match length {
            Some(length) => body.checked_add(length).filter(|end| *end <= self.waiting.len())?,
            // the line break before the next boundary belongs to the boundary
            None => body + find(&self.waiting[body..], &self.boundary)?,
        };
        self.waiting.advance(body);
        let part = self.waiting.split_to(end - body).freeze();
        Some(if length.is_none() && part.ends_with(b"\r\n") { part.slice(..part.len() - 2) } else { part })
    }
}

fn find(data: &[u8], what: &[u8]) -> Option<usize> {
    data.windows(what.len()).position(|w| w == what)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(parts: &mut Parts, data: &[u8], step: usize) -> Vec<Bytes> {
        data.chunks(step).flat_map(|c| parts.push(c).unwrap()).collect()
    }

    #[test]
    fn pictures_come_out_whole_however_they_arrive() {
        let data = b"--frame\r\nContent-Type: image/jpeg\r\nContent-Length: 9\r\n\r\n--frame\r\n\r\n--frame\r\ncontent-length: 2\r\n\r\nhi\r\n";
        for step in [1, 7, 1000] {
            let mut parts = Parts::of("multipart/x-mixed-replace; boundary=frame").unwrap();
            assert_eq!(all(&mut parts, data, step), [&b"--frame\r\n"[..], b"hi"], "step {step}");
        }
    }

    #[test]
    fn a_length_is_not_needed() {
        let mut parts = Parts::of("Multipart/X-Mixed-Replace;boundary=\"--x\"").unwrap();
        assert_eq!(all(&mut parts, b"--x\r\nA: b\r\n\r\none\r\n--x\r\nA: b\r\n\r\ntwo\r\n--x", 5), [&b"one"[..], b"two"]);
    }

    #[test]
    fn other_answers_are_left_alone() {
        assert!(Parts::of("text/html; charset=utf-8").is_none());
        assert!(Parts::of("image/jpeg").is_none());
    }
}
