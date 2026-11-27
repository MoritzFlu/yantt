//! Seeded corpus, query timings and the 10k gate (invariant 15).
//!
//! `cargo test --release -p yantt-index -- --ignored --nocapture` runs the 10k bench.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use yantt_index::{Index, Query, search};
use yantt_vault::fs::RealFs;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Zipf vocabulary: word `k` is drawn with probability proportional to 1/(k+1).
struct Vocab {
    words: Vec<String>,
    cdf: Vec<f64>,
}

impl Vocab {
    fn new(n: usize) -> Self {
        let words = (0..n)
            .map(|k| {
                // Pronounceable-ish, unique: base-26 digits of k, prefixed with "w".
                let mut s = String::from("w");
                let mut x = k + 1;
                while x > 0 {
                    s.push((b'a' + (x % 26) as u8) as char);
                    x /= 26;
                }
                s
            })
            .collect();
        let mut acc = 0.0;
        let cdf = (0..n)
            .map(|k| {
                acc += 1.0 / (k as f64 + 1.0);
                acc
            })
            .collect::<Vec<_>>();
        let total = acc;
        Self {
            words,
            cdf: cdf.into_iter().map(|c| c / total).collect(),
        }
    }
    fn pick(&self, r: &mut Rng) -> usize {
        let u = r.unit();
        self.cdf
            .partition_point(|&c| c < u)
            .min(self.words.len() - 1)
    }
}

const TYPES: [&str; 8] = [
    "idea", "log", "paper", "meeting", "task", "ref", "draft", "memo",
];

