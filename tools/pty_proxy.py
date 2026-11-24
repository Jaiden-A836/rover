#!/usr/bin/env python3
"""Runs a command on a pty inside a real terminal window and accepts keystrokes from a fifo.

Used by term.py. Usage: pty_proxy.py FIFO CMD...
The real terminal answers capability queries (graphics, size, colour) on stdin;
those replies are forwarded to the command, so it sees the real terminal.
"""
import fcntl, os, pty, select, signal, struct, sys, termios, tty

fifo, cmd = sys.argv[1], sys.argv[2:]
pid, master = pty.fork()
if pid == 0:
    os.execvp(cmd[0], cmd)

def sync_size(*_):
    size = fcntl.ioctl(0, termios.TIOCGWINSZ, b"\0" * 8)
    fcntl.ioctl(master, termios.TIOCSWINSZ, size)
    os.kill(pid, signal.SIGWINCH)

signal.signal(signal.SIGWINCH, sync_size)
sync_size()
saved = termios.tcgetattr(0)
tty.setraw(0)
fd = os.open(fifo, os.O_RDONLY | os.O_NONBLOCK)
try:
    while True:
        try:
            ready, _, _ = select.select([0, master, fd], [], [], 0.2)
        except InterruptedError:
            continue
        if master in ready:
            try:
                data = os.read(master, 65536)
            except OSError:
                break
            if not data:
                break
            os.write(1, data)
        if 0 in ready:
            os.write(master, os.read(0, 4096))
        if fd in ready:
            data = os.read(fd, 4096)
            if data:
                os.write(master, data)
        done, _ = os.waitpid(pid, os.WNOHANG)
        if done:
            break
finally:
    termios.tcsetattr(0, termios.TCSADRAIN, saved)
