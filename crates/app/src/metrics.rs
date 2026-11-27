//! Process memory metrics read from `/proc` (Linux).

/// Parses the `VmRSS:` line (in kiB) of a `/proc/<pid>/status` text.
fn parse_vmrss(status: &str) -> Option<u64> {
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// Parses the parent pid (field 4) of a `/proc/<pid>/stat` text.
///
/// The comm field may contain spaces and parentheses, so parsing starts after the last `)`.
fn parse_ppid(stat: &str) -> Option<u32> {
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// Resident set size of `pid` in kiB.
pub fn rss_kib(pid: u32) -> Option<u64> {
    parse_vmrss(&std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?)
}

/// All transitive child pids of `pid`.
pub fn descendants(pid: u32) -> Vec<u32> {
    let mut parent_of = Vec::new();
    if let Ok(rd) = std::fs::read_dir("/proc") {
        for e in rd.flatten() {
            let Some(p) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
                continue;
            };
            if let Some(pp) = std::fs::read_to_string(format!("/proc/{p}/stat"))
                .ok()
                .and_then(|s| parse_ppid(&s))
            {
                parent_of.push((p, pp));
            }
        }
    }
    collect(pid, &parent_of)
}

fn collect(root: u32, parent_of: &[(u32, u32)]) -> Vec<u32> {
    let mut out = Vec::new();
    let mut todo = vec![root];
    while let Some(cur) = todo.pop() {
        for &(p, pp) in parent_of {
            if pp == cur && !out.contains(&p) {
                out.push(p);
                todo.push(p);
            }
        }
    }
    out
}

/// RSS in kiB of this process, and of this process plus all descendants.
pub fn total_rss_kib() -> (u64, u64) {
    let me = std::process::id();
    let own = rss_kib(me).unwrap_or(0);
    let kids: u64 = descendants(me).into_iter().filter_map(rss_kib).sum();
    (own, own + kids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vmrss() {
        let s = "Name:\tyantt\nVmPeak:\t 100 kB\nVmRSS:\t  12345 kB\nThreads:\t4\n";
        assert_eq!(parse_vmrss(s), Some(12345));
        assert_eq!(parse_vmrss("Name:\tx\n"), None);
    }

    #[test]
    fn ppid_with_odd_comm() {
        assert_eq!(parse_ppid("123 (Web Content (x)) S 45 123 123 0"), Some(45));
        assert_eq!(parse_ppid("1 (a b) R 0 1"), Some(0));
        assert_eq!(parse_ppid("garbage"), None);
    }

    #[test]
    fn tree() {
        let m = [(2, 1), (3, 2), (4, 9), (5, 1)];
        let mut d = collect(1, &m);
        d.sort_unstable();
        assert_eq!(d, [2, 3, 5]);
    }

    #[test]
    fn self_rss() {
        let (own, total) = total_rss_kib();
        assert!(own > 0 && total >= own);
    }
}
