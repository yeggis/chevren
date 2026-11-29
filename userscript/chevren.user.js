// ==UserScript==
// @name         chevren
// @namespace    https://github.com/yeggis/chevren
// @version      2.0.0
// @description  Open the current YouTube video in chevren (Turkish subtitles in mpv)
// @match        https://www.youtube.com/*
// @updateURL    https://raw.githubusercontent.com/yeggis/chevren/main/userscript/chevren.user.js
// @downloadURL  https://raw.githubusercontent.com/yeggis/chevren/main/userscript/chevren.user.js
// @grant        none
// @run-at       document-idle
// ==/UserScript==

// No network requests, no data collection: a click only navigates to a local
// chevren:// link that the operating system hands to the chevren program.
(function () {
  'use strict';

  const ATTR = 'data-chevren-button';
  const ID_RE = /^[A-Za-z0-9_-]{11}$/;
  const tr = (document.documentElement.lang || '').toLowerCase().startsWith('tr');
  const TITLE = tr ? "chevren'de aç (Türkçe altyazı)" : 'Open in chevren (Turkish subtitles)';
  const TOAST = tr
    ? 'chevren açılmadıysa: `chevren setup` çalıştırın'
    : 'If chevren did not open, run: `chevren setup`';
  const SVG_NS = 'http://www.w3.org/2000/svg';

  // Built with createElementNS (no innerHTML): YouTube enforces Trusted Types,
  // and assigning a plain string to innerHTML throws there.
  function makeIcon() {
    const el = (name, attrs) => {
      const n = document.createElementNS(SVG_NS, name);
      for (const k in attrs) n.setAttribute(k, attrs[k]);
      return n;
    };
    const svg = el('svg', { viewBox: '0 0 36 36', width: '100%', height: '100%', 'aria-hidden': 'true' });
    svg.appendChild(el('path', {
      d: 'M8 9h20a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2H17l-6 5v-5H8a2 2 0 0 1-2-2V11a2 2 0 0 1 2-2z',
      fill: 'none', stroke: '#fff', 'stroke-width': '2', 'stroke-linejoin': 'round'
    }));
    const text = el('text', {
      x: '18', y: '21', 'text-anchor': 'middle', 'font-size': '9', 'font-weight': '700',
      'font-family': 'Arial,sans-serif', fill: '#fff'
    });
    text.textContent = 'TR';
    svg.appendChild(text);
    return svg;
  }

  function videoId() {
    const url = new URL(location.href);
    let id = null;
    if (url.pathname === '/watch') id = url.searchParams.get('v');
    else if (url.pathname.startsWith('/shorts/')) id = url.pathname.split('/')[2];
    return id && ID_RE.test(id) ? id : null;
  }

  function toast() {
    const el = document.createElement('div');
    el.textContent = TOAST;
    el.style.cssText =
      'position:fixed;bottom:80px;right:20px;z-index:2147483647;background:#212121;color:#fff;' +
      'padding:10px 14px;border-radius:8px;font:14px/1.4 Roboto,Arial,sans-serif;box-shadow:0 2px 8px #0008';
    document.body.appendChild(el);
    setTimeout(() => el.remove(), 6000);
  }

  function onClick(event) {
    event.preventDefault();
    event.stopPropagation();
    const id = videoId();
    if (!id) return;
    const video = document.querySelector('video');
    const raw = video ? Math.floor(video.currentTime) || 0 : 0;
    const t = Math.min(Math.max(raw, 0), 86400);
    if (video) video.pause();
    location.href = 'chevren://open?v=' + id + '&t=' + t;
    setTimeout(toast, 1500);
  }

  function makeButton(floating) {
    const b = document.createElement('button');
    b.setAttribute(ATTR, floating ? 'floating' : 'native');
    b.title = TITLE;
    b.setAttribute('aria-label', TITLE);
    b.appendChild(makeIcon());
    b.addEventListener('click', onClick);
    b.style.cssText = floating
      ? 'position:fixed;bottom:20px;right:20px;z-index:2147483646;width:44px;height:44px;padding:8px;' +
        'border:0;border-radius:50%;background:#212121cc;cursor:pointer'
      : 'width:48px;height:100%;padding:0 6px;border:0;background:none;cursor:pointer;opacity:.9;vertical-align:top';
    return b;
  }

  let waitingSince = 0;

  function sync() {
    const existing = document.querySelector('[' + ATTR + ']');
    if (!videoId()) {
      if (existing) existing.remove();
      waitingSince = 0;
      return;
    }
    const controls = document.querySelector('.ytp-right-controls');
    if (existing) {
      // Upgrade a floating fallback once the native bar shows up.
      if (controls && existing.getAttribute(ATTR) === 'floating') existing.remove();
      else if (controls && !controls.contains(existing)) existing.remove();
      else return;
    }
    if (controls) {
      controls.insertBefore(makeButton(false), controls.firstChild);
      return;
    }
    if (!waitingSince) waitingSince = Date.now();
    if (Date.now() - waitingSince > 5000) document.body.appendChild(makeButton(true));
  }

  window.addEventListener('yt-navigate-finish', () => { waitingSince = 0; sync(); });
  new MutationObserver(sync).observe(document.documentElement, { childList: true, subtree: true });
  // The observer is silent on a quiet page, so re-check until the 5 s fallback fires.
  setInterval(sync, 1000);
  sync();
})();
