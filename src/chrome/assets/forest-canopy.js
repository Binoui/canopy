let mapView = null;
let mapRequest = 0;

function stopMotion() {
  if (!mapView) return;
  cancelCanopyZoom();
  if (mapView.motion) { cancelAnimationFrame(mapView.motion.raf); mapView.motion = null; }
  if (mapView.inertia) { cancelAnimationFrame(mapView.inertia.raf); mapView.inertia = null; }
}

function resetCanopy() {
  if (mapView) {
    clearTimeout(mapView.tipTimer);
    stopMotion();
  }
  mapView = null;
  $('canopy-tip').hidden = true;
  delete $('forest-canopy').dataset.tracing;
  delete $('forest-canopy').dataset.finding;
}

function acceptCanopy(value) {
  return mapView ? value.place.request === mapView.request : value.place.request === 0;
}

const canopyValue = () => mapView?.value;
const band = level => canopyValue().levels.find(l => l.level === level);
const levelOf = k => canopyValue().levels.find(l => k >= l.min && k < l.max)?.level
  ?? (k < canopyValue().levels[0].min ? 'far' : 'near');
const scaleNow = () => mapView.k / band(mapView.drawn).rest;

function applyTransform() {
  const world = $('forest-canopy').querySelector('.canopy-world');
  world.style.setProperty('--s', scaleNow());
  world.style.setProperty('--px', mapView.pan[0]);
  world.style.setProperty('--py', mapView.pan[1]);
}

function screenOf(node, s = scaleNow()) {
  return [mapView.pan[0] + node.x * s, mapView.pan[1] + node.y * s];
}

let pictureRequest = 0;
let overview = null;

function startOverview() {
  const pair = S.frame?.panes;
  const front = (pair ? [pair.left,pair.right] : [mainPage()]).filter(Boolean);
  const retained = Object.values(S.frame.visits).filter(v => v.canPair && (v.live || v.loaded));
  const visits = [...new Set([...front, ...retained.map(v => v.id)])].slice(0,8);
  const request = ++pictureRequest;
  overview = {request, pictures:new Map(), pending:new Set(front)};
  post({t:'map-pictures', request, visits});
}

function endOverview() {
  if (!overview) return;
  overview = null;
  post({t:'map-pictures', request:++pictureRequest, visits:[]});
  $('forest-canopy').querySelectorAll('.page-picture > img').forEach(image => image.remove());
}

async function receiveMapPicture(request, id, url) {
  if (request !== overview?.request) return;
  if (url) {
    const img = new Image();
    img.draggable = false;
    img.alt = '';
    img.src = url;
    try { await img.decode(); } catch { url = null; }
    if (request !== overview?.request) return;
    if (url) {
      overview.pictures.set(id, img);
      if (mapView) nodeOfPage(id)?.el.querySelector('.page-picture')?.append(img);
    }
  }
  overview.pending.delete(id);
  if (!overview.pending.size && mapView?.zoom?.waiting) startPageMotion();
}

function cancelCanopyZoom() {
  if (!mapView?.zoom) return;
  const zoom = mapView.zoom;
  mapView.zoom = null;
  clearTimeout(zoom.timer);
  for (const animation of zoom.animations) animation.cancel();
  for (const tile of zoom.tiles) tile.remove();
  delete $('forest').dataset.capturing;
}

function playCanopyZoom(closing = false, go = null) {
  if (!S.frame?.pageWindows || !mapView || reducedMotion.matches || !S.layout || S.surface !== 'reading' || canopyValue().focusedTree) return false;
  if (mapView.zoom) {
    if (mapView.zoom.waiting) { cancelCanopyZoom(); return false; }
    for (const animation of mapView.zoom.animations) animation.reverse();
    mapView.zoom.closing = !mapView.zoom.closing;
    return true;
  }
  settleMotion();
  const zoom = mapView.zoom = {animations:[], tiles:[], closing, go};
  if (!closing && overview?.pending.size) {
    $('forest').dataset.capturing = '';
    zoom.waiting = true;
    zoom.timer = setTimeout(startPageMotion, 240);
    return true;
  }
  return startPageMotion();
}

