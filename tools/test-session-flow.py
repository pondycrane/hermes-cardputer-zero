#!/usr/bin/env python3
"""Session-flow harness: drives the real App/Gateway classes.

Covers the behaviours the PR body claims, so every claim traces to a file:

    python3 tools/test-session-flow.py

Real code under test: zeroagent's Gateway (with the real inflight/timer
bookkeeping, atomic last_session write and transcript logic) and App (submit,
key, slash commands, _on_rpc).  The only test doubles are the transport
(fake WebSocket) and the screen (no /dev/fb0 on a host); zeroagent is executed
with runpy under a non-__main__ name so main() does not start the UI.  Pillow
is required; the real packages are used, not stubs.
"""
import asyncio
import importlib.util
import json
import os
import sys
import tempfile
from importlib.machinery import SourceFileLoader

HERE = os.path.dirname(os.path.abspath(__file__))
MODULE = os.path.join(os.path.dirname(HERE), "zeroagent")


class FakeScreen:
    """Stands in for the framebuffer writer; records frame count only."""

    def __init__(self):
        self.frames = 0

    def show(self, img):
        self.frames += 1


class FakeWS:
    def __init__(self):
        self.sent = []

    async def send(self, raw):
        self.sent.append(json.loads(raw))
        return None

    async def close(self):
        return None

    def methods(self):
        return [m.get("method") for m in self.sent]

    def params_of(self, method):
        for m in self.sent:
            if m.get("method") == method:
                return m.get("params")
        return None

    def params_last_of(self, method):
        for m in reversed(self.sent):
            if m.get("method") == method:
                return m.get("params")
        return None


class FakeTunnel:
    def last_error(self):
        return "fake tunnel"

    def ensure(self):           # sync: reconnect calls it via to_thread
        return False

    def up(self):
        return False

    def ticket(self):
        return None, "fake tunnel: no ticket"


def reply(m):
    return m


async def drive(app):
    """Deliver everything the app queued to itself, once."""
    try:
        while True:
            kind, payload = app.events.get_nowait()
            app.dispatch(kind, payload)
    except asyncio.QueueEmpty:
        pass
    await asyncio.sleep(0.02)


