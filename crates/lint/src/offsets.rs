//! Byte offset to UTF-16 offset conversion (CodeMirror counts UTF-16 code units).

/// Maps byte offsets of one text to UTF-16 code-unit offsets.
pub struct Utf16Map {
    /// `(byte, utf16)` at every char boundary that starts a char, plus the end.
    points: Vec<(usize, usize)>,
    ascii: bool,
}

impl Utf16Map {
    #[must_use]
    pub fn new(text: &str) -> Self {
        if text.is_ascii() {
            return Self {
                points: vec![(text.len(), text.len())],
                ascii: true,
            };
        }
        let mut points = Vec::with_capacity(text.len() / 2);
        let mut u = 0;
        for (b, c) in text.char_indices() {
            points.push((b, u));
            u += c.len_utf16();
        }
        points.push((text.len(), u));
        Self {
            points,
            ascii: false,
        }
    }

    /// UTF-16 offset of byte offset `b` (rounded down to a char boundary).
    #[must_use]
    pub fn at(&self, b: usize) -> usize {
        if self.ascii {
            return b.min(self.points[0].0);
        }
        match self.points.binary_search_by_key(&b, |p| p.0) {
            Ok(i) => self.points[i].1,
            Err(0) => 0,
            Err(i) => self.points[i - 1].1,
        }
    }

    /// Total length in UTF-16 units.
    #[must_use]
    pub fn len16(&self) -> usize {
        self.points.last().map_or(0, |p| p.1)
    }
}

/// The UTF-16 slice `[from, to)` of `s` (lossy at surrogate cuts).
#[must_use]
pub fn slice16(s: &str, from: usize, to: usize) -> String {
    let u: Vec<u16> = s.encode_utf16().collect();
    let to = to.min(u.len());
    let from = from.min(to);
    String::from_utf16_lossy(&u[from..to])
}

/// UTF-16 offset of the code point index `cp`.
#[must_use]
pub fn cp_to_utf16(s: &str, cp: usize) -> usize {
    s.chars().take(cp).map(char::len_utf16).sum()
}
