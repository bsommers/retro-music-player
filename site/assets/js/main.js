// Retro Music Player site: hero pattern display, tabs, copy buttons,
// library filter, screenshot swap. No dependencies; everything degrades to
// readable static content without JavaScript.
(function () {
  "use strict";

  var reduceMotion = window.matchMedia("(prefers-reduced-motion: reduce)");

  // ---------------------------------------------------------------- tracker
  // A decorative pattern display. The "song" is generated here, it is not a
  // rendering of any real module, and it makes no sound.
  function initTracker(canvas) {
    var ctx = canvas.getContext("2d");
    if (!ctx) return;

    var C = {
      bg: "#352879", row: "#a59cf0", dim: "#6c5eb5", hi: "#ffffff", bar: "#6c5eb5",
      chan: ["#b8c76f", "#9ad284", "#70a4b2", "#d99a8a"]
    };
    var WAVES = ["pulse", "saw", "tri", "noise"];
    var NAMES = ["C-", "C#", "D-", "D#", "E-", "F-", "F#", "G-", "G#", "A-", "A#", "B-"];
    var ROWS = 64;

    // Small deterministic PRNG so the pattern is the same on every visit.
    var seed = 0x64c64;
    function rnd() {
      seed = (seed * 1664525 + 1013904223) >>> 0;
      return seed / 4294967296;
    }
    function note(n) { return NAMES[n % 12] + Math.floor(n / 12); }
    function hex(n) { return (n < 16 ? "0" : "") + n.toString(16).toUpperCase(); }

    var scale = [0, 3, 5, 7, 10];
    var roots = [33, 33, 29, 31]; // A minor-ish progression, one root per 16 rows
    var pattern = [];
    for (var r = 0; r < ROWS; r++) {
      var root = roots[(r >> 4) % 4];
      var cells = [null, null, null, null];
      if (r % 4 === 0 || (r % 8 === 6 && rnd() < 0.6)) cells[0] = { n: root - 12 + (r % 8 === 6 ? 7 : 0), i: 1, fx: "C30" };
      if (r % 2 === 0) cells[1] = { n: root + 12 + [0, 3, 7, 12][(r >> 1) % 4], i: 2, fx: r % 8 === 0 ? "A04" : "..." };
      if (rnd() < 0.3 || r % 16 === 0) cells[2] = { n: root + 24 + scale[Math.floor(rnd() * 5)], i: 3, fx: rnd() < 0.4 ? "486" : "..." };
      if (r % 4 === 2 || (r % 8 === 7 && rnd() < 0.5)) cells[3] = { n: 60, i: 4, fx: r % 8 === 2 ? "C40" : "C20" };
      pattern.push(cells);
    }

    var w = 0, h = 0, dpr = 1, chans = 4;
    var row = 0, level = [0, 0, 0, 0], freq = [2, 3, 5, 1], phase = [0, 0, 0, 0];
    var noise = [];
    for (var i = 0; i < 64; i++) noise.push(rnd() * 2 - 1);

    function resize() {
      dpr = Math.min(window.devicePixelRatio || 1, 2);
      w = canvas.clientWidth; h = canvas.clientHeight;
      canvas.width = Math.round(w * dpr); canvas.height = Math.round(h * dpr);
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      chans = w < 330 ? 2 : w < 450 ? 3 : 4;
    }

    function wave(kind, t) {
      t -= Math.floor(t);
      if (kind === "pulse") return t < 0.3 ? 1 : -1;
      if (kind === "saw") return 2 * t - 1;
      if (kind === "tri") return 4 * Math.abs(t - 0.5) - 1;
      return noise[Math.floor(t * 64) % 64];
    }

    function step() {
      row = (row + 1) % ROWS;
      for (var c = 0; c < 4; c++) {
        var cell = pattern[row][c];
        if (cell) { level[c] = 1; freq[c] = 1.5 + ((cell.n % 12) / 12) * 3 + (c === 0 ? 0 : 2); }
      }
    }

    function draw(dt) {
      var pad = 12, numW = 30, scopeH = 64, headH = 20;
      var colW = (w - pad * 2 - numW) / chans;
      var fs = Math.max(11, Math.min(14, Math.floor(colW / 7.4)));
      var lh = fs + 6;

      ctx.fillStyle = C.bg; ctx.fillRect(0, 0, w, h);
      ctx.font = "700 " + fs + "px ui-monospace, 'SF Mono', Menlo, Consolas, monospace";
      ctx.textBaseline = "middle";

      // channel headers + scopes
      for (var c = 0; c < chans; c++) {
        var x = pad + numW + c * colW;
        ctx.fillStyle = C.chan[c];
        ctx.fillText("CH" + (c + 1) + " " + WAVES[c].toUpperCase(), x, pad + headH / 2);
        var sy = pad + headH + scopeH / 2, sw = colW - 14, amp = (scopeH / 2 - 4) * level[c];
        ctx.strokeStyle = C.dim; ctx.lineWidth = 1;
        ctx.strokeRect(x - 0.5, pad + headH + 0.5, sw, scopeH - 2);
        ctx.strokeStyle = C.chan[c]; ctx.lineWidth = 2; ctx.beginPath();
        for (var px = 0; px <= sw - 4; px += 2) {
          var y = sy - wave(WAVES[c], phase[c] + (px / sw) * freq[c]) * amp;
          if (px === 0) ctx.moveTo(x + 2, y); else ctx.lineTo(x + 2 + px, y);
        }
        ctx.stroke();
        phase[c] += dt * (c === 3 ? 9 : 1.3);
        level[c] *= Math.pow(c === 3 ? 0.002 : 0.08, dt);
      }

      // pattern rows, current row pinned to the middle
      var top = pad + headH + scopeH + 12;
      var visible = Math.floor((h - top - pad) / lh);
      var mid = Math.floor(visible / 2);
      ctx.fillStyle = C.bar; ctx.fillRect(pad - 4, top + mid * lh, w - pad * 2 + 8, lh);
      for (var v = 0; v < visible; v++) {
        var r = row - mid + v;
        if (r < 0 || r >= ROWS) continue;
        var yy = top + v * lh + lh / 2, cur = v === mid;
        ctx.fillStyle = cur ? C.hi : r % 4 === 0 ? C.row : C.dim;
        ctx.fillText(hex(r), pad, yy);
        for (var k = 0; k < chans; k++) {
          var cell = pattern[r][k], xx = pad + numW + k * colW;
          ctx.fillStyle = cur ? C.hi : cell ? C.chan[k] : C.dim;
          ctx.globalAlpha = cur || cell ? 1 : 0.75;
          ctx.fillText(cell ? note(cell.n) + " " + hex(cell.i) + " " + cell.fx : "--- .. ...", xx, yy);
          ctx.globalAlpha = 1;
        }
      }
    }

    var running = false, visible = true, userPaused = false, last = 0, acc = 0, raf = 0;
    var ROW_MS = 118; // ~127 BPM at speed 4

    function frame(now) {
      raf = 0;
      if (!running) return;
      var dt = Math.min(now - last, 100); last = now; acc += dt;
      while (acc >= ROW_MS) { acc -= ROW_MS; step(); }
      draw(dt / 1000);
      raf = requestAnimationFrame(frame);
    }
    function update() {
      var should = visible && !userPaused && !document.hidden;
      if (should && !running) { running = true; last = performance.now(); raf = requestAnimationFrame(frame); }
      else if (!should && running) { running = false; if (raf) cancelAnimationFrame(raf); }
    }
    function still() { level = [0.9, 0.7, 0.8, 0.5]; draw(0); }

    resize();
    row = 8; still();

    var toggle = document.getElementById("tracker-toggle");
    function label() { if (toggle) { toggle.textContent = userPaused ? "Play" : "Pause"; toggle.setAttribute("aria-pressed", String(!userPaused)); } }
    userPaused = reduceMotion.matches;
    label();
    if (toggle) toggle.addEventListener("click", function () { userPaused = !userPaused; label(); update(); });

    if ("IntersectionObserver" in window) {
      new IntersectionObserver(function (e) { visible = e[0].isIntersecting; update(); }).observe(canvas);
    }
    document.addEventListener("visibilitychange", update);
    window.addEventListener("resize", function () { resize(); if (!running) draw(0); });
    update();
  }

  // ------------------------------------------------------------------- tabs
  function initTabs(root) {
    var tabs = Array.prototype.slice.call(root.querySelectorAll('[role="tab"]'));
    function select(tab, focus) {
      tabs.forEach(function (t) {
        var on = t === tab;
        t.setAttribute("aria-selected", String(on));
        t.tabIndex = on ? 0 : -1;
        document.getElementById(t.getAttribute("aria-controls")).hidden = !on;
      });
      if (focus) tab.focus();
    }
    tabs.forEach(function (tab, i) {
      tab.addEventListener("click", function () { select(tab, false); });
      tab.addEventListener("keydown", function (e) {
        var n = e.key === "ArrowRight" ? i + 1 : e.key === "ArrowLeft" ? i - 1 : e.key === "Home" ? 0 : e.key === "End" ? tabs.length - 1 : null;
        if (n === null) return;
        e.preventDefault();
        select(tabs[(n + tabs.length) % tabs.length], true);
      });
    });
    // Preselect the visitor's platform.
    var p = ((navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || "").toLowerCase();
    var want = p.indexOf("win") >= 0 ? "windows" : p.indexOf("linux") >= 0 ? "linux" : p.indexOf("mac") >= 0 ? "macos" : null;
    var match = want && root.querySelector('[role="tab"][data-os="' + want + '"]');
    if (match) select(match, false);
  }

  // ------------------------------------------------------------------- copy
  function initCopy(btn) {
    btn.addEventListener("click", function () {
      var pre = btn.closest(".term").querySelector("pre");
      // Prompts and comments are presentation; copy only what you would type.
      var clone = pre.cloneNode(true);
      Array.prototype.forEach.call(clone.querySelectorAll(".p, .nocopy"), function (n) { n.remove(); });
      var text = clone.textContent.replace(/\n{3,}/g, "\n\n").trim() + "\n";
      function done(ok) {
        btn.textContent = ok ? "Copied" : "Press Ctrl+C";
        setTimeout(function () { btn.textContent = "Copy"; }, 1600);
      }
      if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(text).then(function () { done(true); }, function () { done(false); });
      } else {
        var range = document.createRange(); range.selectNodeContents(pre);
        var sel = window.getSelection(); sel.removeAllRanges(); sel.addRange(range);
        done(false);
      }
    });
  }

  // ---------------------------------------------------------- library pills
  function initPills(root) {
    var pills = Array.prototype.slice.call(root.querySelectorAll("button[data-filter]"));
    var items = Array.prototype.slice.call(document.querySelectorAll(".lib[data-tags]"));
    var status = document.getElementById("lib-count");
    pills.forEach(function (pill) {
      pill.addEventListener("click", function () {
        var f = pill.getAttribute("data-filter"), shown = 0;
        pills.forEach(function (p) { p.setAttribute("aria-pressed", String(p === pill)); });
        items.forEach(function (li) {
          var on = f === "all" || li.getAttribute("data-tags").split(" ").indexOf(f) >= 0;
          li.hidden = !on; if (on) shown++;
        });
        if (status) status.textContent = "Showing " + shown + " of " + items.length + " libraries.";
      });
    });
  }

  // ------------------------------------------------------- screenshot swap
  // The page ships with an illustration. If a real screenshot has been added
  // to the site, show that instead.
  function initShot(fig) {
    var src = fig.getAttribute("data-screenshot");
    if (!src) return;
    var img = new Image();
    img.onload = function () {
      if (!img.naturalWidth) return;
      img.alt = fig.getAttribute("data-alt") || "Retro Music Player main window";
      img.width = img.naturalWidth; img.height = img.naturalHeight;
      var frame = fig.querySelector(".shot-frame");
      frame.textContent = ""; frame.appendChild(img);
      var cap = fig.querySelector("figcaption");
      if (cap) cap.textContent = fig.getAttribute("data-caption") || "";
    };
    img.src = src;
  }

  var canvas = document.getElementById("tracker");
  if (canvas) initTracker(canvas);
  Array.prototype.forEach.call(document.querySelectorAll(".tabs"), initTabs);
  Array.prototype.forEach.call(document.querySelectorAll(".copy"), initCopy);
  Array.prototype.forEach.call(document.querySelectorAll(".pills"), initPills);
  Array.prototype.forEach.call(document.querySelectorAll("figure[data-screenshot]"), initShot);
})();