function startPageMotion() {
  const zoom = mapView?.zoom;
  if (!zoom) return false;
  clearTimeout(zoom.timer);
  zoom.waiting = false;
  delete $('forest').dataset.capturing;
  const view = $('forest-canopy'), box = view.getBoundingClientRect();
  const {closing, go, animations, tiles} = zoom;
  const reading = readingPages();
  const alreadyShown = reading.some(([id]) => id === go);
  const frames = [];
  for (const [page, rect] of reading) {
    const id = go && !alreadyShown && (page === current() || reading.length === 1) ? go : page;
    const node = nodeOfPage(id);
    if (!node) continue;
    const picture = node.el.querySelector('.page-picture');
    const target = (picture ?? node.el).getBoundingClientRect();
    if (target.right <= box.left || target.left >= box.right || target.bottom <= box.top || target.top >= box.bottom) continue;
    frames.push({node, rect, target, picture, id});
  }
  if (!frames.length) { cancelCanopyZoom(); return false; }

  const timing = {duration:closing ? 285 : 390, easing:'cubic-bezier(.22,.65,.22,1)',
    direction:closing ? 'reverse' : 'normal', fill:'both'};
  const world = view.querySelector('.canopy-world');
  const [px,py] = mapView.pan;
  const first = frames[0], last = frames.at(-1);
  const scale = Math.max(1.35, first.rect[2] / first.target.width);
  const [x,y,w,h] = S.layout.content;
  const cx = (first.target.left+last.target.right)/2-box.left;
  const cy = (first.target.top+last.target.bottom)/2-box.top;
  const tx = x+w/2-box.left+(px-cx)*scale;
  const ty = y+h/2-box.top+(py-cy)*scale;
  animations.push(world.animate([
    {transform:`translate(${tx}px,${ty}px) scale(${scale})`},
    {transform:`translate(${px}px,${py}px) scale(1)`},
  ], timing));
  for (const {node,rect,target,picture,id} of frames) {
    const tile = document.createElement('div');
    tile.className = 'page-flight';
    const caption = node.el.querySelector('.page-caption')?.cloneNode(true);
    if (caption) tile.append(caption);
    const surface = document.createElement('span');
    surface.className = 'flight-surface';
    const image = overview?.pictures.get(id);
    if (image) surface.append(image.cloneNode());
    else if (picture) surface.append(picture.cloneNode(true));
    else surface.textContent = visit(id)?.label ?? '';
    tile.append(surface);
    document.body.append(tile);
    tiles.push(tile);
    const [left,top,width,height] = rect;
    const at = (x,y,w,h) => ({left:x+'px',top:y+'px',width:w+'px',height:h+'px'});
    animations.push(tile.animate([at(left,top,width,height),at(target.left,target.top,target.width,target.height)], timing));
    if (caption) animations.push(caption.animate([{opacity:0},{opacity:1,offset:.65},{opacity:1}],timing));
    animations.push(node.el.animate([{opacity:0},{opacity:0}],timing));
  }
  const main = animations[0];
  animations.push(repaintChrome(timing));
  main.onfinish = () => {
    if (mapView?.zoom !== zoom || main.playState !== 'finished') return;
    if (zoom.closing && go) {
      if (!nodeOfPage(go)) { cancelCanopyZoom(); return; }
      post({t:'forest',do:'go',id:go});
      return;
    }
    cancelCanopyZoom();
    if (zoom.closing) closeOverlay();
  };
  return true;
}

function holdAt(key) {
  const node = mapView?.nodes.get(key);
  if (!node) return;
  mapView.witness = { key, at: screenOf(node) };
}

function edgePath(a, b, style, via) {
  if (via?.length) return `M${via[0][0]} ${via[0][1]}` + via.slice(1).map(p => `L${p[0]} ${p[1]}`).join('');
  if (style === 'line') return `M${a[0]} ${a[1]}L${b[0]} ${b[1]}`;
  const mx = (a[0] + b[0]) / 2;
  return `M${a[0]} ${a[1]}C${mx} ${a[1]} ${mx} ${b[1]} ${b[0]} ${b[1]}`;
}

function snapshot() {
  const value = canopyValue();
  const nodes = new Map();
  for (const [k, n] of mapView.nodes) nodes.set(k, [n.x, n.y]);
  const edges = new Map();
  for (const item of value.items) {
    if (item.up === null || item.up === undefined || item.e === 'none') continue;
    const a = value.items[item.up];
    edges.set(item.k, { a: [a.x, a.y], b: [item.x, item.y], via: item.via ?? [] });
  }
  return { pan: [...mapView.pan], k: mapView.k, level: mapView.drawn, style: value.edge, nodes, edges };
}

function settleMotion() {
  if (!mapView) return;
  cancelCanopyZoom();
  if (mapView.inertia) {
    cancelAnimationFrame(mapView.inertia.raf);
    mapView.inertia = null;
  }
  const m = mapView.motion;
  if (!m) return;
  cancelAnimationFrame(m.raf);
  mapView.motion = null;
  mapView.k = m.to.k;
  mapView.pan = [...m.to.pan];
  applyTransform();
  for (const [k, pos] of m.to.nodes) {
    const node = mapView.nodes.get(k);
    if (!node) continue;
    node.el.style.setProperty('--x', pos[0]);
    node.el.style.setProperty('--y', pos[1]);
    node.el.style.opacity = '';
  }
  for (const [k, e] of m.to.edges) {
    const path = mapView.edges.get(k);
    if (path) path.setAttribute('d', edgePath(e.a, e.b, m.to.style, e.via));
  }
  if (mapView.trace) {
    const el = mapView.nodes.get(mapView.trace)?.el;
    if (el) trace(el);
  }
}

