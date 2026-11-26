//! The page script that reads layout for Rover's renderer.
//!
//! It returns geometry, computed colors, text, and image references as JSON.
//! It never returns pixels of the page. Rover paints from this data.

/// JavaScript that reports whether the page changed since the last scene.
///
/// The scene script installs a `MutationObserver` that counts changes. This
/// reads the counter and how long the page has been quiet.
pub fn probe_script() -> &'static str {
    r###"(function() {
  var r = window.__roverRev || 0, t = window.__roverAt || 0;
  var m = false;
  try {
    var c = window.__roverMedia;
    if (c && c.isConnected) m = !c.paused && !c.ended;
    else { var l = document.querySelectorAll("video,audio"); for (var i = 0; i < l.length; i++) { if (!l[i].paused && !l[i].ended) { window.__roverMedia = l[i]; m = true; break; } } }
  } catch (e) {}
  return JSON.stringify({ rev: r, quiet: t ? Math.round(performance.now() - t) : 100000, on: !!window.__roverObserver, media: m });
})()"###
}

/// JavaScript that serializes the current document as a scene.
pub fn scene_script() -> &'static str {
    r###"(function() {
  try {
    if (!window.__roverObserver && window.MutationObserver) {
      window.__roverRev = 0;
      window.__roverObserver = new MutationObserver(function(list) {
        for (var i = 0; i < list.length; i++) {
          var m = list[i];
          if (m.type === "attributes" && (m.attributeName || "").indexOf("data-rover") === 0) continue;
          window.__roverRev++; window.__roverAt = performance.now();
          return;
        }
      });
      window.__roverObserver.observe(document.documentElement, { subtree: true, childList: true, attributes: true, characterData: true,
        attributeFilter: ["class", "style", "src", "srcset", "hidden", "href", "value", "open", "aria-hidden", "aria-expanded", "disabled", "checked", "width", "height"] });
      window.addEventListener("load", function() { window.__roverRev++; window.__roverAt = performance.now(); }, true);
      window.addEventListener("resize", function() { window.__roverRev++; window.__roverAt = performance.now(); });
    }
    var MAX_ITEMS = 14000, MAX_TEXT = 9000;
    var sx = window.scrollX || 0, sy = window.scrollY || 0;
    // On a long page only the part near the view is read: two screens above
    // and three below. Rover asks again when the view nears an edge.
    var innerH = window.innerHeight || 800;
    var fullH = Math.max(document.documentElement.scrollHeight || 0, document.body ? document.body.scrollHeight : 0);
    var WIN = fullH > innerH * 7 ? [sy - innerH * 2, sy + innerH * 4] : null;
    // What is on screen is always read in full, with everything that holds it,
    // so a fixed banner or a dropdown inside a far-off block is not lost.
    var KEEP = new Set();
    if (WIN && document.elementsFromPoint) {
      var kw = window.innerWidth || 1000;
      for (var ky = 0; ky < 12; ky++) {
        for (var kx = 0; kx < 16; kx++) {
          var stack = [];
          try { stack = document.elementsFromPoint((kx + 0.5) * kw / 16, (ky + 0.5) * innerH / 12); } catch (e) {}
          for (var ki = 0; ki < stack.length; ki++) {
            for (var ka = stack[ki]; ka && !KEEP.has(ka); ka = ka.parentElement) KEEP.add(ka);
          }
        }
      }
    }
    var OX = sx, OY = sy, curKey = [], curTier = 0, curFx = null;
    var items = [], hits = [], textCount = 0, seq = 0;
    var cv = document.createElement("canvas"); cv.width = 1; cv.height = 1;
    var cx = cv.getContext("2d", { willReadFrequently: true });
    var colorCache = {};
    function col(value) {
      if (!value) return null;
      var hit = colorCache[value];
      if (hit !== undefined) return hit;
      var out = null;
      // Computed colors are almost always plain rgb()/rgba(). Reading those
      // directly is exact; the canvas can shift values by a step when the
      // browser color-manages it.
      var plain = /^rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)(?:\s*[,\/]\s*([\d.]+)(%?))?\s*\)$/.exec(value);
      if (plain) {
        var alpha = plain[4] === undefined ? 1 : parseFloat(plain[4]) / (plain[5] ? 100 : 1);
        out = [Math.round(+plain[1]), Math.round(+plain[2]), Math.round(+plain[3]), Math.round(Math.max(0, Math.min(1, alpha)) * 255)];
        colorCache[value] = out;
        return out;
      }
      try {
        cx.clearRect(0, 0, 1, 1);
        cx.fillStyle = "#000"; cx.fillStyle = value;
        cx.fillRect(0, 0, 1, 1);
        var d = cx.getImageData(0, 0, 1, 1).data;
        out = [d[0], d[1], d[2], d[3]];
      } catch (e) { out = null; }
      colorCache[value] = out;
      return out;
    }
    function fade(c, o) {
      if (!c || o >= 1) return c;
      return [c[0], c[1], c[2], Math.round(c[3] * o)];
    }
    function ensureId(el) {
      var id = el.getAttribute("data-rover-id");
      if (!id) {
        id = "r" + Math.random().toString(36).slice(2, 10);
        el.setAttribute("data-rover-id", id);
      }
      return id;
    }
    function px(v) { var n = parseFloat(v); return isFinite(n) ? n : 0; }
    function abs(r) { return { x: r.left + OX, y: r.top + OY, w: r.width, h: r.height }; }
    function inter(a, b) {
      if (!a) return b; if (!b) return a;
      var x1 = Math.max(a.x, b.x), y1 = Math.max(a.y, b.y);
      var x2 = Math.min(a.x + a.w, b.x + b.w), y2 = Math.min(a.y + a.h, b.y + b.h);
      return { x: x1, y: y1, w: Math.max(0, x2 - x1), h: Math.max(0, y2 - y1) };
    }
    function push(item, z, clip) {
      if (items.length >= MAX_ITEMS) return;
      if (clip) item.clip = clip;
      if (curFx && item.t !== "frame") item.fx = curFx;
      item._k = curKey.concat([item.t === "text" ? 0.2 : curTier, seq++]);
      items.push(item);
    }
    function splitTop(s) {
      var out = [], depth = 0, start = 0;
      for (var i = 0; i < s.length; i++) {
        var ch = s.charCodeAt(i);
        if (ch === 40) depth++;
        else if (ch === 41) depth--;
        else if (ch === 44 && depth === 0) { out.push(s.slice(start, i).trim()); start = i + 1; }
      }
      out.push(s.slice(start).trim());
      return out;
    }
    function spot(token, total, axis) {
      var m = /^(-?[\d.]+)(%|px)?$/.exec(token);
      if (!m) return null;
      var v = parseFloat(m[1]);
      return m[2] === "%" ? v / 100 : (m[2] === "px" || !m[2] ? v / Math.max(1e-4, total) : null);
    }
    function place(word, size) {
      if (word === "left" || word === "top") return 0;
      if (word === "right" || word === "bottom") return size;
      if (word === "center") return size / 2;
      var m = /^(-?[\d.]+)(%|px)?$/.exec(word);
      if (!m) return size / 2;
      return m[2] === "%" ? size * parseFloat(m[1]) / 100 : parseFloat(m[1]);
    }
    // One gradient function laid out in a tile of w by h pixels.
    function gradientOf(layer, w, h, o) {
      var m = /^(repeating-)?(linear|radial)-gradient\(([\s\S]*)\)$/.exec(layer);
      if (!m) return null;
      var radial = m[2] === "radial", args = splitTop(m[3]), cfg = "";
      if (args.length && !/^(rgba?|hsla?|color|#)/.test(args[0])) {
        if (radial ? /circle|ellipse|closest|farthest|\bat\b|^[\d.]/.test(args[0]) : /^(to |-?[\d.]+(deg|rad|turn|grad))/.test(args[0])) cfg = args.shift();
      }
      var g = { k: radial ? "r" : "l", angle: 180, st: [], rep: !!m[1] };
      var length = 1;
      if (!radial) {
        var a = /^(-?[\d.]+)(deg|rad|turn|grad)/.exec(cfg);
        if (a) {
          var v = parseFloat(a[1]);
          g.angle = a[2] === "rad" ? v * 180 / Math.PI : (a[2] === "turn" ? v * 360 : (a[2] === "grad" ? v * 0.9 : v));
        } else if (/^to /.test(cfg)) {
          var top = /top/.test(cfg), bottom = /bottom/.test(cfg), left = /left/.test(cfg), right = /right/.test(cfg);
          var t = Math.atan2(h, w) * 180 / Math.PI;
          if (top && right) g.angle = t;
          else if (top && left) g.angle = -t;
          else if (bottom && right) g.angle = 180 - t;
          else if (bottom && left) g.angle = 180 + t;
          else if (right) g.angle = 90;
          else if (left) g.angle = 270;
          else if (top) g.angle = 0;
          else g.angle = 180;
        }
        var rad = g.angle * Math.PI / 180;
        length = Math.abs(w * Math.sin(rad)) + Math.abs(h * Math.cos(rad));
      } else {
        var at = /\bat\s+(.*)$/.exec(cfg), head = at ? cfg.slice(0, at.index) : cfg;
        var cx = w / 2, cy = h / 2;
        if (at) {
          var pp = at[1].trim().split(/\s+/);
          if (pp.length === 1) {
            if (pp[0] === "top" || pp[0] === "bottom") { cy = place(pp[0], h); }
            else cx = place(pp[0], w);
          } else if (pp.length >= 2) {
            var first = pp[0], second = pp[1];
            if (first === "top" || first === "bottom" || second === "left" || second === "right") { var tmp = first; first = second; second = tmp; }
            cx = place(first, w); cy = place(second, h);
          }
        }
        var dl = cx, dr = w - cx, dt = cy, db = h - cy;
        var circle = /circle/.test(head);
        var nums = head.match(/-?[\d.]+(?:px|%)?/g) || [];
        var rx, ry;
        if (nums.length) {
          var lens = nums.map(function(n, i) { return /%$/.test(n) ? parseFloat(n) / 100 * (i === 0 ? w : h) : parseFloat(n); });
          rx = lens[0]; ry = lens.length > 1 ? lens[1] : lens[0];
        } else {
          var mode = (/(closest|farthest)-(side|corner)/.exec(head) || [0, "farthest", "corner"]);
          var far = mode[1] === "farthest";
          var sx = far ? Math.max(dl, dr) : Math.min(dl, dr), sy = far ? Math.max(dt, db) : Math.min(dt, db);
          if (mode[2] === "side") {
            if (circle) { rx = ry = far ? Math.max(sx, sy) : Math.min(sx, sy); } else { rx = sx; ry = sy; }
          } else if (circle) {
            rx = ry = Math.sqrt(sx * sx + sy * sy);
          } else { rx = sx * Math.SQRT2; ry = sy * Math.SQRT2; }
        }
        g.cx = cx; g.cy = cy; g.rx = Math.max(0.01, rx); g.ry = Math.max(0.01, ry);
        length = g.rx;
      }
      var stops = [];
      for (var i = 0; i < args.length; i++) {
        var sm = /^((?:rgba?|hsla?|color|lab|lch|oklab|oklch)\([^)]*\)|#[0-9a-fA-F]+|[a-zA-Z]+)\s*(.*)$/.exec(args[i]);
        if (!sm) continue;
        var c = col(sm[1]);
        if (!c) continue;
        c = fade(c, o);
        var ps = sm[2] ? sm[2].trim().split(/\s+/) : [];
        if (!ps.length) stops.push({ p: null, c: c });
        for (var j = 0; j < ps.length && j < 2; j++) stops.push({ p: spot(ps[j], length), c: c });
      }
      if (stops.length < 1) return null;
      if (stops.length === 1) stops.push({ p: null, c: stops[0].c });
      if (stops[0].p === null) stops[0].p = 0;
      if (stops[stops.length - 1].p === null) stops[stops.length - 1].p = 1;
      var prev = stops[0].p;
      for (var k = 1; k < stops.length; k++) {
        if (stops[k].p !== null) { if (stops[k].p < prev) stops[k].p = prev; prev = stops[k].p; }
      }
      for (var s0 = 0; s0 < stops.length; s0++) {
        if (stops[s0].p !== null) continue;
        var e = s0; while (stops[e].p === null) e++;
        var lo = stops[s0 - 1].p, hi = stops[e].p;
        for (var q = s0; q < e; q++) stops[q].p = lo + (hi - lo) * (q - s0 + 1) / (e - s0 + 1);
        s0 = e;
      }
      // Colors blend with their alpha premultiplied in CSS. A fully clear stop
      // takes its neighbor's color so a fade to "transparent" stays clean.
      for (var z = 0; z < stops.length; z++) {
        if (stops[z].c[3] !== 0) continue;
        var near = z > 0 && stops[z - 1].c[3] !== 0 ? stops[z - 1].c : (z + 1 < stops.length && stops[z + 1].c[3] !== 0 ? stops[z + 1].c : null);
        if (near) stops[z].c = [near[0], near[1], near[2], 0];
      }
      g.st = stops;
      return g;
    }
    // Every gradient layer of a background, bottom layer first, each with the
    // tile that background-size and background-position give it.
    function gradientLayers(cs, rect, o) {
      var image = cs.backgroundImage;
      if (!image || image === "none" || image.indexOf("gradient(") < 0) return [];
      var layers = splitTop(image), sizes = splitTop(cs.backgroundSize || "auto"), poss = splitTop(cs.backgroundPosition || "0% 0%"), reps = splitTop(cs.backgroundRepeat || "repeat");
      var out = [];
      for (var i = layers.length - 1; i >= 0; i--) {
        if (layers[i].indexOf("gradient(") < 0) continue;
        var size = sizes[i % sizes.length], tile = null, w = rect.w, h = rect.h;
        var tx = 0, ty = 0;
        if (size && !/^(auto|auto auto|cover|contain)$/.test(size)) {
          var p = lenPair(size);
          if (p) {
            w = p[0][1] === 2 ? rect.w * p[0][0] / 100 : (p[0][1] === 1 ? p[0][0] : rect.w);
            h = p[1][1] === 2 ? rect.h * p[1][0] / 100 : (p[1][1] === 1 ? p[1][0] : rect.h);
          }
        }
        var rep = repeatOf(reps[i % reps.length]);
        if (Math.abs(w - rect.w) > 0.5 || Math.abs(h - rect.h) > 0.5) {
          var pos = position2(poss[i % poss.length]);
          tx = pos ? (pos[0][1] ? (rect.w - w) * pos[0][0] / 100 : pos[0][0]) : 0;
          ty = pos ? (pos[1][1] ? (rect.h - h) * pos[1][0] / 100 : pos[1][0]) : 0;
          tile = [tx, ty, w, h];
        }
        var g = gradientOf(layers[i], w, h, o);
        if (!g) continue;
        g.i = i;
        if (tile) { g.tile = tile; g.trep = rep !== "no-repeat"; }
        out.push(g);
        if (out.length >= 6) break;
      }
      return out;
    }
    function shadows(value, o, text, inset) {
      if (!value || value === "none") return [];
      var out = [], parts = value.split(/,(?![^(]*\))/);
      for (var i = 0; i < parts.length && out.length < 4; i++) {
        var part = parts[i].trim();
        if (!text && /(^|\s)inset(\s|$)/.test(part) !== !!inset) continue;
        part = part.replace(/(^|\s)inset(\s|$)/, " ");
        var cm = /rgba?\([^)]*\)/.exec(part);
        var c = cm ? col(cm[0]) : null;
        if (!c) continue;
        var nums = part.replace(cm[0], "").match(/-?[\d.]+(?:px)?/g) || [];
        if (nums.length < 2) continue;
        var v = nums.map(parseFloat);
        out.push({ dx: v[0], dy: v[1], b: Math.max(0, v[2] || 0), s: v[3] || 0, c: fade(c, o) });
      }
      return out;
    }
    function filters(value) {
      if (!value || value === "none") return [];
      var out = [], re = /(blur|grayscale|brightness|contrast|invert|saturate)\(([^)]*)\)/g, m;
      while ((m = re.exec(value)) !== null && out.length < 6) {
        var n = parseFloat(m[2]);
        if (!isFinite(n)) continue;
        if (m[2].indexOf("%") >= 0) n = n / 100;
        out.push([m[1], n]);
      }
      return out;
    }
    function lenPair(text) {
      var parts = String(text || "").trim().split(/\s+/), out = [];
      for (var i = 0; i < parts.length && out.length < 2; i++) {
        var p = parts[i];
        if (p === "auto") out.push([0, 0]);
        else if (/%$/.test(p)) out.push([parseFloat(p), 2]);
        else if (/px$/.test(p) || /^-?[\d.]+$/.test(p)) out.push([parseFloat(p), 1]);
        else return null;
      }
      if (out.length === 1) out.push(out[0][1] === 0 ? [0, 0] : [0, 0]);
      return out.length === 2 ? out : null;
    }
    function position2(text) {
      var p = lenPair(String(text || "").replace(/\bauto\b/g, "0px"));
      if (!p) return null;
      return [[p[0][0], p[0][1] === 2], [p[1][0], p[1][1] === 2]];
    }
    function repeatOf(v) {
      if (!v) return "no-repeat";
      v = v.split(",")[0].trim();
      if (v === "repeat" || v === "repeat repeat") return "repeat";
      if (v === "repeat-x" || v === "repeat no-repeat") return "repeat-x";
      if (v === "repeat-y" || v === "no-repeat repeat") return "repeat-y";
      return "no-repeat";
    }
    function urlOf(bgImage) {
      var m = /url\((['"]?)(.*?)\1\)/.exec(bgImage || "");
      return m ? m[2] : "";
    }
    function kindOf(el) {
      var tag = el.tagName;
      if (tag === "A") return el.href ? "link" : null;
      if (tag === "VIDEO" || tag === "AUDIO") return "media";
      if (tag === "INPUT") {
        var t = (el.type || "text").toLowerCase();
        if (t === "hidden") return null;
        if (t === "password") return "password";
        if (t === "file") return "file";
        if (t === "button" || t === "submit" || t === "reset" || t === "checkbox" || t === "radio" || t === "image") return "button";
        return "field";
      }
      if (tag === "TEXTAREA") return "field";
      if (tag === "SELECT") return "select";
      if (el.isContentEditable && !(el.parentElement && el.parentElement.isContentEditable)) return "field";
      if (el.getAttribute("role") === "textbox") return "field";
      if (tag === "BUTTON" || el.getAttribute("role") === "button" || el.hasAttribute("onclick")) return "button";
      return null;
    }
    function textOf(node, cs) {
      var s = node.nodeValue;
      var tt = cs.textTransform;
      if (tt === "uppercase") s = s.toUpperCase();
      else if (tt === "lowercase") s = s.toLowerCase();
      else if (tt === "capitalize") s = s.replace(/(^|\s)(\S)/g, function(_, a, b) { return a + b.toUpperCase(); });
      return s;
    }
    function textRuns(node, cs, o, z, clip) {
      var raw = node.nodeValue;
      if (!raw || !/\S/.test(raw)) return;
      var s = textOf(node, cs);
      var fs = px(cs.fontSize) || 14;
      var color = fade(col(cs.color), o);
      if (!color || color[3] === 0) return;
      var deco = cs.textDecorationLine || "";
      var decoCode = deco.indexOf("underline") >= 0 ? 1 : (deco.indexOf("line-through") >= 0 ? 2 : 0);
      var preserve = /^(pre|pre-wrap|break-spaces)$/.test(cs.whiteSpace);
      var tsh = shadows(cs.textShadow, o, true);
      var re = /\S+/g, m, run = null, range = document.createRange();
      function flush() {
        if (run && textCount < MAX_TEXT) {
          textCount++;
          push({ t: "text", x: run.x, y: run.y, w: run.w, h: run.h, s: run.s, fs: fs,
                 fw: parseInt(cs.fontWeight, 10) || (cs.fontWeight === "bold" ? 700 : 400),
                 it: cs.fontStyle === "italic" || cs.fontStyle === "oblique",
                 ff: cs.fontFamily, c: color, deco: decoCode,
                 ls: cs.letterSpacing === "normal" ? 0 : px(cs.letterSpacing), sh: tsh }, z, clip);
        }
        run = null;
      }
      while ((m = re.exec(raw)) !== null) {
        try { range.setStart(node, m.index); range.setEnd(node, m.index + m[0].length); }
        catch (e) { continue; }
        var rects = range.getClientRects();
        if (!rects.length) continue;
        var r = rects[0];
        if (r.width === 0 && r.height === 0) continue;
        var word = s.substr(m.index, m[0].length);
        if (word.length !== m[0].length) word = m[0];
        var rx = r.left + OX, ry = r.top + OY;
        if (run && Math.abs(ry - run.y) < Math.max(2, run.h * 0.4) && rx >= run.x + run.w - 1) {
          var gap = rx - (run.x + run.w);
          var spaces = Math.max(1, Math.round(gap / Math.max(1, fs * 0.28)));
          run.s += (preserve ? new Array(spaces + 1).join(" ") : " ") + word;
          run.w = rx + r.width - run.x;
          run.h = Math.max(run.h, r.height);
        } else {
          flush();
          run = { x: rx, y: ry, w: r.width, h: r.height, s: word };
        }
      }
      flush();
    }
    function control(el, cs, rect, o, z, clip) {
      var tag = el.tagName, text = "", c = fade(col(cs.color), o);
      var fs = px(cs.fontSize) || 14;
      if (tag === "INPUT") {
        var t = (el.type || "text").toLowerCase();
        if (t === "checkbox" || t === "radio") {
          push({ t: "box", x: rect.x, y: rect.y, w: rect.w, h: rect.h, r: t === "radio" ? rect.w / 2 : 3,
                 bg: el.checked ? [26, 115, 232, 255] : [255, 255, 255, 255],
                 bw: [1, 1, 1, 1], bc: [[118,118,118,255],[118,118,118,255],[118,118,118,255],[118,118,118,255]] }, z, clip);
          if (el.checked) push({ t: "text", x: rect.x, y: rect.y, w: rect.w, h: rect.h, s: t === "radio" ? "●" : "✓", fs: rect.h * 0.8, fw: 700, ff: "sans-serif", c: [255,255,255,255] }, z, clip);
          return;
        }
        if (t === "password") text = new Array((el.value || "").length + 1).join("•");
        else if (t === "submit" || t === "button" || t === "reset") text = el.value || "";
        else if (t === "file" || t === "range" || t === "color" || t === "image") return;
        else text = el.value || "";
        if (!text && el.placeholder) { text = el.placeholder; c = [117, 117, 117, Math.round(255 * o)]; }
      } else if (tag === "TEXTAREA") {
        text = el.value || el.placeholder || "";
        if (!el.value) c = [117, 117, 117, Math.round(255 * o)];
      } else if (tag === "SELECT") {
        var opt = el.options && el.options[el.selectedIndex];
        text = (opt ? opt.text : "") + "  ▾";
      } else return;
      var focused = el === document.activeElement && typeof el.selectionStart === "number";
      if (!focused && (!text || !c)) return;
      var padL = px(cs.paddingLeft) + px(cs.borderLeftWidth), padT = px(cs.paddingTop) + px(cs.borderTopWidth);
      var centered = cs.textAlign === "center" || (tag === "INPUT" && /^(submit|button|reset)$/i.test(el.type));
      var lines = String(text).split("\n").slice(0, 12);
      var lh = px(cs.lineHeight) || fs * 1.25;
      for (var i = 0; i < lines.length; i++) {
        var w = Math.min(rect.w - padL * 2, lines[i].length * fs * 0.55);
        var x = centered ? rect.x + (rect.w - w) / 2 : rect.x + padL;
        var y = tag === "TEXTAREA" ? rect.y + padT + i * lh : rect.y + (rect.h - lh) / 2;
        if (!text || !c) continue;
        push({ t: "text", x: x, y: y, w: w, h: lh, s: lines[i], fs: fs,
               fw: parseInt(cs.fontWeight, 10) || 400, ff: cs.fontFamily, c: c }, z, clip);
      }
      if (focused) {
        var before = String(el.type === "password" ? new Array((el.value || "").length + 1).join("•") : (el.value || "")).slice(0, el.selectionStart).split("\n");
        var ln = tag === "TEXTAREA" ? before.length - 1 : 0;
        var cx = Math.min(rect.x + padL + before[before.length - 1].length * fs * 0.55, rect.x + rect.w - 2);
        var cy = tag === "TEXTAREA" ? rect.y + padT + ln * lh : rect.y + (rect.h - lh) / 2;
        var cc = c || [0, 0, 0, 255];
        push({ t: "box", x: cx, y: cy, w: Math.max(1.5, fs * 0.1), h: lh, r: 0, bg: [cc[0], cc[1], cc[2], 255],
               bw: [0, 0, 0, 0], bc: [[0,0,0,0],[0,0,0,0],[0,0,0,0],[0,0,0,0]] }, z, clip);
      }
    }
    function walk(el, clip, o, z) {
      var prev = curKey, prevFx = curFx;
      walkEl(el, clip, o, z);
      curKey = prev; curFx = prevFx;
    }
    var frameDepth = 0;
    function walkFrame(el, rect, clip, o, z) {
      var doc = null;
      try { doc = el.contentDocument; } catch (e) {}
      if (!doc || !doc.body) {
        // A different site: Rover asks the browser for that frame's own layout.
        var fsrc = el.src || "";
        if (/^https?:/i.test(fsrc) && rect.w >= 80 && rect.h >= 40 && frameDepth === 0) {
          push({ t: "frame", x: rect.x, y: rect.y, w: rect.w, h: rect.h, src: fsrc }, z, clip);
        }
        return;
      }
      if (frameDepth >= 3) return;
      var cs = getComputedStyle(el);
      var bl = px(cs.borderLeftWidth), bt = px(cs.borderTopWidth);
      var view = { x: rect.x + bl, y: rect.y + bt, w: Math.max(0, rect.w - bl - px(cs.borderRightWidth)), h: Math.max(0, rect.h - bt - px(cs.borderBottomWidth)) };
      var ox = OX, oy = OY;
      OX = view.x; OY = view.y; frameDepth++;
      var inner = inter(clip, view);
      var win = doc.defaultView;
      var ibg = win ? col(win.getComputedStyle(doc.documentElement).backgroundColor) : null;
      if (ibg && ibg[3] > 0) push({ t: "box", x: view.x, y: view.y, w: view.w, h: view.h, bg: fade(ibg, o), r: 0, bw: [0,0,0,0], bc: [[0,0,0,0],[0,0,0,0],[0,0,0,0],[0,0,0,0]] }, z, inner);
      try { walk(doc.body, inner, o, z); } catch (e) {}
      frameDepth--; OX = ox; OY = oy;
    }
    function walkEl(el, clip, o, z) {
      if (items.length >= MAX_ITEMS) return;
      var tag = el.tagName;
      if (/^(SCRIPT|STYLE|NOSCRIPT|TEMPLATE|HEAD|META|LINK|TITLE|BASE)$/.test(tag)) return;
      var cs = (el.ownerDocument.defaultView || window).getComputedStyle(el);
      if (cs.display === "none") return;
      var eo = o * (cs.opacity === "" ? 1 : parseFloat(cs.opacity));
      if (eo <= 0.01) return;
      var rect = abs(el.getBoundingClientRect());
      var visible = cs.visibility !== "hidden" && cs.visibility !== "collapse";
      var ez = z;
      if (cs.position !== "static" && cs.zIndex !== "auto") ez = parseInt(cs.zIndex, 10) || 0;
      if (cs.position === "fixed" && cs.zIndex === "auto") ez = Math.max(ez, 1);
      var hasBox = rect.w > 0 && rect.h > 0;
      var positioned = cs.position !== "static";
      if (WIN && hasBox && !positioned && frameDepth === 0 && tag !== "BODY" && tag !== "HTML" && !KEEP.has(el) &&
          (rect.y + rect.h < WIN[0] || rect.y > WIN[1])) return;
      var zi = cs.zIndex === "auto" ? null : (parseInt(cs.zIndex, 10) || 0);
      var flexItem = el.parentElement && /flex|grid/.test((el.ownerDocument.defaultView || window).getComputedStyle(el.parentElement).display);
      var creates = positioned || (flexItem && zi !== null) || eo < 1 || (cs.transform && cs.transform !== "none") ||
        (cs.filter && cs.filter !== "none") || cs.isolation === "isolate" || (cs.mixBlendMode && cs.mixBlendMode !== "normal");
      // CSS paints a stacking context in layers: block backgrounds, floats,
      // then inline content. Floats, inline-blocks and flex items paint as
      // one unit in their own layer.
      var floated = !positioned && cs.cssFloat && cs.cssFloat !== "none";
      var atomic = !positioned && (/^inline-/.test(cs.display) || flexItem);
      if (creates || floated || atomic) {
        var cz = ((positioned || flexItem) && zi !== null && zi !== 0) ? zi : (positioned || creates ? 0.5 : (floated ? 0.1 : 0.2));
        curKey = curKey.concat([cz, seq++]);
      }
      curTier = /^(block|flex|grid|list-item|table|table-.*|flow-root)$/.test(cs.display) ? 0 : 0.2;
      var blendMode = cs.mixBlendMode && cs.mixBlendMode !== "normal" ? cs.mixBlendMode : "";
      var maskText = (cs.webkitMaskImage && cs.webkitMaskImage !== "none") ? cs.webkitMaskImage : (cs.maskImage || "none");
      var maskGrad = hasBox && maskText.indexOf("gradient(") >= 0 ? gradientOf(splitTop(maskText)[0], rect.w, rect.h, 1) : null;
      if (maskGrad || blendMode) {
        var prevFx = curFx;
        curFx = { x: rect.x, y: rect.y, w: rect.w, h: rect.h, mask: maskGrad, blend: blendMode };
        if (prevFx) {
          if (!maskGrad) { curFx.mask = prevFx.mask; curFx.x = prevFx.x; curFx.y = prevFx.y; curFx.w = prevFx.w; curFx.h = prevFx.h; }
          if (!blendMode) curFx.blend = prevFx.blend;
        }
      }
      var maskValue = (cs.webkitMaskImage && cs.webkitMaskImage !== "none") ? cs.webkitMaskImage : (cs.maskImage || "none");
      var maskUrl = urlOf(maskValue);
      if (visible && hasBox && maskUrl && /^(DIV|SPAN|I|A|BUTTON|LI|EM|B|SVG|svg)$/.test(tag)) {
        var tint = fade(col(cs.backgroundColor), eo);
        if (!tint || tint[3] === 0) tint = fade(col(cs.color), eo);
        if (tint && tint[3] > 0) {
          el.setAttribute("data-rover-bg", maskUrl);
          var msize = cs.webkitMaskSize || cs.maskSize || "auto";
          var mpos = cs.webkitMaskPosition || cs.maskPosition || "50% 50%";
          push({ t: "img", x: rect.x, y: rect.y, w: rect.w, h: rect.h, id: ensureId(el), src: maskUrl,
                 fit: msize === "cover" ? "cover" : (msize === "contain" ? "contain" : (msize === "auto" || msize === "auto auto" ? "none" : "fill")),
                 pos: position2(mpos), tint: tint, o: 1 }, ez, clip);
        }
        registerHit(el, rect, ez);
      } else if (visible && hasBox) {
        var bg = fade(col(cs.backgroundColor), eo);
        var bgImage = cs.backgroundImage;
        var bw = [px(cs.borderTopWidth), px(cs.borderRightWidth), px(cs.borderBottomWidth), px(cs.borderLeftWidth)];
        var bs = [cs.borderTopStyle, cs.borderRightStyle, cs.borderBottomStyle, cs.borderLeftStyle];
        for (var i = 0; i < 4; i++) if (bs[i] === "none" || bs[i] === "hidden") bw[i] = 0;
        var bc = [fade(col(cs.borderTopColor), eo), fade(col(cs.borderRightColor), eo), fade(col(cs.borderBottomColor), eo), fade(col(cs.borderLeftColor), eo)];
        for (var j = 0; j < 4; j++) if (!bc[j]) bc[j] = [0, 0, 0, 0];
        var hasBorder = bw[0] + bw[1] + bw[2] + bw[3] > 0;
        var radius = Math.max(px(cs.borderTopLeftRadius), px(cs.borderTopRightRadius));
        var sh = shadows(cs.boxShadow, eo), ins = shadows(cs.boxShadow, eo, false, true), fl = filters(cs.filter);
        if ((bg && bg[3] > 0) || hasBorder || sh.length || ins.length) {
          push({ t: "box", x: rect.x, y: rect.y, w: rect.w, h: rect.h, bg: bg && bg[3] > 0 ? bg : null,
                 r: radius, bw: bw, bc: bc, sh: sh, ins: ins, fl: fl }, ez, clip);
        }
        var pad = { x: rect.x + bw[3], y: rect.y + bw[0], w: Math.max(0, rect.w - bw[1] - bw[3]), h: Math.max(0, rect.h - bw[0] - bw[2]) };
        var grads = gradientLayers(cs, pad, eo);
        var bgUrl = urlOf(bgImage);
        var urlAt = bgUrl ? splitTop(bgImage).findIndex(function(l) { return l.indexOf("url(") === 0; }) : -1;
        function pushGradients(above) {
          for (var gi = 0; gi < grads.length; gi++) {
            if ((urlAt >= 0 && grads[gi].i < urlAt) !== above) continue;
            push({ t: "box", x: pad.x, y: pad.y, w: pad.w, h: pad.h, grad: grads[gi], r: radius, bw: [0, 0, 0, 0], fl: fl }, ez, clip);
          }
        }
        pushGradients(false);
        if (bgUrl && tag !== "IMG") {
          el.setAttribute("data-rover-bg", bgUrl);
          var ui = Math.max(0, urlAt);
          var sizes = splitTop(cs.backgroundSize || "auto"), poss = splitTop(cs.backgroundPosition || "0% 0%"), reps = splitTop(cs.backgroundRepeat || "repeat");
          var size = sizes[ui % sizes.length];
          var explicit = !/^(auto|auto auto|cover|contain)$/.test(size) ? lenPair(size) : null;
          push({ t: "img", x: rect.x, y: rect.y, w: rect.w, h: rect.h, id: ensureId(el), src: bgUrl,
                 fit: size === "cover" ? "cover" : (size === "contain" ? "contain" : (explicit ? "size" : "none")),
                 sz: explicit, pos: position2(poss[ui % poss.length]), rep: repeatOf(reps[ui % reps.length]),
                 r: radius, o: eo, fl: fl }, ez, clip);
        }
        pushGradients(true);
        if (tag === "IMG") {
          if (el.loading === "lazy" && !el.complete) { try { el.loading = "eager"; } catch (e) {} }
          var src = el.currentSrc || el.src || "";
          var lazy = el.getAttribute("data-src") || el.getAttribute("data-lazy-src") || el.getAttribute("data-original") || el.getAttribute("data-lazy");
          var loaded = el.naturalWidth > 0 && src && src.indexOf("data:image/gif") !== 0;
          if (!loaded && lazy) {
            try { src = new URL(lazy, document.baseURI).href; el.setAttribute("data-rover-bg", src); loaded = true; } catch (e) {}
          } else if (!loaded && src && !el.complete) {
            loaded = true;
          }
          if (src && loaded) {
            var id = ensureId(el);
            if (src.length > 2000) src = "rover-image:" + id;
            var fit = cs.objectFit;
            push({ t: "img", x: rect.x, y: rect.y, w: rect.w, h: rect.h, id: id, src: src,
                   fit: fit === "cover" ? "cover" : (fit === "contain" || fit === "scale-down" ? "contain" : (fit === "none" ? "none" : "fill")),
                   pos: position2(cs.objectPosition), r: radius, o: eo, fl: fl }, ez, clip);
          }
        } else if (tag === "svg" || tag === "SVG") {
          var sid = ensureId(el);
          push({ t: "img", x: rect.x, y: rect.y, w: rect.w, h: rect.h, id: sid, src: "rover-svg:" + sid, fit: "contain", o: eo }, ez, clip);
          registerHit(el, rect, ez);
          return;
        } else if (tag === "CANVAS") {
          try {
            var url = el.toDataURL("image/png");
            if (url.length < 600000) push({ t: "img", x: rect.x, y: rect.y, w: rect.w, h: rect.h, id: ensureId(el), src: url, fit: "fill", o: eo }, ez, clip);
          } catch (e) {}
        } else if (tag === "VIDEO") {
          // The poster, or else the frame the video is showing, when the page
          // lets script read it.
          var vsrc = el.poster || "";
          if (el.getAttribute("data-rover-live")) {
            // Rover is playing this one: the picture arrives as frames.
            vsrc = "rover-video:" + ensureId(el);
          } else if (!vsrc && el.readyState >= 2 && el.videoWidth > 0) {
            try {
              var vk = Math.min(1, 640 / el.videoWidth), vc = document.createElement("canvas");
              vc.width = Math.max(1, Math.round(el.videoWidth * vk)); vc.height = Math.max(1, Math.round(el.videoHeight * vk));
              vc.getContext("2d").drawImage(el, 0, 0, vc.width, vc.height);
              var vu = vc.toDataURL("image/jpeg", 0.72);
              if (vu.length < 400000) vsrc = vu;
            } catch (e) {}
          }
          if (vsrc) push({ t: "img", x: rect.x, y: rect.y, w: rect.w, h: rect.h, id: ensureId(el), src: vsrc,
                           fit: cs.objectFit === "cover" ? "cover" : (cs.objectFit === "fill" ? "fill" : "contain"), pos: position2(cs.objectPosition), r: radius, o: eo }, ez, clip);
        } else if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") {
          control(el, cs, rect, eo, ez, clip);
        }
        registerHit(el, rect, ez);
      }
      var childClip = clip;
      if (cs.overflowX !== "visible" || cs.overflowY !== "visible") {
        if (tag !== "HTML" && tag !== "BODY" && hasBox) childClip = inter(clip, rect);
      }
      if (tag === "IFRAME" && hasBox && visible) { walkFrame(el, rect, childClip, eo, ez); return; }
      if (tag === "IFRAME" || tag === "OBJECT" || tag === "EMBED" || tag === "TEXTAREA" || tag === "SELECT" || tag === "BUTTON" && false) return;
      // A closed <details> and content-visibility:hidden keep their boxes but
      // never paint them.
      var closed = tag === "DETAILS" && !el.open;
      if (cs.contentVisibility === "hidden") return;
      for (var n = el.firstChild; n; n = n.nextSibling) {
        if (n.nodeType === 3) {
          if (visible && !closed) textRuns(n, cs, eo, ez, childClip);
        } else if (n.nodeType === 1) {
          if (closed && n.tagName !== "SUMMARY") continue;
          walk(n, childClip, eo, ez);
        }
      }
      if (el.shadowRoot) {
        for (var s = el.shadowRoot.firstChild; s; s = s.nextSibling) {
          if (s.nodeType === 1) walk(s, childClip, eo, ez);
        }
      }
    }
    function registerHit(el, rect, z) {
      var k = kindOf(el);
      if (!k || hits.length > 3000 || rect.w < 1 || rect.h < 1) return;
      var label = (el.innerText || el.value || el.placeholder || el.getAttribute("aria-label") || el.title || "").replace(/\s+/g, " ").trim().slice(0, 80);
      hits.push({ x: rect.x, y: rect.y, w: rect.w, h: rect.h, id: ensureId(el),
                  href: k === "link" ? el.href : null, k: k, label: label || (el.href || "") });
    }
    var root = document.documentElement;
    var bgEl = col(getComputedStyle(root).backgroundColor);
    if (!bgEl || bgEl[3] === 0) bgEl = document.body ? col(getComputedStyle(document.body).backgroundColor) : null;
    if (!bgEl || bgEl[3] === 0) bgEl = [255, 255, 255, 255];
    if (document.body) walk(document.body, null, 1, 0);
    items.sort(function(a, b) {
      var ka = a._k, kb = b._k, n = Math.min(ka.length, kb.length);
      for (var i = 0; i < n; i++) if (ka[i] !== kb[i]) return ka[i] - kb[i];
      return ka.length - kb.length;
    });
    for (var q = 0; q < items.length; q++) delete items[q]._k;
    // @font-face rules from style sheets this page may read, and the address of
    // each sheet it may not. Rover fetches those itself.
    var fontRules = [], sheetUrls = [];
    function weightsOf(v) {
      var w = String(v || "400").trim().split(/\s+/).map(function(x) { return x === "bold" ? 700 : (x === "normal" ? 400 : (parseFloat(x) || 400)); });
      return [Math.min.apply(null, w), Math.max.apply(null, w)];
    }
    function latinIn(range) {
      if (!range) return true;
      return range.split(",").some(function(r) {
        var m = /U\+([0-9a-f?]+)(?:-([0-9a-f]+))?/i.exec(r);
        if (!m) return false;
        var lo = parseInt(m[1].replace(/\?/g, "0"), 16), hi = m[2] ? parseInt(m[2], 16) : parseInt(m[1].replace(/\?/g, "f"), 16);
        return lo <= 0x41 && hi >= 0x41;
      });
    }
    function collectRules(list, base, depth) {
      for (var i = 0; i < list.length && fontRules.length < 160; i++) {
        var r = list[i];
        if (r.type === 5) {
          var st = r.style, fam = (st.getPropertyValue("font-family") || "").replace(/^["'\s]+|["'\s]+$/g, "");
          var src = st.getPropertyValue("src") || "", srcs = [], re = /url\(\s*(["']?)(.*?)\1\s*\)(?:\s*format\(\s*(["']?)(.*?)\3\s*\))?/g, m;
          while ((m = re.exec(src)) !== null) {
            try { srcs.push([/^data:/.test(m[2]) ? m[2] : new URL(m[2], base).href, m[4] || ""]); } catch (e) {}
          }
          if (fam && srcs.length) {
            var wr = weightsOf(st.getPropertyValue("font-weight"));
            fontRules.push({ family: fam, lo: wr[0], hi: wr[1], it: /^(italic|oblique)/.test(st.getPropertyValue("font-style") || ""),
                             src: srcs, latin: latinIn(st.getPropertyValue("unicode-range")) });
          }
        } else if (r.type === 3 && r.styleSheet && depth < 4) {
          collectSheet(r.styleSheet, depth + 1);
        } else if (r.cssRules && depth < 6) {
          collectRules(r.cssRules, base, depth + 1);
        }
      }
    }
    function collectSheet(sheet, depth) {
      var rules;
      try { rules = sheet.cssRules; } catch (e) { rules = null; }
      if (!rules) { if (sheet.href && sheetUrls.length < 24 && sheetUrls.indexOf(sheet.href) < 0) sheetUrls.push(sheet.href); return; }
      collectRules(rules, sheet.href || document.baseURI, depth);
    }
    try { for (var si = 0; si < document.styleSheets.length && si < 80; si++) collectSheet(document.styleSheets[si], 0); } catch (e) {}
    var width = Math.max(1, window.innerWidth || root.clientWidth || 1);
    var height = Math.max(root.scrollHeight || 0, document.body ? document.body.scrollHeight : 0, window.innerHeight || 0);
    return JSON.stringify({ width: width, height: height, bg: bgEl, rev: window.__roverRev || 0, win: WIN, items: items, hits: hits, fonts: fontRules, sheets: sheetUrls });
  } catch (e) {
    return JSON.stringify({ width: 0, height: 0, items: [], error: String(e) });
  }
})()"###
}
