use super::*;
use std::time::Duration;
use yantt_config::lint::{LintRule, LintTool, RuleSeverity, ToolKind};
use yantt_core_types::DiagSeverity;

fn rule(name: &str, pat: &str, replace: Option<&str>) -> LintRule {
    LintRule {
        name: name.into(),
        pattern: pat.into(),
        message: format!("{name} found"),
        severity: RuleSeverity::Warning,
        replace: replace.map(Into::into),
        ignore_case: false,
    }
}

fn tool(kind: ToolKind, url: Option<&str>) -> LintTool {
    LintTool {
        name: "t".into(),
        kind,
        command: None,
        url: url.map(Into::into),
        language: Some("en-US".into()),
        allow_remote: false,
        timeout_s: 5,
        disabled: None,
    }
}

#[test]
fn regex_rule_offsets_are_utf16_and_crlf_safe() {
    // The emoji is 2 UTF-16 units and 4 bytes; "é" 1 unit and 2 bytes.
    let text = "caf\u{e9} \u{1F600}  x\r\nsecond  line\r\n";
    let map = offsets::Utf16Map::new(text);
    let items = rules::run(&[rule("sp", "  +", Some(" "))], text, &map);
    assert_eq!(items.len(), 2);
    let units: Vec<u16> = text.encode_utf16().collect();
    let sl = |i: &yantt_core_types::DiagItem| {
        String::from_utf16(&units[i.from as usize..i.to as usize]).unwrap()
    };
    assert_eq!(sl(&items[0]), "  ");
    assert_eq!(items[0].from, 7); // c a f e(1) space(1) emoji(2) = 4+1+2... see below
    assert_eq!(sl(&items[1]), "  ");
    assert_eq!(items[0].fixes[0].insert, " ");
    assert_eq!(items[0].severity, DiagSeverity::Warning);
}

#[test]
fn regex_groups_and_empty_matches() {
    let text = "foo bar\n";
    let map = offsets::Utf16Map::new(text);
    let items = rules::run(
        &[
            rule("sw", r"(\w+) (\w+)", Some("$2 $1")),
            rule("e", "x*", None),
        ],
        text,
        &map,
    );
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].fixes[0].insert, "bar foo");
}

const VALE: &str = r#"{"a.md":[
 {"Action":{"Name":"replace","Params":["use"]},"Span":[9,15],"Check":"House.Terms","Description":"","Link":"","Message":"Use 'use'.","Severity":"error","Match":"utilize","Line":1},
 {"Action":{"Name":"","Params":null},"Span":[10,12],"Check":"Vale.Spelling","Message":"Unknown 'zzz'","Severity":"warning","Match":"zzz","Line":2},
 {"Action":{"Name":"remove","Params":null},"Span":[1,5],"Check":"X.Y","Message":"bad","Severity":"suggestion","Match":"naïve","Line":3}
]}"#;

#[test]
fn vale_json_with_multibyte_spans() {
    // Line 1 is ASCII: Span [9,15] is a 1-based inclusive column range.
    // Line 2 has "é" and an emoji before the match: the span counts characters
    // here (9..12 would be wrong as bytes: the match is at char column 10..12).
    let text = "Please utilize it\n\u{e9}\u{e9}\u{e9} \u{1F600} a zzz b\nnaïve idea\n";
    let v = vale::parse(VALE, text, "vale").unwrap();
    assert_eq!(v.len(), 3);
    let units: Vec<u16> = text.encode_utf16().collect();
    let sl = |i: &yantt_core_types::DiagItem| {
        String::from_utf16(&units[i.from as usize..i.to as usize]).unwrap()
    };
    assert_eq!(sl(&v[0]), "utilize");
    assert_eq!(v[0].fixes[0].insert, "use");
    assert_eq!(v[0].severity, DiagSeverity::Error);
    assert_eq!(sl(&v[1]), "zzz");
    assert_eq!(sl(&v[2]), "naïve");
    assert_eq!(v[2].fixes[0].insert, "");
    assert_eq!(v[2].severity, DiagSeverity::Info);
}

