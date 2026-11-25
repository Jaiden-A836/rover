#!/usr/bin/env python3
"""Drive a real Terminal.app window in the background (macOS).

  term.py start [--cols N --rows N] [--visible] -- CMD...   open a window running CMD
  term.py send TEXT                                        type into it (\\r \\e \\t \\xNN escapes)
  term.py key NAME...                                      enter esc tab up down left right pgup pgdn home end delete f1-f12 ctrl-backslash
  term.py shot OUT.png                                     screenshot of that window only
  term.py wait SECONDS
  term.py stop                                             quit CMD and close the window

The window opens with `open -g`, so Terminal is never activated and the window
stays behind what you are using; nothing is raised, minimised or focused. Needs Automation
(Terminal, System Events) and Screen Recording permission for the caller.
State lives in $ROVER_TERM_STATE or /tmp/rover-term.json.
"""
import json, os, subprocess, sys, time

STATE = os.environ.get("ROVER_TERM_STATE", "/tmp/rover-term.json")
HERE = os.path.dirname(os.path.abspath(__file__))
KEYS = {"enter": "\r", "esc": "\x1b", "tab": "\t", "up": "\x1b[A", "down": "\x1b[B",
        "right": "\x1b[C", "left": "\x1b[D", "pgup": "\x1b[5~", "pgdn": "\x1b[6~",
        "backspace": "\x7f", "space": " ", "home": "\x1b[H", "end": "\x1b[F",
        "delete": "\x1b[3~", "ctrl-backslash": "\x1c",
        # F1-F4 use the SS3 form, F5 and up the CSI tilde form, as terminals send them.
        **{f"f{n}": f"\x1bO{c}" for n, c in zip(range(1, 5), "PQRS")},
        **{f"f{n}": f"\x1b[{code}~" for n, code in zip(range(5, 13), (15, 17, 18, 19, 20, 21, 23, 24))}}

def osa(script):
    r = subprocess.run(["osascript", "-e", script], capture_output=True, text=True)
    if r.returncode:
        sys.exit("osascript failed: " + r.stderr.strip())
    return r.stdout.strip()

def load():
    try:
        return json.load(open(STATE))
    except FileNotFoundError:
        sys.exit("no window: run `term.py start` first")

def front():
    return osa('tell application "System Events" to get name of first process whose frontmost is true')

def window_ids():
    out = osa('tell application "Terminal" to get id of every window')
    return [int(x) for x in out.split(",") if x.strip()]

def start(args):
    cols, rows = 120, 40
    while args and args[0] != "--":
        flag = args.pop(0)
        if flag == "--cols": cols = int(args.pop(0))
        elif flag == "--rows": rows = int(args.pop(0))
        else: sys.exit("unknown flag " + flag)
    cmd = args[1:]
    if not cmd:
        sys.exit("usage: term.py start [--cols N --rows N] -- CMD...")
    if os.path.exists(STATE):
        stop([])
    fifo = f"/tmp/rover-term-{os.getpid()}.fifo"
    os.mkfifo(fifo)
    # Opened with `open -g`: Terminal does not become the active app and the new
    # window lands behind the window you are using.
    launcher = f"/tmp/rover-term-{os.getpid()}.command"
    with open(launcher, "w") as f:
        f.write("#!/bin/sh\ncd " + q(os.getcwd()) + "\nclear\nsleep 1.2\nexec python3 -I " + " ".join(
            q(a) for a in [os.path.join(HERE, "pty_proxy.py"), fifo, *cmd]) + "\n")
    os.chmod(launcher, 0o755)
    before, prev = window_ids(), front()
    subprocess.run(["open", "-g", "-a", "Terminal", launcher], check=True)
    wid = 0
    for _ in range(40):
        time.sleep(0.25)
        new = [w for w in window_ids() if w not in before]
        if new:
            wid = new[0]
            break
    if not wid:
        sys.exit("Terminal did not open a window")
    # Size by character cells; this does not change which window is in front.
    osa(f'''tell application "Terminal"
  set number of columns of selected tab of window id {wid} to {cols}
  set number of rows of selected tab of window id {wid} to {rows}
end tell''')
    park(wid)
    json.dump({"window": wid, "fifo": fifo, "launcher": launcher}, open(STATE, "w"))
    time.sleep(1.5)
    if prev and prev != "Terminal":
        osa(f'tell application "System Events" to set frontmost of process "{prev}" to true')
    now = front()
    note = "" if now == prev else f"  WARNING: focus moved {prev} -> {now}"
    print(f"window {wid} {cols}x{rows}{note}")

def park(wid):
    """Move the window past the right edge of the screen so it cannot cover
    anything, and keep the window you were using in front of it."""
    osa(f'''tell application "Finder" to set b to bounds of window of desktop
tell application "Terminal"
  set {{x1, y1, x2, y2}} to bounds of window id {wid}
  set bounds of window id {wid} to {{(item 3 of b) + 40, y1, (item 3 of b) + 40 + (x2 - x1), y2}}
end tell''')

def q(s):
    return "'" + s.replace("'", "'\\''") + "'"

def send_raw(text):
    st = load()
    fd = os.open(st["fifo"], os.O_WRONLY | os.O_NONBLOCK)
    os.write(fd, text.encode())
    os.close(fd)

def shot(path):
    st = load()
    r = subprocess.run(["screencapture", "-x", "-o", "-l", str(st["window"]), path],
                       capture_output=True, text=True)
    if r.returncode:
        sys.exit("could not capture the window (is Screen Recording allowed?) " + r.stderr)
    print(path)

def stop(_):
    try:
        st = json.load(open(STATE))
    except FileNotFoundError:
        return
    try:
        send_raw("\x03")
    except OSError:
        pass
    time.sleep(0.3)
    subprocess.run(["osascript", "-e", f'tell application "Terminal" to close window id {st["window"]} saving no'],
                   capture_output=True)
    for p in (STATE, st["fifo"], st.get("launcher", STATE)):
        try: os.remove(p)
        except FileNotFoundError: pass

def main():
    a = sys.argv[1:]
    if not a: sys.exit(__doc__)
    c, rest = a[0], a[1:]
    if c == "start": start(rest)
    elif c == "send": send_raw(rest[0].encode().decode("unicode_escape").encode("latin-1").decode("utf-8", "replace") if not rest[0].isascii() else rest[0].encode().decode("unicode_escape"))
    elif c == "key": send_raw("".join(KEYS.get(k, k) for k in rest))
    elif c == "shot": shot(rest[0])
    elif c == "wait": time.sleep(float(rest[0]))
    elif c == "stop": stop(rest)
    else: sys.exit(__doc__)

main()