function startMotion(from, to, ms = 220) {
  settleMotion();
  const value = canopyValue();
  const movingNodes = [];
  for (const [k, toPos] of to.nodes) {
    const node = mapView.nodes.get(k);
    if (!node) continue;
    const fromPos = from.nodes.get(k);
    if (fromPos) {
      if (fromPos[0] !== toPos[0] || fromPos[1] !== toPos[1]) {
        movingNodes.push({ el: node.el, from: fromPos, to: toPos, fade: false });
      }
    } else {
      const item = value.items[+node.el.dataset.index];
      const upKey = item?.up !== null && item?.up !== undefined ? value.items[item.up]?.k : null;
      const origin = (upKey && from.nodes.get(upKey)) ?? toPos;
      movingNodes.push({ el: node.el, from: origin, to: toPos, fade: true });
    }
  }
  const movingEdges = [];
  for (const [k, toEdge] of to.edges) {
    const path = mapView.edges.get(k);
    if (!path) continue;
    const fromEdge = from.edges.get(k);
    if (fromEdge && fromEdge.via.length === toEdge.via.length) {
      movingEdges.push({ path, from: fromEdge, to: toEdge });
    } else if (!fromEdge && toEdge.via.length === 0) {
      const node = mapView.nodes.get(k);
      const item = node && value.items[+node.el.dataset.index];
      const upKey = item?.up !== null && item?.up !== undefined ? value.items[item.up]?.k : null;
      const origin = upKey && from.nodes.get(upKey);
      if (origin) movingEdges.push({ path, from: { a: origin, b: origin, via: [] }, to: toEdge });
    }
  }
  const t0 = performance.now();
  const lerp = (a, b, e) => a + (b - a) * e;
  const lerpPt = (a, b, e) => [lerp(a[0], b[0], e), lerp(a[1], b[1], e)];
  const step = (now) => {
    if (!mapView?.motion) return;
    const u = Math.min(1, (now - t0) / ms);
    const e = 1 - Math.pow(1 - u, 3);
    mapView.k = lerp(from.k, to.k, e);
    mapView.pan = lerpPt(from.pan, to.pan, e);
    applyTransform();
    for (const n of movingNodes) {
      n.el.style.setProperty('--x', lerp(n.from[0], n.to[0], e));
      n.el.style.setProperty('--y', lerp(n.from[1], n.to[1], e));
      if (n.fade) n.el.style.opacity = String(e);
    }
    for (const edge of movingEdges) {
      const a = lerpPt(edge.from.a, edge.to.a, e);
      const b = lerpPt(edge.from.b, edge.to.b, e);
      const via = edge.to.via.map((p, i) => lerpPt(edge.from.via[i], p, e));
      edge.path.setAttribute('d', edgePath(a, b, to.style, via));
    }
    if (u >= 1) settleMotion();
    else mapView.motion.raf = requestAnimationFrame(step);
  };
  mapView.motion = { from, to, raf: requestAnimationFrame(step) };
}

function witnessAt(at, focused = false) {
  const view = $('forest-canopy').getBoundingClientRect();
  const el = focused ? canopyFocus() : document.elementFromPoint(at[0] + view.left, at[1] + view.top)?.closest('.canopy-item');
  const node = el && mapView.nodes.get(el.dataset.key);
  const item = node && canopyValue().items[+el.dataset.index];
  const anchorPage = item?.anchorPage ?? item?.go;
  if (!anchorPage) return { world: at.map((p, i) => (p - mapView.pan[i]) / scaleNow()), at };
  const r = el.getBoundingClientRect();
  const retained = mapView.witness?.page;
  const page = retained && item.pages?.includes(retained) ? retained : anchorPage;
  return { page, fraction: [(at[0] + view.left - r.left) / r.width, (at[1] + view.top - r.top) / r.height], at };
}

// Over empty space the world point holds while the layout stays, but a new zoom level
// lays the map out again, so the nearest page keeps its screen offset from the pointer.
function nearestPage(at) {
  let best = null;
  for (const node of mapView.nodes.values()) {
    const item = canopyValue().items[+node.el.dataset.index];
    if (!item?.go || !item.pages?.length) continue;
    const p = screenOf(node), d = Math.hypot(p[0] - at[0], p[1] - at[1]);
    if (!best || d < best.d) best = { d, page: item.anchorPage ?? item.go, off: [at[0] - p[0], at[1] - p[1]] };
  }
  return best && { page: best.page, off: best.off };
}

function nodeOfPage(page) {
  const item = canopyValue().items.find(i => i.pages?.includes(page));
  return item && mapView.nodes.get(item.k);
}

function witnessScreen(witness) {
  if (witness?.key) return witness;
  if (!witness?.page) return witness;
  const item = canopyValue().items.find(i => i.pages?.includes(witness.page));
  const node = item && mapView.nodes.get(item.k);
  if (!node) return null;
  const center = screenOf(node), r = node.el.getBoundingClientRect();
  return { ...witness, at: [center[0] + (witness.fraction[0] - .5) * r.width, center[1] + (witness.fraction[1] - .5) * r.height] };
}

function reanchor(witness, relaid = false) {
  if (!witness) return;
  if (witness.key) {
    const n = mapView.nodes.get(witness.key);
    if (n) mapView.pan = witness.at.map((p, i) => p - (i ? n.y : n.x) * scaleNow());
    return;
  }
  const near = relaid && witness.near && nodeOfPage(witness.near.page);
  if (near) {
    mapView.pan = witness.at.map((p, i) => p - witness.near.off[i] - (i ? near.y : near.x) * scaleNow());
    return;
  }
  if (witness.world) {
    mapView.pan = witness.at.map((p, i) => p - witness.world[i] * scaleNow());
    return;
  }
  const item = canopyValue().items.find(i => i.pages?.includes(witness.page));
  const node = item && mapView.nodes.get(item.k);
  if (!node) return;
  const r = node.el.getBoundingClientRect();
  mapView.pan = [
    witness.at[0] - node.x * scaleNow() - (witness.fraction[0] - .5) * r.width,
    witness.at[1] - node.y * scaleNow() - (witness.fraction[1] - .5) * r.height,
  ];
}

function untrace() {
  if (!mapView) return;
  delete $('forest-canopy').dataset.tracing;
  for (const n of mapView.nodes.values()) delete n.el.dataset.path;
  for (const p of mapView.edges.values()) delete p.dataset.path;
  mapView.trace = null;
}