#[test]
fn vale_span_in_bytes_is_also_resolved() {
    // The same alert with byte columns: "éé " is 5 bytes, emoji 4, so zzz is bytes 14..16.
    let text = "\u{e9}\u{e9} \u{1F600} a zzz b\n";
    let json = r#"{"a.md":[{"Span":[14,16],"Check":"c","Message":"m","Severity":"error","Match":"zzz","Line":1}]}"#;
    let v = vale::parse(json, text, "vale").unwrap();
    let units: Vec<u16> = text.encode_utf16().collect();
    assert_eq!(
        String::from_utf16(&units[v[0].from as usize..v[0].to as usize]).unwrap(),
        "zzz"
    );
}

#[test]
fn vale_crlf_and_garbage() {
    let text = "a\r\nzzz\r\n";
    let json = r#"{"a.md":[{"Span":[1,3],"Check":"c","Message":"m","Severity":"error","Match":"zzz","Line":2}]}"#;
    let v = vale::parse(json, text, "vale").unwrap();
    assert_eq!((v[0].from, v[0].to), (3, 6));
    assert!(vale::parse("nope", text, "vale").is_err());
    // A line beyond the text is skipped.
    let json = r#"{"a.md":[{"Span":[1,3],"Check":"c","Message":"m","Severity":"error","Match":"zzz","Line":9}]}"#;
    assert!(vale::parse(json, text, "vale").unwrap().is_empty());
}

struct FakeRunner(&'static str);
impl LintRunner for FakeRunner {
    fn run(&self, _: &ProcSpec) -> std::io::Result<ProcOutput> {
        Ok(ProcOutput {
            status: Some(0),
            stdout: self.0.as_bytes().to_vec(),
            ..ProcOutput::default()
        })
    }
}

#[test]
fn std_runner_runs_and_times_out() {
    let spec = |p: &str, a: &[&str], t| ProcSpec {
        program: p.into(),
        args: a.iter().map(|s| (*s).into()).collect(),
        cwd: std::env::temp_dir(),
        timeout: Duration::from_millis(t),
        max_output: 100,
    };
    let o = StdRunner
        .run(&spec("sh", &["-c", "echo hi"], 5000))
        .unwrap();
    assert_eq!(o.status, Some(0));
    assert_eq!(o.stdout, b"hi\n");
    let o = StdRunner.run(&spec("sleep", &["5"], 100)).unwrap();
    assert!(o.timed_out);
    assert!(
        StdRunner
            .run(&spec("definitely-not-a-program", &[], 100))
            .is_err()
    );
}

#[test]
fn lint_combines_sources_and_survives_a_failing_tool() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = LintConfig {
        rules: vec![rule("sp", "  +", None)],
        tools: vec![tool(ToolKind::Vale, None), {
            let mut t = tool(ToolKind::LanguageTool, Some("http://127.0.0.1:1"));
            t.name = "lt".into();
            t
        }],
    };
    let text = "a  b utilize\n";
    let json = r#"{"a.md":[{"Span":[6,12],"Check":"c","Message":"m","Severity":"error","Match":"utilize","Line":1}]}"#;
    let rep = lint(
        &cfg,
        &LintInput {
            text,
            file: &dir.path().join("a.md"),
            cwd: dir.path(),
        },
        &FakeRunner(json),
    );
    assert_eq!(rep.items.len(), 2);
    assert!(rep.items[0].from < rep.items[1].from);
    assert_eq!(rep.errors.len(), 1, "{:?}", rep.errors);
    assert!(rep.errors[0].starts_with("lt:"));
}

mod languagetool {
    use super::*;
    use yantt_zotero::mock::Mock;

