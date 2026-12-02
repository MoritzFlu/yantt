//! Templates and `capture`.

use crate::clock::Civil;
use crate::doc::normalize_eol;
use crate::error::OpsError;
use crate::meta::{MetaValue, set_meta_text};
use crate::policy::{check_frontmatter, keys, off_error};
use crate::{Metadata, OpsCtx, Response, Writes};
use yantt_core_types::{VaultPath, detect};
use yantt_index::note::ParsedNote;
use yantt_vault::fs::Fs;

/// Used when the folder has no `templates/note.md`.
const DEFAULT_NOTE: &str =
    "---\ntype: note\ntopics: []\ncreated: {{date}}\n---\n\n# {{title}}\n\n{{cursor}}\n";

/// Used when the folder has no `templates/daily.md`.
const DEFAULT_DAILY: &str =
    "---\ntype: daily\ncreated: {{date}}\n---\n\n# {{title}}\n\n{{cursor}}\n";

/// Used instead of the default template where metadata is not `full`: no
/// frontmatter.
const PLAIN_NOTE: &str = "# {{title}}\n\n{{cursor}}";

/// The built-in skeleton of template `name`, if there is one.
fn builtin(name: &str) -> Option<&'static str> {
    match name {
        "note" => Some(DEFAULT_NOTE),
        "daily" => Some(DEFAULT_DAILY),
        _ => None,
    }
}

const MAX_SLUG: usize = 60;

/// Replaces `{{date}}`, `{{time}}`, `{{title}}` and `{{weekday}}` and removes the
/// first `{{cursor}}`, returning its byte offset in the result. Unknown names stay.
fn render(tpl: &str, title: &str, now: &Civil) -> (String, Option<usize>) {
    let mut out = String::with_capacity(tpl.len() + 32);
    let mut cursor = None;
    let mut rest = tpl;
    while let Some(i) = rest.find("{{") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        let Some(j) = after.find("}}") else {
            out.push_str(&rest[i..]);
            rest = "";
            break;
        };
        let name = after[..j].trim().to_ascii_lowercase();
        match name.as_str() {
            "date" => out.push_str(&now.date()),
            "time" => out.push_str(&now.time()),
            "title" => out.push_str(title),
            "weekday" => out.push_str(now.weekday_name()),
            "cursor" => {
                cursor.get_or_insert(out.len());
            }
            _ => out.push_str(&rest[i..i + 2 + j + 2]),
        }
        rest = &after[j + 2..];
    }
    out.push_str(rest);
    (out, cursor)
}

fn valid_template_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && !n.starts_with('.') && !n.contains(['/', '\\', '\0'])
}

fn template_path(name: &str) -> Result<VaultPath, OpsError> {
    if !valid_template_name(name) {
        return Err(OpsError::invalid(format!("bad template name {name:?}")));
    }
    Ok(VaultPath::from_rel(&format!("templates/{name}.md"))?)
}

fn read_template<F: Fs>(ctx: &OpsCtx<'_, F>, name: &str) -> Result<String, OpsError> {
    let p = template_path(name)?;
    let bytes = ctx.read_bytes(&p)?;
    let body = bytes
        .strip_prefix(&[0xEF, 0xBB, 0xBF][..])
        .unwrap_or(&bytes);
    String::from_utf8(body.to_vec())
        .map_err(|_| OpsError::invalid(format!("{}: not valid UTF-8", p.as_str())))
}

pub(crate) fn template<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    name: &str,
    title: Option<&str>,
) -> Result<Response, OpsError> {
    let tpl = match read_template(ctx, name) {
        Err(OpsError::NotFound { .. }) if builtin(name).is_some() => {
            builtin(name).unwrap_or_default().to_owned()
        }
        r => r?,
    };
    let (text, cursor) = render(&tpl, title.unwrap_or("Untitled"), &(ctx.now)());
    Ok(Response::Template { text, cursor })
}

/// Creates `path` (which must not exist) from `templates/<template>.md` (default
/// `note`, builtin if the folder has none). `{{title}}` is `title`, else the file stem.
pub(crate) fn create<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    path: &VaultPath,
    template: Option<&str>,
    title: Option<&str>,
) -> Result<Response, OpsError> {
    if !path.as_str().to_ascii_lowercase().ends_with(".md") {
        return Err(OpsError::invalid("a note must have the .md extension"));
    }
    // Where metadata is not full, no template means no frontmatter; a template the
    // user chose is written as it is (and refused below where metadata is off).
    let plain = template.is_none() && ctx.metadata(path) != Metadata::Full;
    let name = template.unwrap_or("note");
    let tpl = match read_template(ctx, name) {
        _ if plain => PLAIN_NOTE.to_owned(),
        Ok(t) => t,
        Err(OpsError::NotFound { .. }) if builtin(name).is_some() => {
            builtin(name).unwrap_or_default().to_owned()
        }
        Err(e) => return Err(e),
    };
    let title = title.map(str::trim).filter(|t| !t.is_empty());
    if title.is_some_and(|t| t.contains(['\n', '\r'])) {
        return Err(OpsError::invalid("the title must be one line"));
    }
    let stem = path.file_name().trim_end_matches(".md");
    let (text, _) = render(&tpl, title.unwrap_or(stem), &(ctx.now)());
    check_frontmatter(ctx, path, None, &text)?;
    let mut w = Writes::default();
    match w.write(ctx, path, None, text.as_bytes()) {
        Ok(hash) => {
            w.settle(ctx);
            Ok(Response::Capture {
                path: path.clone(),
                hash,
            })
        }
        Err(OpsError::Stale { .. }) => Err(OpsError::Conflict {
            msg: format!("{} exists", path.as_str()),
        }),
        Err(e) => Err(e),
    }
}

