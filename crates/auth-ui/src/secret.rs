//! Password buffer: allocated once (so typing never leaves copies behind on reallocation)
//! and overwritten with zeros when cleared or dropped.

const CAPACITY_BYTES: usize = 512;

pub struct Secret {
    bytes: Vec<u8>,
}

impl Default for Secret {
    fn default() -> Self {
        Self { bytes: Vec::with_capacity(CAPACITY_BYTES) }
    }
}

impl Secret {
    /// Appends the printable part of `text`; input beyond the capacity is dropped.
    pub fn push(&mut self, text: &str) {
        for ch in text.chars().filter(|ch| !ch.is_control()) {
            if self.bytes.len() + ch.len_utf8() > CAPACITY_BYTES {
                return;
            }
            self.bytes.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
        }
    }

    pub fn pop(&mut self) {
        let Some(last) = self.as_str().chars().next_back() else { return };
        let keep = self.bytes.len() - last.len_utf8();
        wipe(&mut self.bytes[keep..]);
        self.bytes.truncate(keep);
    }

    pub fn clear(&mut self) {
        wipe(&mut self.bytes);
        self.bytes.clear();
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes).unwrap_or_default()
    }

    pub fn char_count(&self) -> usize {
        self.as_str().chars().count()
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut self.bytes);
    }
}

fn wipe(bytes: &mut [u8]) {
    for byte in bytes {
        // SAFETY: `byte` is a valid, exclusive reference; volatile keeps the write from being optimised away.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_whole_characters_and_ignores_controls() {
        let mut secret = Secret::default();
        secret.push("pä\r\u{1b}ß");
        assert_eq!(secret.as_str(), "päß");
        secret.pop();
        assert_eq!((secret.as_str(), secret.char_count()), ("pä", 2));
        secret.clear();
        assert!(secret.is_empty());
    }

    #[test]
    fn never_reallocates() {
        let mut secret = Secret::default();
        let start = secret.bytes.as_ptr();
        secret.push(&"x".repeat(CAPACITY_BYTES * 2));
        assert_eq!(secret.char_count(), CAPACITY_BYTES);
        assert_eq!(secret.bytes.as_ptr(), start);
    }
}