function trace(el) {
  untrace();
  if (!mapView || !el || mapView.drag || mapView.motion) return;
  const items = canopyValue().items;
  let i = +el.dataset.index;
  while (i !== null && i !== undefined && items[i]) {
    const it = items[i];
    mapView.nodes.get(it.k)?.el.setAttribute('data-path', '');
    mapView.edges.get(it.k)?.setAttribute('data-path', '');
    i = it.up;
  }
  $('forest-canopy').dataset.tracing = '';
  mapView.trace = el.dataset.key;
}

function renderCanopy(value) {
  if (!acceptCanopy(value)) return;
  const first = !mapView;
  if (first) {
    mapView = {
      k: value.place.k,
      pan: [...value.place.pan],
      drawn: value.level,
      request: 0,
      asked: null,
      nodes: new Map([...$('forest-canopy').querySelector('.canopy-items').children].map(el => [el.dataset.key, { el, sig: null, x: NaN, y: NaN }])),
      edges: new Map([...$('forest-canopy').querySelector('.canopy-edges g').children].map(el => [el.dataset.key, el])),
      focus: null,
      focusPage: null,
      drag: null,
      moved: false,
      tipTimer: 0,
      tipKey: null,
      room: null,
      witness: null,
      glide: false,
      motion: null,
      zoom: null,
      gestureAt: 0,
      samples: [],
      inertia: null,
      reveal: value.place.reveal?.seq ?? 0,
      fitAfter: false,
      trace: null,
      value,
    };
  }
  if (mapView.motion || mapView.inertia) settleMotion();
  const before = first ? null : snapshot();
  const prevTrace = mapView.trace;
  const changedLayout = !first && canopyValue().layout !== value.layout;
  const changedFocusedTree = !first
    && !!value.focusedTree
    && (canopyValue().focusedTree ?? null) !== value.focusedTree;
  const active = document.activeElement?.closest('.canopy-item');
  const oldFocus = canopyValue().items.find(i => i.k === mapView.focus);
  const focusedPage = mapView.focusPage ?? oldFocus?.anchorPage ?? oldFocus?.go;
  const witness = first ? null : witnessScreen(mapView.witness) ?? (active ? witnessAt(focusedPoint(), true) : null);
  if (focusedPage) {
    const next = value.items.find(i => i.pages?.includes(focusedPage));
    mapView.focus = next?.k ?? homeKey(value);
    mapView.focusPage = next ? focusedPage : null;
  }
  mapView.value = value;
  mapView.drawn = value.level;
  mapView.asked = null;
  const view = $('forest-canopy');
  view.hidden = false;
  view.dataset.level = value.level;
  view.dataset.layout = value.layout;
  if (value.find) view.dataset.finding = '';
  else delete view.dataset.finding;
  for (const [name, px] of Object.entries(value.css)) view.style.setProperty(name, `${px}px`);
  patchItems(value);
  patchEdges(value);
  const tipNode = mapView.nodes.get(mapView.tipKey);
  if (!tipNode) hideTip();
  else if (!$('canopy-tip').hidden) $('canopy-tip').textContent = value.items[+tipNode.el.dataset.index].tip;
  if (changedLayout || changedFocusedTree) {
    cancelCanopyZoom();
    mapView.k = value.place.k;
    mapView.pan = [...value.place.pan];
    mapView.witness = null;
  } else {
    reanchor(witness, true);
    if (witness?.key) mapView.witness = null;
  }
  let revealedNode = null;
  const rev = value.place.reveal;
  if (rev && rev.seq > mapView.reveal) {
    mapView.reveal = rev.seq;
    const item = value.items.find(i => i.pages?.includes(rev.page));
    const node = item && mapView.nodes.get(item.k);
    if (node) {
      revealedNode = node;
      for (const [k, n] of mapView.nodes) n.el.tabIndex = k === item.k ? 0 : -1;
      mapView.focus = item.k;
      mapView.focusPage = rev.page;
      mapView.witness = null;
      const room = canopyRoom();
      const s = scaleNow();
      const [sx, sy] = screenOf(node, s);
      const pad = 48;
      if (sx < pad || sx > room.width - pad || sy < pad || sy > room.height - pad) {
        mapView.pan = [room.width / 2 - node.x * s, room.height / 2 - node.y * s];
      }
    }
  }
  const shouldGlide = Boolean(
    before
    && mapView.glide
    && !reducedMotion.matches
    && !changedLayout
    && value.level === before.level
    && performance.now() - mapView.gestureAt > 250
    && !mapView.drag
  );
  mapView.glide = false;
  if (shouldGlide) startMotion(before, snapshot(), 220);
  else applyTransform();
  if (revealedNode) {
    revealedNode.el.focus({ preventScroll: true });
    if (mapView.motion) mapView.trace = revealedNode.el.dataset.key;
    else trace(revealedNode.el);
  } else if (active && (!active.isConnected || active.dataset.key !== mapView.focus)) {
    canopyFocus()?.focus({ preventScroll: true });
  }
  if (!revealedNode && prevTrace) {
    const traced = mapView.nodes.get(prevTrace)?.el;
    if (traced && !mapView.motion) trace(traced);
    else if (!traced) untrace();
  }
  if (changedLayout || changedFocusedTree || mapView.showFocus) {
    focusItem(mapView.showFocus ? mapView.focus : homeKey(value));
    mapView.showFocus = false;
    untrace();
    hideTip();
  }
  if (mapView.fitAfter && !mapView.asked) {
    mapView.fitAfter = false;
    fitTree(false);
  }
  renderCanopyHeader(value);
  if (first) playCanopyZoom();
}