async def main():
    # importlib rather than runpy: the module dict must be the live one so the
    # screen can be stood in before App() is built.
    loader = SourceFileLoader("zeroagent_test_mod", MODULE)
    spec = importlib.util.spec_from_loader(loader.name, loader)
    g = importlib.util.module_from_spec(spec)
    sys.modules[loader.name] = g
    loader.exec_module(g)
    g.Screen = FakeScreen

    home = tempfile.mkdtemp(prefix="zeroagent-test-")
    g.LAST_SESSION = os.path.join(home, ".config", "zeroagent", "last_session")
    read_last, write_last, clear_last = (g.read_last_session,
                                         g.write_last_session,
                                         g.clear_last_session)

    app = g.App()
    G = g.Gateway
    gw = G(None, app.events)
    gw.ws = FakeWS()
    app.tunnel = FakeTunnel()
    app.gw = gw

    checks = []

    def ok(name, cond, detail=""):
        checks.append((name, bool(cond), detail))

    def blocks_text():
        return [g.btext(b) for b in app.blocks if b["kind"] != "sys"]

    def sent_methods():
        return gw.ws.methods()

    def params_last_of(method):
        return gw.ws.params_last_of(method)

    def non_sys_blocks():
        # sys/err are transient notes, not transcript rows
        return [b for b in app.blocks if b["kind"] not in ("sys", "err")]

    # -- remember_session persists only a store key -----------------------
    clear_last()
    g.remember_session({"session_id": "runtime-12345678"})
    ok("remember_session: runtime id never persisted",
       not os.path.exists(g.LAST_SESSION))
    g.remember_session({"stored_session_id": "store-abc12345",
                           "session_id": "runtime-12345678"})
    ok("remember_session: stored_session_id written",
       read_last() == "store-abc12345")
    g.remember_session({"session_key": "store-key-99"})
    ok("remember_session: session_key written",
       read_last() == "store-key-99")
    g.remember_session({})
    ok("remember_session: empty reply keeps the old value",
       read_last() == "store-key-99")

    # -- load_transcript maps content/tool_name, skips empty assistants ---
    rows = [
        {"role": "user", "content": "why is sym empty?"},
        {"role": "assistant", "content": ""},
        {"role": "tool", "tool_name": "grep", "content": "no matches"},
        {"role": "assistant", "content": "the keymap parser missed it"},
        {"role": "user", "content": ["part-a", "part-b"]},
    ]
    app.load_transcript(rows)
    kinds = [b["kind"] for b in app.blocks]
    ok("load_transcript: content/tool_name mapping, empty assistant skipped",
       kinds == ["user", "tool", "agent", "user"], str(kinds))
    ok("load_transcript: tool row keeps its name",
       app.blocks[1].get("name") == "grep")
    ok("load_transcript: list content coerced",
       "part-a" in blocks_text()[-1])
    long_rows = [{"role": "user", "content": "u%d" % i} for i in range(60)]
    app.load_transcript(long_rows)
    ok("load_transcript: capped to the tail budget",
       len(app.blocks) == g.RESUME_TAIL, str(len(app.blocks)))
    ok("load_transcript: keeps the newest rows, in order",
       blocks_text()[0] == "u20" and blocks_text()[-1] == "u59")

    # -- live resume with zero messages fetches session.history -----------
    rid = gw.next_id = 100
    gw.inflight[rid] = "session.resume"
    m = {"id": rid, "result": {"session_id": "runtime-1",
                               "stored_session_id": "store-live",
                               "messages": []}}
    app._on_rpc(m)
    await drive(app)
    ok("empty resume: session.history fetched",
       "session.history" in sent_methods(),
       str(sent_methods()))
    ok("empty resume: parks in starting while it loads",
       app.state == "starting")
    ok("empty resume: timer armed",
       any(gw.inflight.get(r) == "session.history" for r in gw.timers))
    hid = max(gw.timers)
    hist = {"id": hid, "result": {"messages": [
        {"role": "user", "content": "hello"},
        {"role": "assistant", "content": "hi there"},
    ]}}
    app._on_rpc(hist)
    await drive(app)
    ok("history reply replaces the transcript",
       blocks_text() == ["hello", "hi there"], str(blocks_text()))
    ok("history reply returns the panel to idle", app.state == "idle")
    ok("history timer cancelled on reply", hid not in gw.timers)

    # -- resume error clears the transcript and falls back to create ------
    app.picker = [{"id": "store-2"}]
    app.note("stale row")
    rid = gw.next_id = 200
    gw.inflight[rid] = "session.resume"
    app._on_rpc({"id": rid, "error": {"code": -1,
                                      "message": "session not_found"}})
    await drive(app)
    ok("resume error: transcript cleared immediately", non_sys_blocks() == [])
    ok("resume error: picker dropped", app.picker is None)
    ok("resume error: not_found clears last_session",
       not os.path.exists(g.LAST_SESSION))
    ok("resume error: session.create fallback issued",
       sent_methods()[-1] == "session.create", str(sent_methods()[-1:]))
    ok("resume error: armed create timer",
       any(gw.inflight.get(r) == "session.create" for r in gw.timers))

    # -- the startup membership check -------------------------------------
    clear_last()
    write_last("store-gone")
    app.resume_checked("store-gone", {"sessions": [{"id": "store-x"}]})
    await drive(app)
    ok("check: unknown stored id clears the file (short list)",
       not os.path.exists(g.LAST_SESSION))
    ok("check: unknown stored id creates, does not resume",
       sent_methods()[-1] == "session.create")
    write_last("store-ok")
    app.resume_checked("store-ok",
                       {"sessions": [{"id": "store-ok", "title": "sym notes",
                                      "message_count": 3}]})
    await drive(app)
    ok("check: known row resumes by the full store key",
       params_last_of("session.resume") == {"session_id": "store-ok"},
       str(gw.ws.params_of("session.resume")))
    ok("check: validated store key kept for the picker filter",
       gw.stored_sid == "store-ok")
    ok("check: picker title carried into the marker",
       app.session_title == "sym notes")

    # a capped list makes the absence inconclusive: attempt, don't clear
    write_last("store-cap")
    n_before = len(gw.ws.sent)
    app.resume_checked("store-cap", {"sessions": [{"id": "x%d" % i}
                                                  for i in range(100)]})
    await drive(app)
    ok("check: capped list falls back to a resume attempt",
       gw.ws.params_last_of("session.resume") == {"session_id": "store-cap"}
       and os.path.exists(g.LAST_SESSION))

    # -- watchdog: an unanswered create fires the shared timeout ----------
    g.RESUME_TIMEOUT = 0.05
    rid = gw.next_id = 300
    gw.inflight[rid] = "session.create"
    gw.arm(rid, "session.create", "create")
    await asyncio.sleep(0.15)
    kinds_seen = []
    try:
        while True:
            k, p = app.events.get_nowait()
            kinds_seen.append((k, p))
    except asyncio.QueueEmpty:
        pass
    ok("timeout: fired and popped the request",
       ("timeout", ("create", None)) in kinds_seen and rid not in gw.inflight,
       str(kinds_seen))
    # A late reply for a fired timer must arm nothing.
    app._on_rpc({"id": rid, "result": {"session_id": "runtime-late",
                                       "stored_session_id": "store-late"}})
    await drive(app)
    ok("timeout: late reply dropped, no session armed", gw.sid is None)
    sent_history = [gw.ws.sent]
    for kind, payload in kinds_seen:
        if kind == "timeout":
            app.dispatch(kind, payload)
    await drive(app)
    ok("timeout: create timeout reconnects instead of parking",
       app.state == "dead" and app.reconnecting, str(app.state))
    # close() dropped the transport; keep the recorded history for the rest.
    hist = gw.ws.sent if gw.ws else sent_history[-1]
    gw.ws = FakeWS()
    gw.ws.sent = hist

    # -- picker: filtering, Esc-cancel of an outstanding list -------------
    app.gw.ready = True
    app.gw.sid = "runtime-cur"
    app.gw.stored_sid = "store-cur"
    app.show_picker({"sessions": [
        {"id": "store-cur", "title": "current"},
        {"session_id": "runtime-cur", "title": "runtime twin"},
        {"title": "no id at all"},
        {"id": "store-a", "title": "alpha"},
        {"id": "store-b", "title": "beta"},
    ]})
    ok("picker: current session and id-less rows filtered out",
       [g.session_row_sid(r) for r in (app.picker or [])]
       == ["store-a", "store-b"], str(app.picker))
    ok("picker: state is pick", app.state == "pick")
    app.input = "hello there"
    app.submit()
    ok("picker open: typed text refused, not submitted",
       "prompt.submit" not in sent_methods() and app.input == "",
       str(sent_methods()))
    app.key("KEY_2")
    ok("picker: digit 2 selects the second row", app.pick == 1)
    app.key("KEY_ENTER")
    await drive(app)
    ok("picker: Enter resumes by the store key",
       params_last_of("session.resume") == {"session_id": "store-b"},
       str(gw.ws.params_of("session.resume")))
    ok("picker resume: gw.forget before the swap",
       not gw.ready and gw.sid is None)
    ok("picker resume: transcript cleared before the round-trip",
       app.blocks == [])
    ok("picker resume: timer armed",
       any(gw.inflight.get(r) == "session.resume" for r in gw.timers))

    app.picker = None
    app.state = "idle"
    app.await_list = False
    app.gw.ready = True
    app.gw.sid = "runtime-cur"
    app.cmd_resume()
    await drive(app)
    ok("cmd_resume: list request sent with limit 100",
       params_last_of("session.list") == {"scope": "stored", "limit": 100,
                                          "picker": True},
       str(gw.ws.params_of("session.list")))
    ok("cmd_resume: wait is cancellable", app.await_list)
    app.key("KEY_ESC")
    ok("cmd_resume: Esc cancels the wait",
       not app.await_list and app.state == "idle")
    app._on_rpc({"id": gw.next_id, "result": {"sessions": [
        {"id": "late", "title": "late reply"}]}})
    await drive(app)
    ok("cmd_resume: late reply after Esc shows no picker",
       app.picker is None and app.state == "idle")

    # -- slash edges -------------------------------------------------------
    app.gw.ready = True
    app.gw.sid = "runtime-cur"
    app.gw.stored_sid = "store-cur"
    n_sent = len(gw.ws.sent)
    app.input = "/new extra"
    app.submit()
    ok("slash: /new with arguments prints usage and does nothing",
       "usage: /new" in blocks_text()[-1]
       and "session.create" not in sent_methods()[n_sent:])
    app.input = "//leading slash"
    app.submit()
    await asyncio.sleep(0.05)
    ok("slash: //text sends the literal text",
       (params_last_of("prompt.submit") or {}).get("text") == "/leading slash",
       str(params_last_of("prompt.submit")))
    app.input = "/resume extra"
    app.submit()
    ok("slash: /resume with arguments prints usage and does nothing",
       "usage: /resume" in blocks_text()[-1]
       and sent_methods().count("session.list") == 1)
    app.input = "/new"
    app.submit()
    await drive(app)
    ok("slash: plain /new resets and creates",
       non_sys_blocks() == [] and sent_methods()[-1] == "session.create"
       and app.session_marker == "")
    ok("slash: /new armed its create timer",
       any(gw.inflight.get(r) == "session.create" for r in gw.timers))

    # -- last_session round-trip through the real path ---------------------
    write_last("store-round-1234")
    ok("last_session: written 0600, one line, reads back",
       read_last() == "store-round-1234"
       and os.stat(g.LAST_SESSION).st_mode & 0o777 == 0o600)
    with open(g.LAST_SESSION, "w") as f:
        f.write("store-round-1234\nstore two")
    ok("last_session: whitespace-laden file refused", read_last() is None)
    clear_last()
    ok("last_session: clear removes the file",
       not os.path.exists(g.LAST_SESSION))

    # -- teardown ----------------------------------------------------------
    for t in gw.timers.values():
        t.cancel()
    me = asyncio.current_task()
    for t in asyncio.all_tasks():
        if t is not me and not t.done():
            t.cancel()

    bad = [c for c in checks if not c[1]]
    for name, passed, detail in checks:
        print("%s %s%s" % ("ok " if passed else "FAIL", name,
                           (" — " + detail) if (detail and not passed) else ""))
    print("harness: %d checks, %d failed" % (len(checks), len(bad)))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(asyncio.run(main()))
