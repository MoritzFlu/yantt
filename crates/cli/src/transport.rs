//! Reaching the operations: through the app's socket, or directly on the files.
//!
//! Decision (`XDG_RUNTIME_DIR` unset: direct, no lock):
//! 1. connect to `<runtime>/yantt/<hash>.sock`;
//! 2. connected: hello, version check (mismatch: exit 4), then requests;
//! 3. `ENOENT` / `ECONNREFUSED`: try the non-blocking `flock` on `<hash>.lock`.
//!    Held means the app runs without a usable socket: exit 4. Otherwise run
//!    directly and keep the lock for the whole run, so an app starting meanwhile
//!    waits for or refuses to start next to us instead of racing our writes.

use serde_json::Value;
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use yantt_ops::OpsError;
use yantt_ops::wire::{Hello, ReplyEnvelope, lock_path, negotiate, socket_dir, socket_path};

/// Failure of the transport itself (not of an operation).
#[derive(Debug)]
pub enum TransportError {
    /// Exit 4.
    Unavailable(String),
    /// Exit 5.
    Io(String),
}

/// How requests are served.
pub enum Transport {
    /// Running app behind a socket.
    Socket(Conn),
    /// In process; the file is the held lock (if any).
    Direct(#[allow(dead_code)] Option<File>),
}

/// A handshaken connection.
pub struct Conn {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    v: u32,
    next_id: u64,
}

fn ctx(what: &str) -> impl Fn(io::Error) -> TransportError + '_ {
    move |e| TransportError::Io(format!("{what}: {e}"))
}

impl Conn {
    fn handshake(stream: UnixStream, client: Option<String>) -> Result<Self, TransportError> {
        let writer = stream.try_clone().map_err(ctx("socket"))?;
        let mut c = Self {
            reader: BufReader::new(stream),
            writer,
            v: 0,
            next_id: 1,
        };
        let mine = Hello::current(env!("CARGO_PKG_VERSION")).with_client(client);
        c.send(&serde_json::to_value(&mine).expect("hello serialises"))?;
        let line = c.read_line()?;
        let theirs: Hello = serde_json::from_str(&line).map_err(|_| {
            TransportError::Unavailable(
                "unexpected answer from the app: restart app or update CLI".into(),
            )
        })?;
        match negotiate(&mine, &theirs) {
            Some(v) => c.v = v,
            None => {
                return Err(TransportError::Unavailable(format!(
                    "incompatible protocol (app {} speaks {}-{}, CLI {} speaks {}-{}): restart app or update CLI",
                    theirs.app_version,
                    theirs.proto_min,
                    theirs.proto_max,
                    mine.app_version,
                    mine.proto_min,
                    mine.proto_max
                )));
            }
        }
        Ok(c)
    }

    fn send(&mut self, v: &Value) -> Result<(), TransportError> {
        let mut s = v.to_string();
        s.push('\n');
        self.writer
            .write_all(s.as_bytes())
            .and_then(|()| self.writer.flush())
            .map_err(ctx("socket write"))
    }

    fn read_line(&mut self) -> Result<String, TransportError> {
        let mut line = String::new();
        match self.reader.read_line(&mut line) {
            Ok(0) => Err(TransportError::Unavailable(
                "app closed the connection".into(),
            )),
            Ok(_) => Ok(line),
            Err(e) => Err(TransportError::Unavailable(format!("socket read: {e}"))),
        }
    }

    /// Sends one request object, returns the `ok` value or the operation error.
    pub fn call(&mut self, req: &Value) -> Result<Result<Value, OpsError>, TransportError> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&serde_json::json!({ "v": self.v, "id": id, "req": req }))?;
        let line = self.read_line()?;
        let raw: Value = serde_json::from_str(&line)
            .map_err(|e| TransportError::Unavailable(format!("bad reply: {e}")))?;
        if raw.get("id").and_then(Value::as_u64) != Some(id) {
            return Err(TransportError::Unavailable("reply id mismatch".into()));
        }
        if let Some(ok) = raw.get("ok") {
            return Ok(Ok(ok.clone()));
        }
        let reply: ReplyEnvelope = serde_json::from_value(raw)
            .map_err(|e| TransportError::Unavailable(format!("bad reply: {e}")))?;
        reply
            .into_result()
            .map(|_| Ok(Value::Null))
            .or_else(|e| Ok(Err(e)))
    }
}

/// Picks the transport for `root` (canonical).
pub fn connect(
    root: &Path,
    runtime_dir: Option<&Path>,
    client: Option<String>,
) -> Result<Transport, TransportError> {
    let Some(rt) = runtime_dir else {
        return Ok(Transport::Direct(None));
    };
    let sock = socket_path(rt, root);
    match UnixStream::connect(&sock) {
        Ok(s) => return Conn::handshake(s, client).map(Transport::Socket),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) => {}
        Err(e) => {
            return Err(TransportError::Unavailable(format!(
                "cannot connect to {}: {e}",
                sock.display()
            )));
        }
    }
    Ok(Transport::Direct(take_lock(rt, root)?))
}

fn take_lock(rt: &Path, root: &Path) -> Result<Option<File>, TransportError> {
    let dir: PathBuf = socket_dir(rt);
    if std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .is_err()
    {
        return Ok(None);
    }
    let Ok(file) = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path(rt, root))
    else {
        return Ok(None);
    };
    match rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(Some(file)),
        Err(e) if e == rustix::io::Errno::WOULDBLOCK => Err(TransportError::Unavailable(
            "the app is running for this vault but its socket is missing: restart the app".into(),
        )),
        Err(_) => Ok(None),
    }
}