function patchItems(value) {
  const host = $('forest-canopy').querySelector('.canopy-items'), seen = new Set();
  if (!value.items.some(i => i.k === mapView.focus)) mapView.focus = homeKey(value);
  value.items.forEach((item, index) => {
    seen.add(item.k);
    const { x, y, nav, up, via, ...shown } = item, sig = value.level + JSON.stringify(shown);
    let node = mapView.nodes.get(item.k);
    if (!node) {
      const el = document.createElement('button');
      el.className = 'canopy-item';
      el.dataset.key = item.k;
      host.append(el);
      node = { el, sig: null, x: NaN, y: NaN };
      mapView.nodes.set(item.k, node);
    }
    const el = node.el;
    if (node.sig !== sig) {
      el.dataset.kind = item.kind;
      el.dataset.st = item.st ?? '';
      if (item.standing) el.dataset.standing = item.standing; else delete el.dataset.standing;
      el.dataset.current = String(!!item.current);
      if (item.pane) el.dataset.pane = item.pane; else delete el.dataset.pane;
      if (item.current && item.go) el.setAttribute('aria-current', 'page'); else el.removeAttribute('aria-current');
      el.dataset.previous = String(!!item.previous);
      el.dataset.playing = String(!!item.playing);
      if (item.dormant) el.dataset.dormant = 'true'; else delete el.dataset.dormant;
      if (item.hit) el.dataset.hit = 'true'; else delete el.dataset.hit;
      if (item.hits) el.dataset.hits = String(item.hits); else delete el.dataset.hits;
      if (item.page) el.dataset.page = item.page; else delete el.dataset.page;
      if (item.kind === 'tree' || item.kind === 'day') {
        el.dataset.id = item.id;
        el.dataset.treeMenu = '';
      } else {
        delete el.dataset.id;
        delete el.dataset.treeMenu;
      }
      if (item.kind === 'day') {
        el.dataset.open = String(!!item.open);
        el.setAttribute('aria-expanded', String(!!item.open));
      } else {
        delete el.dataset.open;
        el.removeAttribute('aria-expanded');
      }
      el.setAttribute('aria-label', item.tip ?? `${item.t}, ${item.sub}`);
      el.style.width = `${item.w}px`;
      el.style.height = `${item.h}px`;
      el.innerHTML = itemHtml(item);
      const img = overview?.pictures.get(item.go);
      if (img) el.querySelector('.page-picture')?.append(img);
      node.sig = sig;
    }
    if (node.x !== x || node.y !== y) {
      el.style.setProperty('--x', x);
      el.style.setProperty('--y', y);
      node.x = x;
      node.y = y;
    }
    if (el.dataset.index !== String(index)) el.dataset.index = index;
    const tabIndex = item.k === mapView.focus ? 0 : -1;
    if (el.tabIndex !== tabIndex) el.tabIndex = tabIndex;
  });
  for (const [key, node] of mapView.nodes) if (!seen.has(key)) { node.el.remove(); mapView.nodes.delete(key); }
}

function itemHtml(item) {
  if (item.kind === 'tree') return `<b>${esc(item.t)}</b> <i>${esc(item.sub)}</i>`;
  if (item.kind === 'day') {
    const body = item.hits
      ? `<i class="hits">${item.hits}</i>`
      : `<span class="spark">${(item.bars ?? []).map(n => `<i style="--n:${Math.min(n, 6)}"${n >= 3 ? ' class="deep"' : ''}></i>`).join('')}${item.more ? `<i class="more">+${item.more}</i>` : ''}</span>`;
    return `<span class="day-top"><b>${esc(item.t)}</b><em>${esc(item.sub)}</em></span>${body}`;
  }
  if (S.frame.pageWindows && mapView.drawn === 'near') {
    const page = visit(item.go);
    const status = item.pane ?? (item.current ? 'Current' : item.st === 'waiting' ? 'Waiting' : item.st === 'open' ? 'Open' : 'Visited');
    const grip = page?.canPair ? windowGrip(page) : '';
    const context = page?.source?.excerpt || page?.source?.text;
    const fallback = item.st === 'waiting'
      ? `<span class="waiting-preview">${context ? `<span>${esc(context)}</span>` : ''}<b>Open page →</b></span>`
      : `<span class="picture-label">${fav(item.url,true,26)}${esc(hostOf(item.url))}</span>`;
    return `<span class="page-caption">${grip}<span class="mk">${fav(item.url,item.st!=='waiting',18)}${playingMark(item.playing)}</span>
      <span class="lb"><b>${esc(item.t)}</b><em>${esc(item.url)}</em></span>
      <span class="page-status">${esc(status)}</span></span>
      <span class="page-picture">${fallback}</span>`;
  }
  const tags = (item.tags ?? []).map(t => `<i class="tag${t === 'Back' ? ' back' : ''}">${esc(t)}</i>`).join('');
  const count = item.n ? `<i class="cnt">${esc(item.n)}</i>` : '';
  const lines = item.t ? `<span class="lb"><b>${esc(item.t)}</b>${item.sub ? `<em>${esc(item.sub)}</em>` : ''}</span>` : '';
  return `<span class="tags">${tags}</span><span class="mk">${fav(item.url, item.st !== 'waiting', item.sz)}${playingMark(item.playing)}${count}</span>${lines}`;
}

