//! Settle check: wait until an externally written file has stopped changing.

use crate::fs::{Fs, Stat};
use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;
use yantt_core_types::ContentHash;

/// Time source for the settle loop (a seam so tests need not sleep).
pub trait Clock: Send + Sync {
    /// Blocks for `d`.
    fn sleep(&self, d: Duration);
}

/// The real clock.
#[derive(Debug, Default, Clone, Copy)]
pub struct RealClock;

impl Clock for RealClock {
    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }
}

/// Outcome of [`settle`].
#[derive(Debug, PartialEq, Eq)]
pub enum Settled {
    /// Two reads agreed on content, length and mtime.
    Stable {
        /// The stable bytes.
        bytes: Vec<u8>,
        /// Their hash.
        hash: ContentHash,
    },
    /// The file does not exist.
    Gone,
    /// Still changing after the time limit; nothing may be auto-applied.
    Unsettled,
}

const STEP: Duration = Duration::from_millis(50);
const LIMIT: Duration = Duration::from_secs(2);

/// One observation of the file. Errors other than "not found" (a half-renamed
/// file, a permission blip) count as `Err`, which never agrees as stable.
#[derive(PartialEq, Eq)]
enum Sample {
    Missing,
    Failed,
    Present(ContentHash, Stat),
}

fn sample<F: Fs + ?Sized>(fs: &F, p: &Path) -> (Sample, Vec<u8>) {
    let bytes = match fs.read(p) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return (Sample::Missing, Vec::new()),
        Err(_) => return (Sample::Failed, Vec::new()),
    };
    match fs.stat(p) {
        Ok(st) => (Sample::Present(ContentHash::of(&bytes), st), bytes),
        Err(e) if e.kind() == ErrorKind::NotFound => (Sample::Missing, Vec::new()),
        Err(_) => (Sample::Failed, Vec::new()),
    }
}

/// Reads `p` until two reads 50 ms apart agree on hash, length and mtime, giving
/// up after 2 s ([`Settled::Unsettled`]). A file that is missing on both reads is
/// [`Settled::Gone`]. If the stable content is empty and `base_nonempty`, one
/// more agreeing read is required (an in-place writer may have truncated the
/// file and not yet written).
pub fn settle<F: Fs + ?Sized>(fs: &F, p: &Path, clock: &dyn Clock, base_nonempty: bool) -> Settled {
    let (mut prev, _) = sample(fs, p);
    let mut agree = 1u32;
    let mut waited = Duration::ZERO;
    while waited < LIMIT {
        clock.sleep(STEP);
        waited += STEP;
        let (cur, cur_bytes) = sample(fs, p);
        if cur == prev {
            agree += 1;
            let needed = match &cur {
                Sample::Present(_, st) if st.len == 0 && base_nonempty => 3,
                _ => 2,
            };
            if agree >= needed {
                match cur {
                    Sample::Present(hash, _) => {
                        return Settled::Stable {
                            bytes: cur_bytes,
                            hash,
                        };
                    }
                    Sample::Missing => return Settled::Gone,
                    Sample::Failed => {}
                }
            }
        } else {
            agree = 1;
        }
        prev = cur;
    }
    Settled::Unsettled
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::MemFs;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    type Script = Box<dyn FnMut(usize) + Send>;

    /// Records sleeps and runs a closure (with the 1-based sleep number) on each.
    struct FakeClock {
        slept: Mutex<Vec<Duration>>,
        script: Mutex<Script>,
    }

    impl FakeClock {
        fn new(script: impl FnMut(usize) + Send + 'static) -> Self {
            Self {
                slept: Mutex::new(Vec::new()),
                script: Mutex::new(Box::new(script)),
            }
        }
        fn total(&self) -> Duration {
            self.slept.lock().unwrap().iter().sum()
        }
        fn count(&self) -> usize {
            self.slept.lock().unwrap().len()
        }
    }

    impl Clock for FakeClock {
        fn sleep(&self, d: Duration) {
            let n = {
                let mut s = self.slept.lock().unwrap();
                s.push(d);
                s.len()
            };
            (self.script.lock().unwrap())(n);
        }
    }

    fn p() -> PathBuf {
        PathBuf::from("/a.md")
    }

    fn mem(content: &[u8]) -> Arc<MemFs> {
        let m = Arc::new(MemFs::new());
        m.write(&p(), content);
        m
    }

    #[test]
    fn stable_immediately() {
        let m = mem(b"hello");
        let c = FakeClock::new(|_| {});
        assert_eq!(
            settle(&*m, &p(), &c, true),
            Settled::Stable {
                bytes: b"hello".to_vec(),
                hash: ContentHash::of(b"hello")
            }
        );
        assert_eq!(c.count(), 1);
    }

    #[test]
    fn changing_twice_then_stable() {
        let m = mem(b"v0");
        let m2 = Arc::clone(&m);
        let c = FakeClock::new(move |n| {
            if n <= 2 {
                m2.write(&p(), format!("v{n}").as_bytes());
            }
        });
        let r = settle(&*m, &p(), &c, true);
        assert!(matches!(r, Settled::Stable { ref bytes, .. } if bytes == b"v2"));
        assert_eq!(c.count(), 3);
    }

    #[test]
    fn always_changing_is_unsettled_within_two_seconds() {
        let m = mem(b"x");
        let m2 = Arc::clone(&m);
        let c = FakeClock::new(move |n| m2.write(&p(), format!("v{n}").as_bytes()));
        assert_eq!(settle(&*m, &p(), &c, false), Settled::Unsettled);
        assert_eq!(c.total(), Duration::from_secs(2));
    }

    #[test]
    fn gone() {
        let m = MemFs::new();
        let c = FakeClock::new(|_| {});
        assert_eq!(settle(&m, &p(), &c, true), Settled::Gone);
    }

    #[test]
    fn empty_over_nonempty_needs_extra_read() {
        let m = mem(b"");
        let c = FakeClock::new(|_| {});
        assert!(matches!(
            settle(&*m, &p(), &c, false),
            Settled::Stable { .. }
        ));
        assert_eq!(c.count(), 1);
        let c = FakeClock::new(|_| {});
        assert!(matches!(
            settle(&*m, &p(), &c, true),
            Settled::Stable { .. }
        ));
        assert_eq!(c.count(), 2);
        // The writer fills the file during the extra wait: not accepted as empty.
        let m2 = Arc::clone(&m);
        let c = FakeClock::new(move |n| {
            if n == 2 {
                m2.write(&p(), b"real");
            }
        });
        let r = settle(&*m, &p(), &c, true);
        assert!(matches!(r, Settled::Stable { ref bytes, .. } if bytes == b"real"));
    }
}
