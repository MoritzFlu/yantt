//! Document metadata needed to write a file back unchanged.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Line-ending style of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum Eol {
    /// `\n`.
    Lf,
    /// `\r\n`.
    Crlf,
    /// `\r`.
    Cr,
    /// More than one style occurs.
    Mixed,
}

impl Eol {
    /// Separator the editor must use. `Mixed` yields `"\n"`; the `'\r'` of CRLF
    /// lines stays in the text as a normal character.
    pub fn separator(self) -> &'static str {
        match self {
            Eol::Lf | Eol::Mixed => "\n",
            Eol::Crlf => "\r\n",
            Eol::Cr => "\r",
        }
    }
}

/// Facts about a file needed to write it back unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DocMeta {
    /// Line-ending style.
    pub eol: Eol,
    /// Whether the file starts with a UTF-8 BOM.
    pub bom: bool,
    /// Whether the content ends with a line terminator.
    pub final_newline: bool,
}

/// Identifier of an open document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[ts(export, type = "number")]
pub struct DocId(pub u32);

/// Detects metadata from raw file bytes.
pub fn detect(bytes: &[u8]) -> DocMeta {
    let bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
    let c = if bom { &bytes[3..] } else { bytes };
    let (mut crlf, mut cr, mut lf) = (0usize, 0usize, 0usize);
    for (i, &b) in c.iter().enumerate() {
        match b {
            b'\r' if c.get(i + 1) == Some(&b'\n') => crlf += 1,
            b'\r' => cr += 1,
            b'\n' if i > 0 && c[i - 1] == b'\r' => {}
            b'\n' => lf += 1,
            _ => {}
        }
    }
    let kinds = [crlf, cr, lf].iter().filter(|&&n| n > 0).count();
    let eol = match kinds {
        0 => Eol::Lf,
        1 if crlf > 0 => Eol::Crlf,
        1 if cr > 0 => Eol::Cr,
        1 => Eol::Lf,
        _ => Eol::Mixed,
    };
    DocMeta {
        eol,
        bom,
        final_newline: matches!(c.last(), Some(b'\n' | b'\r')),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eol_kinds() {
        assert_eq!(detect(b"a\nb\n").eol, Eol::Lf);
        assert_eq!(detect(b"a\r\nb\r\n").eol, Eol::Crlf);
        assert_eq!(detect(b"a\rb\r").eol, Eol::Cr);
        assert_eq!(detect(b"a\nb\r\nc").eol, Eol::Mixed);
        assert_eq!(detect(b"a\nb\rc").eol, Eol::Mixed);
        assert_eq!(detect(b"no newline").eol, Eol::Lf);
        assert_eq!(detect(b"a\r\r\n").eol, Eol::Mixed);
    }

    #[test]
    fn bom_and_empty() {
        let m = detect(b"\xEF\xBB\xBFa\r\n");
        assert!(m.bom && m.eol == Eol::Crlf && m.final_newline);
        assert_eq!(
            detect(b""),
            DocMeta {
                eol: Eol::Lf,
                bom: false,
                final_newline: false
            }
        );
        let m = detect(b"\xEF\xBB\xBF");
        assert!(m.bom && !m.final_newline && m.eol == Eol::Lf);
    }

    #[test]
    fn final_newline() {
        assert!(detect(b"a\n").final_newline);
        assert!(detect(b"a\r").final_newline);
        assert!(detect(b"a\r\n").final_newline);
        assert!(!detect(b"a\nb").final_newline);
    }

    #[test]
    fn separators() {
        assert_eq!(Eol::Lf.separator(), "\n");
        assert_eq!(Eol::Crlf.separator(), "\r\n");
        assert_eq!(Eol::Cr.separator(), "\r");
        assert_eq!(Eol::Mixed.separator(), "\n");
    }

    #[test]
    fn serde_names() {
        assert_eq!(serde_json::to_string(&Eol::Crlf).unwrap(), "\"crlf\"");
        let m = detect(b"a\n");
        assert_eq!(
            serde_json::to_string(&m).unwrap(),
            r#"{"eol":"lf","bom":false,"finalNewline":true}"#
        );
    }
}
