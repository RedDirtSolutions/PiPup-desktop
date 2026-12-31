// Finds videos (also inside shadow roots, where go2rtc keeps its own), keeps them muted if asked, and says when
// one plays.
(() => {
  let muted = __MUTED__;
  const report = message => chrome.webview.postMessage(message), known = new Set(), roots = new Set();
  const apply = media => { if (muted) media.muted = true; };
  window.__pipupMute = value => { muted = value; known.forEach(m => { m.muted = value; }); };
  const add = media => {
    if (known.has(media)) return;
    known.add(media);
    report('sound');
    if (media.tagName === 'VIDEO') {
      report('video');
      // not quite opaque, for the same reason as in cameras.html
      if (getComputedStyle(media).opacity === '1') media.style.opacity = '.999';
    }
    apply(media);
    media.addEventListener('volumechange', () => { if (muted && !media.muted) apply(media); });
    const playing = () => { if (media.tagName === 'VIDEO') report('playing'); };
    if (!media.paused && media.readyState >= 2) playing();
    media.addEventListener('playing', playing);
  };
  const scan = root => {
    if (!roots.has(root)) {
      roots.add(root);
      new MutationObserver(() => scan(root)).observe(root, { childList: true, subtree: true });
    }
    root.querySelectorAll('video, audio').forEach(add);
    root.querySelectorAll('*').forEach(e => { if (e.shadowRoot && !roots.has(e.shadowRoot)) scan(e.shadowRoot); });
  };
  scan(document);
  addEventListener('load', () => scan(document));
})();