function patchEdges(value) {
  const host = $('forest-canopy').querySelector('.canopy-edges g'), seen = new Set();
  value.items.forEach(item => {
    if (item.up === null || item.up === undefined || item.e === 'none') return;
    const a = value.items[item.up];
    const d = edgePath([a.x, a.y], [item.x, item.y], value.edge, item.via);
    let path = mapView.edges.get(item.k);
    if (!path) {
      path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
      path.dataset.key = item.k;
      host.append(path);
      mapView.edges.set(item.k, path);
    }
    if (path.getAttribute('d') !== d) path.setAttribute('d', d);
    if (path.dataset.e !== item.e) path.dataset.e = item.e;
    seen.add(item.k);
  });
  for (const [key, path] of mapView.edges) if (!seen.has(key)) { path.remove(); mapView.edges.delete(key); }
}

function homeKey(value) {
  if (value.focusedTree) {
    const start = value.items.findIndex(i => i.kind === 'tree' && i.id === value.focusedTree);
    if (start >= 0) {
      let firstPage = null;
      for (let i = start + 1; i < value.items.length && value.items[i].kind !== 'tree'; i++) {
        const item = value.items[i];
        if (!item.go) continue;
        if (item.current) return item.k;
        firstPage ??= item.k;
      }
      if (firstPage) return firstPage;
      return value.items[start].k;
    }
  }
  return value.items.find(i => i.current && i.go)?.k ?? value.items[0]?.k;
}

function renderCanopyHeader(value) {
  patchChildren($('canopy-layout'), value.layouts.map(l => `<button data-key="${l.layout}" data-layout="${l.layout}" aria-pressed="${l.layout === value.layout}">${esc(l.label)}</button>`).join(''));
  patchChildren($('canopy-zoom'), value.levels.map(l => `<button data-key="${l.level}" data-level="${l.level}" aria-pressed="${l.level === value.level}">${esc(l.label)}</button>`).join(''));
  const back = $('canopy-back');
  back.hidden = !value.back;
  if (value.back) {
    back.dataset.go = value.back.id;
    patchChildren(back, `<span data-key="b">${esc(value.back.label)} <b>${esc(value.back.title)}</b></span>`);
  }
  patchChildren($('canopy-legend'), value.legend.map(([st, label]) => `<span data-key="${st}"><i class="legend-mark ${st}"></i>${esc(label)}</span>`).join('') + `<span data-key="help" class="map-help">${esc(value.help)}</span>`);
}

function zoomAround(at, k, focused = false) {
  if (!mapView) return;
  settleMotion();
  mapView.gestureAt = performance.now();
  hideTip();
  untrace();
  const v = canopyValue(), witness = witnessAt(at, focused);
  const next = clamp(k, v.levels[0].min, v.levels[v.levels.length - 1].max);
  mapView.k = next;
  reanchor(witness);
  applyTransform();
  if (witness.world) witness.near = nearestPage(at);
  mapView.witness = witness;
  const want = levelOf(next);
  // A reversal to the still-drawn level must supersede an outstanding request too.
  if (want === (mapView.asked ?? mapView.drawn)) return;
  mapView.asked = want;
  post({ t: 'forest', do: 'zoom', level: want, request: (mapView.request = ++mapRequest), anchor: witness.page ?? null });
}

function fitTree(allowDrop = true) {
  if (!mapView) return;
  settleMotion();
  mapView.gestureAt = 0;
  mapView.witness = null;
  hideTip();
  untrace();
  const [x0, y0, x1, y1] = canopyValue().place.fit ?? [];
  if (x0 === undefined || x1 <= x0 || y1 <= y0) return;
  const room = canopyRoom(), pad = 32, b = band(mapView.drawn);
  const s = Math.min((room.width - 2 * pad) / (x1 - x0), (room.height - 2 * pad) / (y1 - y0));
  const k = s * b.rest;
  const levels = canopyValue().levels;
  const idx = levels.findIndex(l => l.level === mapView.drawn);
  const lower = allowDrop && idx > 0 ? levels[idx - 1] : null;
  if (k < b.min && lower) {
    mapView.fitAfter = true;
    zoomAround(centre(), lower.rest);
    return;
  }
  const from = snapshot();
  const kk = clamp(k, b.min, b.rest);
  const ss = kk / b.rest;
  const pan = [
    (room.width - (x1 - x0) * ss) / 2 - x0 * ss,
    (room.height - (y1 - y0) * ss) / 2 - y0 * ss,
  ];
  mapView.k = kk;
  mapView.pan = pan;
  if (reducedMotion.matches) applyTransform();
  else startMotion(from, { ...from, k: kk, pan }, 260);
}

function centre() { const r = $('forest-canopy').getBoundingClientRect(); return [r.width / 2, r.height / 2]; }
function focusedPoint() { const el = canopyFocus(), node = el && mapView.nodes.get(el.dataset.key); return node ? screenOf(node) : centre(); }
function viewportPoint(e) { const r = $('forest-canopy').getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top]; }