    /// Answer for "😀 helo wrld" as the real server gives it: offsets in UTF-16 units
    /// (the emoji counts 2), with context.
    fn answer(shift: usize) -> String {
        format!(
            r#"{{"matches":[
 {{"message":"Possible spelling mistake","offset":{o1},"length":4,"replacements":[{{"value":"hello"}},{{"value":"help"}}],
   "rule":{{"id":"MORFOLOGIK_RULE_EN_US","issueType":"misspelling"}},"context":{{"text":"😀 helo wrld","offset":{c1},"length":4}}}},
 {{"message":"Possible spelling mistake","offset":{o2},"length":4,"replacements":[],
   "rule":{{"id":"MORFOLOGIK_RULE_EN_US","issueType":"misspelling"}},"context":{{"text":"😀 helo wrld","offset":{c2},"length":4}}}}]}}"#,
            o1 = 3 - shift,
            c1 = 3,
            o2 = 8 - shift,
            c2 = 8,
        )
    }

    #[test]
    fn utf16_offsets_with_an_emoji() {
        let mock = Mock::start(|m, p, body| {
            assert_eq!((m, p), ("POST", "/v2/check"));
            assert!(body.contains("language=en-US"), "{body}");
            assert!(body.contains("text=%F0%9F%98%80%20helo%20wrld"), "{body}");
            (200, answer(0), Duration::ZERO)
        });
        let items = lt::check(
            &tool(ToolKind::LanguageTool, Some(&mock.url)),
            "\u{1F600} helo wrld",
        )
        .unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!((items[0].from, items[0].to), (3, 7));
        assert_eq!((items[1].from, items[1].to), (8, 12));
        assert_eq!(items[0].fixes[0].insert, "hello");
        assert_eq!(items[0].severity, DiagSeverity::Error);
        assert_eq!(items[0].rule, "MORFOLOGIK_RULE_EN_US");
    }

    #[test]
    fn code_point_offsets_are_converted() {
        // A server that counted code points (1 less per emoji) is detected via context.
        let t = "\u{1F600} helo wrld";
        let items = lt::parse(&answer(1), t, "lt").unwrap();
        assert_eq!((items[0].from, items[0].to), (3, 7));
        assert_eq!((items[1].from, items[1].to), (8, 12));
    }

    #[test]
    fn markdown_is_masked_with_equal_length() {
        let t = "---\ntitle: x\n---\nSee `co de` and [link](http://a.b/c) \u{1F600}\n```\nfenced\n```\nend\r\n";
        let m = lt::mask_markdown(t);
        assert_eq!(m.encode_utf16().count(), t.encode_utf16().count());
        assert!(m.contains("See "));
        assert!(m.contains("[link]"));
        assert!(
            !m.contains("fenced")
                && !m.contains("title")
                && !m.contains("co de")
                && !m.contains("http")
        );
        assert!(m.ends_with("end\r\n"));
    }

    #[test]
    fn remote_and_disabled_servers_are_never_contacted() {
        let mut t = tool(ToolKind::LanguageTool, Some("http://example.com:8081"));
        assert!(
            lt::check(&t, "x")
                .unwrap_err()
                .contains("not on this machine")
        );
        t.disabled = Some("off".into());
        assert_eq!(lt::check(&t, "x").unwrap_err(), "off");
    }

    #[test]
    fn redirects_are_not_followed() {
        let target = Mock::start(|_, _, _| (200, r#"{"matches":[]}"#.into(), Duration::ZERO));
        let hits = target.hits.clone();
        let _ = hits;
        let mock = Mock::start(|_, _, _| (302, String::new(), Duration::ZERO));
        assert!(lt::check(&tool(ToolKind::LanguageTool, Some(&mock.url)), "x").is_err());
        assert_eq!(target.hits.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[test]
    fn server_error_and_bad_json() {
        let mock = Mock::start(|_, _, _| (500, "boom".into(), Duration::ZERO));
        assert!(lt::check(&tool(ToolKind::LanguageTool, Some(&mock.url)), "x").is_err());
        assert!(lt::parse("<html>", "x", "lt").is_err());
    }
}

#[test]
fn lt_parse_scales_with_many_matches_in_a_big_note() {
    // ~2 MB with an emoji (2 UTF-16 units) early, 2000 matches read as code points.
    let text = format!("\u{1F600} {}", "word ".repeat(400_000));
    let ms: Vec<String> = (0..2000)
        .map(|i| {
            let cp = 2 + i * 5 * 100;
            format!(
                r#"{{"message":"m","offset":{cp},"length":4,"replacements":[],"rule":{{"id":"R","issueType":"misspelling"}},"context":{{"text":"word","offset":0,"length":4}}}}"#
            )
        })
        .collect();
    let json = format!(r#"{{"matches":[{}]}}"#, ms.join(","));
    let t = std::time::Instant::now();
    let items = lt::parse(&json, &text, "lt").unwrap();
    assert_eq!(items.len(), 2000);
    // Code points are one unit behind UTF-16 after the emoji.
    assert_eq!(items[0].from, 3);
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
}
