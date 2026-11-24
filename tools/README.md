# tools

`term.py` drives a real Terminal.app window in the background on macOS, so Rover can be checked in the terminal people actually use.

```
tools/term.py start --cols 140 --rows 45 -- ./target/release/rover --graphics halfblocks
tools/term.py send '\x0c'                      # ctrl-L
tools/term.py send 'https://example.com\r'
tools/term.py key tab enter esc up down
tools/term.py wait 10
tools/term.py shot out.png                     # that window only
tools/term.py stop
```

The window opens with `open -g`, so Terminal is not activated and the window stays behind what you are using. `start` warns if focus moved. Needs Screen Recording permission for the caller and Automation permission for Terminal. `pty_proxy.py` runs inside the window and forwards keys from a fifo.