fn slugify(title: &str) -> String {
    let mut s = String::new();
    for c in title.chars() {
        if c.is_alphanumeric() {
            s.extend(c.to_lowercase());
        } else if !s.ends_with('-') {
            s.push('-');
        }
    }
    let mut s: String = s.trim_matches('-').chars().take(MAX_SLUG).collect();
    while s.ends_with('-') {
        s.pop();
    }
    if s.is_empty() { "untitled".into() } else { s }
}

pub(crate) fn capture<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    title: &str,
    type_: Option<&str>,
    topics: Option<&[String]>,
    body: Option<&str>,
) -> Result<Response, OpsError> {
    let title = title.trim();
    if title.is_empty() || title.contains(['\n', '\r']) {
        return Err(OpsError::invalid("the title must be one non-empty line"));
    }
    let now = (ctx.now)();
    let inbox = VaultPath::from_rel("inbox/capture.md")?;
    let level = ctx.metadata(&inbox);
    if level == Metadata::Off && (type_.is_some() || topics.is_some()) {
        return Err(off_error(&inbox, "a type or topics"));
    }
    // `templates/<type>.md` if there is one, else `templates/note.md`, else built in;
    // where metadata is not full, only a template of the given type is used.
    let tpl = type_
        .filter(|t| valid_template_name(t))
        .and_then(|t| read_template(ctx, t).ok())
        .map_or_else(
            || match read_template(ctx, "note") {
                _ if level != Metadata::Full => Ok(PLAIN_NOTE.to_owned()),
                Ok(t) => Ok(t),
                Err(OpsError::NotFound { .. }) => Ok(DEFAULT_NOTE.to_owned()),
                Err(e) => Err(e),
            },
            Ok,
        )?;
    let (mut text, cursor) = render(&tpl, title, &now);
    let eol = detect(text.as_bytes()).eol.separator();
    if let Some(b) = body {
        let mut b = normalize_eol(b, eol);
        if !b.is_empty() && !b.ends_with(eol) {
            b.push_str(eol);
        }
        match cursor {
            Some(c) => text.insert_str(c, &b),
            None => {
                if !text.is_empty() && !text.ends_with(['\n', '\r']) {
                    text.push_str(eol);
                }
                text.push_str(&b);
            }
        }
    }
    if let Some(t) = type_ {
        text = set_meta_text(&text, eol, keys::TYPE, Some(&MetaValue::Str(t.to_owned())))?;
    }
    if let Some(ts) = topics {
        text = set_meta_text(
            &text,
            eol,
            keys::TOPICS,
            Some(&MetaValue::List(ts.to_vec())),
        )?;
    }
    // Only where metadata is full: the type and the creation date nobody asked for.
    let meta = ParsedNote::new(VaultPath::from_rel("x.md")?, &text)
        .frontmatter
        .meta;
    if level == Metadata::Full && meta.type_.is_none() {
        text = set_meta_text(&text, eol, keys::TYPE, Some(&MetaValue::Str("note".into())))?;
    }
    if level == Metadata::Full && meta.created.is_none() {
        text = set_meta_text(&text, eol, keys::CREATED, Some(&MetaValue::Str(now.date())))?;
    }
    check_frontmatter(ctx, &inbox, None, &text)?;
    let bytes = text.into_bytes();
    let base = format!("{}-{}", now.date(), slugify(title));
    let mut w = Writes::default();
    for n in 1..=100 {
        let name = if n == 1 {
            format!("{base}.md")
        } else {
            format!("{base}-{n}.md")
        };
        let path = VaultPath::from_rel(&format!("inbox/{name}"))?;
        match w.write(ctx, &path, None, &bytes) {
            Ok(hash) => {
                w.settle(ctx);
                return Ok(Response::Capture { path, hash });
            }
            Err(OpsError::Stale { .. }) => {}
            Err(e) => return Err(e),
        }
    }
    Err(OpsError::Conflict {
        msg: format!("no free name for {base}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rendering() {
        let now = Civil::from_epoch(1_709_210_096);
        let (t, c) = render(
            "{{date}} {{ time }} {{Title}} {{weekday}} {{x}}\n{{cursor}}end",
            "T",
            &now,
        );
        assert_eq!(t, "2024-02-29 12:34 T Thursday {{x}}\nend");
        assert_eq!(c, Some("2024-02-29 12:34 T Thursday {{x}}\n".len()));
        assert_eq!(render("a {{ b", "T", &now).0, "a {{ b");
    }

    #[test]
    fn slugs() {
        assert_eq!(slugify("Hello, World!"), "hello-world");
        assert_eq!(slugify("  --  "), "untitled");
        assert_eq!(slugify("Größe & Ärger"), "größe-ärger");
        assert!(slugify(&"ab ".repeat(40)).len() <= MAX_SLUG);
    }
}