$('forest-canopy').addEventListener('wheel', e => {
  if (!mapView) return;
  e.preventDefault();
  settleMotion();
  mapView.gestureAt = performance.now();
  const dy = e.deltaY * (e.deltaMode ? 33 : 1), dx = e.deltaX * (e.deltaMode ? 33 : 1);
  if (Math.abs(dy) >= Math.abs(dx)) zoomAround(viewportPoint(e), mapView.k * Math.exp(-dy * .0021));
  else { hideTip(); untrace(); mapView.pan[0] -= dx; applyTransform(); }
}, { passive: false });

$('canopy-zoom').addEventListener('click', e => {
  const b = e.target.closest('[data-level]');
  if (b && mapView) {
    mapView.showFocus = b.dataset.level !== mapView.drawn;
    zoomAround(focusedPoint(), band(b.dataset.level).rest, true);
  }
});

$('canopy-fit').addEventListener('click', () => fitTree());

$('forest-canopy').addEventListener('pointerdown', e => {
  if (e.button !== 0 || !mapView) return;
  settleMotion();
  hideTip();
  untrace();
  mapView.witness = null;
  mapView.moved = false;
  mapView.samples = [];
  mapView.drag = { x: e.clientX, y: e.clientY, pan: [...mapView.pan], moved: false, id: e.pointerId };
});

$('forest-canopy').addEventListener('pointermove', e => {
  const d = mapView?.drag;
  if (!d || d.id !== e.pointerId) return;
  const dx = e.clientX - d.x, dy = e.clientY - d.y;
  if (!d.moved && Math.hypot(dx, dy) < 5) return;
  if (!d.moved) {
    d.moved = true;
    $('forest-canopy').setPointerCapture(d.id);
    $('forest-canopy').classList.add('dragging');
  }
  mapView.gestureAt = performance.now();
  mapView.samples.push({ t: e.timeStamp, x: e.clientX, y: e.clientY });
  if (mapView.samples.length > 6) mapView.samples.shift();
  mapView.pan = [d.pan[0] + dx, d.pan[1] + dy];
  applyTransform();
});

function maybeFling(upTime) {
  const s = mapView?.samples;
  const last = s?.at(-1);
  if (!s || reducedMotion.matches || !last || upTime - last.t > 30) return;
  const w = s.filter(p => last.t - p.t <= 80);
  if (w.length < 3) return;
  const dx = last.x - w[0].x, dy = last.y - w[0].y;
  const dist = Math.hypot(dx, dy);
  const dt = Math.max(1, last.t - w[0].t);
  if (dist < 64 || dist / dt < 1.0) return;
  let vx = dx / dt, vy = dy / dt, traveled = 0, prev = performance.now();
  const step = (now) => {
    if (!mapView?.inertia) return;
    const stepMs = Math.min(32, Math.max(1, now - prev));
    prev = now;
    const stepX = vx * stepMs, stepY = vy * stepMs;
    const stepDist = Math.hypot(stepX, stepY);
    if (traveled + stepDist > 600 || Math.hypot(vx, vy) < 0.05) {
      mapView.inertia = null;
      return;
    }
    traveled += stepDist;
    mapView.pan = [mapView.pan[0] + stepX, mapView.pan[1] + stepY];
    applyTransform();
    const decay = Math.pow(0.92, stepMs / 16);
    vx *= decay;
    vy *= decay;
    mapView.inertia.raf = requestAnimationFrame(step);
  };
  mapView.inertia = { raf: requestAnimationFrame(step) };
}

function endDrag(e) {
  const d = mapView?.drag;
  if (!d || (e.pointerId !== undefined && d.id !== e.pointerId)) return;
  mapView.moved = d.moved;
  mapView.drag = null;
  $('forest-canopy').classList.remove('dragging');
  if (d.moved && e.type === 'pointerup') maybeFling(e.timeStamp);
  mapView.samples = [];
}

for (const name of ['pointerup', 'pointercancel', 'lostpointercapture']) $('forest-canopy').addEventListener(name, endDrag);
window.addEventListener('blur', endDrag);

function canopyClick(e) {
  if (mapView?.moved) { mapView.moved = false; return; }
  const el = e.target.closest('.canopy-item');
  if (!el || !mapView) return;
  settleMotion();
  const item = canopyValue().items[+el.dataset.index];
  if (item.kind === 'day') {
    holdAt(item.k);
    mapView.glide = true;
    post({ t: 'forest', do: 'day', tree: item.tree, day: item.day, act: item.open ? 'close' : 'open' });
    return;
  }
  if (item.kind === 'tree') post({ t: 'forest', do: 'act', tree: item.id, act: 'open' });
  else if (!playCanopyZoom(true, item.go)) post({ t: 'forest', do: 'go', id: item.go });
}

$('canopy-back').addEventListener('click', () => post({ t: 'forest', do: 'go', id: $('canopy-back').dataset.go }));

function showTip(el) {
  hideTip();
  if (!mapView) return;
  mapView.tipKey = el.dataset.key;
  mapView.tipTimer = setTimeout(() => {
    const item = canopyValue()?.items[+el.dataset.index];
    if (!item?.tip || mapView?.drag || !el.isConnected) return;
    const tip = $('canopy-tip'), r = el.getBoundingClientRect(), v = $('forest-canopy').getBoundingClientRect();
    tip.textContent = item.tip;
    tip.hidden = false;
    tip.style.left = `${clamp(r.left - v.left, 8, Math.max(8, v.width - tip.offsetWidth - 8))}px`;
    tip.style.top = `${clamp(r.bottom - v.top + 8, 8, Math.max(8, v.height - tip.offsetHeight - 8))}px`;
  }, 400);
}