/// Writes `n` notes under `root` and returns a few words to query.
fn generate(root: &Path, n: usize, seed: u64) -> Corpus {
    let mut r = Rng(seed);
    let vocab = Vocab::new(20_000);
    let dirs: Vec<String> = (0..120)
        .map(|_| {
            let depth = 1 + r.below(4);
            (0..depth)
                .map(|_| format!("d{}", r.below(6)))
                .collect::<Vec<_>>()
                .join("/")
        })
        .collect();
    for d in &dirs {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    let mut phrase = String::new();
    for i in 0..n {
        let dir = &dirs[r.below(dirs.len())];
        let mut t = String::new();
        if r.below(100) < 30 {
            let _ = write!(t, "---\ntype: {}\ntopics: [", TYPES[r.below(TYPES.len())]);
            for k in 0..1 + r.below(3) {
                let _ = write!(t, "{}t{}", if k > 0 { ", " } else { "" }, r.below(50));
            }
            let _ = writeln!(
                t,
                "]\ncreated: 2025-{:02}-{:02}\n---",
                1 + r.below(12),
                1 + r.below(28)
            );
        }
        let target = 3000 + r.below(2000);
        let mut words_since_heading = 0;
        let mut line_words = 0;
        let _ = writeln!(
            t,
            "# {} {}",
            vocab.words[vocab.pick(&mut r)],
            vocab.words[vocab.pick(&mut r)]
        );
        while t.len() < target {
            if words_since_heading > 80 {
                let _ = write!(t, "\n## {}\n", vocab.words[vocab.pick(&mut r)]);
                words_since_heading = 0;
                line_words = 0;
            }
            if line_words == 0 && r.below(40) == 0 {
                t.push_str("- [ ] ");
            }
            if r.below(150) == 0 {
                let _ = write!(t, "[[n{}]] ", r.below(n));
            } else if r.below(300) == 0 {
                let _ = write!(t, "[x](../n{}.md) ", r.below(n));
            }
            t.push_str(&vocab.words[vocab.pick(&mut r)]);
            t.push(' ');
            words_since_heading += 1;
            line_words += 1;
            if line_words > 12 {
                t.push('\n');
                line_words = 0;
            }
        }
        if i == n / 2 {
            phrase = t
                .lines()
                .find(|l| l.starts_with("w") && l.split(' ').count() > 6)
                .map(|l| l.split(' ').skip(2).take(3).collect::<Vec<_>>().join(" "))
                .unwrap_or_default();
        }
        std::fs::write(root.join(dir).join(format!("n{i}.md")), t).unwrap();
    }
    Corpus {
        common: vocab.words[0].clone(),
        mid: vocab.words[300].clone(),
        rare: vocab.words[12_000].clone(),
        phrase,
    }
}

struct Corpus {
    common: String,
    mid: String,
    rare: String,
    phrase: String,
}

fn p95(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[(v.len() * 95 / 100).min(v.len() - 1)]
}

fn run_queries(idx: &Index, c: &Corpus, reps: usize) -> Vec<(String, Duration, usize, bool)> {
    let queries: Vec<(String, String)> = vec![
        ("selective term".into(), c.rare.clone()),
        ("selective + facet".into(), format!("{} type:idea", c.mid)),
        ("common term".into(), c.common.clone()),
        ("two common terms".into(), format!("{} {}", c.common, c.mid)),
        ("unselective facet".into(), "folder:d1".into()),
        (
            "facet + date".into(),
            "type:log created:>=2025-06-01".into(),
        ),
        (
            "common + negation".into(),
            format!("{} -{}", c.common, c.mid),
        ),
        ("phrase".into(), format!("\"{}\"", c.phrase)),
        (
            "common + phrase".into(),
            format!("{} \"{}\"", c.common, c.phrase),
        ),
        ("regex".into(), "re:/w[a-c]{2}d\\b/".into()),
        ("has:tasks".into(), "has:tasks".into()),
    ];
    let snap = idx.snapshot();
    queries
        .into_iter()
        .map(|(name, q)| {
            let parsed = Query::parse(&q).unwrap_or_else(|e| panic!("{q}: {e}"));
            let mut times = Vec::new();
            let mut last = (0, false);
            for _ in 0..reps {
                let t = Instant::now();
                let r = search(&snap, &parsed, 20);
                times.push(t.elapsed());
                last = (r.total, r.partial);
            }
            (name, p95(times), last.0, last.1)
        })
        .collect()
}

#[test]
fn corpus_2k_is_correct_and_fast_enough() {
    let tmp = tempfile::TempDir::new().unwrap();
    let c = generate(tmp.path(), 2000, 7);
    let t = Instant::now();
    let idx = Index::build(tmp.path(), Arc::new(RealFs));
    let build = t.elapsed();
    let snap = idx.snapshot();
    assert_eq!(snap.notes.len(), 2000);
    // Oracle: the term postings equal a brute-force token scan.
    for w in [&c.rare, &c.mid, &c.common] {
        let want = snap
            .notes
            .iter()
            .filter(|n| {
                yantt_index::store::tokens(&n.text_lc).any(|t| t == w)
                    || yantt_index::store::tokens(&n.title_lc).any(|t| t == w)
            })
            .count();
        let r = search(&snap, &Query::parse(w).unwrap(), 5);
        assert_eq!(r.total, want, "{w}");
        assert!(want > 0);
    }
    assert!(
        search(
            &snap,
            &Query::parse(&format!("\"{}\"", c.phrase)).unwrap(),
            5
        )
        .total
            >= 1
    );
    // Proportional limits (10k: 100 ms, build 500 ms) with slack for debug builds.
    let slack = if cfg!(debug_assertions) { 20 } else { 1 };
    for (name, d, total, _) in run_queries(&idx, &c, 5) {
        if name != "regex" {
            assert!(
                d < Duration::from_millis(20 * slack),
                "{name}: {d:?} for {total} hits"
            );
        }
    }
    assert!(
        build < Duration::from_millis(100 * slack),
        "build {build:?}"
    );
}

#[test]
#[ignore = "10k bench: cargo test --release -p yantt-index -- --ignored --nocapture"]
fn bench_10k() {
    let tmp = tempfile::TempDir::new().unwrap();
    let t = Instant::now();
    let c = generate(tmp.path(), 10_000, 42);
    println!("generate: {:?}", t.elapsed());
    let t = Instant::now();
    let idx = Index::build(tmp.path(), Arc::new(RealFs));
    let build = t.elapsed();
    let snap = idx.snapshot();
    let bytes: usize = snap.notes.iter().map(|n| n.size as usize).sum();
    println!(
        "cold build 10k: {build:?} ({} notes, {} MB, {} terms)",
        snap.notes.len(),
        bytes >> 20,
        snap.dict.len()
    );
    // Incremental updates. An edit appends a line to a note (a link, a few words); a
    // rewrite replaces the whole note, which retires all of its ~400 terms.
    let edit = |k: usize, rewrite: bool| {
        let p = idx.snapshot().notes[(k * 241 + 17) % 10_000].path.clone();
        let abs = p.to_path(tmp.path());
        let text = if rewrite {
            format!("# changed {k}\nnew words here [[n{}]] {}\n", k * 7, c.mid)
        } else {
            let mut t = std::fs::read_to_string(&abs).unwrap();
            let _ = write!(t, "\nedited {k} [[n{}]] {}\n", k * 7, c.mid);
            t
        };
        std::fs::write(&abs, text).unwrap();
        let t = Instant::now();
        idx.apply(vec![yantt_index::IndexEvent::Changed(p)]);
        t.elapsed()
    };
    let edits: Vec<_> = (0..40).map(|k| edit(k, false)).collect();
    let first = edits[0];
    let update = p95(edits);
    println!("single-file edit 10k: p95 {update:?} (first {first:?})");
    let rewrites: Vec<_> = (100..140).map(|k| edit(k, true)).collect();
    let rewrite = p95(rewrites);
    println!("single-file rewrite 10k: p95 {rewrite:?}");
    let paths: Vec<_> = (0..100usize)
        .map(|k| idx.snapshot().notes[(k * 97 + 3) % 10_000].path.clone())
        .collect();
    for (k, p) in paths.iter().enumerate() {
        std::fs::write(
            p.to_path(tmp.path()),
            format!("# batch {k}\nother words {} [[n{}]]\n", c.rare, k * 11),
        )
        .unwrap();
    }
    let t = Instant::now();
    idx.apply(
        paths
            .into_iter()
            .map(yantt_index::IndexEvent::Changed)
            .collect(),
    );
    println!("batch of 100 changed files 10k: {:?}", t.elapsed());
    assert!(
        update < Duration::from_millis(5),
        "single-file edit p95 {update:?}"
    );
    assert!(
        rewrite < Duration::from_millis(10),
        "single-file rewrite p95 {rewrite:?}"
    );

    let res = run_queries(&idx, &c, 40);
    let mut worst = Duration::ZERO;
    for (name, d, total, partial) in &res {
        println!(
            "p95 {name:<20} {d:>10.2?}  {total} hits{}",
            if *partial { " (partial)" } else { "" }
        );
        if name != "regex" {
            worst = worst.max(*d);
        }
    }
    println!(
        "cold build gate 500 ms: {}",
        if build <= Duration::from_millis(500) {
            "met"
        } else {
            "MISSED"
        }
    );
    assert!(
        worst < Duration::from_millis(100),
        "non-regex p95 {worst:?}"
    );
}
