// Runs in every mail document; the CSP lets only this file run. The window
// checks each message (frameMessages.ts).
(function () {
  function send(m) { parent.postMessage(m, '*') }
  function height() { send({ h: document.documentElement.scrollHeight }) }
  addEventListener('load', height);
  document.addEventListener('load', function (e) { if (e.target.tagName === 'IMG') height() }, true);
  document.addEventListener('toggle', function (e) {
    height();
    if (e.target.open && e.target.className === 'q') send({ quotes: 1 });
  }, true);
  document.addEventListener('click', function (e) {
    var a = e.target.closest && e.target.closest('a[href]');
    if (a) { e.preventDefault(); send({ open: a.href, text: a.textContent }) }
  }, true);
  height();

  // The text the reader sees, for a summary: a mail can hide text to tell a
  // model something else. In doubt a text is left out. Not found: text under
  // something else. `hidden` says that some text was left out: a reply would
  // quote it.
  var MAX_TEXT = 8000, MAX_NODES = 20000, MIN_SIZE = 5, MIN_CONTRAST = 48, SLACK = 6;
  function colour(css) {
    var n = (css.match(/^rgba?\(([^)]*)\)/) || ['', ''])[1].split(/[ ,\/]+/).map(Number);
    return n.length >= 3 ? { rgb: n.slice(0, 3), alpha: n.length > 3 ? n[3] : 1 } : null;
  }
  function over(c, back) {
    return c.rgb.map(function (v, i) { return v * c.alpha + back[i] * (1 - c.alpha) });
  }
  function near(a, b) {
    return Math.abs(a[0] - b[0]) + Math.abs(a[1] - b[1]) + Math.abs(a[2] - b[2]) < MIN_CONTRAST;
  }
  // Newsletters pad with characters that show nothing anywhere.
  function blank(t) { return /^[\s\u00ad\u034f\u200b-\u200f\u2060]*$/.test(t) }
  function inside(r, box) {
    return r.left >= box.left - SLACK && r.top >= box.top - SLACK && r.right <= box.right + SLACK && r.bottom <= box.bottom + SLACK;
  }
  // What an element does to the text in it: null when it hides it. `back` is
  // the colour behind the text, null over a picture, and `box` where text shows.
  function look(el, up, clips) {
    var s = getComputedStyle(el), opacity = up.opacity * s.opacity, bg = colour(s.backgroundColor), ink = colour(s.webkitTextFillColor);
    if (s.display === 'none' || opacity < 0.1 || !bg || !ink || s.clipPath !== 'none' || s.clip !== 'auto' || s.filter !== 'none' ||
      s.transform !== 'none' || s.scale !== 'none' || s.rotate !== 'none' || s.webkitMaskImage !== 'none' ||
      s.mixBlendMode !== 'normal' || s.contentVisibility === 'hidden' || s.webkitTextSecurity !== 'none' || el.getAnimations().length) return null;
    var back = up.back, box = up.box, r = el.getBoundingClientRect();
    if (s.backgroundImage !== 'none') back = { rgb: null, box: r, up: back };
    else if (bg.alpha) back = { rgb: bg.alpha === 1 ? bg.rgb : back.rgb && over(bg, back.rgb), box: r, up: back };
    if (clips && (s.overflowX !== 'visible' || s.overflowY !== 'visible' || /paint|strict|content/.test(s.contain) || s.contentVisibility !== 'visible')) {
      box = { left: Math.max(box.left, r.left), top: Math.max(box.top, r.top), right: Math.min(box.right, r.right), bottom: Math.min(box.bottom, r.bottom) };
    }
    var seen = s.visibility === 'visible' && parseFloat(s.fontSize) >= MIN_SIZE && el.checkVisibility();
    return { back: back, box: box, opacity: opacity, ink: ink, seen: seen };
  }
  function shows(l, rect, first) {
    if (!l.seen || rect.width < 2 || first.height < MIN_SIZE || !inside(rect, l.box)) return false;
    // A background is only behind the text where it is painted.
    var back = l.back;
    while (back.box && !inside(rect, back.box)) back = back.up;
    return !!back.rgb && !near(over(l.ink, back.rgb), back.rgb);
  }
  function cuts(overflow) { return overflow === 'hidden' || overflow === 'clip' }
  // The first line can look unlike its element, which `look` does not see.
  // Rust has taken the escapes out of the styles.
  function hasFirstLine() {
    return Array.from(document.querySelectorAll('style')).some(function (style) { return /:first-line/i.test(style.textContent) });
  }
  function visibleText() {
    if (hasFirstLine()) return { text: '', hidden: true };
    var root = document.documentElement, body = document.body;
    // The colour of the page itself, light or dark.
    var probe = body.appendChild(document.createElement('i'));
    probe.style.setProperty('background-color', 'Canvas', 'important');
    probe.style.setProperty('color-scheme', getComputedStyle(root).colorScheme, 'important');
    var page = colour(getComputedStyle(probe).backgroundColor);
    probe.remove();
    // Nobody scrolls far to the right to read. What the page itself cuts off,
    // nobody can.
    var rootStyle = getComputedStyle(root), edge = rootStyle.overflowX === 'visible' && rootStyle.overflowY === 'visible' ? getComputedStyle(body) : rootStyle;
    var all = {
      left: -scrollX, top: -scrollY,
      right: innerWidth * (cuts(edge.overflowX) ? 1 : 3) - scrollX,
      bottom: cuts(edge.overflowY) ? innerHeight - scrollY : Infinity
    };
    var top = look(root, { back: { rgb: page.rgb }, box: all, opacity: 1 }, false);
    // The backgrounds of the root and, without one, of the body fill the page;
    // the same goes for `overflow`, which then clips nothing.
    top.back.box = null;
    var first = look(body, top, rootStyle.overflowX !== 'visible' || rootStyle.overflowY !== 'visible');
    if (top.back.rgb === page.rgb && !top.back.up) first.back.box = null;
    var looks = new Map(), range = document.createRange(), out = '', last = null, count = 0;
    looks.set(body, first);
    // Open while this looks: folded history is not in the text, but a reply
    // quotes it.
    var history = document.querySelector('details.q'), open = history && history.open, hidden = false;
    if (history) history.open = true;
    var walk = document.createTreeWalker(body, 5, function (n) {
      if (n.nodeType === 3) return 1;
      if (n.tagName === 'SCRIPT' || n.tagName === 'STYLE') return 2;
      // The label of the folded history is ours.
      if (n.tagName === 'SUMMARY' && n.parentNode.className === 'q') return 2;
      var up = looks.get(n.parentNode), l = look(n, up, true);
      if (l) l.quoted = up.quoted || n === history;
      else if (!blank(n.textContent)) hidden = true;
      looks.set(n, l);
      return l ? 1 : 2;
    });
    for (var n = walk.nextNode(); n; n = walk.nextNode()) {
      if (++count > MAX_NODES) {
        hidden = true;
        if (out.length < MAX_TEXT) out = '';
        break;
      }
      if (n.nodeType !== 3 || blank(n.data)) continue;
      range.selectNodeContents(n);
      var lines = range.getClientRects(), l = looks.get(n.parentNode);
      if (!lines.length || !shows(l, range.getBoundingClientRect(), lines[0])) {
        hidden = true;
        continue;
      }
      if (l.quoted || out.length >= MAX_TEXT) continue;
      if (last) out += lines[0].top >= last.bottom - 1 || lines[0].left < last.right - 1 ? '\n' : lines[0].left > last.right + 2 ? ' ' : '';
      out += n.data;
      last = lines[lines.length - 1];
    }
    if (history) history.open = open;
    return { text: out.slice(0, MAX_TEXT), hidden: hidden };
  }
  // Not of a translation. Later than the first height, which the window
  // applies: CSS can depend on it. A mail can break this with the names of its
  // elements; then there is no summary.
  if (!/[?&]lang=/.test(location.search)) {
    setTimeout(function () { try { send(visibleText()) } catch (e) {} }, 400);
  }
})()
