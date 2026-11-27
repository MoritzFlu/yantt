use super::{Extractor, NoteFacts};
use crate::note::ParsedNote;

/// Frontmatter `title:`, else the first level-1 heading, else the file stem.
/// Register after the headings extractor.
pub struct TitleExtractor;

impl Extractor for TitleExtractor {
    fn id(&self) -> &'static str {
        "title"
    }
    fn version(&self) -> u32 {
        1
    }
    fn extract(&self, note: &ParsedNote, out: &mut NoteFacts) {
        out.title = note
            .frontmatter
            .meta
            .title
            .clone()
            .or_else(|| {
                out.headings
                    .iter()
                    .find(|h| h.level == 1)
                    .map(|h| h.text.clone())
            })
            .unwrap_or_else(|| {
                let n = note.path.file_name();
                n.strip_suffix(".md").unwrap_or(n).to_owned()
            });
    }
}

#[cfg(test)]
mod tests {
    use super::super::Extractors;
    use crate::note::note;

    #[test]
    fn precedence() {
        let e = Extractors::default();
        let t = |s: &str| e.run(&note(s)).title;
        assert_eq!(t("---\ntitle: FM\n---\n# H1\n"), "FM");
        assert_eq!(t("intro\n## Two\n# H1\n"), "H1");
        assert_eq!(t("no headings"), "n");
        assert_eq!(t("## only h2"), "n");
        assert_eq!(t("---\ntitle: \"\"\n---\n# H1\n"), "H1");
    }
}
