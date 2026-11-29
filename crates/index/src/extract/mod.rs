//! Fact extractors run over a [`ParsedNote`].

mod cites;
mod headings;
mod links;
mod tasks;
mod title;

pub use cites::{Cite, CiteExtractor};
pub use headings::{Heading, HeadingExtractor, slugify};
pub use links::{Link, LinkExtractor, WikiLink, WikiLinkExtractor};
pub use tasks::{Task, TaskExtractor, TaskLine, identity};
pub use title::TitleExtractor;

use crate::note::ParsedNote;
use std::collections::BTreeMap;

/// Everything extracted from one note.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NoteFacts {
    /// Frontmatter title, else first H1, else file stem.
    pub title: String,
    /// Headings in document order.
    pub headings: Vec<Heading>,
    /// Inline links and images.
    pub links: Vec<Link>,
    /// Wiki-links and embeds.
    pub wikilinks: Vec<WikiLink>,
    /// Task list items.
    pub tasks: Vec<Task>,
    /// Pandoc citation keys.
    pub cites: Vec<Cite>,
    /// Output of user-registered extractors, keyed by their id.
    pub custom: BTreeMap<&'static str, Vec<String>>,
}

/// One kind of fact. Extractors run in registration order and may read what earlier
/// ones wrote to `out`. They must skip code (`ParsedNote::in_code`).
pub trait Extractor: Send + Sync {
    /// Stable identifier.
    fn id(&self) -> &'static str;
    /// Bump when the output changes, so caches can be invalidated.
    fn version(&self) -> u32;
    /// Adds facts about `note` to `out`.
    fn extract(&self, note: &ParsedNote, out: &mut NoteFacts);
}

/// Ordered set of extractors.
pub struct Extractors {
    list: Vec<Box<dyn Extractor>>,
}

impl Default for Extractors {
    /// The built-ins: headings, links, wiki-links, tasks, citekeys, title.
    fn default() -> Self {
        let mut e = Self { list: Vec::new() };
        e.register(Box::new(HeadingExtractor));
        e.register(Box::new(LinkExtractor));
        e.register(Box::new(WikiLinkExtractor));
        e.register(Box::new(TaskExtractor));
        e.register(Box::new(CiteExtractor));
        e.register(Box::new(TitleExtractor));
        e
    }
}

impl Extractors {
    /// Adds an extractor after the existing ones.
    pub fn register(&mut self, e: Box<dyn Extractor>) {
        self.list.push(e);
    }

    /// Runs all extractors.
    pub fn run(&self, note: &ParsedNote) -> NoteFacts {
        let mut out = NoteFacts::default();
        for e in &self.list {
            e.extract(note, &mut out);
        }
        out
    }

    /// `(id, version)` of every extractor, in order.
    pub fn versions(&self) -> Vec<(&'static str, u32)> {
        self.list.iter().map(|e| (e.id(), e.version())).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::note::note;

    struct Shout;
    impl Extractor for Shout {
        fn id(&self) -> &'static str {
            "shout"
        }
        fn version(&self) -> u32 {
            3
        }
        fn extract(&self, n: &ParsedNote, out: &mut NoteFacts) {
            let v = n
                .body()
                .lines()
                .filter(|l| l.ends_with('!'))
                .map(str::to_owned);
            out.custom.entry("shout").or_default().extend(v);
        }
    }

    #[test]
    fn registry_runs_builtins_and_custom() {
        let mut e = Extractors::default();
        e.register(Box::new(Shout));
        let f = e.run(&note("# T\nhey!\n- [ ] x\n"));
        assert_eq!(f.title, "T");
        assert_eq!(f.tasks.len(), 1);
        assert_eq!(f.custom["shout"], ["hey!"]);
        let v = e.versions();
        assert_eq!(v.first(), Some(&("headings", 1)));
        assert_eq!(v.last(), Some(&("shout", 3)));
    }
}
