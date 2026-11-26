//! Playing video and audio that a page holds.
//!
//! The browser decodes and plays the media, sound included. Rover controls the
//! page's own `<video>` and `<audio>` elements with one small script per
//! request, and shows the video picture by asking the page for a frame.

use crate::error::RoverError;
use serde::Deserialize;

/// Width in pixels of the frames Rover asks for. Terminal pictures are small,
/// so a wider frame only costs time.
pub const FRAME_WIDTH: u32 = 480;

/// What to do to the page's media.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaAction {
    /// Change nothing, only report.
    Poll,
    /// Play when paused, pause when playing.
    Toggle,
    /// Move by this many seconds, back when negative.
    Seek(i32),
    /// Mute, or unmute.
    Mute,
    /// Change the volume by this many percent points.
    Volume(i32),
}

impl MediaAction {
    fn name(self) -> &'static str {
        match self {
            Self::Poll => "poll",
            Self::Toggle => "toggle",
            Self::Seek(_) => "seek",
            Self::Mute => "mute",
            Self::Volume(_) => "volume",
        }
    }

    fn argument(self) -> f64 {
        match self {
            Self::Seek(by) => f64::from(by),
            Self::Volume(by) => f64::from(by) / 100.0,
            _ => 0.0,
        }
    }
}

/// What the page reported about one media element.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct MediaReport {
    /// The script found an element.
    #[serde(default)]
    pub ok: bool,
    /// Why not.
    #[serde(default)]
    pub error: Option<String>,
    /// Rover's id for the element, shared with the page layout.
    #[serde(default)]
    pub id: String,
    /// A `<video>`, not an `<audio>`.
    #[serde(default)]
    pub video: bool,
    /// Not playing right now.
    #[serde(default)]
    pub paused: bool,
    /// Reached the end.
    #[serde(default)]
    pub ended: bool,
    /// Muted.
    #[serde(default)]
    pub muted: bool,
    /// Volume from 0 to 1.
    #[serde(default)]
    pub volume: f64,
    /// Position in seconds.
    #[serde(default)]
    pub t: f64,
    /// Length in seconds, 0 when unknown or live.
    #[serde(default)]
    pub d: f64,
    /// A stream with no end.
    #[serde(default)]
    pub live: bool,
    /// Picture size in pixels.
    #[serde(default)]
    pub w: u32,
    /// Picture height in pixels.
    #[serde(default)]
    pub h: u32,
    /// Waiting for data.
    #[serde(default)]
    pub waiting: bool,
    /// The browser could not play it. `MediaError.code`, or 0.
    #[serde(default)]
    pub failed: u32,
    /// The page muted it because the browser refused sound without a click.
    #[serde(default)]
    pub forced_mute: bool,
    /// A frame of the picture as a JPEG data URL.
    #[serde(default)]
    pub frame: Option<String>,
    /// The page does not let script read the picture.
    #[serde(default)]
    pub tainted: bool,
    /// Protected (DRM) media: the browser plays it but gives no picture.
    #[serde(default)]
    pub protected: bool,
    /// Elements on the page.
    #[serde(default)]
    pub count: u32,
    /// Where the element sits on the page: left, top, width, height.
    #[serde(default)]
    pub rect: Option<[f64; 4]>,
}

impl MediaReport {
    /// Parse the script's reply.
    pub fn parse(text: &str) -> Result<Self, RoverError> {
        serde_json::from_str(text)
            .map_err(|err| RoverError::Protocol(format!("the media reply was not readable: {err}")))
    }

    /// Making sound or picture right now.
    pub fn playing(&self) -> bool {
        self.ok && !self.paused && !self.ended && self.failed == 0
    }

