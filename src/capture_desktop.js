  const contexts = [];
  let lastPointer = null;

  function record(event) {
    if (!event.isTrusted || (event.button !== 0 && event.button !== 1)) return;
    const target = element(event.composedPath ? event.composedPath()[0] : event.target);
    if (target?.closest(excluded)) return;
    const anchor = target && target.closest('a[href]');
    if (!anchor || anchor.hasAttribute('download')) return;
    let url;
    try { url = new URL(anchor.href, location.href); } catch (_) { return; }
    if (!/^https?:$/.test(url.protocol)) return;
    const now = Date.now();
    if (event.type !== 'mousedown' && lastPointer && lastPointer.anchor === anchor && now - lastPointer.at < 1000) return;
    if (event.type === 'mousedown') lastPointer = { anchor, at: now };
    const container = anchor.closest(postSelector) || anchor.closest('p,li,blockquote') || anchor.parentElement;
    contexts.push({ url: url.href, page_url: location.href, link_text: limit(anchor.textContent.trim(), 300),
      excerpt: compact(container ? cleanText(container) : ''), citation_url: citation(container), at: now });
    while (contexts.length > 12) contexts.shift();
  }

  document.addEventListener('mousedown', record, true);
  document.addEventListener('click', record, true);
  document.addEventListener('auxclick', record, true);

  function takeContext(url) {
    const now = Date.now();
    while (contexts.length && now - contexts[0].at > 10000) contexts.shift();
    const matching = contexts.filter(item => item.url === url && item.page_url === location.href);
    if (!matching.length) return null;
    const first = matching[0];
    const ambiguous = matching.some(item => item.excerpt !== first.excerpt || item.citation_url !== first.citation_url);
    if (ambiguous) {
      for (let index = contexts.length - 1; index >= 0; index--) if (contexts[index].url === url) contexts.splice(index, 1);
      return null;
    }
    contexts.splice(contexts.indexOf(first), 1);
    return first;
  }

  // Tells Canopy where the page was left, once scrolling pauses.
  let scrollTimer = 0;
  function reportScroll() {
    try {
      webkit.messageHandlers.canopyScrolled.postMessage(JSON.stringify({ url: location.href, y: Math.round(scrollY), epoch: globalThis.__canopyDocumentEpoch }));
    } catch (_) {}
  }
  addEventListener('scroll', event => {
    if (event.target !== document) return;
    clearTimeout(scrollTimer);
    scrollTimer = setTimeout(reportScroll, 250);
  }, { capture: true, passive: true });

  // Returns a page reloaded from the tree to where it was left. Layout can grow after the
  // load finishes, so it tries again a few times, and stops for good once anything else
  // scrolls the page: the user, or the page itself.
  function restoreScroll(target, viewport = null) {
    let stopped = false;
    let reached = scrollY;
    const stop = () => { stopped = true; };
    for (const type of ['wheel', 'keydown', 'mousedown', 'touchstart']) {
      addEventListener(type, stop, { capture: true, once: true, passive: true });
    }
    const attempt = () => {
      if (stopped || Math.abs(scrollY - reached) > 1) return stop();
      if (Math.abs(scrollY - target) > 1) scrollTo({ top: target, behavior: 'instant' });
      reached = scrollY;
    };
    const begin = () => {
      reached = scrollY;
      attempt();
      for (const delay of [300, 1000, 2500]) setTimeout(attempt, delay);
    };
    // Session load completion can precede the web process receiving GTK's viewport.
    if (viewport) {
      let previousSize = null;
      let frames = 0;
      const ready = () => {
        if (stopped) return;
        const size = [innerWidth, innerHeight];
        if (++frames >= 30 || (previousSize && size[0] === previousSize[0] && size[1] === previousSize[1])) return begin();
        previousSize = size;
        requestAnimationFrame(ready);
      };
      requestAnimationFrame(ready);
    } else {
      begin();
    }
    return true;
  }

  Object.defineProperty(globalThis, '__canopyMemory', { value: Object.freeze({ takeContext, capture, restoreScroll }) });
