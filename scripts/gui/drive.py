#!/usr/bin/env python3
"""Drive the headless YANTT app via the dev-only devhook socket.

Commands:
  eval '<js>'            run JS as an async function body; prints JSON result ('return x' to get x)
  logs [--clear]         console output + uncaught errors captured since page load
  errors                 only error/uncaught/unhandledrejection entries
  dom [css]              outerHTML of the element (default: body), truncated to 20k chars
  text [css]             innerText of the element (default: body)
  click <css>            element.click() (synthetic) on the first match
  type <text>            insert text at the focused element (works for inputs and CodeMirror)
  key <key> [mods]       dispatch keydown/keyup on the focused element, mods e.g. ctrl,shift
  shot <out.png>         screenshot (grim on the private compositor)
  wait <css> [secs]      wait until a selector matches
  close-overlays         press Escape until no modal/palette is left (H3); fails if one stays, so a
                         lingering overlay cannot contaminate later commands
"""
import json, os, socket, subprocess, sys

GUI_DIR = os.environ.get("GUI_DIR") or f"{os.environ.get('TMPDIR', '/tmp')}/yantt-gui-{os.getuid()}"
SOCK = os.environ.get("GUI_RUN_DIR", f"/tmp/yantt-gui-run-{os.getuid()}") + "/devhook.sock"
HERE = os.path.dirname(os.path.abspath(__file__))


def ev(js):
    s = socket.socket(socket.AF_UNIX)
    try:
        s.connect(SOCK)
    except OSError as e:
        sys.exit(f"cannot connect to {SOCK} ({e}); is scripts/gui/start.sh running?")
    s.sendall(js.encode())
    s.shutdown(socket.SHUT_WR)
    data = b""
    while chunk := s.recv(65536):
        data += chunk
    r = json.loads(data)
    if not r["ok"]:
        print("JS error:", r["value"], file=sys.stderr)
        sys.exit(1)
    return r["value"]


def q(s):
    return json.dumps(s)


def main(a):
    if not a or a[0] in ("-h", "--help"):
        print(__doc__); return
    c, rest = a[0], a[1:]
    if c == "eval":
        out = ev(rest[0])
    elif c == "logs":
        out = ev("const l = window.__devlog || []; " + ("window.__devlog = [];" if "--clear" in rest else "") + " return l")
        for e in out:
            print(f"[{e['level']}] {e['msg']}")
        return
    elif c == "errors":
        out = ev("return (window.__devlog||[]).filter(e => /error|uncaught|unhandled/.test(e.level))")
        for e in out:
            print(f"[{e['level']}] {e['msg']}")
        return
    elif c == "dom":
        out = ev(f"const e = document.querySelector({q(rest[0] if rest else 'body')}); return e ? e.outerHTML.slice(0, 20000) : null")
        print(out); return
    elif c == "text":
        out = ev(f"const e = document.querySelector({q(rest[0] if rest else 'body')}); return e ? e.innerText : null")
        print(out); return
    elif c == "click":
        out = ev(f"const e = document.querySelector({q(rest[0])}); if (!e) throw new Error('no match: ' + {q(rest[0])}); e.scrollIntoView({{block:'center'}}); for (const t of ['pointerdown','mousedown','pointerup','mouseup']) e.dispatchEvent(new MouseEvent(t, {{bubbles:true, cancelable:true, view:window}})); e.click(); e.focus?.(); return true")
    elif c == "type":
        out = ev(f"const t = document.activeElement; if (!t) throw new Error('nothing focused'); if (!document.execCommand('insertText', false, {q(rest[0])})) {{ if ('value' in t) {{ t.value += {q(rest[0])}; t.dispatchEvent(new InputEvent('input', {{bubbles:true}})); }} }} return t.tagName + (t.className ? '.' + t.className : '')")
    elif c == "key":
        mods = (rest[1] if len(rest) > 1 else "").split(",")
        opts = {"key": rest[0], "bubbles": True, "cancelable": True, "ctrlKey": "ctrl" in mods, "shiftKey": "shift" in mods, "altKey": "alt" in mods, "metaKey": "meta" in mods}
        if len(rest[0]) == 1:
            opts["code"] = ("Key" + rest[0].upper()) if rest[0].isalpha() else ""
        out = ev(f"const t = document.activeElement || document.body; const o = {json.dumps(opts)}; const d = t.dispatchEvent(new KeyboardEvent('keydown', o)); t.dispatchEvent(new KeyboardEvent('keyup', o)); return {{target: t.tagName, defaultPrevented: !d}}")
    elif c == "shot":
        subprocess.run([f"{HERE}/shot.sh", rest[0]], check=True); return
    elif c == "close-overlays":
        js = "const sel = '.y-modal-backdrop, .overlay'; for (let i = 0; i < 5 && document.querySelector(sel); i++) { const t = document.querySelector('.y-modal-backdrop input, .overlay input') || document.activeElement || document.body; const o = {key:'Escape', bubbles:true, cancelable:true}; t.dispatchEvent(new KeyboardEvent('keydown', o)); t.dispatchEvent(new KeyboardEvent('keyup', o)); await new Promise(r => setTimeout(r, 80)); } return document.querySelectorAll(sel).length"
        left = ev(js)
        if left:
            print(f"{left} overlay(s) still open", file=sys.stderr); sys.exit(1)
        out = True
    elif c == "wait":
        import time
        end = time.time() + float(rest[1] if len(rest) > 1 else 10)
        while time.time() < end:
            if ev(f"return !!document.querySelector({q(rest[0])})"):
                print("true"); return
            time.sleep(0.2)
        print("timeout", file=sys.stderr); sys.exit(1)
    else:
        print(__doc__); sys.exit(2)
    print(json.dumps(out, indent=None))


if __name__ == "__main__":
    main(sys.argv[1:])