    /// One short line for the status bar.
    pub fn status(&self) -> String {
        if !self.ok {
            return "No video or audio on this page.".into();
        }
        let kind = if self.video { "video" } else { "audio" };
        if self.failed != 0 {
            return format!("This {kind} cannot be played by the browser.");
        }
        let state = if self.ended {
            "ended"
        } else if self.waiting && !self.paused {
            "buffering"
        } else if self.paused {
            "paused"
        } else {
            "playing"
        };
        let clock = if self.live {
            format!("live {}", clock(self.t))
        } else if self.d > 0.0 {
            format!("{} / {}", clock(self.t), clock(self.d))
        } else {
            clock(self.t)
        };
        let sound = if self.muted {
            if self.forced_mute {
                "muted (click the page first for sound)".to_string()
            } else {
                "muted".to_string()
            }
        } else {
            format!("volume {}%", (self.volume * 100.0).round() as i32)
        };
        let shield = if self.protected && self.video {
            ", protected"
        } else {
            ""
        };
        format!("{kind} {state} {clock}, {sound}{shield}")
    }
}

/// `1:05`, or `1:02:03` past an hour.
pub fn clock(seconds: f64) -> String {
    let total = if seconds.is_finite() && seconds > 0.0 {
        seconds as u64
    } else {
        0
    };
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// The script that does `action` to a media element and reports on it.
///
/// `id` names the element Rover marked, and `None` lets the page choose: the
/// one playing, else the largest video, else the first. `frame` is the width of
/// the picture to return, or 0 for none.
pub fn media_script(
    id: Option<&str>,
    action: MediaAction,
    frame: u32,
) -> Result<String, RoverError> {
    let id = match id {
        Some(id) if !id.is_empty() => {
            if !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                return Err(RoverError::Protocol("that element id is not valid".into()));
            }
            serde_json::to_string(id)?
        }
        _ => "null".to_string(),
    };
    let arg = action.argument();
    let arg = if arg.is_finite() { arg } else { 0.0 };
    Ok(SCRIPT
        .replace("__ID__", &id)
        .replace("__ACT__", &format!("\"{}\"", action.name()))
        .replace("__ARG__", &arg.to_string())
        .replace("__FRAME__", &frame.to_string()))
}

