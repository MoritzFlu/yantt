/**
 * Makes `text` safe to paste into a terminal: removes ESC, C0 controls except tab
 * and newline (CRLF becomes LF; a lone CR is dropped), DEL, the C1 controls
 * U+0080..U+009F and the bracketed-paste markers (`[200~`, `[201~`, with or
 * without their ESC, also when removing one assembles another). Invariant 20.
 * The Rust twin is `yantt_term::sanitise_paste`; both run the table in
 * `crates/term/testdata/sanitise.json`.
 */
export function sanitisePaste(text: string): string {
  let s = text.replace(/\r\n/g, "\n");
  // eslint-disable-next-line no-control-regex
  s = s.replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f]/g, "");
  for (let prev = ""; prev !== s; ) {
    prev = s;
    s = s.replace(/\[20[01]~/g, "");
  }
  return s;
}