function hideTip() {
  if (mapView) { clearTimeout(mapView.tipTimer); mapView.tipKey = null; }
  $('canopy-tip').hidden = true;
}

$('forest-canopy').addEventListener('pointerover', e => {
  const el = e.target.closest('.canopy-item');
  if (el && !el.contains(e.relatedTarget) && !mapView?.zoom) {
    if (!S.frame.pageWindows || mapView?.drawn !== 'near') showTip(el);
    trace(el);
  }
});

$('forest-canopy').addEventListener('pointerout', e => {
  const el = e.target.closest('.canopy-item');
  if (el && !el.contains(e.relatedTarget)) {
    if (mapView?.tipKey === el.dataset.key) hideTip();
    if (mapView?.trace === el.dataset.key) untrace();
  }
});

$('forest-canopy').addEventListener('focusin', e => {
  const el = e.target.closest('.canopy-item');
  if (el && mapView) {
    mapView.focus = el.dataset.key;
    const item = canopyValue().items[+el.dataset.index];
    mapView.focusPage = item.anchorPage ?? item.go ?? null;
  }
});

$('forest-canopy').addEventListener('focusout', e => {
  if (!e.relatedTarget?.closest?.('.canopy-item')) untrace();
});

$('forest').addEventListener('keydown', e => {
  if (e.key === 'Tab') queueMicrotask(() => {
    const el = document.activeElement.closest('.canopy-item');
    if (el && mapView) { showTip(el); trace(el); }
  });
});

const CANOPY_STEP = { ArrowLeft: 0, ArrowRight: 1, ArrowUp: 2, ArrowDown: 3 };

function canopyKey(e) {
  if (!mapView) return false;
  if (e.target === $('forest-find')) {
    if (e.key === 'Enter') {
      e.preventDefault();
      mapView.glide = true;
      post({ t: 'forest', do: 'reveal' });
      return true;
    }
    if (forestFindKey(e, 'find')) {
      e.preventDefault();
      return true;
    }
    return false;
  }
  const el = e.target.closest('.canopy-item'), item = el && canopyValue().items[+el.dataset.index];
  if (item && e.key in CANOPY_STEP) {
    settleMotion();
    const next = item.nav[CANOPY_STEP[e.key]];
    if (next !== null) focusItem(canopyValue().items[next].k);
  } else if (item && e.key === 'Enter') {
    canopyClick({ target: el });
  } else if (e.key === '0') {
    fitTree();
  } else if (['+', '=', 'Add', '-', 'Subtract'].includes(e.key)) {
    zoomAround(focusedPoint(), mapView.k * (['-', 'Subtract'].includes(e.key) ? .8 : 1.25), true);
  } else if (e.key === '/') {
    $('forest-find').focus();
    $('forest-find').select();
  } else if (!forestFindKey(e, 'find')) {
    return false;
  }
  e.preventDefault();
  return true;
}

function focusItem(key) {
  settleMotion();
  const node = mapView.nodes.get(key);
  if (!node) return;
  for (const [k, n] of mapView.nodes) n.el.tabIndex = k === key ? 0 : -1;
  mapView.focus = key;
  const item = canopyValue().items[+node.el.dataset.index];
  mapView.focusPage = item.anchorPage ?? item.go ?? null;
  mapView.witness = null;
  node.el.focus({ preventScroll: true });
  const r = $('forest-canopy').getBoundingClientRect(), [x, y] = screenOf(node), box = node.el.getBoundingClientRect();
  for (const [i, p, extent, limit] of [[0, x, box.width / 2, r.width], [1, y, box.height / 2, r.height]]) {
    mapView.pan[i] += Math.max(0, extent + 8 - p) - Math.max(0, p + extent + 8 - limit);
  }
  applyTransform();
  showTip(node.el);
  trace(node.el);
}

function canopyFocus() { return mapView?.nodes.get(mapView.focus ?? homeKey(canopyValue()))?.el; }

function canopyRoom() {
  const actual = $('forest-canopy').getBoundingClientRect();
  if (actual.width > 0 && actual.height > 0) return { width: Math.round(actual.width), height: Math.round(actual.height) };
  const pop = $('forest').querySelector('.forest-pop').getBoundingClientRect();
  const head = $('forest').querySelector('.forest-toolbar').getBoundingClientRect();
  return { width: Math.max(1, Math.round(pop.width)), height: Math.max(1, Math.round(pop.height - head.height - 32)) };
}

new ResizeObserver(() => {
  if (!mapView || S.overlay !== 'forest' || S.forest?.view !== 'canopy') return;
  const room = canopyRoom();
  if (mapView.room?.width === room.width && mapView.room?.height === room.height) return;
  mapView.room = room;
  post({ t: 'forest', do: 'room', ...room });
}).observe($('forest-canopy'));

$('canopy-layout').addEventListener('click', e => {
  const b = e.target.closest('[data-layout]');
  if (b && mapView) {
    settleMotion();
    post({ t: 'forest', do: 'layout', layout: b.dataset.layout });
  }
});

window.canopy.canopyPinch = (factor, x, y) => {
  if (!mapView || S.overlay !== 'forest' || S.forest?.view !== 'canopy') return;
  const r = $('forest-canopy').getBoundingClientRect();
  if (x < r.left || y < r.top || x > r.right || y > r.bottom) return;
  zoomAround([x - r.left, y - r.top], mapView.k * factor);
};
