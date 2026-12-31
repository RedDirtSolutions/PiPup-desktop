// Finds videos, also inside shadow roots, and says when one plays.
(() => {
  const report = message => webkit.messageHandlers.pipup.postMessage(message), known = new Set(), roots = new Set();
  const add = media => {
    if (known.has(media)) return;
    known.add(media);
    report('sound');
    if (media.tagName !== 'VIDEO') return;
    report('video');
    if (!media.paused && media.readyState >= 2) report('playing');
    media.addEventListener('playing', () => report('playing'));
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