const SCRIPT: &str = r###"(function() {
  var id = __ID__, act = __ACT__, arg = __ARG__, fw = __FRAME__;
  try {
    function gather(root, out, depth) {
      var found = root.querySelectorAll("video,audio");
      for (var i = 0; i < found.length; i++) out.push(found[i]);
      if (depth > 3) return;
      var all = root.querySelectorAll("*"), seen = 0;
      for (var j = 0; j < all.length && seen < 4000; j++, seen++) {
        if (all[j].shadowRoot) gather(all[j].shadowRoot, out, depth + 1);
      }
    }
    function area(m) { var r = m.getBoundingClientRect(); return r.width * r.height; }
    function pick() {
      if (id) {
        var named = document.querySelector('[data-rover-id="' + id + '"]');
        if (named && named.play) return named;
      }
      var cached = window.__roverMedia;
      if (!id && cached && cached.isConnected) return cached;
      var list = [];
      gather(document, list, 0);
      window.__roverCount = list.length;
      if (!list.length) return null;
      var live = list.filter(function(m) { return !m.paused && !m.ended; });
      if (live.length) return live[0];
      var big = list.filter(function(m) { return area(m) > 1600; });
      big.sort(function(a, b) { return area(b) - area(a); });
      return big[0] || list[0];
    }
    var el = pick();
    if (!el) return JSON.stringify({ ok: false, error: "none", count: 0 });
    window.__roverMedia = el;
    if (!el.getAttribute("data-rover-id")) el.setAttribute("data-rover-id", "r" + Math.random().toString(36).slice(2, 10));
    function begin() {
      if (el.ended) { try { el.currentTime = 0; } catch (e) {} }
      var p = el.play();
      if (p && p.catch) {
        p.catch(function() {
          el.muted = true; el.__roverForced = true;
          var q = el.play();
          if (q && q.catch) q.catch(function() {});
        });
      }
    }
    if (act === "toggle") {
      if (el.paused || el.ended) begin(); else el.pause();
    } else if (act === "seek") {
      var top = isFinite(el.duration) ? el.duration : (el.seekable && el.seekable.length ? el.seekable.end(el.seekable.length - 1) : 1e9);
      el.currentTime = Math.max(0, Math.min(top, el.currentTime + arg));
    } else if (act === "mute") {
      el.muted = !el.muted;
      if (!el.muted) { el.__roverForced = false; if (el.volume === 0) el.volume = 0.5; }
    } else if (act === "volume") {
      el.volume = Math.max(0, Math.min(1, Math.round((el.volume + arg) * 100) / 100));
      if (arg > 0 && el.muted) { el.muted = false; el.__roverForced = false; }
    }
    var out = {
      ok: true, id: el.getAttribute("data-rover-id"), video: el.tagName === "VIDEO",
      paused: el.paused, ended: el.ended, muted: el.muted, volume: el.volume,
      t: el.currentTime || 0, d: isFinite(el.duration) ? el.duration : 0, live: el.duration === Infinity,
      w: el.videoWidth || 0, h: el.videoHeight || 0, waiting: el.readyState < 3 && !el.paused,
      failed: el.error ? (el.error.code || 1) : 0, forced_mute: !!el.__roverForced, protected: !!el.mediaKeys, count: window.__roverCount || 1
    };
    if (fw > 0 && out.video && el.readyState >= 2 && el.videoWidth > 0) {
      var stamp = el.currentTime + ":" + el.videoWidth;
      if (act !== "poll" || el.__roverStamp !== stamp) {
        try {
          if (out.protected) throw new Error("protected");
          var k = Math.min(1, fw / el.videoWidth), c = document.createElement("canvas");
          c.width = Math.max(1, Math.round(el.videoWidth * k)); c.height = Math.max(1, Math.round(el.videoHeight * k));
          c.getContext("2d").drawImage(el, 0, 0, c.width, c.height);
          out.frame = c.toDataURL("image/jpeg", 0.7);
          el.__roverStamp = stamp;
          el.setAttribute("data-rover-live", "1");
        } catch (e) {
          out.tainted = true;
          el.setAttribute("data-rover-live", "1");
          var b = el.getBoundingClientRect();
          out.rect = [b.left + (window.scrollX || 0), b.top + (window.scrollY || 0), b.width, b.height];
        }
      }
    }
    return JSON.stringify(out);
  } catch (e) { return JSON.stringify({ ok: false, error: String(e) }); }
})()"###;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn clocks_read_naturally() {
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(65.4), "1:05");
        assert_eq!(clock(3723.0), "1:02:03");
        assert_eq!(clock(f64::NAN), "0:00");
        assert_eq!(clock(-4.0), "0:00");
    }

    #[test]
    fn the_script_carries_its_arguments() {
        let script = media_script(Some("rab12"), MediaAction::Seek(-5), 480).unwrap();
        assert!(script.contains(r#"var id = "rab12", act = "seek", arg = -5, fw = 480;"#));
        let any = media_script(None, MediaAction::Toggle, 0).unwrap();
        assert!(any.contains("var id = null, act = \"toggle\""));
        assert!(media_script(Some("a\"b"), MediaAction::Poll, 0).is_err());
    }

    #[test]
    fn reports_parse_and_read_as_a_line() {
        let report = MediaReport::parse(
            r#"{"ok":true,"id":"r1","video":true,"paused":false,"ended":false,"muted":false,"volume":0.8,"t":65,"d":300,"w":640,"h":360}"#,
        )
        .unwrap();
        assert!(report.playing());
        assert_eq!(report.status(), "video playing 1:05 / 5:00, volume 80%");
        let muted = MediaReport {
            ok: true,
            muted: true,
            forced_mute: true,
            paused: true,
            ..MediaReport::default()
        };
        assert!(!muted.playing());
        assert!(muted.status().contains("click the page first"));
        let shielded = MediaReport {
            ok: true,
            video: true,
            protected: true,
            ..MediaReport::default()
        };
        assert!(shielded.status().ends_with("protected"));
        let none = MediaReport::parse(r#"{"ok":false,"error":"none"}"#).unwrap();
        assert_eq!(none.status(), "No video or audio on this page.");
    }
}
