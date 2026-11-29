//! Wire types of the local socket protocol shared by the app (server) and the CLI.
//!
//! Framing: one JSON object per line (UTF-8, `\n`-terminated), over a Unix socket at
//! [`socket_path`]. The client opens with a [`Hello`] line; the server answers with
//! its own [`Hello`]. If the version ranges do not overlap ([`negotiate`]) the client
//! stops. After that every line is a [`RequestEnvelope`], answered by exactly one
//! [`ReplyEnvelope`] with the same `id`.

use crate::{OpsError, PROTO, PROTO_MAX, Request, Response};
use serde::{Deserialize, Serialize};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// First line of a connection, sent by both sides.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    /// Lowest protocol version the sender speaks.
    pub proto_min: u32,
    /// Highest protocol version the sender speaks.
    pub proto_max: u32,
    /// Version of the sending program.
    pub app_version: String,
    /// Name the client gives itself (`--as`, `YANTT_CLIENT`, parent process name);
    /// absent from older clients and from servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
}

/// Longest accepted client name (characters).
pub const MAX_CLIENT: usize = 64;

/// A client name as shown to the user: control characters dropped, trimmed,
/// at most [`MAX_CLIENT`] characters; `None` if nothing is left.
pub fn clean_client(name: &str) -> Option<String> {
    let s: String = name.chars().filter(|c| !c.is_control()).collect();
    let s: String = s.trim().chars().take(MAX_CLIENT).collect();
    (!s.is_empty()).then_some(s)
}

impl Hello {
    /// Hello for this build of the ops crate.
    pub fn current(app_version: &str) -> Self {
        Self {
            proto_min: PROTO,
            proto_max: PROTO_MAX,
            app_version: app_version.to_owned(),
            client: None,
        }
    }

    /// The same hello, naming the client.
    pub fn with_client(mut self, client: Option<String>) -> Self {
        self.client = client.as_deref().and_then(clean_client);
        self
    }
}

/// Highest version both sides speak, `None` if the ranges do not overlap.
pub fn negotiate(a: &Hello, b: &Hello) -> Option<u32> {
    let hi = a.proto_max.min(b.proto_max);
    (hi >= a.proto_min.max(b.proto_min)).then_some(hi)
}

/// A request line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestEnvelope {
    /// Negotiated protocol version.
    pub v: u32,
    /// Chosen by the client, echoed in the reply.
    pub id: u64,
    /// The operation.
    pub req: Request,
}

/// A reply line: exactly one of `ok` and `err` is set.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplyEnvelope {
    /// Protocol version.
    pub v: u32,
    /// Id of the request.
    pub id: u64,
    /// Success.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ok: Option<Response>,
    /// Failure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub err: Option<OpsError>,
}

impl ReplyEnvelope {
    /// Wraps a result.
    pub fn new(v: u32, id: u64, r: Result<Response, OpsError>) -> Self {
        match r {
            Ok(ok) => Self {
                v,
                id,
                ok: Some(ok),
                err: None,
            },
            Err(err) => Self {
                v,
                id,
                ok: None,
                err: Some(err),
            },
        }
    }

    /// The wrapped result; a reply with neither field is an error.
    pub fn into_result(self) -> Result<Response, OpsError> {
        match (self.ok, self.err) {
            (Some(ok), None) => Ok(ok),
            (_, Some(err)) => Err(err),
            (None, None) => Err(OpsError::Io {
                msg: "empty reply".into(),
            }),
        }
    }
}

/// First 16 hex digits of the blake3 hash of the (canonical) vault root bytes.
pub fn vault_hash(root: &Path) -> String {
    blake3::hash(root.as_os_str().as_bytes()).to_hex()[..16].to_owned()
}

/// Directory holding socket and lock file: `<runtime_dir>/yantt`.
pub fn socket_dir(runtime_dir: &Path) -> PathBuf {
    runtime_dir.join("yantt")
}

/// `<runtime_dir>/yantt/<hash>.sock`. `root` must be canonical.
pub fn socket_path(runtime_dir: &Path, root: &Path) -> PathBuf {
    socket_dir(runtime_dir).join(format!("{}.sock", vault_hash(root)))
}

/// `<runtime_dir>/yantt/<hash>.lock`: held (flock) by whoever works on the vault.
pub fn lock_path(runtime_dir: &Path, root: &Path) -> PathBuf {
    socket_dir(runtime_dir).join(format!("{}.lock", vault_hash(root)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_16_hex_and_stable() {
        let h = vault_hash(Path::new("/home/u/notes"));
        assert_eq!(h.len(), 16);
        assert!(h.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(h, blake3::hash(b"/home/u/notes").to_hex()[..16]);
        assert_ne!(h, vault_hash(Path::new("/home/u/notes2")));
        assert_eq!(
            socket_path(Path::new("/run/user/1"), Path::new("/n")),
            PathBuf::from(format!(
                "/run/user/1/yantt/{}.sock",
                vault_hash(Path::new("/n"))
            ))
        );
    }

    #[test]
    fn negotiation() {
        let h = |a, b| Hello {
            proto_min: a,
            proto_max: b,
            app_version: String::new(),
            client: None,
        };
        assert_eq!(negotiate(&h(1, 1), &h(1, 3)), Some(1));
        assert_eq!(negotiate(&h(1, 2), &h(2, 5)), Some(2));
        assert_eq!(negotiate(&h(1, 1), &h(2, 2)), None);
    }

    #[test]
    fn hello_client_is_optional_and_cleaned() {
        let old: Hello =
            serde_json::from_str(r#"{"proto_min":1,"proto_max":1,"app_version":"t"}"#).unwrap();
        assert_eq!(old.client, None);
        assert_eq!(negotiate(&Hello::current("x"), &old), Some(1));
        let h = Hello::current("x").with_client(Some("  claude\n-code ".into()));
        assert_eq!(h.client.as_deref(), Some("claude-code"));
        let s = serde_json::to_string(&h).unwrap();
        assert_eq!(serde_json::from_str::<Hello>(&s).unwrap(), h);
        assert!(
            !serde_json::to_string(&Hello::current("x"))
                .unwrap()
                .contains("client")
        );
        assert_eq!(clean_client(" \t "), None);
        assert_eq!(clean_client(&"a".repeat(200)).unwrap().len(), MAX_CLIENT);
    }

    #[test]
    fn reply_round_trip() {
        let r = ReplyEnvelope::new(1, 7, Err(OpsError::Stale { current: None }));
        let s = serde_json::to_string(&r).unwrap();
        assert!(!s.contains("\"ok\""));
        let back: ReplyEnvelope = serde_json::from_str(&s).unwrap();
        assert_eq!(back, r);
    }
}
