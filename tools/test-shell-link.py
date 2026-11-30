#!/usr/bin/env python3
"""Drive the gh0st shell link against a real client, on the device.

The link is one end of a `socketpair(AF_UNIX, SOCK_SEQPACKET)` whose fd
number the shell puts in `GH0ST_SHELL_FD` (`docs/apps.md`, "Shell link").
This script plays the shell: it makes the pair, starts the client with one
end, and holds the other, so the handshake and the pause/resume cycle are
exercised without a tile tap.

    python3 tools/test-shell-link.py [--bin /usr/bin/tinyhermes] [--fb /dev/fb0]

What it asserts:

  1. the client says `hello 2` as it starts (an app that never speaks is
     treated as stock, and the shell keeps painting the grid over it);
  2. `pause` is answered `paused`, and the client then draws nothing — a
     control-socket change while paused leaves the panel byte-identical;
  3. `resume` repaints, and that change is then on the glass.

Run it with `APPLaunch.service` stopped: two writers on `/dev/fb0` flicker,
and the shell would be painting its own grid. `--fb` reads the panel to
compare frames; the client's own log lines land in `/tmp/tinyhermes.log`.
"""
import argparse
import json
import os
import socket
import subprocess
import sys
import time

PANEL_BYTES = 320 * 170 * 2


def read_fb(path):
    with open(path, "rb") as f:
        return f.read(PANEL_BYTES)


def send(sock, *fields):
    sock.send("\t".join(fields).encode())
    print(f"  shell -> {' '.join(fields)}")


def expect(sock, verb, timeout=5.0):
    """The next message, checked to be `verb` (and returned whole)."""
    sock.settimeout(timeout)
    try:
        raw = sock.recv(8192)
    except socket.timeout:
        return None
    fields = raw.decode("utf-8", "replace").split("\t")
    print(f"  app   -> {' '.join(fields)}")
    return fields if fields[0] == verb else None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default="/usr/bin/tinyhermes")
    ap.add_argument("--fb", default="/dev/fb0")
    ap.add_argument("--sock", default="/tmp/tinyhermes.sock")
    args = ap.parse_args()

    if not os.path.exists(args.bin):
        sys.exit(f"no client at {args.bin}")

    shell_end, app_end = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
    env = dict(os.environ)
    env["GH0ST_SHELL_FD"] = str(app_end.fileno())
    env["ZERO_CTL_SOCK"] = args.sock

    log = "/tmp/tinyhermes.log"
    try:
        os.unlink(log)
    except OSError:
        pass

    proc = subprocess.Popen(
        [args.bin],
        env=env,
        pass_fds=(app_end.fileno(),),
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    app_end.close()  # the child owns it now; holding it would keep the link open

    ok = True
    def check(cond, what):
        nonlocal ok
        print(f"  {'ok  ' if cond else 'FAIL'} {what}")
        if not cond:
            ok = False

    try:
        # 1. the handshake, both directions
        send(shell_end, "hello", "2")
        check(expect(shell_end, "hello") is not None, "the client said `hello 2`")

        time.sleep(1.5)  # let the first frame land
        frame_a = read_fb(args.fb)
        check(any(frame_a), "the client painted the panel")

        # 2. pause: answered, and nothing more is drawn
        send(shell_end, "pause")
        check(expect(shell_end, "paused") is not None, "`pause` answered `paused`")
        time.sleep(0.5)

        # A change that would repaint if the client were still drawing: the
        # control socket appends to the prompt bar.
        try:
            ctl = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            ctl.connect(args.sock)
            ctl.sendall(
                (json.dumps({"cmd": "text", "value": "paused-probe"}) + "\n").encode()
            )
            ctl.close()
            print("  shell -> control socket: text paused-probe")
        except OSError as e:
            check(False, f"the control socket answered ({e})")
        time.sleep(1.0)
        frame_b = read_fb(args.fb)
        check(frame_a == frame_b, "no frame while paused (panel byte-identical)")

        # 3. resume: the change lands
        send(shell_end, "resume")
        time.sleep(1.5)
        frame_c = read_fb(args.fb)
        check(frame_c != frame_b, "`resume` repainted the panel")
    finally:
        try:
            shell_end.close()
        except OSError:
            pass
        # Closing the link is how the shell tells an app it is gone; the
        # client keeps running (docs: "If the shell goes away, keep
        # running"), so stop it explicitly.
        time.sleep(0.5)
        proc.terminate()
        try:
            out, _ = proc.communicate(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            out, _ = proc.communicate()
        if out:
            print("--- client output ---")
            print(out.strip())
        print("--- client log ---")
        try:
            print(open(log).read().strip())
        except OSError as e:
            print(f"(no log: {e})")

    print("\nRESULT:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
