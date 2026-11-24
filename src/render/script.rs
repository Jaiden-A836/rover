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
  return JSON.stringify({ rev: r, quiet: t ? Math.round(performance.now() - t) : 100000, on: !!window.__roverObserver });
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
    var OX = sx, OY = sy, posLayer = 0;
    var items = [], hits = [], textCount = 0, seq = 0;
    var cv = document.createElement("canvas"); cv.width = 1; cv.height = 1;
    var cx = cv.getContext("2d", { willReadFrequently: true });
    var colorCache = {};
    function col(value) {
      if (!value) return null;
      var hit = colorCache[value];
      if (hit !== undefined) return hit;
      var out = null;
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
      item._z = z; item._l = posLayer; item._n = seq++;
      items.push(item);
    }
    function gradient(bgImage, o) {
      var m = /(linear|radial)-gradient\(/.exec(bgImage || "");
      if (!m) return null;
      var colors = bgImage.match(/rgba?\([^)]*\)/g);
      if (!colors || colors.length < 1) return null;
      var angle = 180;
      var a = /(-?[\d.]+)deg/.exec(bgImage);
      if (a) angle = parseFloat(a[1]);
      else if (/to right/.test(bgImage)) angle = 90;
      else if (/to left/.test(bgImage)) angle = 270;
      else if (/to top/.test(bgImage)) angle = 0;
      var from = col(colors[0]), to = col(colors[colors.length - 1]);
      if (!from || !to) return null;
      return { angle: angle, from: fade(from, o), to: fade(to, o) };
    }
    function shadows(value, o) {
      if (!value || value === "none") return [];
      var out = [], parts = value.split(/,(?![^(]*\))/);
      for (var i = 0; i < parts.length && out.length < 4; i++) {
        var part = parts[i].trim();
        if (/(^|\s)inset(\s|$)/.test(part)) continue;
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
    function urlOf(bgImage) {
      var m = /url\((['"]?)(.*?)\1\)/.exec(bgImage || "");
      return m ? m[2] : "";
    }
    function kindOf(el) {
      var tag = el.tagName;
      if (tag === "A") return el.href ? "link" : null;
      if (tag === "INPUT") {
        var t = (el.type || "text").toLowerCase();
        if (t === "hidden") return null;
        if (t === "password") return "password";
        if (t === "file") return "file";
        if (t === "button" || t === "submit" || t === "reset" || t === "checkbox" || t === "radio" || t === "image") return "button";
        return "field";
      }
      if (tag === "TEXTAREA" || tag === "SELECT") return "field";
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
      var re = /\S+/g, m, run = null, range = document.createRange();
      function flush() {
        if (run && textCount < MAX_TEXT) {
          textCount++;
          push({ t: "text", x: run.x, y: run.y, w: run.w, h: run.h, s: run.s, fs: fs,
                 fw: parseInt(cs.fontWeight, 10) || (cs.fontWeight === "bold" ? 700 : 400),
                 it: cs.fontStyle === "italic" || cs.fontStyle === "oblique",
                 ff: cs.fontFamily, c: color, deco: decoCode,
                 ls: cs.letterSpacing === "normal" ? 0 : px(cs.letterSpacing) }, z, clip);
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
      if (!text || !c) return;
      var padL = px(cs.paddingLeft) + px(cs.borderLeftWidth), padT = px(cs.paddingTop) + px(cs.borderTopWidth);
      var centered = cs.textAlign === "center" || (tag === "INPUT" && /^(submit|button|reset)$/i.test(el.type));
      var lines = String(text).split("\n").slice(0, 12);
      var lh = px(cs.lineHeight) || fs * 1.25;
      for (var i = 0; i < lines.length; i++) {
        var w = Math.min(rect.w - padL * 2, lines[i].length * fs * 0.55);
        var x = centered ? rect.x + (rect.w - w) / 2 : rect.x + padL;
        var y = tag === "TEXTAREA" ? rect.y + padT + i * lh : rect.y + (rect.h - lh) / 2;
        push({ t: "text", x: x, y: y, w: w, h: lh, s: lines[i], fs: fs,
               fw: parseInt(cs.fontWeight, 10) || 400, ff: cs.fontFamily, c: c }, z, clip);
      }
    }
    function walk(el, clip, o, z) {
      var prev = posLayer;
      walkEl(el, clip, o, z);
      posLayer = prev;
    }
    var frameDepth = 0;
    function walkFrame(el, rect, clip, o, z) {
      var doc = null;
      try { doc = el.contentDocument; } catch (e) {}
      if (!doc || !doc.body || frameDepth >= 3) return;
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
      if (cs.position !== "static" || (cs.transform && cs.transform !== "none")) posLayer = Math.max(posLayer, 1);
      var masked = (cs.maskImage && cs.maskImage !== "none") || (cs.webkitMaskImage && cs.webkitMaskImage !== "none");
      if (visible && hasBox && !masked) {
        var bg = fade(col(cs.backgroundColor), eo);
        var bgImage = cs.backgroundImage;
        var grad = bgImage && bgImage !== "none" ? gradient(bgImage, eo) : null;
        var bw = [px(cs.borderTopWidth), px(cs.borderRightWidth), px(cs.borderBottomWidth), px(cs.borderLeftWidth)];
        var bs = [cs.borderTopStyle, cs.borderRightStyle, cs.borderBottomStyle, cs.borderLeftStyle];
        for (var i = 0; i < 4; i++) if (bs[i] === "none" || bs[i] === "hidden") bw[i] = 0;
        var bc = [fade(col(cs.borderTopColor), eo), fade(col(cs.borderRightColor), eo), fade(col(cs.borderBottomColor), eo), fade(col(cs.borderLeftColor), eo)];
        for (var j = 0; j < 4; j++) if (!bc[j]) bc[j] = [0, 0, 0, 0];
        var hasBorder = bw[0] + bw[1] + bw[2] + bw[3] > 0;
        var radius = Math.max(px(cs.borderTopLeftRadius), px(cs.borderTopRightRadius));
        var sh = shadows(cs.boxShadow, eo), fl = filters(cs.filter);
        if ((bg && bg[3] > 0) || grad || hasBorder || sh.length) {
          push({ t: "box", x: rect.x, y: rect.y, w: rect.w, h: rect.h, bg: bg && bg[3] > 0 ? bg : null,
                 grad: grad, r: radius, bw: bw, bc: bc, sh: sh, fl: fl }, ez, clip);
        }
        var bgUrl = urlOf(bgImage);
        if (bgUrl && tag !== "IMG") {
          el.setAttribute("data-rover-bg", bgUrl);
          var size = cs.backgroundSize;
          push({ t: "img", x: rect.x, y: rect.y, w: rect.w, h: rect.h, id: ensureId(el), src: bgUrl,
                 fit: size === "cover" ? "cover" : (size === "contain" ? "contain" : (size === "auto" || size === "auto auto" ? "none" : "fill")),
                 r: radius, o: eo, fl: fl }, ez, clip);
        }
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
                   r: radius, o: eo, fl: fl }, ez, clip);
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
          if (el.poster) push({ t: "img", x: rect.x, y: rect.y, w: rect.w, h: rect.h, id: ensureId(el), src: el.poster, fit: "contain", o: eo }, ez, clip);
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
      for (var n = el.firstChild; n; n = n.nextSibling) {
        if (n.nodeType === 3) {
          if (visible) textRuns(n, cs, eo, ez, childClip);
        } else if (n.nodeType === 1) {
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
    items.sort(function(a, b) { return a._z !== b._z ? a._z - b._z : (a._l !== b._l ? a._l - b._l : a._n - b._n); });
    for (var q = 0; q < items.length; q++) { delete items[q]._z; delete items[q]._l; delete items[q]._n; }
    var width = Math.max(1, window.innerWidth || root.clientWidth || 1);
    var height = Math.max(root.scrollHeight || 0, document.body ? document.body.scrollHeight : 0, window.innerHeight || 0);
    return JSON.stringify({ width: width, height: height, bg: bgEl, rev: window.__roverRev || 0, items: items, hits: hits });
  } catch (e) {
    return JSON.stringify({ width: 0, height: 0, items: [], error: String(e) });
  }
})()"###
}
