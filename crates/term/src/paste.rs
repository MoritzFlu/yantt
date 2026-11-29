//! Paste sanitising (invariant 20), shared in behaviour with `ui/src/terminal/sanitise.ts`
//! through the table in `testdata/sanitise.json`.

/// Makes `text` safe to paste into a terminal: removes ESC, C0 controls except
/// tab and newline (CRLF becomes LF; a lone CR is dropped), DEL, the C1 controls
/// U+0080..U+009F and the bracketed-paste markers (`[200~`, `[201~`, with or
/// without their ESC, also when removing one assembles another).
#[must_use]
pub fn sanitise_paste(text: &str) -> String {
    let mut s: String = text
        .replace("\r\n", "\n")
        .chars()
        .filter(|&c| !matches!(c, '\0'..='\u{8}' | '\u{b}'..='\u{1f}' | '\u{7f}'..='\u{9f}'))
        .collect();
    loop {
        let t = s.replace("[200~", "").replace("[201~", "");
        if t == s {
            return s;
        }
        s = t;
    }
}

/// The bytes of a paste of `text`: sanitised, wrapped in the bracketed-paste
/// markers when `bracketed`. Newlines stay LF (a stale-mode paste into a shell
/// that does not bracket must not press Enter, which CR would). Never ends in Enter.
///
/// # Errors
/// Multi-line text while bracketed mode is not known to be on.
pub fn paste_bytes(text: &str, bracketed: bool) -> Result<Vec<u8>, &'static str> {
    let clean = sanitise_paste(text);
    if !bracketed {
        if clean.contains('\n') {
            return Err(
                "bracketed paste is not enabled in this terminal, so a multi-line paste is refused",
            );
        }
        return Ok(clean.into_bytes());
    }
    let mut v = b"\x1b[200~".to_vec();
    v.extend_from_slice(clean.as_bytes());
    v.extend_from_slice(b"\x1b[201~");
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_table() {
        let t: Vec<(String, String, String)> =
            serde_json::from_str(include_str!("../testdata/sanitise.json")).unwrap();
        assert!(t.len() >= 11);
        for (name, input, want) in t {
            assert_eq!(sanitise_paste(&input), want, "{name}");
        }
    }

    #[test]
    fn bracketed_keeps_lf_and_ends_inside() {
        let b = paste_bytes("a\nb\n", true).unwrap();
        assert_eq!(b, b"\x1b[200~a\nb\n\x1b[201~");
        assert!(!b.contains(&b'\r'));
    }

    #[test]
    fn unbracketed_multiline_refused() {
        assert!(paste_bytes("a\nb", false).is_err());
        assert_eq!(paste_bytes("a\x1b[201~b", false).unwrap(), b"ab");
    }
}
