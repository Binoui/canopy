// Canopy's chrome view. Rust sends state with `canopy.present` and friends; this script
// paints it and reports input back with `post`. Rust owns the browsing state and window geometry.
'use strict';

const MONOGRAM = ['#d95c42', '#3b7ad6', '#2e9e5e', '#9c6bde', '#d9962e', '#3b99ad', '#d1547a', '#6b7380'];
const ICONS = {
  panes: '<rect x="2.5" y="4" width="19" height="16" rx="2.5" stroke-width="1.7"/><path d="M12 4v16" stroke-width="1.6"/><path class="active-pane" d="M5 6.5h5v11H5z" fill="currentColor" stroke="none"/>',
  popOut: '<path d="M10 5H5a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-5M10 14 21 3m-8 0h8v8" stroke-width="1.8"/>',
  dock: '<path d="M10 5H5a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-5M21 3 10 14m0-8v8h8" stroke-width="1.8"/>',
  read: '<path d="M4 10l8-5 8 5v9H4z" stroke-width="1.7"/><path d="M4 10l8 5.5 8-5.5" stroke-width="1.7"/>',
  mail: '<path d="M4 6h16v12H4z" stroke-width="1.7"/><path d="M4 7l8 6 8-6" stroke-width="1.7"/>',
  bookmark: '<path d="M6 3h12v18l-6-4-6 4z" stroke-width="1.7"/>',
  pencil: '<path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L8 18l-4 1 1-4z" stroke-width="1.7"/>',
  sound: '<path d="M4 9.5h3.5L12 5.5v13l-4.5-4H4z" fill="currentColor" stroke-width="1.6"/><path d="M15.5 9a4.2 4.2 0 0 1 0 6M18.3 6.5a8 8 0 0 1 0 11" stroke-width="1.9"/>',
  muted: '<path d="M4 9.5h3.5L12 5.5v13l-4.5-4H4z" fill="currentColor" stroke-width="1.6"/><path d="M15.5 9.5l5 5M20.5 9.5l-5 5" stroke-width="2"/>',
  pinned: '<path d="M9 3h6l-1 7 4 4v2H6v-2l4-4zM12 16v6" stroke-width="1.6"/>',
  plus: '<path d="M12 5v14M5 12h14" stroke-width="1.9"/>',
  history: '<path d="M3 5v5h5M3.5 10a8.6 8.6 0 1 1 1 7M12 7v5l3 2" stroke-width="1.8"/>',
  sort: '<path d="M4 5h10M4 10h7M4 15h4M17 7v13m-4-4 4 4 4-4" stroke-width="1.8"/>',
  search: '<circle cx="11" cy="11" r="6.5" stroke-width="1.9"/><path d="M20 20l-4.2-4.2" stroke-width="1.9"/>',
  spark: '<path d="M11 2.5l1.9 5.6 5.6 1.9-5.6 1.9L11 17.5l-1.9-5.6L3.5 10l5.6-1.9z" fill="currentColor" stroke="none"/><path d="M18.5 14l.9 2.6 2.6.9-2.6.9-.9 2.6-.9-2.6-2.6-.9 2.6-.9z" fill="currentColor" stroke="none" opacity=".7"/>',
  column: '<rect x="3" y="4" width="18" height="16" rx="2" stroke-width="1.8"/><path d="M10 4v16" stroke-width="1.8"/>',
  forest: '<circle cx="4.5" cy="12" r="2" stroke-width="1.8"/><circle cx="19.5" cy="5.5" r="2" stroke-width="1.8"/><circle cx="19.5" cy="12" r="2" stroke-width="1.8"/><circle cx="19.5" cy="18.5" r="2" stroke-width="1.8"/><path d="M6.5 12h11M10 12c2.5 0 3-6.5 7.5-6.5M10 12c2.5 0 3 6.5 7.5 6.5" stroke-width="1.8"/>',
  chevron: '<path d="M7 10l5 5 5-5" stroke-width="2"/>',
  globe: '<circle cx="12" cy="12" r="8.5" stroke-width="1.7"/><path d="M3.5 12h17M12 3.5c2.6 2.6 2.6 14.4 0 17M12 3.5c-2.6 2.6-2.6 14.4 0 17" stroke-width="1.7"/>',
  close: '<path d="M6 6l12 12M18 6L6 18" stroke-width="1.9"/>',
  file: '<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z" stroke-width="1.7"/><path d="M14 3v5h5" stroke-width="1.7"/>',
  key: '<circle cx="7.5" cy="15.5" r="5.5" stroke-width="1.7"/><path d="M21 2l-9.6 9.6M15.5 7.5l3 3L22 7l-3-3" stroke-width="1.7"/>',
  folder: '<path d="M3 7a2 2 0 0 1 2-2h4l2 2.5h8a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" stroke-width="1.7"/>',
  back: '<path d="M15 6l-6 6 6 6" stroke-width="1.9"/>',
  forward: '<path d="M9 6l6 6-6 6" stroke-width="1.9"/>',
  shield: '<path d="M12 3l7 3v5.5c0 4.5-3 7.8-7 9.5-4-1.7-7-5-7-9.5V6z" stroke-width="1.7"/>',
  settings: '<path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" stroke-width="1.6"/><circle cx="12" cy="12" r="3" stroke-width="1.6"/>',
  shield: '<path d="M12 3l7 3v5c0 4.5-3 8.2-7 10-4-1.8-7-5.5-7-10V6l7-3z" stroke-width="1.7"/>',
};

const $ = (id) => document.getElementById(id);
const post = (message) => window.ipc.postMessage(JSON.stringify(message));
/// The old GTK buttons did not take focus from the page.
const NAVIGATES = new Set(['continue-page', 'reload', 'back', 'forward', 'stop', 'restore', 'open-beside', 'open-detached', 'restore-tab-row', 'settle-current', 'open-suggestion', 'open-bookmark', 'open-mail', 'open-inbox', 'open-citation', 'open-saved', 'branch-queued', 'fill-login', 'save-login', 'answer-permission', 'set-page-mute', 'set-tree-mute']);
const intent = (kind, extra = {}, { keepFocus = false } = {}) => {
  post({ t: 'intent', kind, ...extra });
  if (!keepFocus && NAVIGATES.has(kind) && S.surface === 'reading' && !veiled()) post({ t: 'focus', target: 'page' });
};
const esc = (text) => String(text ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
const icon = (name) => `<svg class="icon" viewBox="0 0 24 24">${ICONS[name]}</svg>`;
const clamp = (v, lo, hi) => Math.min(Math.max(v, lo), hi);

const S = {
  frame: null,
  keyboard: null,
  pageScale: null,
  loading: null,
  logins: null,
  passwordSettings: null,
  importProfiles: null,
  passwords: {
    open: false,
    query: '',
    entries: [],
    neverSave: [],
    provider: '',
    providerIsVault: true,
    held: 0,
    available: true,
    revealed: null,
    form: null,
    exportConfirm: false,
    importPreview: null,
  },
  save: null,
  locked: null,
  strip: null,
  revisions: new Map(),
  systemDark: null,
  surface: 'reading',
  overlay: null,
  formReturn: false,
  permissionPrompt: null,
  layer: 'none',
  popover: null,
  switcher: null,
  mailTab: 'all',
  mailIconRevision: 0,
  openMailSenders: new Set(),
  startContext: null,
  continueTree: null,
  continueHidden: false,
  palette: null,
  reader: null,
  find: null,
  errors: { recent: [], toast: null, unread: false },
  forest: null,
  forestWants: 'canopy',
  layout: null,
  bookmarkChoice: { kind: 'all' },
  bookmarkManual: false,
  bookmarkFoldersExpanded: false,
  navSeq: 0,
  leaveStartSeq: 0,
  veilFocus: false,
};
let nextBookmarkToken = 0;
let pendingBookmarkFocus = null;

const shortcut = (id, style = 'text') => S.keyboard?.labels[id]?.[style] ?? '';
const keyTitle = (text, key) => key ? `${text} · ${key}` : text;
const shortcutTitle = (text, id) => keyTitle(text, shortcut(id));
const kbd = (key) => key ? `<kbd>${esc(key)}</kbd>` : '';
const shortcutChip = (id, style = 'chip') => kbd(shortcut(id, style));
const undoShortcut = () => {
  const label = shortcut('undo-settle');
  return label ? ` (${label})` : '';
};

const focusReturns = new Map();
function rememberFocus(kind, trigger = document.hasFocus() ? document.activeElement : document.body) {
  focusReturns.set(kind, { trigger, id: trigger?.id, data: trigger?.dataset.id, start: trigger?.dataset.start });
}
function returnFocus(kind) {
  const saved = focusReturns.get(kind);
  focusReturns.delete(kind);
  const trigger = saved?.trigger?.isConnected ? saved.trigger
    : saved?.id ? $(saved.id)
    : saved?.data ? [...document.querySelectorAll('[data-id]')].find((el) => el.dataset.id === saved.data && el.dataset.start === saved.start && el.getClientRects().length) : null;
  if (canFocus(trigger)) {
    post({ t: 'focus', target: 'chrome' });
    trigger.focus();
  } else if (pageShows()) post({ t: 'focus', target: 'page' });
  else if (S.surface === 'start') focusStart();
}
// WebKitGTK reports the reverse tab key as Unidentified on X11.
const tabKey = (event) => ['Tab', 'ISO_Left_Tab'].includes(event.key) || event.code === 'Tab' || event.keyCode === 9;
const controlsIn = (root) => [...root.querySelectorAll('button:not(:disabled), input, [tabindex="0"]')].filter((el) => el.tabIndex >= 0 && el.getClientRects().length);

const visit = (id) => S.frame?.visits[id] ?? S.forest?.canopy?.visits?.[id];
const current = () => S.frame?.current ?? null;
/// The files downloaded from a page of the current tree, oldest first.
const filesOf = (id) => S.frame?.files?.[id] ?? [];

// ---------- favicons ----------

function iconSite(url) {
  try { return new URL(url).hostname; } catch { return url; }
}

function hostOf(url) {
  try { return new URL(url).hostname.replace(/^www\./, ''); } catch { return '?'; }
}

function monogramColor(name) {
  let hash = 2166136261;
  for (let i = 0; i < name.length; i++) hash = Math.imul(hash ^ (name.charCodeAt(i) & 255), 16777619) >>> 0;
  return MONOGRAM[hash % MONOGRAM.length];
}

/// A page icon from Rust's cache, over the host's monogram, which shows until (or unless)
/// the icon loads.
function fav(url, opened, size, lazy = false) {
  const host = hostOf(url);
  const color = monogramColor(host);
  const letter = esc((host[0] || '?').toUpperCase());
  const src = `icon?u=${encodeURIComponent(url)}&o=${opened ? 1 : 0}&r=${S.revisions.get(iconSite(url)) ?? 0}`;
  return `<span class="fav" style="width:${size}px;height:${size}px;background:var(--monogram-color, ${color});border-radius:${Math.min(3, size / 4)}px">`
    + `<b aria-hidden="true" style="font-size:${Math.round(size * 0.62)}px">${letter}</b>`
    + `<img${lazy ? ' loading="lazy"' : ''} src="${src}" alt="" onload="this.style.visibility='';this.parentNode.style.background='none';this.previousSibling.style.visibility='hidden'" onerror="this.style.visibility='hidden'"></span>`;
}
const waitState = (v) => v.dot === 'queued' ? (v.loaded ? 'loaded' : 'unloaded') : null;
const visitFav = (v, size) => fav(v.url, waitState(v) !== 'unloaded', size);
/// A page playing sound wears a speaker on its icon wherever the icon is drawn; a muted one wears a crossed speaker.
const playingMark = (on, muted = false, interactive = null) => {
  if (!on && !muted) return '';
  const isMuted = !on && muted;
  const glyph = icon(isMuted ? 'muted' : 'sound');
  if (!interactive) return `<i class="playing-mark${isMuted ? ' muted' : ''}" aria-hidden="true">${glyph}</i>`;
  const attr = interactive.kind === 'tree' ? 'data-mute-tree' : 'data-mute-page';
  const label = isMuted
    ? (interactive.kind === 'tree' ? 'Unmute tree' : 'Unmute page')
    : (interactive.kind === 'tree' ? 'Mute tree' : 'Mute page');
  return `<span class="playing-mark${isMuted ? ' muted' : ''}" ${attr}="${interactive.id}" data-muted="${isMuted}" title="${label}" aria-label="${label}">${glyph}</span>`;
};
const playingFav = (html, on) => on ? `<span class="mk">${html}${playingMark(true)}</span>` : html;
const markedFav = (v, size, live = v.live, files = '', interactiveAudio = null) => {
  return `<span class="mk">${visitFav(v, size)}`
    + (live ? '<i class="live-dot"></i>' : '') + playingMark(v.playing, v.muted, interactiveAudio)
    + (v.dot ? `<i class="pending-dot${v.loaded ? ' loaded' : ''}"></i>` : '') + files + '</span>';
};

// ---------- timers and layers, as the GTK chrome's presentation state machine ----------

const timers = {};
function setLayer(layer) {
  S.layer = layer;
  if (layer !== 'none') strip.dismissPreview();
  syncLayer();
}

let lastLayerReport;
function syncLayer() {
  if (!S.layout) return;
  const preview = tabPreview.reconcile();
  const escape = pageDrag ? 'pageDrag' : S.formReturn ? 'formReturn' : S.keyboard?.editor ? 'shortcuts'
    : S.passwords.open ? 'passwords'
    : S.reader ? 'reader' : S.popover ? 'popover' : S.palette ? 'palette'
    : S.overlay ? 'overlay' : S.permissionPrompt ? 'permissionPrompt'
    : preview ? 'tabPreview' : sessionUi.directoryOpen() ? 'sidebar' : S.surface !== 'reading' && current() ? 'start' : null;
  const toast = $('toast');
  if (!toast.hidden && toast.dataset.waiting && laterVisible(toast.dataset.waiting)) toast.hidden = true;
  const sidebarInteractive = !S.keyboard?.editor && !S.passwords.open && !S.formReturn && !S.reader && !S.overlay && !S.switcher;
  const pageInteractive = !pageDrag && sidebarInteractive && S.surface === 'reading' && !veiled();
  const overviewOpen = S.frame?.pageWindows && S.overlay === 'forest' && S.forest?.view === 'canopy';
  sessionUi.setInteractive(sidebarInteractive || (overviewOpen && !S.popover && !pageDrag), !!S.popover?.anchor.closest('#session-sidebar'));
  let input = { kind: 'window' };
  if (pageInteractive) {
    const rects = [];
    let paintBottom = S.layout.band[3];
    const add = (el, shadow = 0) => {
      const r = el.getBoundingClientRect();
      rects.push([r.x, r.y, r.width, r.height]);
      paintBottom = Math.max(paintBottom, r.bottom + shadow);
    };
    if (!$('page-bars').hidden) add($('page-bars'));
    if (!$('page-picker').hidden) add($('page-picker'));
    if (preview?.geometry) {
      const rect = preview.geometry.bounds;
      rects.push(rect);
      // As far as the card's shadow reaches: 14 px offset plus 36 px blur.
      paintBottom = Math.max(paintBottom, rect[1] + rect[3] + 52);
    }
    if (!$('session-preview').hidden) add($('session-preview'), 30);
    if (!$('popover').hidden) add($('popover'), 30);
    if (!$('permission-prompt').hidden) add($('permission-prompt'), 28);
    if (!toast.hidden) {
      for (const button of toast.querySelectorAll('button')) add(button);
      paintBottom = Math.max(paintBottom, toast.getBoundingClientRect().bottom + 24);
    }
    const card = $('strip-preview');
    if (!card.hidden) paintBottom = Math.max(paintBottom, card.getBoundingClientRect().bottom + 24);
    input = { kind: 'floating', rects, paintBottom };
  }
  const focus = document.activeElement?.closest('#session-sidebar, #session-preview, #tree-column') ? 'column' : 'other';
  const sessionOverflow = $('session-top-overflow');
  if (sessionOverflow) sessionOverflow.setAttribute('aria-expanded', String(S.popover?.kind === 'session-overflow'));
  const report = JSON.stringify({ t: 'layer', layoutId: S.layout.id, input, escape, focus, previewGeometry: preview?.geometry?.serial });
  if (report !== lastLayerReport) {
    lastLayerReport = report;
    window.ipc.postMessage(report);
  }
}

// ---------- theme ----------

function applyTheme() {
  const mode = S.frame?.theme ?? 'dark';
  const system = S.systemDark ?? matchMedia('(prefers-color-scheme: dark)').matches;
  document.documentElement.classList.toggle('dark', mode === 'dark' || (mode === 'system' && system));
}

// ---------- tab row ----------

function patchChildren(container, html) {
  const template = document.createElement('template');
  template.innerHTML = html;
  motion.change(container, () => patchInto(container, template.content));
}
const keyOf = el => el.dataset.key || el.dataset.id;
const allKeyed = el => el.childNodes.length > 0 && [...el.childNodes].every(n => n.nodeType === Node.ELEMENT_NODE ? !!keyOf(n) : !n.textContent.trim());
function patchInto(container, fresh) {
  const previous = [...container.children], used = new Set();
  const kept = new Map(previous.filter(el => keyOf(el)).map(el => [keyOf(el), el]));
  let cursor = container.firstElementChild;
  for (const next of [...fresh.children]) {
    const key = keyOf(next), el = (key && kept.get(key)) || next;
    if (key) kept.delete(key);
    used.add(el);
    if (el !== next) {
      for (const attr of next.attributes) if (el.getAttribute(attr.name) !== attr.value) el.setAttribute(attr.name, attr.value);
      for (const attr of [...el.attributes]) if (!next.hasAttribute(attr.name)) el.removeAttribute(attr.name);
      if (allKeyed(el) && allKeyed(next)) patchInto(el, next);
      else if (el.innerHTML !== next.innerHTML) el.innerHTML = next.innerHTML;
    }
    if (el !== cursor) container.insertBefore(el, cursor);
    cursor = el.nextElementSibling;
  }
  for (const el of previous) if (!used.has(el)) el.remove();
}
function treeAct(tree, act) {
  if (S.overlay === 'forest') { post({t:'forest',do:'act',tree,act}); return; }
  const navigates = act === 'open';
  const lands = ['save','settle','delete'].includes(act) && S.overlay !== 'forest' && S.surface !== 'start';
  if (navigates) uncoverForPage();
  post({t:'tree', tree, act});
  if ((navigates && S.surface === 'reading' && !veiled()) || lands) post({t:'focus', target:'page'});
}
const openTree = (tree) => treeAct(tree, 'open');

const brandHtml = (label = true) => icon('forest') + (label ? '<span class="brand-label">Canopy</span>' : '');
function treeMark(tree, { size = 16, audio = null } = {}) {
  const site = visit(tree.icon);
  if (!site) return '';
  const otherSite = visit(tree.otherSite);
  const tabMuted = !tree.playing && !!tree.muted;
  return `<span class="mk">${visitFav(site, size)}`
    + (otherSite ? `<span class="tab-rest-icon" aria-hidden="true">${visitFav(otherSite, Math.round(size * 0.69))}</span>` : '')
    + `${playingMark(tree.playing, tabMuted, audio)}</span>`;
}
function goBack(shown = S.strip?.steps?.current) {
  if (S.strip?.steps?.previous) intent('back', { shown });
}

function startLabel() {
  return S.startContext?.branchTree ? 'New branch' : S.startContext ? 'Search' : 'New tree';
}

function renderTabs() {
  const start = S.surface === 'start';
  $('new-tree-tab').hidden = !start;
  for (const id of ['nav-back', 'nav-forward', 'search-pill']) $(id).hidden = start;
  $('new-tree-tab').setAttribute('aria-selected', String(start));
  // A new tree that is still loading shows its site on the tab it will replace.
  const opening = S.frame?.newTree?.title;
  $('new-tree-tab').querySelector('.tab-title').textContent = opening ?? startLabel();
  $('new-tree-tab').setAttribute('aria-label', opening ? `${opening}, loading` : startLabel());
  $('new-tree-close').setAttribute('aria-label', `Close ${startLabel().toLowerCase()}`);
  $('new-tree-close').hidden = !current();
  const row = $('tab-row');
  motion.change(row, () => {
    const focusedTab = document.hasFocus() && row.contains(document.activeElement) ? document.activeElement.closest('.tab')?.dataset.id : null;
    const trees = S.frame?.tabs ?? [];
    const kept = new Map([...row.children].map((tab) => [tab.dataset.id, tab]));
    const nodes = trees.map((tree, index) => {
      const active = tree.active && !start;
      const sub = tree.lineKind === 'page' ? tree.line : null;
      const waiting = tree.waiting ?? 0;
      const pages = `${tree.pages} page${tree.pages === 1 ? '' : 's'}`;
      const pending = waiting ? `, ${waiting} waiting` : '';
      const pinned = tree.pinned ? ', pinned' : '';
      const tabMuted = !tree.playing && !!tree.muted;
      const playing = tree.playing ? ', playing sound' : tabMuted ? ', muted' : '';
      const key = S.keyboard?.digitLabels[index];
      const html = `<button class="tab${tree.pinned ? ' pinned' : ''}${tree.playing ? ' playing' : ''}${tabMuted ? ' muted' : ''}" draggable="true" role="tab" tabindex="${active ? 0 : -1}" aria-selected="${active}" data-id="${tree.id}" title="${esc(keyTitle(`${tree.title}${sub ? ` · ${sub}` : ''} · ${pages}${pending}${pinned}${playing}`, key))}" aria-label="${esc(tree.name + playing)}">`
        + treeMark(tree, { size: 16, audio: { kind: 'tree', id: tree.id } })
        + `<span class="tab-title two-line"><span class="tab-name">${esc(tree.title)}</span><span class="tab-sub">${esc(tree.line)}</span></span>`
        + (tree.pinned ? `<span class="tab-pinned-mark" aria-hidden="true">${icon('pinned')}</span>` : '')
        + (waiting ? `<span class="wait-pill" aria-hidden="true">${waiting}</span>` : '')
        + `<span class="tab-settle" data-settle="${tree.id}" title="${esc(active ? shortcutTitle('Put away tree', 'settle-tree') : 'Put away tree')}" aria-hidden="true">${icon('close')}</span>`
        + '</button>';
      const template = document.createElement('template');
      template.innerHTML = html;
      const fresh = template.content.firstChild;
      const tab = kept.get(tree.id) ?? fresh;
      if (tab !== fresh) {
        tab.classList.toggle('pinned', tree.pinned);
        tab.classList.toggle('playing', !!tree.playing);
        tab.classList.toggle('muted', tabMuted);
        tab.setAttribute('aria-selected', String(active));
        tab.setAttribute('aria-label', fresh.getAttribute('aria-label'));
        const settle = tab.querySelector('[data-settle]');
        const freshSettle = fresh.querySelector('[data-settle]');
        settle.title = freshSettle.title;
        freshSettle.replaceWith(settle);
        tab.replaceChildren(...fresh.childNodes);
      }
      setTooltip(tab, active ? fresh.title : null);
      if (!active) tab.querySelector('[data-settle]').removeAttribute('title');
      return tab;
    });
    [...row.children].filter((tab) => !nodes.includes(tab)).forEach((tab) => tab.remove());
    nodes.forEach((tab, index) => { if (row.children[index] !== tab) row.insertBefore(tab, row.children[index] ?? null); });
    if (S.frame?.tabFit) window.canopy.tabsFit(S.frame.tabFit);
    fitTabs();
    if (focusedTab) nodes.find(tab => tab.dataset.id === focusedTab && !tab.hidden)?.focus({preventScroll:true});
    const focused = row.contains(document.activeElement) && !document.activeElement.hidden ? document.activeElement : row.querySelector('[aria-selected="true"]') ?? row.querySelector('.tab:not([hidden])');
    for (const tab of row.children) tab.tabIndex = tab === focused ? 0 : -1;
  });
}

function fitTabs() {
  if (S.layout?.mode === 'left') return;
  const header = $('tabs');
  const fixed = [...header.children].filter((el) => !['tab-row', 'tab-overflow'].includes(el.id) && !el.classList.contains('spacer'))
    .reduce((sum, el) => sum + (el.hidden ? 0 : el.getBoundingClientRect().width + parseFloat(getComputedStyle(el).marginLeft || 0) + parseFloat(getComputedStyle(el).marginRight || 0) + 2), 0);
  post({ t: 'tab-room', room: Math.max(0, header.clientWidth - 14 - fixed - 4) });
}

function tabItem(el) {
  const width = el.style.width;
  const selected = el.getAttribute('aria-selected') === 'true';
  return {
    key: el.dataset.id, selected, hidden: el.hidden, width, unfitted: !width,
    signature: JSON.stringify([el.className, width, el.hidden, selected]),
  };
}

// ---------- strip ----------

const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
// WebKit can leave CSS media styles stale after a desktop preference change.
const applyMotionPreference = () => document.documentElement.classList.toggle('reduced-motion', reducedMotion.matches);
reducedMotion.addEventListener('change', applyMotionPreference);
applyMotionPreference();

const motion = CanopyMotion.mount({
  reduced: reducedMotion, dragging: () => !!nativeDrag, patch: patchInto,
  modal: () => S.layer !== 'none' || !!(S.formReturn || S.keyboard?.editor || S.reader || S.switcher),
  viewport: () => [innerWidth, S.layout?.column.rect ? innerHeight : Math.min(innerHeight, S.layout?.band[3] ?? 0)],
});
const bandBox = () => ({ w: S.layout?.window[2] ?? 0, h: 0 });
const hasDot = face => face.state === 'queued' || face.state === 'kept';
motion.lane($('strip-track'), {
  name: 'strip', axis: 'x', swap: 'slide', reorder: 'reappear', box: bandBox, item: CanopyStrip.item,
  transitions: '.strip-keep, .strip-tab',
  dots: () => new Set(Object.entries(S.strip?.pages ?? {}).filter(([, face]) => hasDot(face)).map(([id]) => id)),
});
motion.lane($('column-rows'), {
  name: 'rows', axis: 'y', swap: 'rise', travel: 'highlight', item: CanopyColumnRows.item,
  box: () => ({ w: S.layout?.column.rect?.[2] ?? 0, h: S.layout?.column.rect?.[3] ?? 0 }),
  dots: () => new Set((S.frame?.column?.nodes ?? []).filter(node => hasDot(node.face)).map(node => node.id)),
});
motion.lane($('tab-row'), {
  name: 'tabs', axis: 'x', reorder: 'slide', travel: 'mark', box: bandBox, item: tabItem,
  geometryChanged: CanopyMotionPlan.tabGeometryChanged, placeholder: $('new-tree-tab'),
});

function playEntrance(el, name) {
  if (!el || reducedMotion.matches) return;
  el.classList.remove(name);
  void el.offsetWidth; // Restart even when moving directly between adjacent groups.
  el.classList.add(name);
}

function activate(id, options) {
  uncover();
  if (id === current()) post({ t: 'focus', target: 'page' });
  else intent('restore', { id }, options);
}

const strip = CanopyStrip.mount($('strip-track'), $('strip-preview'), {
  esc, icon, patchChildren, intent, activate, syncLayer,
  focusPage: () => post({ t: 'focus', target: 'page' }),
  pageIcon: (page, id) => markedFav({ ...page, dot: page.state === 'read' ? null : page.state }, 16, false, '', id ? { kind: 'page', id } : null),
  // Arming ignores a tab card: it starts leaving on this same move and is gone before the strip card's delay ends.
  canPreview: (arming = false) => !nativeDrag && (arming || !tabPreview.busy()) && S.layer === 'none' && pageShows(),
  requestPreview: (id, seq) => post({ t: 'preview', id, seq }),
});

const rowView = CanopyColumnRows.mount({ esc, icon,
  pageIcon(face, foldDot) {
    const dot = face.state === 'queued' || face.state === 'kept' ? face.state : null;
    const files = face.files === 'none' ? '' : `<i class="column-file-mark ${face.files}" aria-hidden="true">${icon('file')}</i>`;
    return markedFav({ ...face, dot }, 16, face.live, files + foldDot);
  },
});
const presentColumn = motion.panel($('tree-column'), $('column-rows'));
let cancelRailDwell;
const column = CanopyColumn.mount($('tree-column'), {
  icon, rowView, patchChildren,
  intent(kind, extra) {
    if (kind !== 'rail-presence') return intent(kind, extra);
    cancelRailDwell?.();
    if (extra.inside) cancelRailDwell = motion.later('dwell', () => intent(kind, extra));
    else {
      cancelRailDwell = null;
      intent(kind, extra);
    }
  },
  activate(id, options) {
    if (id !== current() || !options.keepFocus) activate(id, options);
  },
});

const sessionUi = CanopySession.mount($('session-sidebar'), $('session-top-row'), {
  esc, icon, fav, playingMark, patchChildren,
  trees: () => S.frame?.tabs ?? [],
  post, visit, syncLayer, openPalette, startLabel,
  brandHtml,
  goBack,
  intent(kind, extra) {
    if (kind !== 'rail-presence') return intent(kind, extra);
    cancelRailDwell?.();
    if (extra.inside) cancelRailDwell = motion.later('dwell', () => intent(kind, extra));
    else {
      cancelRailDwell = null;
      intent(kind, extra);
    }
  },
  activate(id, options) {
    if (id !== current() || !options?.keepFocus) activate(id, options);
  },
  treeAct,
  openTreeMenu(anchor, id) {
    openPopover('tree', anchor, { source: 'tab', id });
    post({ t: 'focus', target: 'chrome' });
    $('popover').querySelector('button')?.focus();
  },
  openArchive(tree) {
    closePopover(false);
    intent('open-archive', { tree });
  },
  openOverflow(anchor) {
    if (S.popover?.kind === 'session-overflow') closePopover();
    else openPopover('session-overflow', anchor, {});
  },
  isOverflowOpen: () => S.popover?.kind === 'session-overflow',
  closePopover,
  newTree: () => window.canopy.newTree(),
  toggleForest: view => window.canopy.toggleForest(view),
  shortcutTitle,
  reducedMotion,
  visit,
  surface: () => S.surface,
});

const tabPreview = CanopyTabPreview.mount($('tab-row'), $('tab-preview'), $('tab-preview-status'), {
  esc, fav, rowView, patchChildren, syncLayer,
  layout: () => S.layout,
  eligible: tab => !nativeDrag && !S.layout?.fullscreen && tab.getAttribute('aria-selected') !== 'true'
    && !S.formReturn && !S.keyboard?.editor && !S.reader && !S.palette && !S.popover && !S.overlay && !S.switcher,
  shortcut: tab => S.keyboard?.digitLabels[[...$('tab-row').children].indexOf(tab)],
  dismissStrip: () => strip.dismissPreview(),
  watch: (ticket, tree) => post({ t: 'watch-tab-preview', ticket, tree }),
  openRow: (tree, page) => { uncoverForPage(); intent('restore-tab-row', { tree, page }); },
  openTree: tree => openTree(tree),
  applyPicture: callback => rebuild('tabPreviewPicture', callback, []),
});

$('pane-switch').innerHTML = icon('panes');
$('pane-single').innerHTML = icon('close');
$('pane-switch').onclick = () => {
  const pair = S.frame?.panes;
  if (pair) activate(pair.left === current() ? pair.right : pair.left);
};
$('pane-window').onclick = () => intent(S.frame.panes?.detached ? 'dock-pane' : 'pop-out');
$('pane-single').onclick = () => intent('single-pane');

function renderPaneControls() {
  const pair = S.surface === 'reading' && S.frame?.panes;
  for (const id of ['pane-switch', 'pane-window', 'pane-single']) $(id).hidden = !pair;
  if (!pair) return;
  const right = pair.right === current();
  const other = visit(right ? pair.left : pair.right);
  const target = $('pane-switch');
  target.classList.toggle('right', right);
  const label = 'Switch to ' + (other?.label ?? 'other page');
  target.setAttribute('aria-label', label);
  setTooltip(target, label);
  const move = $('pane-window');
  const action = pair.detached ? 'Dock page' : 'Pop out right page';
  move.innerHTML = icon(pair.detached ? 'dock' : 'popOut');
  move.setAttribute('aria-label', action);
  setTooltip(move, action);
}

function renderTopControls() {
  renderPaneControls();
  renderPageWindows();
  const mode = S.layout?.mode ?? S.frame?.chromeMode ?? 'left';
  const col = S.layout?.column;
  const colToggle = $('column-toggle');
  const showColToggle = mode === 'left' && !S.layout?.fullscreen && !!col && ['hidden', 'hiddenOverlay'].includes(col.placement);
  const colToggleChanged = colToggle.hidden === showColToggle;
  colToggle.hidden = !showColToggle;
  if (showColToggle) {
    const openOverlay = col.placement === 'hiddenOverlay';
    const label = openOverlay ? 'Hide sidebar' : 'Show sidebar';
    colToggle.setAttribute('aria-expanded', String(openOverlay));
    colToggle.setAttribute('aria-label', label);
    setTooltip(colToggle, label);
  }

  const steps = S.strip?.steps;
  const reading = S.surface === 'reading';
  const backBtn = $('nav-back');
  const backTitle = steps?.previous && (steps.previousTitle ?? S.strip.pages[steps.previous]?.title);
  backBtn.disabled = !reading || !steps?.previous;
  setTooltip(backBtn, shortcutTitle(backTitle ? `Back to ${backTitle}` : 'Back', 'back'));

  const forwardBtn = $('nav-forward');
  const forwardTitle = steps?.next && S.strip.pages[steps.next.id]?.title;
  forwardBtn.disabled = !reading || !steps?.next;
  setTooltip(forwardBtn, shortcutTitle(forwardTitle ? `Forward to ${forwardTitle}` : 'Forward', 'forward'));

  const pill = $('search-pill');
  const pillSpan = pill.querySelector('span');
  const curVisit = reading && current() ? visit(current()) : null;
  if (curVisit) {
    const page = visit(S.frame.panes?.left) ?? curVisit;
    const host = hostOf(page.url);
    const address = !S.frame.pageWindows ? (host && host !== '?' ? `${host} · ${page.label}` : page.label)
      : page.label && page.label !== page.url ? `${page.url} · ${page.label}` : page.url;
    pillSpan.textContent = !$('page-bars').hidden || S.frame.unpaired === 'window' ? 'Search or go…' : address;
    setTooltip(pill, shortcutTitle(`${page.label}\n${page.url}`, 'search'));
  } else {
    pillSpan.textContent = 'Search or go…';
    setTooltip(pill, shortcutTitle('Search your forest or go to an address', 'search'));
  }

  const memory = $('memory-dot');
  if (memory) {
    memory.classList.toggle('on', !!S.frame?.captureEnabled);
    memory.setAttribute('aria-expanded', String(S.popover?.anchor === memory));
    setTooltip(memory, S.frame?.captureEnabled ? 'Saved text · saving pages as you read' : 'Saved text · not saving');
  }

  const blocking = $('blocking-chip');
  const site = pageShows() ? S.frame?.blocking?.site : null;
  const blockingChanged = blocking.hidden === !!site;
  blocking.hidden = !site;
  if (site) {
    blocking.setAttribute('aria-pressed', String(!!site.on));
    const label = site.on ? `Blocking ads and trackers on ${site.detail}` : `Blocking paused on ${site.detail}`;
    blocking.setAttribute('aria-label', label);
    setTooltip(blocking, label);
  }

  if (colToggleChanged || blockingChanged) fitTabs();
}

function applyStrip(value) {
  S.strip = value;
  if (S.frame) S.frame.strip = value;
  renderTopControls();
  const liveAnchor = S.popover?.parent?.anchor ?? S.popover?.anchor;
  if (liveAnchor && !liveAnchor.isConnected) closePopover(false);
  $('pins').toggleAttribute('data-compact', value.fit.compactPins);
  renderPlayingPin();
  renderMailPin();
  syncLayer();
}

function currentLoading() {
  if (S.surface === 'start') return !!S.frame?.newTree && S.loading?.page == null && S.loading?.state === 'busy';
  return S.loading?.page === S.strip?.steps?.current && S.loading?.state === 'busy';
}

function paintLoading() {
  const bar = $('load-progress');
  const busy = currentLoading();
  bar.hidden = !busy;
  const progress = busy ? S.loading.progress : null;
  bar.classList.toggle('waiting', busy && progress == null);
  bar.firstElementChild.style.width = `${progress == null ? 20 : Math.max(2, progress)}%`;
  if (progress == null) bar.removeAttribute('aria-valuenow');
  else bar.setAttribute('aria-valuenow', progress);
}

function renderMailPin() {
  const pin = S.frame?.mail?.pin;
  $('mail-pin').hidden = S.strip?.pins.unreadMail == null;
  if (!pin) return;
  $('mail-pin').style.setProperty('--digits', String(S.strip.pins.unreadMail).length);
  $('mail-pin').innerHTML = icon('mail') + (pin.count ? `<span class="count">${esc(pin.count)}</span>` : '');
  $('mail-pin').setAttribute('aria-label', pin.name);
  $('mail-pin').toggleAttribute('data-stale', pin.stale);
  setTooltip($('mail-pin'), pin.name);
}

/// Pages playing sound away from the screen stay one click away, whatever tree is shown.
function renderPlayingPin() {
  const ids = S.strip?.pins.playing ?? [];
  const first = visit(ids[0]);
  const pin = $('playing-pin');
  pin.hidden = !first;
  pin.style.setProperty('--digits', String(ids.length).length);
  pin.dataset.go = first?.id ?? '';
  pin.innerHTML = first ? visitFav(first, 16) + icon('sound') + (ids.length > 1 ? `<span class="count">${ids.length}</span>` : '') : '';
  const names = ids.map((id) => visit(id)?.label).filter(Boolean);
  const label = first ? `Playing sound: ${names.join(', ')}` : 'Nothing playing';
  pin.setAttribute('aria-label', first ? `${label}. Go to ${first.label}` : label);
  setTooltip(pin, first ? `${label} · a click goes to ${first.label}` : '');
}

// ---------- held page filmstrip ----------

function switcherBox(el, box) {
  el.hidden = !box;
  if (!box) return;
  [el.style.left, el.style.top, el.style.width, el.style.height] = box.map(n => `${n}px`);
}

function layoutSwitcher(layout) {
  const deck = $('switcher');
  for (const [name, box] of Object.entries({
    backdrop: layout.backdrop, stage: layout.stage, caption: layout.caption, row: layout.row,
    run: layout.run, more: layout.more, keys: layout.footer,
  })) switcherBox($(`switcher-${name}`), box);
  deck.style.setProperty('--picture-height', `${layout.picture_height}px`);
  for (const [id, { el }] of S.switcher.rows) switcherBox(el, layout.cards[id]);
  switcherBox(S.switcher.divider, layout.divider);
  scrollSwitcherSelection();
}

function switcherCard(v) {
  return `<div class="switcher-fallback">${visitFav(v, 20)}<b>${esc(v.label)}</b><span>${esc(v.pictureStatus)}</span></div>`;
}

function showSwitcher(data) {
  rememberFocus('switcher');
  closeReader(false);
  closePalette(false);
  closePopover(false);
  strip.dismissPreview();
  const run = $('switcher-run');
  const divider = document.createElement('div');
  divider.className = 'switcher-divider';
  divider.setAttribute('aria-hidden', 'true');
  run.append(divider);
  const rows = new Map();
  for (const v of data.rows) {
    const el = document.createElement('div');
    el.id = `switcher-choice-${v.id}`;
    el.className = 'switcher-option';
    el.dataset.id = v.id;
    el.dataset.kind = v.kind;
    el.setAttribute('role', 'option');
    el.setAttribute('aria-label', v.name);
    el.title = v.kind === 'here' ? `${v.label} · You are here` : v.label;
    el.innerHTML = `<div class="switcher-picture">${switcherCard(v)}</div>
      <div class="switcher-label">${markedFav(v, 14, false)}<span>${esc(v.kind === 'here' ? 'You are here' : v.shortName)}</span></div>`;
    run.append(el);
    rows.set(v.id, { el, v });
  }
  S.switcher = { opening: data.opening, rows, divider, selected: data.selected };
  $('switcher').hidden = false;
  $('switcher-row').scrollLeft = 0;
  $('switcher-more').textContent = `${data.moreWaiting} more waiting`;
  for (const el of document.querySelectorAll('[data-switcher-key]')) {
    el.textContent = data.keys[el.dataset.switcherKey] ?? '';
    el.hidden = !el.textContent;
  }
  layoutSwitcher(data.layout);
  selectSwitcher(data.selected);
  syncLayer();
  $('switcher-row').focus({ preventScroll: true });
  const opening = S.switcher;
  requestAnimationFrame(() => {
    if (S.switcher !== opening) return;
    if (data.timing) opening.revealed = performance.now();
    post({ t: 'switcher', opening: opening.opening, action: 'painted' });
  });
}

function scrollSwitcherSelection() {
  const selected = S.switcher.rows.get(S.switcher.selected)?.el;
  if (!selected) return;
  const row = $('switcher-row');
  const bounds = row.getBoundingClientRect();
  const card = selected.getBoundingClientRect();
  if (card.left - 6 < bounds.left) row.scrollLeft += card.left - 6 - bounds.left;
  else if (card.right + 6 > bounds.right) row.scrollLeft += card.right + 6 - bounds.right;
}

function patchSwitcher(data) {
  const sw = S.switcher;
  if (sw?.opening !== data.opening) return;
  const kept = new Set(data.rows.map(v => v.id));
  for (const [id, row] of sw.rows) {
    if (kept.has(id)) continue;
    row.images?.forEach(img => img.removeAttribute('src'));
    row.el.remove();
    sw.rows.delete(id);
  }
  for (const v of data.rows) {
    const row = sw.rows.get(v.id);
    if (!row || row.v.name === v.name && row.v.shortName === v.shortName && row.v.caption === v.caption) continue;
    row.v = { ...v, pictureStatus: row.v.pictureStatus };
    row.el.setAttribute('aria-label', v.name);
    row.el.title = v.kind === 'here' ? `${v.label} · You are here` : v.label;
    row.el.lastElementChild.innerHTML = `${markedFav(v, 14, false)}<span>${esc(v.kind === 'here' ? 'You are here' : v.shortName)}</span>`;
  }
  $('switcher-more').textContent = `${data.moreWaiting} more waiting`;
  selectSwitcher(sw.rows.has(sw.selected) ? sw.selected : data.selected);
  layoutSwitcher(data.layout);
}

function selectSwitcher(id) {
  const sw = S.switcher;
  const chosen = sw.rows.get(id);
  if (!chosen) return;
  sw.selected = id;
  const { el, v } = chosen;
  for (const row of sw.rows.values()) row.el.setAttribute('aria-selected', String(row === chosen));
  $('switcher-row').setAttribute('aria-activedescendant', el.id);
  paintSwitcherStage(chosen);
  $('switcher-caption').title = `${v.label} · ${v.site} · ${v.caption}`;
  $('switcher-caption').innerHTML = `<div>${markedFav(v, 16, false)}<b>${esc(v.label)}</b><span>${esc(v.site)} · ${esc(v.caption)}</span></div>`;
  scrollSwitcherSelection();
}

function paintSwitcherStage(row) {
  const stage = $('switcher-stage');
  if (row.large) stage.replaceChildren(row.large);
  else stage.innerHTML = switcherCard(row.v);
}

async function fillSwitcherPicture({ id, large, thumb }) {
  const sw = S.switcher;
  const row = sw.rows.get(id);
  if (!row) return;
  try {
    if (!thumb) throw new Error('Snapshot unavailable');
    row.images = [thumb, large].filter(Boolean).map(url => {
      const image = new Image();
      image.alt = '';
      image.src = url;
      return image;
    });
    await Promise.all(row.images.map(img => img.decode()));
    const [tile, stage] = row.images;
    if (S.switcher !== sw || !sw.rows.has(id)) return;
    row.large = stage;
    row.el.firstElementChild.replaceChildren(tile);
    if (sw.selected === id) paintSwitcherStage(row);
    row.el.dataset.picture = 'ready';
    if (sw.revealed !== undefined && [...sw.rows.values()].every(({ el }) => el.dataset.picture === 'ready')) {
      requestAnimationFrame(() => {
        if (S.switcher === sw) sw.picturesPainted = performance.now() - sw.revealed;
      });
    }
  } catch {
    if (S.switcher !== sw || !sw.rows.has(id)) return;
    row.v.pictureStatus = 'Preview unavailable';
    row.el.firstElementChild.innerHTML = switcherCard(row.v);
    if (sw.selected === id) paintSwitcherStage(row);
  }
}

function closeSwitcher(restoreFocus) {
  for (const row of S.switcher.rows.values()) row.images?.forEach(img => img.removeAttribute('src'));
  S.switcher = null;
  $('switcher').hidden = true;
  $('switcher-run').replaceChildren();
  $('switcher-stage').replaceChildren();
  $('switcher-caption').replaceChildren();
  $('switcher-row').removeAttribute('aria-activedescendant');
  syncLayer();
  if (restoreFocus) returnFocus('switcher');
  else focusReturns.delete('switcher');
}

function switcherPointer(action, id) {
  if (id && S.switcher) post({ t: 'switcher', opening: S.switcher.opening, action, id });
}

let switcherPointerPosition;
document.addEventListener('pointermove', (event) => {
  const p = `${event.screenX},${event.screenY}`;
  if (p === switcherPointerPosition) return;
  switcherPointerPosition = p;
  if (!event.buttons) switcherPointer('hover', event.target.closest('.switcher-option')?.dataset.id);
}, true);
$('switcher-row').addEventListener('click', event => {
  switcherPointer('open', event.target.closest('.switcher-option')?.dataset.id);
});
$('switcher-stage').addEventListener('click', () => switcherPointer('open', S.switcher?.selected));

$('playing-pin').addEventListener('click', () => { const id = $('playing-pin').dataset.go; if (id) activate(id); });

// ---------- popovers: Saved text menu, trees that do not fit, a tree's name ----------

function setTooltip(anchor, title) {
  if (S.popover?.anchor === anchor) {
    S.popover.title = title;
    anchor.removeAttribute('title');
  } else if (title == null) anchor.removeAttribute('title');
  else anchor.title = title;
}

/// Opens a menu under `anchor`, or under `below` when the anchor sits on top of something
/// the menu should not cover.
function openPopover(kind, anchor, data, below = anchor) {
  const popover = $('popover');
  const parent = anchor.closest('#popover') ? S.popover : null;
  rememberFocus('popover', anchor);
  S.popover = { kind, anchor, data, parent };
  anchor.setAttribute('aria-expanded', 'true');
  setTooltip(anchor, anchor.getAttribute('title'));
  renderPopover();
  popover.hidden = false;
  positionPopover(anchor, below);
  post({ t: 'focus', target: 'chrome' });
  controlsIn(popover)[0]?.focus();
  if (S.layer !== 'palette') setLayer('menu');
  syncLayer();
}

function positionPopover(anchor, below) {
  const popover = $('popover');
  const posAnchor = anchor.isConnected ? anchor : below;
  const a = posAnchor.getBoundingClientRect();
  const b = below.getBoundingClientRect();
  const width = popover.offsetWidth;
  popover.style.left = `${clamp(a.left, 8, window.innerWidth - width - 8)}px`;
  const windowHeight = S.windowHeight ?? window.innerHeight;
  const belowRoom = windowHeight - b.bottom - 14;
  if (S.popover?.kind === 'bookmark-editor') {
    // Keep Save in reach when the card sits halfway down a short window.
    popover.style.maxHeight = `${windowHeight - 16}px`;
    const height = popover.offsetHeight;
    const top = height > belowRoom && height <= a.top - 14 ? a.top - height - 6 : b.bottom + 6;
    popover.style.top = `${clamp(top, 8, windowHeight - height - 8)}px`;
    return;
  }
  const above = belowRoom < 200 && a.top > belowRoom;
  popover.style.maxHeight = `${Math.max(40, above ? a.top - 20 : belowRoom - 14)}px`;
  popover.style.top = `${above ? Math.max(8, a.top - popover.offsetHeight - 6) : b.bottom + 6}px`;
}

function keepPopoverInside() {
  const popover = $('popover');
  if (!S.popover || popover.hidden) return;
  const anchor = S.popover.anchor.isConnected ? S.popover.anchor : S.popover.parent?.anchor ?? S.popover.anchor;
  const left = anchor.getBoundingClientRect().left;
  popover.style.left = `${clamp(left, 8, window.innerWidth - popover.offsetWidth - 8)}px`;
}

function closePopover(restoreFocus = true) {
  if (!S.popover) return;
  const { kind, anchor, title, parent } = S.popover;
  if (kind === 'sync') resetSyncPopoverState();
  if (kind === 'clear-data') S.clearData = null;
  if (kind === 'search-engine') S.searchEngineForm = null;
  anchor.setAttribute('aria-expanded', 'false');
  S.popover = null;
  setTooltip(anchor, title);
  $('popover').hidden = true;
  if (S.layer === 'menu') setLayer(restingLayer());
  if (restoreFocus && parent) {
    openPopover(parent.kind, parent.anchor, parent.data);
    const row = anchor.id ? $(anchor.id) : [...$('popover').querySelectorAll('[data-id]')].find((el) => el.dataset.id === anchor.dataset.id && el.dataset.start === anchor.dataset.start);
    row?.focus();
  } else if (restoreFocus) returnFocus('popover');
  syncLayer();
}

// ---------- saved logins for the page's sign-in fields ----------

const loginNames = () => S.logins?.names ?? [];
const loginLabel = (name) => name || 'No user name';

/// The key button in the tab row. A login waiting to be saved comes before the logins that
/// could be filled: it is the one that needs an answer.
function renderLoginChip() {
  const chip = $('login-chip');
  const names = loginNames();
  chip.hidden = !S.save && !names.length && !S.locked;
  chip.dataset.offer = String(!!S.save);
  if (S.save) {
    chip.innerHTML = `${icon('key')}<span>${esc(saveAction(S.save))}?</span>`;
    setTooltip(chip, `${S.save.update ? 'Update the saved password' : 'Save the login'} for ${loginLabel(S.save.username)} on ${S.save.site} in ${S.save.keeper}`);
  } else if (S.locked && !names.length) {
    chip.innerHTML = `${icon('key')}<span>${esc(`Unlock ${S.locked}`)}</span>`;
    setTooltip(chip, shortcutTitle(`Unlock ${S.locked} to fill a saved login`, 'fill-login'));
  } else if (names.length) {
    const one = names.length === 1;
    chip.innerHTML = `${icon('key')}<span>${esc(one ? loginLabel(names[0]) : `${names.length} logins`)}</span>`;
    setTooltip(chip, shortcutTitle(one ? `Fill the saved login for ${loginLabel(names[0])}` : 'Choose a saved login to fill', 'fill-login'));
  }
  if (S.popover?.kind === 'save-login' && !S.save) closePopover(false);
  if (S.popover?.kind === 'logins') {
    if (names.length > 1 && !S.save) refreshPopover();
    else closePopover(false);
  }
  fitTabs();
}

const saveAction = (offer) => `${offer.update ? 'Update in' : 'Save to'} ${offer.keeper}`;

function answerSave(answer) {
  const offer = S.save?.offer;
  closePopover(false);
  if (offer != null) intent('save-login', { offer, answer });
}

/// One saved login is filled at once; several open the list under the chip.
function fillLogin() {
  const names = loginNames();
  if (!names.length && S.locked) { intent('unlock-logins'); return; }
  if (!names.length) { canopy.toast('info', 'No saved login for this page'); return; }
  if (names.length === 1) { pickLogin(0); return; }
  if (S.popover?.kind === 'logins') { closePopover(); return; }
  openPopover('logins', $('login-chip'));
  post({ t: 'focus', target: 'chrome' });
  $('popover').querySelector('[data-login]')?.focus();
}

function pickLogin(index) {
  intent('fill-login', { offer: S.logins.offer, index });
}

function visitRow(v) {
  const detail = v.dot === 'queued' ? 'waiting' : v.site.split(' · ').slice(1).join(' · ');
  return `<button class="menu-row" data-id="${v.id}">${visitFav(v, 16)}<span class="grow">${esc(v.label)}</span><span class="menu-detail">${esc(detail)}</span></button>`;
}

function visibleMailAccounts(mail) {
  if (!mail.tabs?.some((tab) => tab.key === S.mailTab)) S.mailTab = 'all';
  return mail.accounts.filter((account) => S.mailTab === 'all' || account.key === S.mailTab);
}

const MAIL_HUES = ['#3b7ad6', '#d9962e', '#d1547a', '#49a888', '#8f6ed0'];

function mailAccountDot(account) {
  return account?.hue === undefined ? ''
    : `<span class="mail-account-dot" style="background:${MAIL_HUES[account.hue % MAIL_HUES.length]}" title="${esc(account.address ?? account.name)}" aria-hidden="true"></span>`;
}

function mailTile(row) {
  const { shape, icon } = row.tile;
  const letter = esc((Array.from(row.from)[0] || '?').toUpperCase());
  const image = icon
    ? `<img src="icon?sender=1&u=${encodeURIComponent(icon)}&s=${encodeURIComponent(row.source)}&r=${S.mailIconRevision}" alt="" onload="this.parentElement.classList.add('has-icon')" onerror="this.parentElement.classList.remove('has-icon')">` : '';
  const dot = row.fresh ? '<i class="mail-new"></i>' : '';
  return `<span class="mail-tile ${shape}" style="--sender-color:${monogramColor(row.from)}" aria-hidden="true"><b>${letter}</b>${image}${dot}</span>`;
}

function mailMark(row) {
  return row.canMarkRead && row.markName ? `<button class="icon-button mail-mark" data-source="${esc(row.source)}" data-account="${esc(row.account)}" data-id="${esc(row.id)}" title="Mark read" aria-label="${esc(row.markName)}">${icon('read')}</button>` : '';
}

function mailNote(row) {
  return row.unmarked ? `<span class="mail-unmarked">${esc(row.unmarked)}</span>` : '';
}

function mailRow(row, accountDot, when) {
  const tag = row.canOpen ? 'button' : 'div';
  const cls = row.canOpen ? 'mail-row' : 'mail-row mail-row-static';
  const roleAttr = row.canOpen ? '' : ' role="listitem"';
  return `<div class="mail-item${row.fresh ? ' fresh' : ''}"><${tag} class="${cls}"${roleAttr} data-source="${esc(row.source)}" data-account="${esc(row.account)}" data-id="${esc(row.id)}" data-sender="${esc(row.sender)}" aria-label="${esc(row.name)}">`
    + mailTile(row) + '<span class="mail-body">'
    + `<span class="mail-line"><span class="mail-from">${esc(row.from)}</span><span class="mail-when">${esc(when)}</span></span>`
    + `<span class="mail-line mail-preview"><span class="mail-subject">${esc(row.subject)}</span><span class="mail-snippet">${esc(row.snippet)}</span>${accountDot}</span>`
    + mailNote(row)
    + `</span></${tag}>` + mailMark(row) + '</div>';
}

function mailTimeline(rows, rowDot) {
  let previousDay;
  return rows.map((row) => {
    const heading = previousDay === row.day ? '' : `<div class="mail-day" role="heading" aria-level="2">${esc(row.day)}</div>`;
    previousDay = row.day;
    return heading + mailRow(row, rowDot(row), row.when);
  }).join('');
}

function mailChild(row, accountDot, showFrom) {
  const tag = row.canOpen ? 'button' : 'div';
  const cls = row.canOpen ? 'mail-row' : 'mail-row mail-row-static';
  const roleAttr = row.canOpen ? '' : ' role="listitem"';
  return `<div class="mail-item mail-kid${row.fresh ? ' fresh' : ''}"><${tag} class="${cls}"${roleAttr} data-source="${esc(row.source)}" data-account="${esc(row.account)}" data-id="${esc(row.id)}" data-sender="${esc(row.sender)}" aria-label="${esc(row.name)}">`
    + '<span class="mail-body"><span class="mail-line mail-preview">'
    + (row.fresh ? '<i class="mail-child-new" aria-hidden="true"></i>' : '')
    + (showFrom ? `<span class="mail-from">${esc(row.from)}</span>` : '')
    + `<span class="mail-subject">${esc(row.subject)}</span><span class="mail-snippet">${esc(row.snippet)}</span>${accountDot}<span class="mail-when">${esc(row.ago)}</span></span>`
    + mailNote(row) + `</span></${tag}>` + mailMark(row) + '</div>';
}

function mailSenders(rows, rowDot) {
  const groups = new Map();
  for (const row of rows) {
    if (!groups.has(row.sender)) groups.set(row.sender, []);
    groups.get(row.sender).push(row);
  }
  return [...groups].map(([sender, group]) => {
    const newest = group[0];
    if (group.length === 1) return mailRow(newest, rowDot(newest), newest.ago);

    const open = S.openMailSenders.has(sender);
    const newCount = group.filter((row) => row.fresh).length;
    const namesDiffer = group.some((row) => row.from !== newest.from);
    const from = namesDiffer ? newest.senderSite ?? newest.from : newest.from;
    const summary = `${newCount ? `${newCount} new, ` : ''}${group.length} unread`;
    const more = `and ${group.length - 1} more`;
    const name = [from, open ? summary : `${newest.subject}, ${more}`, newest.ago].filter(Boolean).join(', ');

    return `<div class="mail-item${newCount ? ' fresh' : ''}"><button class="mail-group-head" data-sender="${esc(sender)}" aria-expanded="${open}" aria-label="${esc(name)}">`
      + mailTile({ ...newest, from, fresh: newCount > 0 })
      + `<span class="mail-body"><span class="mail-line"><span class="mail-from">${esc(from)}</span><span class="count mail-fold">${group.length}${icon('chevron')}</span><span class="mail-when">${esc(newest.ago)}</span></span>`
      + `<span class="mail-line mail-preview"><span class="mail-subject">${esc(open ? summary : newest.subject)}</span>`
      + (open ? '' : `<span class="mail-snippet">${more}</span>`)
      + '</span></span></button></div>'
      + (open ? '<div class="mail-kids">' + group.map((row) => mailChild(row, rowDot(row), namesDiffer)).join('') + '</div>' : '');
  }).join('');
}

// A refresh rebuilds an open popover's rows. The row that had the keyboard keeps it.
function refreshPopover() {
  if (!S.popover) return;
  if (S.popover.form) return;
  const popover = $('popover');
  if (S.popover.kind === 'mail') {
    const active = document.activeElement;
    const source = active?.dataset.source;
    const address = active?.dataset.account;
    const id = active?.dataset.id;
    const key = active?.dataset.key;
    const sender = active?.dataset.sender ?? active?.closest('.mail-kid')?.querySelector('.mail-row')?.dataset.sender;
    const role = ['mail-tab', 'mail-row', 'mail-mark', 'mail-inbox', 'mail-group-head', 'mail-group-toggle', 'mail-unlock']
      .find((c) => active?.classList.contains(c));
    const ids = address ? [...popover.querySelectorAll('button.mail-row')]
      .filter((row) => row.dataset.source === source && row.dataset.account === address)
      .map((row) => row.dataset.id) : [];
    const index = ids.indexOf(id);
    const near = index < 0 ? [] : [...ids.slice(index + 1), ...ids.slice(0, index).reverse()];
    const hadFocus = popover.contains(active);
    const scrollTop = popover.scrollTop;
    renderPopover();
    if (!S.popover) return;
    keepPopoverInside();
    popover.scrollTop = scrollTop;
    if (hadFocus) {
      const selector = role === 'mail-row' ? 'button.mail-row' : `.${role}`;
      const controls = role ? [...popover.querySelectorAll(selector)] : [];
      const sameAccount = (el) => el.dataset.source === source && el.dataset.account === address;
      const sameMessage = (wanted) => controls.find((el) => sameAccount(el) && el.dataset.id === wanted);
      let row = role === 'mail-row' || role === 'mail-mark' ? sameMessage(id)
        : controls.find((el) => role === 'mail-tab' ? el.dataset.key === key
          : role === 'mail-group-head' ? el.dataset.sender === sender
            : role === 'mail-unlock' ? el.dataset.source === source : sameAccount(el));
      row ||= near.map(sameMessage).find(Boolean);
      if (!row && sender !== undefined && S.frame.mail.grouping === 'sender') {
        const related = [...popover.querySelectorAll('.mail-group-head, button.mail-row')];
        row = related.find((el) => el.dataset.sender === sender);
      }
      (row || (role === 'mail-tab' && popover.querySelector('.mail-tab[aria-selected="true"]')) || popover).focus({ preventScroll: true });
      row?.scrollIntoView({ block: 'nearest' });
    }
    syncLayer();
    return;
  }
  if (['sync', 'search-engine', 'mail-settings'].includes(S.popover.kind)) {
    const active = document.activeElement;
    const activeId = active && popover.contains(active) ? active.id : null;
    const selStart = active && 'selectionStart' in active ? active.selectionStart : null;
    const selEnd = active && 'selectionEnd' in active ? active.selectionEnd : null;
    renderPopover();
    if (!S.popover) return;
    keepPopoverInside();
    if (activeId) {
      const next = $(activeId);
      if (next) {
        next.focus({ preventScroll: true });
        if (selStart !== null && 'setSelectionRange' in next) {
          try { next.setSelectionRange(selStart, selEnd ?? selStart); } catch {}
        }
      }
    }
    syncLayer();
    return;
  }
  const index = [...popover.querySelectorAll('button')].indexOf(document.activeElement);
  renderPopover();
  if (index >= 0 && S.popover) popover.querySelectorAll('button')[index]?.focus();
}

function renderPopover() {
  const popover = $('popover');
  const { kind, data } = S.popover;
  if (['errors', 'settings', 'tree', 'permissions', 'search-engine', 'mail-settings', 'import-export'].includes(kind) && popover.dataset.kind !== kind) popover.replaceChildren();
  popover.dataset.kind = kind;
  popover.setAttribute('role', ['node', 'tree', 'bookmark', 'move-tree', 'session-overflow'].includes(kind) ? 'menu' : 'dialog');
  popover.setAttribute('aria-label', kind === 'node' ? 'Page actions' : kind === 'tree' ? 'Tree actions' : kind === 'memory' ? 'Saved text' : kind === 'errors' ? 'Recent errors' : kind === 'permissions' ? 'Site permissions' : kind === 'session-overflow' ? 'More pages' : kind === 'search-engine' ? 'Search engine' : kind === 'mail-settings' ? 'Mail settings' : kind === 'import-export' ? 'Import and export' : kind.replaceAll('-', ' '));
  popover.classList.toggle('mail', kind === 'mail');
  popover.classList.toggle('sync', kind === 'sync');
  popover.classList.toggle('permissions', kind === 'permissions');
  popover.classList.toggle('clear-data', kind === 'clear-data');
  popover.classList.toggle('search-engine', kind === 'search-engine');
  popover.classList.toggle('mail-settings', kind === 'mail-settings');
  if (kind !== 'node') delete popover.dataset.nodeHtml;
  if (kind === 'node') {
    const v = visit(data);
    if (!v) { closePopover(false); return; }
    const actions = [...v.nodeMenu];
    actions.splice(3, 0,
      ...(filesOf(data).length ? [{ kind: 'files', label: 'Downloads' }] : []),
      ...(data === current() ? [{ kind: currentLoading() ? 'stop' : 'reload', label: currentLoading() ? 'Stop loading' : 'Reload' }] : []),
      ...(v.source && v.parent ? [{ kind: 'source', label: 'Return to source page' }] : []),
      ...(v.source?.citation ? [{ kind: 'open-citation', label: 'Open source comment' }] : []),
    );
    const pair = S.frame?.panes;
    if (pair && (data === pair.left || data === pair.right)) {
      const windowAction = pair.detached ? {kind: 'dock-pane', label: 'Dock page'} : {kind: 'pop-out', label: 'Pop out right page'};
      actions.splice(1, 0, windowAction, {kind: 'single-pane', label: 'Keep only the focused page'});
    } else if (S.frame.pageWindows && current() && data !== current() && v.canPair) {
      actions.splice(1, 0, {kind: 'open-beside', label: 'Open beside'}, {kind: 'open-detached', label: 'Open in pop-out'});
    }
    const html = `<div class="node-menu-title" title="${esc(v.label)}">${visitFav(v, 16)}<span title="${esc(v.label)}">${esc(v.label)}</span></div>` + actions.map((r) => `<button class="menu-row" role="menuitem" data-node-action="${r.kind}">${esc(r.label)}</button>`).join('');
    if (popover.dataset.nodeHtml !== html || popover.dataset.nodeId !== data) {
      popover.innerHTML = html;
      popover.dataset.nodeHtml = html;
      popover.dataset.nodeId = data;
      for (const button of popover.querySelectorAll('[data-node-action]')) button.onclick = () => {
        const action = button.dataset.nodeAction;
        if (action === 'files') {
          const anchor = S.popover.anchor;
          closePopover(false);
          openPopover('files', anchor, data);
          return;
        }
        if (action === 'choose-move-tree') {
          const { anchor } = S.popover;
          const request = ++nextMoveRequest;
          closePopover(false);
          openPopover('move-tree', anchor, { head: data, scope: 'branch', request, choices: null });
          post({ t: 'branch-move-choices', head: data, request });
          return;
        }
        if (action === 'pop-page-tree') {
          const { anchor } = S.popover;
          const request = ++nextMoveRequest;
          closePopover(false);
          openPopover('move-tree', anchor, { head: data, scope: 'page', request, choices: null });
          post({ t: 'page-move-choices', id: data, request });
          return;
        }
        closePopover();
        if (action === 'open') activate(data);
        else if (['open-beside','open-detached','pop-out','dock-pane','single-pane'].includes(action)) { uncover(); intent(action, {id: data}); }
        else if (action === 'source') activate(v.parent);
        else if (action === 'new-tree') { uncover(); intent('open-page-in-tree', { id: data }); }
        else if (action === 'branch') openPalette({ scope: data, text: '' });
        else if (action === 'copy') post({ t: 'copy', text: visit(data).url });
        else intent(action, { id: data });
      };
    }
  } else if (kind === 'move-tree') {
    const choices = data.choices;
    const isPage = data.scope === 'page';
    const heading = isPage ? 'Move this page to tree' : 'Choose a tree';
    popover.innerHTML = `<div class="menu-heading">${heading}</div>`
      + (choices?.warning ? `<div class="menu-hint">${esc(choices.warning)}</div>` : '')
      + (choices ? (choices.trees.length ? choices.trees.map((tree) => `<button class="menu-row" role="menuitem" data-move-tree="${tree.id}">${esc(tree.title)}</button>`).join('') : '<div class="menu-hint">No trees available</div>') : '<div class="menu-hint">Loading trees…</div>')
      + '<button class="menu-row" role="menuitem" data-move-cancel>Cancel</button>';
    for (const button of popover.querySelectorAll('[data-move-tree]')) button.onclick = () => {
      const to = { kind: 'tree', id: button.dataset.moveTree };
      closePopover();
      if (isPage) intent('move-pages', { scope: 'page', id: data.head, to });
      else intent('move-branch', { head: data.head, to });
    };
    popover.querySelector('[data-move-cancel]').onclick = () => closePopover();
  } else if (kind === 'session-overflow') {
    if (!sessionUi.renderOverflowPopover(popover)) {
      closePopover(false);
      return;
    }
  } else if (kind === 'tree') {
    const rows = TREE_MENUS[data.source](data.id);
    if (!rows) { closePopover(false); return; }
    const treeObj = S.frame?.tabs?.find((t) => t.id === data.id)
      ?? S.frame?.start?.shelf?.find((c) => c.id === data.id);
    const treeTitle = treeObj?.title ?? rows[0]?.name ?? '';
    const iconHtml = treeObj?.icon
      ? treeMark(treeObj, { size: 16 })
      : (visit(data.id) ? visitFav(visit(data.id), 16) : '');
    const titleHtml = treeTitle
      ? `<div class="node-menu-title" data-key="title" title="${esc(treeTitle)}">${iconHtml}<span title="${esc(treeTitle)}">${esc(treeTitle)}</span></div>`
      : '';
    patchChildren(popover, titleHtml + rows.map((r) => `<button class="menu-row" role="menuitem" data-key="${r.act}" data-tab-action="${r.act}">${esc(r.label)}</button>`).join(''));
    popover.querySelectorAll('[data-tab-action]').forEach((el, i) => { el.onclick = () => {
      const row = rows[i], anchor = S.popover.anchor;
      closePopover();
      if (row.act === 'rename') {
        openPopover('rename', anchor, { ...data, name: row.name });
        S.popover.field.focus(); S.popover.field.select();
      } else if (row.act === 'note') {
        openPopover('tree-note', anchor, { ...data, text: row.text ?? '' });
      } else if (row.forest) {
        if (S.forest?.view === 'canopy' && mapView) {
          if (row.act !== 'put-away' && anchor?.dataset?.key) holdAt(anchor.dataset.key);
          mapView.glide = true;
        }
        post({ t: 'forest', ...row.forest });
      } else treeAct(data.id, row.act);
    }; });
  } else if (kind === 'bookmark') {
    const bm = findBookmark(data);
    if (!bm) { closePopover(false); return; }
    popover.innerHTML = '<button class="menu-row" role="menuitem" data-bm-menu="open"><span class="grow">Open</span></button>'
      + '<button class="menu-row" role="menuitem" data-bm-menu="edit"><span class="grow">Edit bookmark…</span></button>'
      + '<button class="menu-row" role="menuitem" data-bm-menu="copy"><span class="grow">Copy address</span></button>'
      + '<div class="menu-separator"></div>'
      + '<button class="menu-row" role="menuitem" data-remove-bookmark><span class="grow">Remove bookmark</span></button>';
    popover.querySelector('[data-bm-menu="open"]').onclick = () => {
      openStartItem('open-bookmark', { id: bm.id });
    };
    popover.querySelector('[data-bm-menu="edit"]').onclick = () => {
      const anchor = S.popover.anchor;
      closePopover(false);
      openBookmarkEditor(anchor, { mode: 'edit', bookmark: bm, showUrl: true });
    };
    popover.querySelector('[data-bm-menu="copy"]').onclick = () => {
      closePopover(); post({ t: 'copy', text: bm.url });
    };
    popover.querySelector('[data-remove-bookmark]').onclick = () => {
      scheduleBookmarkFocusAfterRemove(bm.id);
      closePopover(false);
      intent('bookmark', { action: 'remove', id: bm.id });
    };
  } else if (kind === 'bookmark-folder') {
    const folder = findBookmarkFolder(data);
    if (!folder) { closePopover(false); return; }
    popover.innerHTML = '<button class="menu-row" role="menuitem" data-bm-folder-menu="rename"><span class="grow">Rename folder…</span></button>'
      + '<div class="menu-separator"></div>'
      + `<button class="menu-row bm-danger-row" role="menuitem" data-bm-folder-menu="delete"><span class="grow">Delete folder and its ${bookmarkCountLabel(folder.count)}</span></button>`;
    popover.querySelector('[data-bm-folder-menu="rename"]').onclick = () => {
      const anchor = S.popover.anchor;
      closePopover(false);
      openFolderRename(anchor, folder);
    };
    popover.querySelector('[data-bm-folder-menu="delete"]').onclick = () => {
      closePopover(false);
      intent('bookmark', { action: 'remove-folder', folder: folder.name });
    };
  } else if (kind === 'folder-rename') {
    S.popover.form = true;
    popover.setAttribute('aria-label', 'Rename folder');
    popover.innerHTML = '<form class="bm-editor" id="bm-folder-rename-form" novalidate>'
      + '<div class="menu-heading">Rename folder</div>'
      + `<label class="bm-field" for="bm-folder-name"><span>Folder name</span><input id="bm-folder-name" class="menu-input" maxlength="80" placeholder="Leave empty to unfile" autocomplete="off" value="${esc(data.value)}"></label>`
      + '<div id="bm-folder-hint" class="bm-folder-hint"></div>'
      + `<div id="bm-folder-error" class="bm-error" role="alert"${data.error ? '' : ' hidden'}>${esc(data.error)}</div>`
      + '<div class="bm-editor-actions">'
      + '<div class="spacer"></div>'
      + '<button type="button" id="bm-folder-cancel" class="sync-secondary">Cancel</button>'
      + '<button type="submit" id="bm-folder-save" class="sync-primary">Save</button>'
      + '</div></form>';
    const input = $('bm-folder-name');
    const hint = $('bm-folder-hint');
    const syncHint = () => {
      const target = input.value.trim();
      data.value = input.value;
      if (!target) {
        hint.textContent = 'Leave empty to move its bookmarks to Unfiled.';
      } else if (target === data.from) {
        hint.textContent = 'Enter a new name, an existing folder to merge into, or leave empty to unfile.';
      } else {
        const existing = findBookmarkFolder(target);
        hint.textContent = existing
          ? `Merge into "${existing.name}" (${bookmarkCountLabel(existing.count)}).`
          : `Rename "${data.from}" to "${target}".`;
      }
    };
    syncHint();
    input.addEventListener('input', syncHint);
    $('bm-folder-cancel').addEventListener('click', () => closePopover());
    $('bm-folder-rename-form').addEventListener('submit', (event) => {
      event.preventDefault();
      if (data.pending) return;
      const target = input.value.trim();
      if (target === data.from) {
        closePopover();
        return;
      }
      data.pending = true;
      data.error = '';
      if ($('bm-folder-save')) $('bm-folder-save').disabled = true;
      if ($('bm-folder-error')) { $('bm-folder-error').hidden = true; $('bm-folder-error').textContent = ''; }
      intent('bookmark', { action: 'rename-folder', token: data.token, folder: data.from, to: target });
    });
  } else if (kind === 'bookmark-editor') {
    S.popover.form = true;
    popover.setAttribute('aria-label', data.mode === 'add' ? 'Add bookmark' : 'Edit bookmark');
    const folders = S.frame?.start?.bookmarks?.folders ?? S.frame?.bookmark?.folders ?? [];
    const currentFolder = data.folder.trim();
    const picks = [{ name: '', label: 'None' }, ...folders.map((f) => ({ name: f.name, label: f.name }))];
    popover.innerHTML = `<form class="bm-editor" id="bm-editor-form" novalidate>`
      + `<div class="menu-heading">${data.mode === 'add' ? 'Add bookmark' : 'Edit bookmark'}</div>`
      + (data.showUrl
        ? `<label class="bm-field" for="bm-url"><span>Address</span><input id="bm-url" class="menu-input" type="url" placeholder="https://example.org" spellcheck="false" autocomplete="off" value="${esc(data.url)}"></label>`
        : '')
      + `<label class="bm-field" for="bm-title"><span>Title</span><input id="bm-title" class="menu-input" placeholder="Optional title" autocomplete="off" value="${esc(data.title)}"></label>`
      + `<label class="bm-field" for="bm-folder"><span>Folder</span><input id="bm-folder" class="menu-input" placeholder="None" autocomplete="off" value="${esc(data.folder)}"></label>`
      + `<div class="bm-folder-picks" role="group" aria-label="Folders">${picks.map((p) =>
        `<button type="button" class="bm-pick" data-bm-folder="${esc(p.name)}" aria-pressed="${currentFolder === p.name}">${esc(p.label)}</button>`
      ).join('')}</div>`
      + `<div id="bm-error" class="bm-error" role="alert"${data.error ? '' : ' hidden'}>${esc(data.error)}</div>`
      + '<div class="bm-editor-actions">'
      + (data.mode === 'edit' ? '<button type="button" id="bm-remove" class="bm-danger">Remove</button>' : '')
      + '<div class="spacer"></div>'
      + '<button type="button" id="bm-cancel" class="sync-secondary">Cancel</button>'
      + `<button type="submit" id="bm-save" class="sync-primary">${data.mode === 'add' ? 'Add' : 'Save'}</button>`
      + '</div></form>';
    const folderInput = $('bm-folder');
    const syncPicks = () => {
      const value = folderInput.value.trim();
      for (const chip of popover.querySelectorAll('.bm-pick')) {
        chip.setAttribute('aria-pressed', String(chip.dataset.bmFolder === value));
      }
    };
    folderInput.addEventListener('input', syncPicks);
    for (const chip of popover.querySelectorAll('.bm-pick')) {
      chip.addEventListener('click', () => {
        folderInput.value = chip.dataset.bmFolder;
        syncPicks();
        folderInput.focus();
      });
    }
    const setPending = (pending) => {
      data.pending = pending;
      if ($('bm-save')) $('bm-save').disabled = pending;
      if ($('bm-remove')) $('bm-remove').disabled = pending;
    };
    $('bm-cancel').addEventListener('click', () => closePopover());
    if ($('bm-remove')) {
      $('bm-remove').addEventListener('click', () => {
        if (data.pending) return;
        setPending(true);
        scheduleBookmarkFocusAfterRemove(data.id);
        intent('bookmark', { action: 'remove', token: data.token, id: data.id });
      });
    }
    $('bm-editor-form').addEventListener('submit', (event) => {
      event.preventDefault();
      if (data.pending) return;
      const url = data.showUrl ? $('bm-url').value : data.url;
      const title = $('bm-title').value;
      const folder = folderInput.value.trim() || null;
      data.url = url;
      data.title = title;
      data.folder = folder ?? '';
      data.error = '';
      if ($('bm-error')) { $('bm-error').hidden = true; $('bm-error').textContent = ''; }
      setPending(true);
      if (data.mode === 'add') {
        intent('bookmark', { action: 'add', token: data.token, url, title, folder });
      } else {
        intent('bookmark', {
          action: 'update',
          token: data.token,
          id: data.id,
          url,
          title,
          folder,
          original: data.original,
        });
      }
    });
  } else if (kind === 'mail') {
    const mail = S.frame.mail;
    const locked = mail.locked ?? [];
    if (!mail.accounts.length && !locked.length) { closePopover(false); return; }
    popover.setAttribute('aria-label', 'Unread mail');
    const accounts = visibleMailAccounts(mail);
    const byKey = new Map(accounts.map((a) => [a.key, a]));
    const rows = mail.rows.filter((row) => byKey.has(row.accountKey));
    const rowDot = (row) => mail.tabs && S.mailTab === 'all' ? mailAccountDot(byKey.get(row.accountKey)) : '';
    const header = mail.tabs ? '<div class="segmented mail-tabs" role="tablist" aria-label="Mail accounts">'
      + mail.tabs.map((tab) => `<button class="mail-tab" role="tab" data-key="${esc(tab.key)}" aria-selected="${tab.key === S.mailTab}" tabindex="${tab.key === S.mailTab ? 0 : -1}" title="${esc(tab.name)}" aria-label="${esc(tab.name)}">${mailAccountDot(tab)}<span class="mail-tab-label">${esc(tab.label)}</span>${tab.count ? `<span class="count">${esc(tab.count)}</span>` : ''}</button>`).join('') + '</div>'
      : accounts.length
        ? `<div class="mail-heading" role="heading" aria-level="1"><span>${esc(accounts[0].address)}</span><span class="menu-detail">${esc(accounts[0].count)}</span></div>`
        : '<div class="mail-heading" role="heading" aria-level="1"><span>Mail</span></div>';
    const bySender = mail.grouping === 'sender';
    const inboxAccounts = accounts.filter((a) => a.hasInbox);
    const footers = inboxAccounts.length
      ? '<div class="mail-footers">' + inboxAccounts.map((a) =>
        `<button class="menu-row mail-inbox" data-source="${esc(a.source)}" data-account="${esc(a.account)}" aria-label="${esc(a.name + (a.more ? '. ' + a.more : ''))}">`
        + (mail.tabs ? mailAccountDot(a) : '')
        + `<span class="grow">${esc(a.address)}</span><span class="menu-detail">${esc(a.more ?? 'Open inbox')}</span></button>`).join('') + '</div>'
      : '';
    const lockedRows = locked.length
      ? '<div class="mail-locked-list">' + locked.map((src) =>
        `<button class="menu-row mail-unlock" data-source="${esc(src.source)}"><span class="grow">Unlock ${esc(src.label)}</span></button>`
      ).join('') + '</div>'
      : '';
    popover.innerHTML = '<div class="mail-header">' + header
      + (accounts.length ? `<button class="label-button mail-group-toggle" aria-pressed="${bySender}" aria-label="Group by sender" title="Group by sender">${icon('forest')}</button>` : '') + '</div>'
      + (mail.notice ? `<div class="mail-notice" role="status">${esc(mail.notice)}</div>` : '')
      + lockedRows
      + (rows.length ? (bySender ? mailSenders(rows, rowDot) : mailTimeline(rows, rowDot))
        : (!locked.length ? '<div class="mail-empty">No unread mail</div>' : ''))
      + footers;
    popover.querySelectorAll('.mail-tab').forEach((tab) => {
      const select = (key) => {
        S.mailTab = key;
        refreshPopover();
        [...popover.querySelectorAll('.mail-tab')].find((el) => el.dataset.key === key)?.focus({ preventScroll: true });
      };
      tab.addEventListener('click', () => select(tab.dataset.key));
      tab.addEventListener('keydown', (event) => {
        if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
        const tabs = mail.tabs;
        const index = tabs.findIndex((item) => item.key === tab.dataset.key);
        const next = event.key === 'Home' ? 0 : event.key === 'End' ? tabs.length - 1 : (index + (event.key === 'ArrowRight' ? 1 : tabs.length - 1)) % tabs.length;
        event.preventDefault();
        event.stopPropagation();
        select(tabs[next].key);
      });
    });
    const groupToggle = popover.querySelector('.mail-group-toggle');
    if (groupToggle) {
      groupToggle.onclick = (event) => {
        event.currentTarget.focus({ preventScroll: true });
        intent('mail-grouping', { grouping: bySender ? 'day' : 'sender' });
      };
    }
    popover.querySelectorAll('.mail-unlock').forEach((button) => button.addEventListener('click', () => {
      intent('unlock-mail', { source: button.dataset.source });
    }));
    popover.querySelectorAll('.mail-group-head').forEach((head) => head.onclick = () => {
      head.focus({ preventScroll: true });
      const sender = head.dataset.sender;
      if (S.openMailSenders.has(sender)) S.openMailSenders.delete(sender);
      else S.openMailSenders.add(sender);
      refreshPopover();
    });
    popover.querySelectorAll('.mail-mark').forEach((button) => button.addEventListener('click', (event) => {
      // Reflow can put the next mail under the second click of a double click.
      if (event.detail > 1) return;
      intent('mark-mail-read', { source: button.dataset.source, account: button.dataset.account, id: button.dataset.id });
    }));
    popover.querySelectorAll('button.mail-row').forEach((row) => row.addEventListener('click', () => {
      closePopover(false);
      intent('open-mail', { source: row.dataset.source, account: row.dataset.account, id: row.dataset.id });
    }));
    popover.querySelectorAll('.mail-inbox').forEach((row) => row.addEventListener('click', () => {
      closePopover(false);
      intent('open-inbox', { source: row.dataset.source, account: row.dataset.account });
    }));
  } else if (kind === 'save-login') {
    const save = S.save;
    if (!save) { closePopover(false); return; }
    popover.innerHTML = `<div class="menu-heading">${save.update ? 'Update the saved password?' : 'Save this login?'}</div>`
      + `<div class="menu-row" id="save-login-account">${icon('key')}<span class="grow">${esc(loginLabel(save.username))}</span><span class="menu-detail">${esc(save.site)}</span></div>`
      + `<div class="card-actions save-actions"><button class="action" data-save="1">${esc(saveAction(save))}</button><button class="action" data-save="0">Not now</button><button class="action" data-save="never">Never for this site</button></div>`;
    popover.querySelectorAll('[data-save]').forEach((button) => button.addEventListener('click', () => {
      const value = button.dataset.save;
      answerSave(value === '1' ? 'save' : value === 'never' ? 'never' : 'not-now');
    }));
  } else if (kind === 'logins') {
    popover.innerHTML = '<div class="menu-heading">Saved logins for this site</div>'
      + loginNames().map((name, index) => `<button class="menu-row" data-login="${index}">${icon('key')}<span class="grow">${esc(loginLabel(name))}</span></button>`).join('');
    popover.querySelectorAll('[data-login]').forEach((row) => row.addEventListener('click', () => {
      const index = Number(row.dataset.login);
      closePopover(false);
      pickLogin(index);
    }));
  } else if (kind === 'trees') {
    const hidden = [...$('tab-row').children].filter((tab) => tab.hidden).map((tab) => tab.dataset.id);
    const rows = (S.frame?.tabs ?? []).filter((tree) => hidden.includes(tree.id));
    const kept = new Map([...popover.children].map((row) => [row.dataset.tree, row]));
    const nodes = rows.map((tree) => {
      const site = visit(tree.icon);
      const row = kept.get(tree.id) ?? document.createElement('div');
      row.className = 'overflow-tree';
      row.dataset.tree = tree.id;
      const html = `<button class="menu-row" data-id="${tree.id}">${site ? visitFav(site, 16) : ''}<span class="tab-title two-line"><span class="tab-name">${esc(tree.title)}</span><span class="tab-sub">${esc(tree.line)}</span></span>`
          + (tree.pending ? `<span class="count" aria-label="${tree.pending} waiting">${tree.pending}</span>` : '') + '</button>'
        + `<button class="overflow-settle" data-settle="${tree.id}" title="Put away tree" aria-label="Put away ${esc(tree.title)}">${icon('close')}</button>`;
      if (row.dataset.html !== html) {
        row.dataset.html = html;
        const select = row.querySelector('[data-id]');
        const settle = row.querySelector('[data-settle]');
        row.innerHTML = html;
        if (select) {
          select.innerHTML = row.querySelector('[data-id]').innerHTML;
          row.querySelector('[data-id]').replaceWith(select);
        }
        if (settle) row.querySelector('[data-settle]').replaceWith(settle);
        row.querySelector('[data-id]').onclick = () => {
          closePopover();
          openTree(tree.id);
        };
        row.querySelector('[data-settle]').onclick = () => {
          treeAct(tree.id, 'settle');
        };
      }
      return row;
    });
    [...popover.children].filter((row) => !nodes.includes(row)).forEach((row) => row.remove());
    nodes.forEach((row, index) => { if (popover.children[index] !== row) popover.insertBefore(row, popover.children[index] ?? null); });
  } else if (kind === 'tree-note') {
    if (S.popover.field) return;
    popover.innerHTML = '<div class="menu-heading">Tree note</div>'
      + '<input id="tree-note" class="menu-input" maxlength="160" aria-label="Tree note">'
      + '<div class="menu-hint">Leave blank to remove the note.</div>'
      + '<button class="menu-row" id="save-note">Save note</button>';
    const field = S.popover.field = $('tree-note');
    field.value = data.text;
    const save = () => {
      if (field.value !== data.text) intent('tree-note', { id: data.id, text: field.value });
      closePopover();
    };
    $('save-note').onclick = save;
    field.addEventListener('keydown', event => {
      if (event.key === 'Enter' && !event.isComposing) {
        event.preventDefault();
        event.stopPropagation();
        save();
      }
    });
  } else if (kind === 'rename') {
    // A frame that arrives while a name is being typed must not reset the field.
    if (S.popover.field) return;
    const title = data.name;
    popover.innerHTML = '<div class="menu-heading">Tree name</div>'
      + `<input id="tree-name" class="menu-input" value="${esc(title)}" maxlength="80" spellcheck="false" aria-label="Tree name">`
      + '<div class="menu-hint">Leave it empty to name the tree after its pages.</div>';
    const field = S.popover.field = $('tree-name');
    field.addEventListener('keydown', (event) => {
      if (event.key !== 'Enter') return;
      event.preventDefault();
      // Enter on the name as it was changes nothing: it stays automatic if it was.
      if (field.value.trim() !== title) intent('rename-tree', { id: data.id, name: field.value });
      closePopover();
    });
  } else if (kind === 'files') {
    const pages = (Array.isArray(data) ? data : [data]).filter((id) => filesOf(id).length);
    const files = pages.flatMap(filesOf);
    if (!files.length) {
      closePopover(false);
      return;
    }
    popover.innerHTML = `<div class="menu-heading">${pages.length > 1 ? `${files.length} files from ${pages.length} pages` : files.length === 1 ? 'Downloaded from this page' : `${files.length} files downloaded from this page`}</div>`
      + files.map((f) => `<div class="file-row${f.missing ? ' missing' : ''}">`
        + `<button class="menu-row" data-file="${f.id}" title="${esc(f.missing ? `${f.name} was moved or deleted` : `Open ${f.name}`)}">`
        + `${icon('file')}<span class="grow">${esc(f.name)}</span><span class="menu-detail">${esc(f.detail)}</span></button>`
        + `<button class="icon-button" data-folder="${f.id}" title="${esc(`Open ${f.folder}`)}" aria-label="${esc(`Open ${f.folder}, where ${f.name} was saved`)}">${icon('folder')}</button>`
        + '</div>').join('');
    popover.querySelectorAll('[data-file]').forEach((row) => row.addEventListener('click', () => {
      closePopover();
      intent('open-file', { file: Number(row.dataset.file) });
    }));
    popover.querySelectorAll('[data-folder]').forEach((button) => button.addEventListener('click', () => {
      closePopover();
      intent('open-file-folder', { file: Number(button.dataset.folder) });
    }));
  } else if (kind === 'memory') {
    popover.innerHTML = '<div class="menu-heading">Saved text</div>'
      + captureRow()
      + `<button class="menu-row" id="remember-selection"><span class="grow">Remember selection</span>${shortcutChip('remember-selection', 'text')}</button>`
      + `<button class="menu-row" id="read-captures"${current() ? '' : ' disabled'}><span class="grow">Read saved text</span></button>`;
    wireCaptureRow();
    $('remember-selection').addEventListener('click', () => { closePopover(); intent('remember'); });
    $('read-captures').addEventListener('click', () => { closePopover(); intent('read-captures', { id: current() }); });
  } else if (kind === 'errors') {
    patchChildren(popover, '<div class="errors-head" data-key="head"><b>Recent errors</b><button id="clear-errors" class="action">Clear</button></div>'
      + (S.errors.recent.length ? S.errors.recent.map((e, i) => `<div class="menu-error" data-key="error-${i}">${esc(e.text)}<small>${esc(e.when)}</small></div>`).join('') : '<div class="menu-hint" data-key="empty">No recent errors</div>'));
    $('clear-errors').disabled = !S.errors.recent.length;
    $('clear-errors').onclick = () => post({ t: 'errors', action: 'clear' });
  } else if (kind === 'passwords') {
    const { activeMode, activeName, selected, helpers = [] } = S.passwordSettings;
    const statusText = activeMode === 'off'
      ? 'Autofill is off'
      : activeName
        ? `Saving logins to ${esc(activeName)}`
        : 'Saving logins is unavailable';
    const choice = (id, name, detail, pressed, extraAttr = '') =>
      `<button class="menu-row"${id ? ` id="${id}"` : ''}${extraAttr} aria-pressed="${pressed}"><span class="grow">${esc(name)}</span><span class="menu-detail">${esc(detail)}</span>${pressed ? '<span aria-hidden="true">✓</span>' : ''}</button>`;
    const selectedKind = selected?.kind ?? 'vault';
    const selectedHelperName = selectedKind === 'helper' ? selected.name : null;
    const selectedListed = selectedHelperName !== null && helpers.some((h) => h.name === selectedHelperName);
    popover.innerHTML = '<div class="menu-heading">Passwords</div>'
      + `<div class="menu-hint" id="password-active">${statusText}</div>`
      + '<button class="menu-row" id="password-manage"><span class="grow">Manage passwords…</span></button>'
      + '<div class="menu-heading">Autofill &amp; save</div>'
      + choice('password-vault', 'Canopy vault', 'This computer', selectedKind === 'vault')
      + choice('password-off', 'Off', 'No autofill or save prompts', selectedKind === 'off')
      + helpers.map((h) => choice(
        '',
        h.displayName || h.name,
        '',
        selectedKind === 'helper' && selectedHelperName === h.name,
        ` data-password-helper="${esc(h.name)}"`,
      )).join('')
      + (selectedKind === 'helper' && !selectedListed
        ? `<div class="menu-hint">Configured helper: ${esc(selected.displayName || selected.name)}</div>`
        : '')
      + (helpers.length === 0
        ? '<div class="menu-hint">Install a canopy-login-NAME program on PATH to use an external manager.</div>'
        : '')
      + '<div class="menu-hint">Existing logins stay in their current vault.</div>';
    $('password-manage').onclick = () => openPasswordsModal();
    $('password-vault').onclick = () => intent('password-vault');
    $('password-off').onclick = () => intent('password-off');
    popover.querySelectorAll('[data-password-helper]').forEach((button) => {
      button.onclick = () => intent('password-helper', { name: button.dataset.passwordHelper });
    });
  } else if (kind === 'sync') {
    renderSyncPopover(popover);
  } else if (kind === 'permissions') {
    const sites = S.frame?.permissions ?? [];
    popover.innerHTML = '<div class="sync-subhead">'
      + '<button class="sync-back" id="permissions-back">← Settings</button>'
      + '<div class="menu-heading">Site permissions</div>'
      + '</div>'
      + (sites.length
        ? sites.map((site) =>
          `<div class="permissions-site" data-origin="${esc(site.origin)}">`
          + `<div class="permissions-site-head"><span class="permissions-origin" title="${esc(site.origin)}">${esc(site.site)}</span>`
          + `<button class="sync-row-action danger" data-revoke-origin="${esc(site.origin)}" aria-label="Clear all permissions for ${esc(site.site)}">Clear</button></div>`
          + site.items.map((item) =>
            `<div class="permissions-item" data-permission-kind="${esc(item.kind)}">`
            + `<span class="permissions-label">${esc(item.label)}</span>`
            + `<span class="permissions-badge ${esc(item.decision)}">${esc(item.decisionLabel)}</span>`
            + `<button class="sync-row-action" data-revoke-origin="${esc(site.origin)}" data-revoke-kind="${esc(item.kind)}" aria-label="Remove ${esc(item.label)} for ${esc(site.site)}">Remove</button>`
            + '</div>').join('')
          + '</div>').join('')
        : '<div class="menu-hint" id="permissions-empty">No saved site permissions</div>');
    $('permissions-back').onclick = () => {
      closePopover(false);
      openPopover('settings', $('settings-button'));
    };
    for (const button of popover.querySelectorAll('[data-revoke-origin]')) {
      button.onclick = () => {
        const origin = button.dataset.revokeOrigin;
        const permission = button.dataset.revokeKind;
        if (permission) intent('revoke-permission', { origin, permission });
        else intent('revoke-origin-permissions', { origin });
      };
    }
  } else if (kind === 'clear-data') {
    renderClearDataPopover(popover, data);
  } else if (kind === 'search-engine') {
    renderSearchEnginePopover(popover);
  } else if (kind === 'mail-settings') {
    renderMailSettingsPopover(popover);
  } else if (kind === 'import-export') {
    renderImportExportPopover(popover);
  } else if (kind === 'settings') {
    const theme = S.frame?.theme ?? 'dark';
    const chromeMode = S.layout?.mode ?? S.frame?.chromeMode ?? 'left';
    const searchEngine = S.frame?.searchEngine;
    const mailSettings = S.frame?.mailSettings;
    const col = S.layout?.column ?? {};
    const rest = col.rest ?? 'open';
    const inTop = chromeMode === 'top';
    const forcedRail = !inTop && !!col.widthForcedRail;
    const minPx = col.openMinWidth ?? 900;
    const sidebarDetail = inTop
      ? 'Left layout only'
      : forcedRail
        ? `Rail below ${minPx} px`
        : '';
    const page = current();
    const blocking = S.frame?.blocking;
    const agentWrites = S.frame?.agentWrites;
    const site = pageShows() ? blocking?.site : null;
    const siteOrigin = pageShows() ? S.frame?.siteOrigin : null;
    const onPage = !!(page && visit(page));
    const livePage = onPage && pageShows();
    const pageMuted = !!(onPage && (visit(page)?.muted || S.strip?.pages?.[page]?.muted));
    const bookmarked = !!S.frame?.bookmark?.current;
    const canBookmark = !!S.frame?.bookmark?.canBookmark;
    const percent = S.pageScale?.page === page ? S.pageScale.percent : 100;
    const steps = S.strip?.steps;
    const back = steps?.previous && (steps.previousTitle ?? S.strip.pages[steps.previous]?.title);
    const forward = steps?.next && S.strip.pages[steps.next.id]?.title;
    const item = (id, label, command, enabled = true) =>
      `<button class="menu-row" role="menuitem" id="${id}" data-key="${id}"${enabled ? '' : ' disabled'}><span class="grow">${esc(label)}</span>${shortcutChip(command)}</button>`;
    const zoomButton = (id, text, name, command) =>
      `<button id="${id}" aria-label="${esc(name)}" title="${esc(shortcutTitle(name, command))}"${onPage ? '' : ' disabled'}>${text}</button>`;
    popover.setAttribute('aria-label', 'Menu');
    patchChildren(popover, '<div class="menu-heading" data-key="page-title">This page</div>'
      + item('menu-find', 'Find in page', 'find', onPage)
      + item('menu-bookmark', bookmarked ? 'Remove bookmark' : 'Bookmark this page', 'bookmark', canBookmark)
      + item('menu-copy', 'Copy address', '', onPage)
      + item('menu-reload', 'Reload', 'reload', onPage)
      + (currentLoading() ? item('menu-stop', 'Stop loading', 'stop') : '')
      + item('menu-mute', pageMuted ? 'Unmute page' : 'Mute page', '', livePage)
      + item('menu-print', 'Print', 'print', livePage)
      + item('menu-inspect', 'Inspect page', 'inspect', livePage)
      + `<div class="menu-row menu-zoom" data-key="zoom"><span class="grow">Page size</span><span class="zoom-steps">${zoomButton('menu-zoom-out', '−', 'Smaller', 'page-size-decrease')}${zoomButton('menu-zoom-reset', `${percent}%`, 'Reset page size', 'page-size-reset')}${zoomButton('menu-zoom-in', '+', 'Larger', 'page-size-increase')}</span></div>`
      + switchRow('site-blocking', site)
      + `<button class="menu-row" role="menuitem" id="menu-clear-site-data" data-key="clear-site-data" aria-haspopup="dialog"${siteOrigin ? '' : ' disabled'}><span class="grow">Clear site data…</span>${siteOrigin ? `<span class="menu-detail">${esc(siteOrigin.host)}</span>` : ''}</button>`
      + '<div class="menu-separator" data-key="trees-separator"></div><div class="menu-heading" data-key="trees-title">Trees</div>'
      + item('menu-back', back ? `Back to ${back}` : 'Back', 'back', !!back)
      + item('menu-forward', forward ? `Forward to ${forward}` : 'Forward', 'forward', !!forward)
      + item('menu-new-tree', 'New tree', 'new-tree')
      + item('menu-forest', 'Forest', 'forest')
      + item('show-trees-help', 'How trees work', 'trees-help')
      + '<div class="menu-separator" data-key="settings-separator"></div><div class="menu-heading" data-key="title">Settings</div>'
      + '<div class="menu-row menu-choice" data-key="theme"><span class="grow">Theme</span><div class="segmented" id="theme-mode">'
      + ['dark', 'light', 'system'].map((mode) => `<button data-mode="${mode}" aria-pressed="${mode === theme}">${mode[0].toUpperCase()}${mode.slice(1)}</button>`).join('')
      + '</div></div>'
      + '<div class="menu-row menu-choice" data-key="chrome-mode"><span class="grow">Layout</span><div class="segmented" id="chrome-layout-mode">'
      + [['left', 'Left'], ['top', 'Top']].map(([mode, label]) => `<button data-chrome-mode="${mode}" aria-pressed="${mode === chromeMode}">${label}</button>`).join('')
      + '</div></div>'
      + `<div class="menu-row menu-choice${inTop ? ' is-disabled' : ''}" data-key="column"${inTop ? ' aria-disabled="true"' : ''}>`
      + `<span class="grow">Sidebar${sidebarDetail ? `<span class="menu-detail" id="column-detail">${esc(sidebarDetail)}</span>` : ''}</span>`
      + `<div class="segmented" id="column-mode"${sidebarDetail ? ' aria-describedby="column-detail"' : ''}>`
      + ['Hidden', 'Rail', 'Open'].map((name) => {
        const value = name.toLowerCase();
        return `<button data-column-rest="${value}" aria-pressed="${value === rest}"${inTop ? ' disabled' : ''}>${name}</button>`;
      }).join('')
      + '</div></div>'
      + switchRow('page-windows', {label:'Page windows', detail:'Experimental', on:!!S.frame?.pageWindows,
        title:shortcutTitle('Drag pages side by side or into a separate window. Zoom out to see page previews', 'forest')})
      + '<div class="menu-separator" data-key="capture-separator"></div>'
      + '<button class="menu-row" role="menuitem" id="menu-shortcuts" data-key="shortcuts" aria-haspopup="dialog"><span class="grow">Keyboard shortcuts</span></button>'
      + `<button class="menu-row" role="menuitem" id="menu-search-engine" data-key="search-engine" aria-haspopup="dialog"><span class="grow">Search engine</span><span class="menu-detail">${esc(searchEngine?.label ?? 'DuckDuckGo')}</span></button>`
      + `<button class="menu-row" role="menuitem" id="menu-passwords" data-key="passwords" aria-haspopup="dialog"${S.passwordSettings ? '' : ' disabled'}><span class="grow">Passwords</span><span class="menu-detail">${esc(passwordSummary(S.passwordSettings))}</span></button>`
      + `<button class="menu-row" role="menuitem" id="menu-mail" data-key="mail-settings" aria-haspopup="dialog"><span class="grow">Mail</span><span class="menu-detail">${esc(mailSettings?.summary ?? 'Auto')}</span></button>`
      + '<button class="menu-row" role="menuitem" id="menu-import-export" data-key="import-export" aria-haspopup="dialog"><span class="grow">Import &amp; export…</span></button>'
      + `<button class="menu-row" role="menuitem" id="menu-permissions" data-key="permissions" aria-haspopup="dialog"><span class="grow">Site permissions</span><span class="menu-detail">${esc(permissionsSummary())}</span></button>`
      + (S.sync ? `<button class="menu-row" role="menuitem" id="menu-sync" data-key="sync" aria-haspopup="dialog"><span class="grow">Sync</span><span class="menu-detail">${esc(syncSummary(S.sync))}</span></button>` : '')
      + '<button class="menu-row" role="menuitem" id="menu-clear-data" data-key="clear-data" aria-haspopup="dialog"><span class="grow">Clear browsing data…</span></button>'
      + captureRow()
      + switchRow('blocking', blocking)
      + switchRow('agent-writes', agentWrites)
      + `<button class="menu-row" role="menuitem" id="recent-errors" data-key="errors"><span class="grow">Recent errors</span>${S.errors.unread ? '<i class="error-dot"></i>' : ''}</button>`
      + '<div class="menu-separator" data-key="quit-separator"></div>'
      + item('menu-quit', 'Quit', 'quit'));
    const act = (id, fn) => { $(id).onclick = fn; };
    act('menu-shortcuts', () => shortcutEditorAct('open'));
    act('menu-search-engine', () => {
      S.searchEngineForm = null;
      closePopover(false);
      openPopover('search-engine', $('settings-button'));
    });
    act('menu-passwords', () => openPopover('passwords', $('menu-passwords')));
    act('menu-mail', () => {
      intent('mail-helpers-refresh');
      openPopover('mail-settings', $('menu-mail'), undefined, $('settings-button'));
    });
    act('menu-import-export', () => {
      S.importProfiles = null;
      closePopover(false);
      openPopover('import-export', $('settings-button'));
      intent('list-import-profiles');
    });
    act('menu-permissions', () => {
      closePopover(false);
      openPopover('permissions', $('settings-button'));
    });
    if (S.sync) act('menu-sync', () => {
      closePopover(false);
      openPopover('sync', $('settings-button'));
      ($('sync-server') ?? $('sync-password'))?.focus();
    });
    act('menu-find', () => { closePopover(false); intent('find-open'); });
    act('menu-bookmark', () => { closePopover(false); intent('bookmark', { action: 'toggle' }); });
    act('menu-copy', () => { const url = visit(page)?.url; closePopover(false); if (url) post({ t: 'copy', text: url }); });
    act('menu-reload', () => { closePopover(false); uncover(); intent('reload'); });
    act('menu-mute', () => { closePopover(false); if (page) intent('set-page-mute', { id: page, muted: !pageMuted }); });
    act('menu-print', () => { closePopover(false); intent('print'); });
    act('menu-inspect', () => { closePopover(false); intent('inspect'); });
    act('menu-zoom-out', () => intent('page-scale', { action: 'decrease' }));
    act('menu-zoom-reset', () => intent('page-scale', { action: 'reset' }));
    act('menu-zoom-in', () => intent('page-scale', { action: 'increase' }));
    act('menu-back', () => { closePopover(false); uncover(); goBack(); });
    act('menu-forward', () => { closePopover(false); uncover(); intent('forward'); });
    act('menu-new-tree', () => { closePopover(false); window.canopy.newTree(); });
    act('menu-forest', () => { closePopover(false); window.canopy.toggleForest(); });
    act('menu-quit', () => { closePopover(false); intent('quit'); });
    $('recent-errors').onclick = () => { closePopover(false); openPopover('errors', $('settings-button')); post({ t: 'errors', action: 'read' }); };
    $('show-trees-help').onclick = () => { closePopover(false); intent('trees-help', { show: true }); };
    wireCaptureRow();
    if (blocking) act('blocking', () => intent('blocking', { on: !blocking.on }));
    act('page-windows', () => intent('page-windows', {on: !S.frame.pageWindows}));
    if (agentWrites) act('agent-writes', () => intent('agent-writes', { on: !agentWrites.on }));
    if (site) act('site-blocking', () => intent('block-site', {
      on: !site.on, origin: site.origin, document: site.document,
    }));
    for (const button of popover.querySelectorAll('[data-chrome-mode]')) {
      button.onclick = () => intent('set-chrome-mode', { mode: button.dataset.chromeMode });
    }
    act('menu-clear-site-data', () => {
      if (!siteOrigin) return;
      openClearDataPopover({
        scope: 'site',
        origin: siteOrigin.origin,
        host: siteOrigin.host,
        includesDomain: !!siteOrigin.includesDomain,
      });
    });
    act('menu-clear-data', () => openClearDataPopover({ scope: 'all' }));
    for (const button of popover.querySelectorAll('[data-column-rest]')) {
      button.onclick = () => {
        if (!button.disabled) intent('set-column-rest', { rest: button.dataset.columnRest });
      };
    }
    popover.querySelectorAll('[data-mode]').forEach((button) => button.onclick = () => {
      S.frame.theme = button.dataset.mode;
      applyTheme();
      intent('theme', { mode: button.dataset.mode });
      refreshPopover();
    });
  }
}

let searchEngineRevision = 0;
let searchEngineSubmittedRevision = 0;

function renderSearchEnginePopover(popover) {
  const current = S.frame?.searchEngine ?? {
    kind: 'preset',
    preset: 'duckduckgo',
    template: 'https://duckduckgo.com/?q=%s',
    label: 'DuckDuckGo',
    presets: [],
  };
  const form = S.searchEngineForm ??= {
    template: current.kind === 'custom' ? current.template : '',
    error: null,
    dirty: false,
    draftRevision: 0,
    submittedRevision: 0,
  };
  if (!form.dirty && current.kind === 'custom') {
    form.template = current.template;
  }
  const presets = current.presets ?? [];
  const customActive = current.kind === 'custom';
  popover.innerHTML = '<div class="sync-subhead">'
    + '<button class="sync-back" id="search-engine-back" aria-label="Back to Settings">← Settings</button>'
    + '<div class="menu-heading">Search engine</div>'
    + '</div>'
    + presets.map((preset) => {
      const selected = current.kind === 'preset' && current.preset === preset.id;
      return `<button class="menu-row" id="search-preset-${esc(preset.id)}" data-search-preset="${esc(preset.id)}" aria-pressed="${selected}"><span class="grow">${esc(preset.label)}</span>${selected ? '<span aria-hidden="true">✓</span>' : ''}</button>`;
    }).join('')
    + '<div class="menu-separator"></div>'
    + `<div class="menu-heading">Custom URL template${customActive ? ' · Active' : ''}</div>`
    + `<input type="url" class="menu-input" id="search-engine-custom-input" placeholder="https://example.com/search?q=%s" value="${esc(form.template)}" spellcheck="false" autocomplete="off" aria-label="Custom search URL template">`
    + '<div class="menu-hint">Use https:// and %s where the search query goes.</div>'
    + (form.error ? `<div class="sync-error" id="search-engine-error" role="alert">${esc(form.error)}</div>` : '')
    + '<div class="sync-actions">'
    + '<button class="sync-primary" id="search-engine-save">Save custom engine</button>'
    + '</div>';

  $('search-engine-back').onclick = () => {
    S.searchEngineForm = null;
    closePopover(false);
    openPopover('settings', $('settings-button'));
  };
  for (const button of popover.querySelectorAll('[data-search-preset]')) {
    button.onclick = () => {
      form.error = null;
      form.dirty = false;
      form.draftRevision = ++searchEngineRevision;
      form.submittedRevision = form.draftRevision;
      searchEngineSubmittedRevision = form.submittedRevision;
      intent('search-engine', {
        mode: 'preset',
        preset: button.dataset.searchPreset,
        revision: form.submittedRevision,
      });
    };
  }
  const input = $('search-engine-custom-input');
  const submitCustom = () => {
    form.template = input.value;
    form.dirty = true;
    form.draftRevision = ++searchEngineRevision;
    form.submittedRevision = form.draftRevision;
    searchEngineSubmittedRevision = form.submittedRevision;
    intent('search-engine', {
      mode: 'custom',
      template: input.value,
      revision: form.submittedRevision,
    });
  };
  input.oninput = () => {
    form.template = input.value;
    form.dirty = true;
    form.draftRevision = ++searchEngineRevision;
    if (form.error) {
      form.error = null;
      $('search-engine-error')?.remove();
      keepPopoverInside();
      syncLayer();
    }
  };
  input.onkeydown = (event) => {
    if (event.key === 'Enter') {
      event.preventDefault();
      submitCustom();
    }
  };
  $('search-engine-save').onclick = submitCustom;
}

function renderMailSettingsPopover(popover) {
  const settings = S.frame?.mailSettings ?? { gmail: 'auto', gmailSeen: false, summary: 'Auto', helpers: [] };
  const current = settings.gmail;
  const helpers = settings.helpers ?? [];
  const choice = (mode, label, detail) => {
    const selected = current === mode;
    return `<button class="menu-row mail-settings-choice" id="mail-gmail-${mode}" data-mail-gmail="${mode}" aria-pressed="${selected}">`
      + `<span class="grow mail-settings-option"><span class="mail-settings-label">${esc(label)}</span><span class="mail-settings-detail">${esc(detail)}</span></span>`
      + `${selected ? '<span class="mail-settings-check" aria-hidden="true">✓</span>' : ''}`
      + '</button>';
  };
  const helperSection = helpers.length
    ? helpers.map((h) => `<button class="menu-row mail-settings-choice mail-helper-toggle" id="mail-helper-${esc(h.name)}" data-mail-helper="${esc(h.name)}" data-enabled="${h.enabled}" aria-pressed="${h.enabled}">`
      + `<span class="grow mail-settings-option"><span class="mail-settings-label">${esc(h.label)}</span><span class="mail-settings-detail">${esc('canopy-mail-' + h.name)}</span></span>`
      + `${h.enabled ? '<span class="mail-settings-check" aria-hidden="true">✓</span>' : ''}`
      + '</button>').join('')
    : '<div class="menu-hint">No mail helpers found. Place a canopy-mail-* executable on your PATH to add other mail providers.</div>';
  popover.innerHTML = '<div class="sync-subhead">'
    + '<button class="sync-back" id="mail-settings-back" aria-label="Back to Settings">← Settings</button>'
    + '<div class="menu-heading">Mail</div>'
    + '</div>'
    + '<div class="menu-heading">Gmail</div>'
    + choice('auto', 'Auto', 'Checks Gmail once you visit it')
    + choice('on', 'Always check Gmail', 'Checks Gmail on startup')
    + choice('off', 'Off', 'Does not check Gmail')
    + '<div class="menu-hint">Uses your signed-in Gmail pages in Canopy. Messages are not saved to disk.</div>'
    + '<div class="menu-separator"></div>'
    + '<div class="menu-heading">Helpers</div>'
    + helperSection;
  $('mail-settings-back').onclick = () => closePopover();
  for (const button of popover.querySelectorAll('[data-mail-gmail]')) {
    button.onclick = () => {
      intent('mail-gmail-mode', { mode: button.dataset.mailGmail });
    };
  }
  for (const button of popover.querySelectorAll('[data-mail-helper]')) {
    button.onclick = () => {
      intent('mail-helper-toggle', {
        name: button.dataset.mailHelper,
        enabled: button.dataset.enabled !== 'true',
      });
    };
  }
}

function renderImportExportPopover(popover) {
  const profiles = S.importProfiles;
  const profileRows = profiles === null
    ? '<div class="menu-hint">Scanning for browser profiles…</div>'
    : profiles.length === 0
      ? '<div class="menu-hint">No Chrome, Chromium, Brave, or Firefox profiles found on this computer.</div>'
      : profiles.map((p, idx) => `<button class="menu-row" role="menuitem" data-import-profile="${idx}"><span class="grow">${esc(p.label)}</span><span class="menu-detail">${esc(p.name)}</span></button>`).join('');
  popover.innerHTML = '<div class="sync-head">'
    + '<button class="sync-back" id="import-export-back" aria-label="Back to Settings">← Settings</button>'
    + '<strong>Import &amp; export</strong></div>'
    + '<div class="menu-heading">Bookmarks (Netscape HTML)</div>'
    + '<button class="menu-row" role="menuitem" id="ie-import-bookmarks"><span class="grow">Import bookmarks from HTML…</span></button>'
    + '<button class="menu-row" role="menuitem" id="ie-export-bookmarks"><span class="grow">Export bookmarks as HTML…</span></button>'
    + '<div class="menu-separator"></div>'
    + '<div class="menu-heading">Passwords (CSV)</div>'
    + '<button class="menu-row" role="menuitem" id="ie-passwords"><span class="grow">Import or export passwords…</span></button>'
    + '<div class="menu-separator"></div>'
    + '<div class="menu-heading">Import from browser</div>'
    + profileRows;
  $('import-export-back').onclick = () => {
    closePopover(false);
    openPopover('settings', $('settings-button'));
  };
  $('ie-import-bookmarks').onclick = () => {
    closePopover(false);
    intent('import-bookmarks-html');
  };
  $('ie-export-bookmarks').onclick = () => {
    closePopover(false);
    intent('export-bookmarks-html');
  };
  $('ie-passwords').onclick = () => {
    closePopover(false);
    openPasswordsModal();
  };
  if (Array.isArray(profiles)) {
    for (const btn of popover.querySelectorAll('button[data-import-profile]')) {
      const p = profiles[Number(btn.dataset.importProfile)];
      if (!p) continue;
      btn.onclick = () => {
        closePopover(false);
        intent('import-browser-profile', { browser: p.browser, path: p.path });
      };
    }
  }
}

let clearDataRequestToken = 0;

function openClearDataPopover(target) {
  S.clearData = {
    scope: target.scope,
    origin: target.origin ?? null,
    host: target.host ?? null,
    includesDomain: !!target.includesDomain,
    cookies: true,
    cache: true,
    storage: true,
    confirming: false,
    busy: false,
    token: null,
    error: null,
  };
  closePopover(false);
  openPopover('clear-data', $('settings-button'), target);
}

function clearDataSummary(state) {
  const parts = [];
  if (state.cookies) parts.push('cookies');
  if (state.cache) parts.push('cache');
  if (state.storage) parts.push('site storage');
  if (parts.length <= 1) return parts[0] ?? '';
  if (parts.length === 2) return `${parts[0]} and ${parts[1]}`;
  return `${parts[0]}, ${parts[1]}, and ${parts[2]}`;
}

function cancelClearDataStep() {
  if (!S.clearData) return false;
  if (S.clearData.busy) return true;
  if (S.clearData.confirming) {
    S.clearData.confirming = false;
    S.clearData.error = null;
    refreshPopover();
    $('clear-data-start')?.focus();
    return true;
  }
  return false;
}

function renderClearDataPopover(popover, data) {
  const state = S.clearData ??= {
    scope: data?.scope ?? 'all',
    origin: data?.origin ?? null,
    host: data?.host ?? null,
    includesDomain: !!data?.includesDomain,
    cookies: true,
    cache: true,
    storage: true,
    confirming: false,
    busy: false,
    token: null,
    error: null,
  };
  const isSite = state.scope === 'site';
  const noneSelected = !state.cookies && !state.cache && !state.storage;
  const heading = isSite ? 'Clear site data' : 'Clear browsing data';
  const summary = clearDataSummary(state);
  const checkRow = (id, key, label, detail) =>
    `<label class="clear-data-option" for="${id}">`
    + `<input type="checkbox" id="${id}"${state[key] ? ' checked' : ''}${state.busy ? ' disabled' : ''}>`
    + `<span class="clear-data-text"><span class="clear-data-label">${esc(label)}</span>`
    + `<span class="clear-data-detail">${esc(detail)}</span></span></label>`;

  const siteHint = isSite && state.host
    ? (state.includesDomain
      ? `<div class="menu-hint" id="clear-data-site-host">Data for <strong>${esc(state.host)}</strong> and other sites on the same domain will be removed.</div>`
      : `<div class="menu-hint" id="clear-data-site-host">Data for <strong>${esc(state.host)}</strong> will be removed.</div>`)
    : '<div class="menu-hint">Remove stored data for all sites. Open pages and trees stay open.</div>';

  let html = '<div class="sync-subhead">'
    + `<button class="sync-back" id="clear-data-back" aria-label="Back to Settings"${state.busy ? ' disabled' : ''}>← Back</button>`
    + `<div class="menu-heading">${heading}</div></div>`
    + siteHint
    + (state.error ? `<div class="sync-error" id="clear-data-error" role="alert">${esc(state.error)}</div>` : '')
    + '<div class="clear-data-list">'
    + checkRow('clear-data-cookies', 'cookies', 'Cookies', 'Sign-ins and site preferences')
    + checkRow('clear-data-cache', 'cache', 'Cache', 'Disk and memory cache')
    + checkRow('clear-data-storage', 'storage', 'Site storage', 'Local storage and IndexedDB')
    + '</div>';

  if (state.confirming) {
    const confirmCopy = isSite && state.host
      ? (state.includesDomain
        ? `Remove ${esc(summary)} for <strong>${esc(state.host)}</strong> and its domain? Open pages stay open.`
        : `Remove ${esc(summary)} for <strong>${esc(state.host)}</strong>? Open pages stay open.`)
      : `Clear ${esc(summary)} for all sites? This cannot be undone.`;
    html += '<div class="sync-confirm" id="clear-data-confirm" role="alert">'
      + `<div>${confirmCopy}</div>`
      + '<div class="sync-actions">'
      + `<button class="sync-secondary" id="clear-data-confirm-cancel"${state.busy ? ' disabled' : ''}>Cancel</button>`
      + `<button class="sync-danger" id="clear-data-confirm-btn"${state.busy ? ' disabled' : ''}>${state.busy ? 'Clearing…' : isSite ? 'Clear site data' : 'Clear data'}</button>`
      + '</div></div>';
  } else {
    html += '<div class="sync-actions">'
      + `<button class="sync-secondary" id="clear-data-cancel"${state.busy ? ' disabled' : ''}>Cancel</button>`
      + `<button class="sync-danger" id="clear-data-start"${noneSelected || state.busy ? ' disabled' : ''}>${isSite ? 'Clear site data…' : 'Clear data…'}</button>`
      + '</div>';
  }

  popover.innerHTML = html;

  const wireCheck = (id, key) => {
    const input = $(id);
    if (!input) return;
    input.onchange = () => {
      state[key] = input.checked;
      state.error = null;
      if (!state.cookies && !state.cache && !state.storage) state.confirming = false;
      renderClearDataPopover(popover, data);
      $(id)?.focus();
    };
  };
  wireCheck('clear-data-cookies', 'cookies');
  wireCheck('clear-data-cache', 'cache');
  wireCheck('clear-data-storage', 'storage');

  $('clear-data-back').onclick = () => {
    if (state.busy) return;
    S.clearData = null;
    closePopover(false);
    openPopover('settings', $('settings-button'));
  };
  const cancelBtn = $('clear-data-cancel');
  if (cancelBtn) cancelBtn.onclick = () => { if (!state.busy) closePopover(); };
  const startBtn = $('clear-data-start');
  if (startBtn) {
    startBtn.onclick = () => {
      if (noneSelected || state.busy) return;
      state.confirming = true;
      state.error = null;
      renderClearDataPopover(popover, data);
      $('clear-data-confirm-btn')?.focus();
    };
  }
  const confirmCancel = $('clear-data-confirm-cancel');
  if (confirmCancel) {
    confirmCancel.onclick = () => {
      if (state.busy) return;
      state.confirming = false;
      state.error = null;
      renderClearDataPopover(popover, data);
      $('clear-data-start')?.focus();
    };
  }
  const confirmBtn = $('clear-data-confirm-btn');
  if (confirmBtn) {
    confirmBtn.onclick = () => {
      if (noneSelected || state.busy) return;
      const token = ++clearDataRequestToken;
      state.token = token;
      state.busy = true;
      state.error = null;
      renderClearDataPopover(popover, data);
      const payload = {
        token,
        scope: state.scope,
        cookies: state.cookies,
        cache: state.cache,
        storage: state.storage,
      };
      if (isSite && state.origin) payload.origin = state.origin;
      intent('clear-site-data', payload);
    };
  }
}

function syncFormState() {
  return S.syncForm ??= {
    mode: 'signin',
    server: '',
    email: '',
    password: '',
    invite: '',
    current: '',
    newPassword: '',
    confirmPassword: '',
    recoveryKey: '',
    resetCode: '',
  };
}

function syncUiState() {
  return S.syncUi ??= {
    view: null,
    submitted: false,
    renameDevice: null,
    removeDevice: null,
    error: null,
    copiedKey: false,
  };
}

function clearSyncSecrets() {
  const form = syncFormState();
  form.password = '';
  form.current = '';
  form.newPassword = '';
  form.confirmPassword = '';
  form.recoveryKey = '';
  form.resetCode = '';
  form.invite = '';
}

function resetSyncPopoverState() {
  clearSyncSecrets();
  const ui = syncUiState();
  ui.view = null;
  ui.submitted = false;
  ui.renameDevice = null;
  ui.removeDevice = null;
  ui.error = null;
  ui.copiedKey = false;
}

function openSyncSubview(view) {
  const ui = syncUiState();
  clearSyncSecrets();
  ui.renameDevice = null;
  ui.removeDevice = null;
  ui.error = null;
  ui.submitted = false;
  ui.view = view;
  const popover = $('popover');
  if (popover) popover.scrollTop = 0;
  refreshPopover();
}

function cancelSyncStep() {
  const ui = syncUiState();
  if (ui.renameDevice) {
    ui.renameDevice = null;
    ui.error = null;
    refreshPopover();
    $('sync-device-rename-btn')?.focus();
    return true;
  }
  if (ui.removeDevice) {
    const id = ui.removeDevice.id;
    ui.removeDevice = null;
    ui.error = null;
    refreshPopover();
    $('popover').querySelector(`[data-sync-remove="${CSS.escape(id)}"]`)?.focus();
    return true;
  }
  if (ui.view) {
    openSyncSubview(null);
    controlsIn($('popover'))[0]?.focus();
    return true;
  }
  return false;
}

function reconcileSyncUi(value) {
  const ui = syncUiState();
  const st = value?.state ?? { kind: 'off' };
  const acct = value?.account ?? null;
  const signedIn = !!acct && st.kind !== 'needs_password' && st.kind !== 'off' && st.kind !== 'removed';
  if (value?.notice?.kind !== 'recovery_key') ui.copiedKey = false;
  if (value?.notice?.kind === 'recovery_key' && ui.view === 'recovery') {
    ui.view = null;
    ui.submitted = false;
    ui.error = null;
  }
  if (value?.notice?.kind === 'password_changed' && ui.view === 'password') {
    ui.view = null;
    ui.submitted = false;
    ui.error = null;
  }
  if (signedIn) syncFormState().mode = 'signin';
  if (signedIn && (ui.view === 'recover' || ui.view === 'reset')) {
    ui.view = null;
    ui.submitted = false;
    ui.error = null;
  }
  if (!signedIn && (ui.view === 'password' || ui.view === 'recovery')) {
    ui.view = null;
    ui.submitted = false;
    ui.error = null;
    ui.renameDevice = null;
    ui.removeDevice = null;
  }
  if (ui.removeDevice) {
    const stillActive = (acct?.devices ?? []).some((d) => !d.retired && d.id === ui.removeDevice.id);
    if (!stillActive) ui.removeDevice = null;
  }
}

function formatBytes(bytes) {
  const n = Math.max(0, Number(bytes) || 0);
  if (n < 1000) return `${Math.round(n)} B`;
  const units = ['kB', 'MB', 'GB', 'TB'];
  let value = n / 1000;
  let unit = 0;
  while (value >= 999.5 && unit + 1 < units.length) {
    value /= 1000;
    unit += 1;
  }
  return `${value < 9.95 ? value.toFixed(1) : Math.round(value)} ${units[unit]}`;
}

function syncNoticeHtml(notice, copiedKey) {
  if (!notice) return '';
  if (notice.kind === 'recovery_key' && notice.key) {
    return '<div class="sync-recovery-card" id="sync-recovery-card" role="alert">'
      + '<div class="sync-recovery-title">Save your recovery key</div>'
      + `<div class="sync-recovery-warn" id="sync-recovery-warn">${esc(notice.text)}</div>`
      + `<div class="sync-recovery-code" id="sync-recovery-key-value">${esc(notice.key)}</div>`
      + '<div class="sync-actions">'
      + `<button class="sync-secondary" id="sync-copy-recovery-key">${copiedKey ? 'Copied' : 'Copy'}</button>`
      + '<button class="sync-primary" id="sync-dismiss">I saved it</button>'
      + '</div></div>';
  }
  return `<div class="sync-notice" id="sync-notice"><span class="sync-notice-body">${esc(notice.text)}</span>`
    + (notice.dismissable ? '<button class="sync-secondary" id="sync-dismiss">Dismiss</button>' : '')
    + '</div>';
}

function syncQuotaHtml(acct) {
  if (!acct || !(acct.quotaBytes > 0)) return '';
  const used = Math.max(0, Number(acct.usedBytes) || 0);
  const quota = Number(acct.quotaBytes);
  const rawPct = (used / quota) * 100;
  const pct = clamp(Math.round(rawPct), 0, 100);
  const fillWidth = used > 0 ? clamp(rawPct, 2, 100) : 0;
  const tone = rawPct >= 95 ? ' full' : rawPct >= 85 ? ' warn' : '';
  return '<div class="sync-quota" id="sync-quota">'
    + '<div class="sync-quota-head"><span>Storage</span>'
    + `<span class="sync-quota-value" id="sync-quota-text">${esc(`${formatBytes(used)} / ${formatBytes(quota)}`)}</span></div>`
    + `<div class="sync-quota-track" role="progressbar" aria-label="Sync storage used" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${pct}">`
    + `<div class="sync-quota-fill${tone}" style="width:${fillWidth.toFixed(1)}%"></div>`
    + '</div></div>';
}

function syncErrorHtml(st, localError, showServerError = true) {
  if (localError) return `<div class="sync-error" id="sync-error" role="alert">${esc(localError)}</div>`;
  if (showServerError && st.kind === 'failed' && st.message) return `<div class="sync-error" id="sync-error" role="alert">${esc(st.message)}</div>`;
  return '';
}

function renderSyncPopover(popover) {
  const sync = S.sync ?? { state: { kind: 'off' }, account: null, notice: null };
  const form = syncFormState();
  const ui = syncUiState();
  const st = sync.state ?? { kind: 'off' };
  const acct = sync.account ?? null;
  const working = st.kind === 'working';
  const signedIn = !!acct && st.kind !== 'needs_password' && st.kind !== 'off' && st.kind !== 'removed';
  const needsPassword = st.kind === 'needs_password' && !!acct && st.reason !== 'copied_profile';

  const wireCommon = () => {
    const dismiss = $('sync-dismiss');
    if (dismiss) dismiss.onclick = () => { ui.copiedKey = false; post({ t: 'sync', action: 'dismiss' }); };
    const copyKey = $('sync-copy-recovery-key');
    if (copyKey) {
      copyKey.onclick = () => {
        post({ t: 'sync', action: 'copy-recovery-key' });
        ui.copiedKey = true;
        refreshPopover();
      };
    }
    const back = $('sync-subview-back');
    if (back) back.onclick = () => openSyncSubview(null);
  };

  if (signedIn && ui.view === 'password') {
    popover.innerHTML = '<div class="sync-subhead">'
      + '<button class="sync-back" id="sync-subview-back" aria-label="Back to Sync">← Back</button>'
      + '<div class="menu-heading">Change password</div></div>'
      + '<div class="menu-hint">Other signed-in devices will need the new password to keep syncing.</div>'
      + syncErrorHtml(st, ui.error, ui.submitted)
      + `<input class="menu-input" id="sync-current-password" type="password" placeholder="Current password" value="${esc(form.current)}" autocomplete="current-password">`
      + `<input class="menu-input" id="sync-new-password" type="password" placeholder="New password" value="${esc(form.newPassword)}" autocomplete="new-password">`
      + `<input class="menu-input" id="sync-confirm-password" type="password" placeholder="Confirm new password" value="${esc(form.confirmPassword)}" autocomplete="new-password">`
      + '<div class="sync-actions">'
      + '<button class="sync-secondary" id="sync-password-cancel">Cancel</button>'
      + `<button class="sync-primary" id="sync-password-submit"${working ? ' disabled' : ''}>${working ? 'Changing…' : 'Change password'}</button>`
      + '</div>';
    wireCommon();
    const submit = () => {
      const current = $('sync-current-password')?.value ?? '';
      const next = $('sync-new-password')?.value ?? '';
      const confirm = $('sync-confirm-password')?.value ?? '';
      if (!current || !next || !confirm) {
        ui.error = 'Fill in all password fields.';
        refreshPopover();
        return;
      }
      if (next !== confirm) {
        ui.error = 'New passwords do not match.';
        refreshPopover();
        return;
      }
      if (next === current) {
        ui.error = 'New password must differ from current password.';
        refreshPopover();
        return;
      }
      ui.error = null;
      ui.submitted = true;
      clearSyncSecrets();
      post({ t: 'sync', action: 'change-password', current, new: next });
      refreshPopover();
    };
    const bind = (id, key) => {
      const el = $(id);
      if (!el) return;
      el.oninput = () => { form[key] = el.value; if (ui.error) { ui.error = null; } };
      el.onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); submit(); } };
    };
    bind('sync-current-password', 'current');
    bind('sync-new-password', 'newPassword');
    bind('sync-confirm-password', 'confirmPassword');
    $('sync-password-submit').onclick = submit;
    $('sync-password-cancel').onclick = () => openSyncSubview(null);
    return;
  }

  if (signedIn && ui.view === 'recovery') {
    const replacing = !!acct.hasRecoveryKey;
    popover.innerHTML = '<div class="sync-subhead">'
      + '<button class="sync-back" id="sync-subview-back" aria-label="Back to Sync">← Back</button>'
      + '<div class="menu-heading">Recovery key</div></div>'
      + `<div class="menu-hint">${replacing
        ? 'Generating a new recovery key replaces the previous one. Confirm your current password to continue.'
        : 'A recovery key lets you regain access to synced data if you forget your password. Confirm your current password to generate one.'}</div>`
      + syncErrorHtml(st, ui.error, ui.submitted)
      + `<input class="menu-input" id="sync-recovery-password" type="password" placeholder="Current password" value="${esc(form.password)}" autocomplete="current-password">`
      + '<div class="sync-actions">'
      + '<button class="sync-secondary" id="sync-recovery-cancel">Cancel</button>'
      + `<button class="sync-primary" id="sync-recovery-submit"${working ? ' disabled' : ''}>${working ? 'Generating…' : replacing ? 'Replace key' : 'Generate key'}</button>`
      + '</div>';
    wireCommon();
    const pw = $('sync-recovery-password');
    pw.oninput = () => { form.password = pw.value; if (ui.error) ui.error = null; };
    const submit = () => {
      const password = pw.value;
      if (!password) {
        ui.error = 'Enter your current password.';
        refreshPopover();
        return;
      }
      ui.error = null;
      ui.submitted = true;
      clearSyncSecrets();
      post({ t: 'sync', action: 'make-recovery-key', password });
      refreshPopover();
    };
    pw.onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); submit(); } };
    $('sync-recovery-submit').onclick = submit;
    $('sync-recovery-cancel').onclick = () => openSyncSubview(null);
    return;
  }

  if (!signedIn && (ui.view === 'recover' || ui.view === 'reset')) {
    const mode = ui.view;
    let html = '<div class="sync-subhead">'
      + '<button class="sync-back" id="sync-subview-back" aria-label="Back to Sync">← Back</button>'
      + '<div class="menu-heading">Account recovery</div></div>'
      + '<div class="segmented" id="sync-recovery-mode">'
      + `<button id="sync-tab-recover" data-sync-recovery-mode="recover" aria-pressed="${mode === 'recover'}">Recovery key</button>`
      + `<button id="sync-tab-reset" data-sync-recovery-mode="reset" aria-pressed="${mode === 'reset'}">Reset code</button>`
      + '</div>';
    if (mode === 'reset') {
      html += '<div class="sync-warn" id="sync-reset-warn">Resetting clears old encrypted sync data on the server and starts fresh with a new password. Local trees on this device are kept.</div>';
    } else {
      html += '<div class="menu-hint">Use your saved recovery key to set a new password without losing synced data.</div>';
    }
    html += syncErrorHtml(st, ui.error, ui.submitted)
      + (working ? '<div class="menu-hint" id="sync-working">Connecting…</div>' : '')
      + `<input class="menu-input" id="sync-recover-server" type="url" placeholder="Server URL (https://…)" value="${esc(form.server)}" spellcheck="false" autocomplete="off">`
      + `<input class="menu-input" id="sync-recover-email" type="email" placeholder="Email" value="${esc(form.email)}" spellcheck="false" autocomplete="off">`
      + (mode === 'recover'
        ? `<input class="menu-input" id="sync-recover-key" type="text" placeholder="Recovery key (XXXX-XXXX-…)" value="${esc(form.recoveryKey)}" spellcheck="false" autocomplete="off">`
        : `<input class="menu-input" id="sync-reset-code" type="text" placeholder="Admin reset code" value="${esc(form.resetCode)}" spellcheck="false" autocomplete="off">`)
      + `<input class="menu-input" id="sync-recover-new-password" type="password" placeholder="New password" value="${esc(form.newPassword)}" autocomplete="new-password">`
      + `<input class="menu-input" id="sync-recover-confirm-password" type="password" placeholder="Confirm new password" value="${esc(form.confirmPassword)}" autocomplete="new-password">`
      + '<div class="sync-actions">'
      + '<button class="sync-secondary" id="sync-recover-cancel">Cancel</button>'
      + (mode === 'recover'
        ? `<button class="sync-primary" id="sync-recover-submit"${working ? ' disabled' : ''}>${working ? 'Recovering…' : 'Recover account'}</button>`
        : `<button class="sync-danger" id="sync-reset-submit"${working ? ' disabled' : ''}>${working ? 'Resetting…' : 'Reset account'}</button>`)
      + '</div>';
    popover.innerHTML = html;
    wireCommon();
    for (const btn of popover.querySelectorAll('[data-sync-recovery-mode]')) {
      btn.onclick = () => {
        ui.view = btn.dataset.syncRecoveryMode;
        ui.submitted = false;
        ui.error = null;
        refreshPopover();
      };
    }
    const submit = () => {
      const server = ($('sync-recover-server')?.value ?? '').trim();
      const email = ($('sync-recover-email')?.value ?? '').trim();
      const newPassword = $('sync-recover-new-password')?.value ?? '';
      const confirmPassword = $('sync-recover-confirm-password')?.value ?? '';
      const credential = mode === 'recover'
        ? ($('sync-recover-key')?.value ?? '').trim()
        : ($('sync-reset-code')?.value ?? '').trim();
      if (!server || !email || !credential || !newPassword || !confirmPassword) {
        ui.error = 'Fill in all required fields.';
        refreshPopover();
        return;
      }
      if (newPassword !== confirmPassword) {
        ui.error = 'New passwords do not match.';
        refreshPopover();
        return;
      }
      form.server = server;
      form.email = email;
      ui.error = null;
      ui.submitted = true;
      clearSyncSecrets();
      if (mode === 'recover') {
        post({ t: 'sync', action: 'recover', server, email, recoveryKey: credential, newPassword });
      } else {
        post({ t: 'sync', action: 'reset-account', server, email, code: credential, newPassword });
      }
      refreshPopover();
    };
    const bind = (id, key) => {
      const el = $(id);
      if (!el) return;
      el.oninput = () => { form[key] = el.value; if (ui.error) ui.error = null; };
      el.onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); submit(); } };
    };
    bind('sync-recover-server', 'server');
    bind('sync-recover-email', 'email');
    bind('sync-recover-key', 'recoveryKey');
    bind('sync-reset-code', 'resetCode');
    bind('sync-recover-new-password', 'newPassword');
    bind('sync-recover-confirm-password', 'confirmPassword');
    ($('sync-recover-submit') ?? $('sync-reset-submit')).onclick = submit;
    $('sync-recover-cancel').onclick = () => openSyncSubview(null);
    return;
  }

  let html = '<div class="menu-heading">Sync</div>' + syncNoticeHtml(sync.notice, ui.copiedKey);

  if (signedIn) {
    html += `<div class="menu-hint" id="sync-account-email">${esc(acct.email)}</div>`
      + `<div class="menu-hint" id="sync-account-status">${esc(syncStateLabel(st))} · ${esc(acct.host)}</div>`
      + syncQuotaHtml(acct)
      + syncErrorHtml(st, ui.error)
      + '<div class="sync-actions">'
      + `<button class="sync-secondary" id="sync-now"${working ? ' disabled' : ''}>Sync now</button>`
      + '<button class="sync-secondary" id="sync-signout">Sign out</button>'
      + '</div>'
      + '<div class="menu-separator"></div>'
      + '<div class="menu-heading">Devices</div>';
    const activeDevs = (acct.devices ?? []).filter((d) => !d.retired);
    const retiredDevs = (acct.devices ?? []).filter((d) => d.retired);
    for (const d of activeDevs) {
      if (d.current && ui.renameDevice) {
        html += '<div class="sync-device-edit" id="sync-device-edit">'
          + `<input class="menu-input" id="sync-device-name-input" type="text" placeholder="Device name" value="${esc(ui.renameDevice.draft)}" maxlength="80" spellcheck="false" aria-label="Device name">`
          + '<div class="sync-actions">'
          + '<button class="sync-secondary" id="sync-device-rename-cancel">Cancel</button>'
          + '<button class="sync-primary" id="sync-device-rename-save">Save</button>'
          + '</div></div>';
      } else if (d.current) {
        html += `<div class="sync-device-row" data-device-current="true"><span class="grow" id="sync-this-device-name">${esc(d.name)}</span>`
          + '<span class="menu-detail">This device</span>'
          + '<button class="sync-row-action" id="sync-device-rename-btn" title="Rename this device">Rename</button></div>';
      } else if (ui.removeDevice?.id === d.id) {
        html += `<div class="sync-confirm" id="sync-remove-confirm" role="alert">`
          + `<div>Remove ${esc(d.name)}? It will stop syncing and keep its local trees.</div>`
          + '<div class="sync-actions">'
          + '<button class="sync-secondary" id="sync-remove-cancel">Cancel</button>'
          + '<button class="sync-danger" id="sync-remove-confirm-btn">Remove</button>'
          + '</div></div>';
      } else {
        html += `<div class="sync-device-row" data-device-id="${esc(d.id)}"><span class="grow">${esc(d.name)}</span>`
          + `<span class="menu-detail">${esc(d.kind)}</span>`
          + `<button class="sync-row-action danger" data-sync-remove="${esc(d.id)}" data-sync-remove-name="${esc(d.name)}">Remove</button></div>`;
      }
    }
    for (const d of retiredDevs) {
      html += `<div class="sync-device-row retired"><span class="grow">${esc(d.name)}</span><span class="menu-detail">Signed out</span></div>`;
    }
    html += '<div class="menu-separator"></div>'
      + '<div class="menu-heading">Account</div>'
      + '<button class="menu-row" id="sync-open-password"><span class="grow">Change password</span></button>'
      + `<button class="menu-row" id="sync-open-recovery"><span class="grow">Recovery key</span><span class="menu-detail" id="sync-recovery-status">${acct.hasRecoveryKey ? 'Saved' : 'Not set'}</span></button>`;
    popover.innerHTML = html;
    wireCommon();
    $('sync-now').onclick = () => post({ t: 'sync', action: 'sync-now' });
    $('sync-signout').onclick = () => post({ t: 'sync', action: 'signout' });
    const renameBtn = $('sync-device-rename-btn');
    if (renameBtn) {
      renameBtn.onclick = () => {
        const currentDev = activeDevs.find((d) => d.current);
        ui.removeDevice = null;
        ui.error = null;
        ui.renameDevice = { draft: currentDev?.name ?? '' };
        refreshPopover();
        const input = $('sync-device-name-input');
        input?.focus();
        input?.select();
      };
    }
    const renameInput = $('sync-device-name-input');
    if (renameInput) {
      const saveRename = () => {
        const nextName = renameInput.value.trim();
        if (!nextName) {
          ui.error = 'Device name cannot be empty.';
          refreshPopover();
          return;
        }
        ui.renameDevice = null;
        ui.error = null;
        post({ t: 'sync', action: 'rename', name: nextName });
        refreshPopover();
      };
      renameInput.oninput = () => { if (ui.renameDevice) ui.renameDevice.draft = renameInput.value; };
      renameInput.onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); saveRename(); } };
      $('sync-device-rename-save').onclick = saveRename;
      $('sync-device-rename-cancel').onclick = () => { ui.renameDevice = null; ui.error = null; refreshPopover(); };
    }
    for (const btn of popover.querySelectorAll('[data-sync-remove]')) {
      btn.onclick = () => {
        ui.renameDevice = null;
        ui.error = null;
        ui.removeDevice = { id: btn.dataset.syncRemove, name: btn.dataset.syncRemoveName };
        refreshPopover();
        $('sync-remove-confirm-btn')?.focus();
      };
    }
    const removeConfirm = $('sync-remove-confirm-btn');
    if (removeConfirm) {
      removeConfirm.onclick = () => {
        const target = ui.removeDevice?.id;
        ui.removeDevice = null;
        if (target) post({ t: 'sync', action: 'remove', device: target });
        refreshPopover();
      };
      $('sync-remove-cancel').onclick = () => { ui.removeDevice = null; refreshPopover(); };
    }
    $('sync-open-password').onclick = () => {
      openSyncSubview('password');
      $('sync-current-password')?.focus();
    };
    $('sync-open-recovery').onclick = () => {
      openSyncSubview('recovery');
      $('sync-recovery-password')?.focus();
    };
  } else if (needsPassword) {
    const reasonText = st.reason === 'password_changed'
      ? 'Your sync password was changed on another device. Enter the new password to resume sync.'
      : st.reason === 'account_reset'
        ? 'This account was reset on another device. Enter the new password to resume sync.'
        : st.reason === 'keyring_unavailable'
          ? 'System keyring is unavailable. Enter your password to unlock sync.'
          : 'Enter your password to unlock sync.';
    html += `<div class="menu-hint">${esc(acct.email)} · ${esc(acct.host)}</div>`
      + `<div class="menu-hint" id="sync-reason">${esc(reasonText)}</div>`
      + syncErrorHtml(st, ui.error)
      + `<input class="menu-input" id="sync-password" type="password" placeholder="Password" value="${esc(form.password)}" autocomplete="current-password">`
      + '<div class="sync-actions">'
      + `<button class="sync-primary" id="sync-unlock"${working ? ' disabled' : ''}>Unlock</button>`
      + '<button class="sync-secondary" id="sync-signout">Sign out</button>'
      + '</div>'
      + '<button class="sync-link" id="sync-open-recover">Forgot password? Recover account</button>';
    popover.innerHTML = html;
    wireCommon();
    const pw = $('sync-password');
    pw.oninput = () => { form.password = pw.value; };
    const submitUnlock = () => {
      if (!pw.value) return;
      post({ t: 'sync', action: 'unlock', password: pw.value });
      form.password = '';
    };
    $('sync-unlock').onclick = submitUnlock;
    pw.onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); submitUnlock(); } };
    $('sync-signout').onclick = () => post({ t: 'sync', action: 'signout' });
    $('sync-open-recover').onclick = () => {
      form.server = acct.server ?? form.server;
      form.email = acct.email ?? form.email;
      openSyncSubview('recover');
      $('sync-recover-key')?.focus();
    };
  } else {
    const mode = form.mode === 'signup' ? 'signup' : 'signin';
    if (st.kind === 'needs_password' && st.reason === 'copied_profile') {
      html += '<div class="sync-notice" id="sync-copied-hint"><span class="sync-notice-body">This copy of Canopy needs to sign in as a new device.</span></div>';
    } else if (st.kind === 'removed') {
      html += '<div class="sync-error">This device was removed from sync. Your local trees are kept.</div>';
    }
    html += syncErrorHtml(st, ui.error);
    if (working) {
      html += '<div class="menu-hint" id="sync-working">Connecting…</div>';
    }
    html += '<div class="segmented" id="sync-mode">'
      + `<button id="sync-mode-signin" data-sync-mode="signin" aria-pressed="${mode === 'signin'}">Sign in</button>`
      + `<button id="sync-mode-signup" data-sync-mode="signup" aria-pressed="${mode === 'signup'}">Sign up</button>`
      + '</div>'
      + `<input class="menu-input" id="sync-server" type="url" placeholder="Server URL (https://…)" value="${esc(form.server)}" spellcheck="false" autocomplete="off">`
      + `<input class="menu-input" id="sync-email" type="email" placeholder="Email" value="${esc(form.email)}" spellcheck="false" autocomplete="off">`
      + `<input class="menu-input" id="sync-password" type="password" placeholder="Password" value="${esc(form.password)}" autocomplete="off">`
      + (mode === 'signup'
        ? `<input class="menu-input" id="sync-invite" type="text" placeholder="Invite code (if required)" value="${esc(form.invite)}" spellcheck="false" autocomplete="off">`
        : '')
      + '<div class="sync-actions">'
      + `<button class="sync-primary" id="sync-submit"${working ? ' disabled' : ''}>${mode === 'signup' ? 'Sign up' : 'Sign in'}</button>`
      + '</div>'
      + (mode === 'signin'
        ? '<button class="sync-link" id="sync-open-recover">Forgot password? Recover account</button>'
        : '');
    popover.innerHTML = html;
    wireCommon();
    for (const b of popover.querySelectorAll('[data-sync-mode]')) {
      b.onclick = () => { form.mode = b.dataset.syncMode; ui.error = null; refreshPopover(); };
    }
    const submitAuth = () => {
      const server = ($('sync-server')?.value ?? '').trim();
      const email = ($('sync-email')?.value ?? '').trim();
      const password = $('sync-password')?.value ?? '';
      const invite = ($('sync-invite')?.value ?? '').trim();
      if (!server || !email || !password) return;
      form.server = server;
      form.email = email;
      form.password = '';
      form.invite = '';
      ui.error = null;
      post({ t: 'sync', action: mode, server, email, password, invite: invite || null });
    };
    const bindInput = (id, key) => {
      const el = $(id);
      if (!el) return;
      el.oninput = () => { form[key] = el.value; };
      el.onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); submitAuth(); } };
    };
    bindInput('sync-server', 'server');
    bindInput('sync-email', 'email');
    bindInput('sync-password', 'password');
    bindInput('sync-invite', 'invite');
    $('sync-submit').onclick = submitAuth;
    const openRecover = $('sync-open-recover');
    if (openRecover) {
      openRecover.onclick = () => {
        openSyncSubview('recover');
        ($('sync-recover-server')?.value ? $('sync-recover-email')?.value ? $('sync-recover-key') : $('sync-recover-email') : $('sync-recover-server'))?.focus();
      };
    }
  }
}

function syncStateLabel(st) {
  switch (st?.kind) {
    case 'off': return 'Off';
    case 'working': return 'Syncing…';
    case 'up_to_date': return 'Up to date';
    case 'offline': return st.pending ? `Offline (${st.pending} pending)` : 'Offline';
    case 'needs_password': return 'Sign in needed';
    case 'needs_update': return 'Update Canopy';
    case 'clock_ahead': return `Clock ahead on ${st.device}`;
    case 'removed': return 'Removed';
    case 'failed': return 'Error';
    default: return 'Off';
  }
}

function syncSummary(sync) {
  if (!sync) return 'Off';
  if (sync.state?.kind === 'up_to_date' && sync.account) return sync.account.email;
  return syncStateLabel(sync.state);
}

function switchRow(id, row) {
  if (!row) return '';
  return `<button class="menu-row" role="switch" aria-checked="${row.on}" id="${id}" data-key="${id}"${row.title ? ` title="${esc(row.title)}"` : ''}><span class="grow">${esc(row.label)}</span>${row.detail ? `<span class="menu-detail">${esc(row.detail)}</span>` : ''}<span class="switch" aria-hidden="true"></span></button>`;
}

function captureRow() {
  const on = !!S.frame?.captureEnabled;
  return `<button class="menu-row" role="switch" aria-checked="${on}" id="automatic-capture" data-key="capture" title="Keep the text of opened pages on this computer. Form fields are never kept."><span class="grow">Remember pages</span><span class="switch" aria-hidden="true"></span></button>`;
}

function wireCaptureRow() {
  $('automatic-capture').onclick = () => {
    const on = !!S.frame?.captureEnabled;
    S.frame.captureEnabled = !on;
    intent('capture', { on: !on });
    refreshPopover();
    $('memory-dot')?.classList.toggle('on', !on);
  };
}

// ---------- palette ----------

let paletteSeq = 0, paletteTimer = 0;

function setStartContext(context) {
  S.startContext = context;
  post({ t: 'paletteScope', id: context?.scope ?? null });
  renderPaletteContext();
}

function showStart(context = null) {
  const toast = $('toast');
  const keepUndo = !toast.hidden && !toast.classList.contains('leaving')
    && ['settled', 'deleted', 'bookmark-removed', 'login-removed'].some((k) => toast.classList.contains(k));
  if (!keepUndo) {
    clearTimeout(timers.toast);
    toast.hidden = true;
  }
  intent('cancel');
  closeReader(false);
  closePopover(false);
  closePalette(false);
  setOverlay(null);
  setStartContext(context);
  if (S.surface === 'start') {
    renderTabs();
    renderPlaceholder();
    sessionUi.present(S.frame?.session, S.layout);
    resetBookmarks();
    renderStart();
    focusStart();
    post({ t: 'suggestions' });
  } else setSurface('start');
  syncLayer();
}

function openPalette({ scope = null, text = '', branchTree = null, typed = false, fromChrome = true }) {
  // Refocusing the field keeps the destination selected on the start page.
  if (S.surface !== 'start' || branchTree) {
    rememberFocus('palette', fromChrome ? document.activeElement : document.body);
    showStart(scope || branchTree ? { scope, branchTree } : null);
  } else {
    closeReader(false);
    closePopover(false);
    setOverlay(null);
    focusStart();
  }
  const input = $('start-search');
  if (text) input.value = text;
  if (typed) input.setSelectionRange(text.length, text.length);
  else input.select();
  if (text) beginSearch();
  else if (!S.palette && S.frame?.newTree) {
    // Dismiss the focused search before stopping the pending page.
    S.palette = { rows: [], selected: 0 };
    syncLayer();
  }
}

function beginSearch() {
  const input = $('start-search');
  clearTimeout(paletteTimer);
  S.palette = { rows: [], selected: 0 };
  $('start').scrollTop = 0;
  $('start-clear').hidden = false;
  $('start-google').hidden = !input.value.trim();
  input.setAttribute('aria-expanded', 'true');
  setLayer('palette');
  queryPalette();
}

function renderPaletteContext() {
  const anchor = $('palette-context');
  anchor.hidden = !S.startContext;
  if (!S.startContext) return;
  const open = S.frame?.session?.open;
  if (S.startContext.branchTree && open?.tree === S.startContext.branchTree) {
    const choices = [
      [null, `New branch in ${open.title}`],
      [open.current, `From current page · ${visit(open.current).label}`],
      ...open.pinned.filter(p => !p.unread && !p.current).map(p => [p.id, `From pin · ${p.title}`]),
    ];
    const content = choices.map(([id, title]) =>
      `<button type="button" class="branch-source" data-parent="${id ?? ''}" aria-pressed="${S.startContext.scope === id}" title="${esc(title)}">${esc(title)}</button>`).join('');
    if (anchor.__content === content) return;
    anchor.innerHTML = content;
    anchor.__content = content;
    for (const button of anchor.children) button.onclick = () => {
      anchor.__content = null;
      S.startContext.scope = button.dataset.parent || null;
      post({ t: 'paletteScope', id: S.startContext.scope });
      for (const option of anchor.children) option.setAttribute('aria-pressed', String(option === button));
      $('start-search').focus();
      if (S.palette) beginSearch();
    };
    return;
  }
  const v = S.startContext.scope && visit(S.startContext.scope);
  const content = v
    ? `From ${visitFav(v, 12)}<span></span>`
    : '<span>From selected page</span>';
  if (anchor.__content !== content) {
    anchor.innerHTML = content;
    anchor.__content = content;
  }
  if (v && anchor.lastElementChild.textContent !== v.label) {
    anchor.lastElementChild.textContent = v.label;
  }
}

function closePalette(restoreFocus = true) {
  if (!S.palette) return;
  clearTimeout(paletteTimer);
  S.palette = null;
  $('start-results').replaceChildren();
  const input = $('start-search');
  input.removeAttribute('aria-activedescendant');
  input.value = '';
  input.setAttribute('aria-expanded', 'false');
  $('start-matches').hidden = true;
  $('start-clear').hidden = true;
  $('start-google').hidden = true;
  $('start-status').textContent = '';
  $('start').scrollTop = 0;
  setLayer(restingLayer());
  if (restoreFocus) focusStart();
}

function queryPalette() {
  if (!S.palette) return;
  paletteSeq += 1;
  S.palette.seq = paletteSeq;
  S.palette.asked = $('start-search').value;
  post({ t: 'palette', q: S.palette.asked, seq: paletteSeq, branchTree: S.startContext?.branchTree });
}

function renderPalette() {
  const { rows, selected, shown } = S.palette;
  const results = $('start-results');
  let group = null;
  results.innerHTML = rows.map((row, i) => {
    const web = row.kind === 'go' || row.kind === 'search';
    const heading = row.group !== group && !web ? `<div class="palette-group">${esc(row.group)}</div>` : '';
    group = row.group;
    const glyph = typeof row.icon === 'string' ? icon(row.icon) : fav(row.icon.url, row.icon.opened, 16, true);
    return heading + `<button class="palette-item" role="option" id="palette-option-${i}" aria-selected="${i === selected}" tabindex="-1" data-row="${i}" data-kind="${row.kind}">${glyph}`
      + `<span class="palette-title">${esc(row.title)}</span>`
      + (row.detail ? `<span class="palette-detail">${esc(row.detail)}</span>` : '')
      + '<kbd aria-hidden="true">Enter ↵</kbd></button>';
  }).join('');
  if (!rows.length && !shown) return closePalette();
  $('start-matches').hidden = false;
  $('start').scrollTop = 0;
  const webOnly = rows.length === 1 && rows[0].kind === 'search';
  $('start-status').textContent = webOnly ? 'No matches in Canopy' : '';
  selectPaletteRow(selected);
}

function selectPaletteRow(index) {
  const input = $('start-search');
  const results = $('start-results');
  results.querySelector('[aria-selected="true"]')?.setAttribute('aria-selected', 'false');
  S.palette.selected = index;
  const active = $(`palette-option-${index}`);
  active?.setAttribute('aria-selected', 'true');
  if (active) input.setAttribute('aria-activedescendant', active.id);
  else input.removeAttribute('aria-activedescendant');
  active?.scrollIntoView({ block: 'nearest' });
}

function runPalette(index, newTree) {
  const palette = S.palette;
  if (!palette) return;
  const query = $('start-search').value;
  // Before the latest results arrive, Rust chooses the default for the current text.
  const row = palette.shown === query ? palette.rows[index] : null;
  if (!row && (palette.shown === query || !query.trim())) return;
  const context = S.startContext;
  if (row?.kind !== 'saved') uncoverForPage();
  else if (context) uncover();
  else closePalette();
  post({ t: 'run', q: query, seq: palette.seq, item: row?.item, newTree, ...context });
}

function searchInput(event) {
  const input = event.target;
  if (!input.value) return closePalette();
  if (!S.palette?.seq) return beginSearch();
  $('start-google').hidden = !input.value.trim();
  clearTimeout(paletteTimer);
  paletteTimer = setTimeout(queryPalette, 40);
}

function openStartItem(kind, data) {
  const context = S.startContext;
  uncoverForPage();
  intent(kind, { ...data, ...context });
}

function searchGoogle() {
  const q = $('start-search').value.trim();
  if (q) openStartItem('search-google', { q });
}

function searchKey(event) {
  if (event.isComposing) return;
  const palette = S.palette;
  if (!palette?.seq && event.key === 'ArrowDown') {
    event.preventDefault();
    beginSearch();
    return;
  }
  if (!palette) return;
  if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
    const delta = event.key === 'ArrowDown' ? 1 : -1;
    selectPaletteRow(clamp(palette.selected + delta, 0, Math.max(palette.rows.length - 1, 0)));
  } else if (event.key === 'Enter' && event.shiftKey) {
    searchGoogle();
  } else if (event.key === 'Enter') {
    runPalette(palette.selected, event.altKey);
  } else if (event.key === 'Escape') {
    window.canopy.escape('palette');
  } else {
    return;
  }
  event.preventDefault();
}
$('start-search').addEventListener('input', searchInput);
$('start-search').addEventListener('keydown', searchKey);
$('start-results').addEventListener('click', (event) => {
  const row = event.target.closest('[data-row]');
  if (row) runPalette(Number(row.dataset.row), event.altKey);
});
$('start-google').onclick = searchGoogle;
$('start-clear').onclick = () => closePalette();

// ---------- surfaces ----------

const restingLayer = () => (S.palette || S.overlay || S.surface !== 'reading') ? 'palette' : 'none';
const veiled = () => !!S.frame?.pageArea && S.surface === 'reading';
const modalOpen = () => !!(S.keyboard?.editor || S.passwords.open || S.formReturn || S.palette || S.reader || S.overlay || S.switcher || S.popover);
const pageShows = () => S.surface === 'reading' && !S.overlay && !veiled();
const laterVisible = (id) => pageShows() && !!(sessionUi.pageElement(id)?.getClientRects().length || strip.pulseTarget(id)?.getClientRects().length);

function renderVeil() {
  const el = $('veil');
  const wasVisible = !el.hidden;
  const show = veiled();
  if (!show) {
    el.hidden = true;
    delete el.dataset.key;
    const hadFocus = S.veilFocus && (document.activeElement === el || document.activeElement === document.body);
    S.veilFocus = false;
    if (hadFocus && S.surface === 'reading' && !modalOpen()) {
      post({ t: 'focus', target: 'page' });
    }
    return;
  }
  const area = S.frame.pageArea;
  let key, mark, title, site;
  if (area.visit) {
    const v = visit(area.visit);
    key = `v:${area.visit}:${v?.label ?? ''}:${v?.url ?? ''}`;
    mark = v ? visitFav(v, 28) : icon('globe');
    title = v?.label || 'Loading…';
    site = v?.url ? hostOf(v.url) : '';
  } else if (area.newTree) {
    key = `n:${area.newTree.url}`;
    mark = icon('globe');
    title = area.newTree.title || area.newTree.url;
    site = hostOf(area.newTree.url);
  } else {
    key = 'empty';
    mark = icon('globe');
    title = 'Loading…';
    site = '';
  }
  if (el.dataset.key !== key) {
    el.dataset.key = key;
    const card = el.querySelector('.veil-card');
    card.querySelector('.veil-mark').innerHTML = mark;
    card.querySelector('.veil-title').textContent = title;
    card.querySelector('.veil-site').textContent = site;
    el.setAttribute('aria-label', site && site !== title ? `Loading ${title}, ${site}` : `Loading ${title}`);
  }
  el.hidden = false;
  if (!wasVisible && !modalOpen()) {
    if (document.activeElement && document.activeElement !== document.body) {
      document.activeElement.blur();
    }
    post({ t: 'focus', target: 'chrome' });
    S.veilFocus = true;
  }
}

function setSurface(surface) {
  if (S.surface === surface) return;
  const wasStart = S.surface === 'start';
  S.surface = surface;
  S.startForNewTree = false;
  post({ t: 'surface', start: surface === 'start' });
  if (surface === 'start') {
    if (S.frame) S.frame.start = null;
    S.startPaint = null;
    S.continueTree = null;
    resetBookmarks();
    $('start-content').replaceChildren();
  } else {
    closePalette(false);
    if (S.startContext) setStartContext(null);
  }
  motion.frame({ tree: null }, () => {
    renderTabs();
    renderBookmarkButton();
    renderPlaceholder();
    sessionUi.present(S.frame?.session, S.layout);
    renderTopControls();
    $('start').hidden = surface !== 'start';
    if (surface === 'start' && S.overlay !== 'forest') focusStart();
    renderVeil();
    setLayer(restingLayer());
    syncLayer();
  });
  if (wasStart && surface === 'reading' && !veiled() && !modalOpen()) {
    post({ t: 'focus', target: 'page' });
  }
}

function setOverlay(kind) {
  if (S.overlay === kind) return;
  cancelPageDrag();
  if (kind) rememberFocus('overlay');
  S.overlay = kind;
  const forest = $('forest');
  if (kind) {
    strip.dismissPreview();
    closePopover(false);
    forest.dataset.pending = '';
    forest.dataset.view = S.forestWants;
    forest.toggleAttribute('data-page-windows', !!S.frame.pageWindows);
    if (S.frame.pageWindows && S.forestWants === 'canopy') startOverview();
    $('forest-canopy').hidden = S.forestWants !== 'canopy';
    $('canopy-legend').hidden = S.forestWants !== 'canopy';
    $('forest-history').hidden = S.forestWants !== 'history';
  }
  forest.hidden = !kind;
  $('forest-button').setAttribute('aria-pressed', String(!!kind));
  $('session-brand-btn')?.setAttribute('aria-pressed', String(!!kind));
  renderTopControls();
  setLayer(restingLayer());
  syncLayer();
  if (kind) requestForest();
  else { resetCanopy(); endOverview(); S.forest = null; post({ t: 'forest', do: 'close' }); }
}

function requestForest() {
  if (S.overlay === 'forest' && $('forest').hasAttribute('data-pending') && window.innerHeight >= S.windowHeight - 1) {
    post({ t: 'forest', do: 'open', view: S.forestWants, ...canopyRoom() });
  }
}
window.addEventListener('resize', requestForest);
window.addEventListener('resize', () => {
  keepPopoverInside();
  syncLayer();
});

function canFocus(el) {
  if (!el?.isConnected || el.disabled || (el.tabIndex < 0 && !el.matches("[data-strip-tab], .column-page")) || el.closest('[hidden], [inert]')) return false;
  const style = getComputedStyle(el), rect = el.getBoundingClientRect();
  return style.visibility === 'visible' && style.display !== 'none' && style.opacity !== '0'
    && rect.width > 0 && rect.height > 0 && rect.bottom > 0 && rect.right > 0
    && rect.top < window.innerHeight && rect.left < window.innerWidth;
}

function closeOverlay() {
  setOverlay(null);
  returnFocus('overlay');
}

function uncover() {
  tabPreview.close();
  closePasswords(false);
  closeReader(false);
  closePalette(false);
  closePopover(false);
  strip.dismissPreview();
  setOverlay(null);
  setSurface('reading');
}

// The new tree page stays up until the next frame says whether the page asked for opens a
// new tree: then the page stays until it commits, as a browser's new tab page does.
function uncoverForPage(seq = null) {
  if (seq !== null) S.navSeq = Math.max(S.navSeq, seq);
  if (S.surface !== 'start') { uncover(); return; }
  if (seq === null) {
    S.navSeq += 1;
    seq = S.navSeq;
    post({ t: 'nav-seq', seq });
  }
  S.leaveStartSeq = seq;
  if (S.startContext) setStartContext(null);
  tabPreview.close();
  closePasswords(false);
  closeReader(false);
  closePalette(false);
  closePopover(false);
  strip.dismissPreview();
  setOverlay(null);
}

function resetBookmarks() {
  S.bookmarkChoice = { kind: 'all' };
  S.bookmarkManual = false;
  S.bookmarkFoldersExpanded = false;
}

function focusStart() {
  post({ t: 'focus', target: 'chrome' });
  $('start-search').focus({ preventScroll: true });
  $('start').scrollTop = 0;
}

function renderPlaceholder() {
  const start = S.surface === 'start';
  $('strip-placeholder').hidden = !start;
  $('strip-placeholder').querySelector('span').textContent = startLabel();
  $('strip-track').hidden = start;
}

function bandHead(label, hint = '', mark = '') {
  return `<div class="band-head">${mark ? icon(mark) : ''}<span class="grow">${esc(label)}</span><span class="hint">${esc(hint)}</span></div>`;
}

function miniHtml(mini) {
  const edges = mini.edges.map((e) => `<path class="${e.wait ? 'wait' : ''}" d="M ${e.c[0]} C ${e.c[1]} ${e.c[2]} ${e.c[3]}"/>`).join('');
  const stub = mini.cut ? `<path class="wait" d="M -6 ${mini.s / 2} H 0"/>` : '';
  return `<span class="mt" style="width:${mini.w}px;height:${mini.h}px"><svg width="${mini.w}" height="${mini.h}">${edges}${stub}</svg>`
    + mini.nodes.map((n) => `<span class="mt-node${n.last ? ' last' : ''}${n.waiting ? ' waiting' : ''}" style="left:${n.x}px;top:${n.y}px">${fav(n.url ?? visit(n.id)?.url ?? '', !n.waiting, mini.s)}</span>`).join('') + '</span>';
}

const TREE_MENUS = {
  forest: (id) => forestMenu(id),
  tab: (id) => S.frame?.tabs.find((t) => t.id === id)?.menu,
  start: (id) => S.frame?.start?.shelf.find((c) => c.id === id)?.menu,
};

function treeCard(t, attrs) {
  return `<button class="tree-card" ${attrs} data-id="${t.id}" aria-label="${esc(t.name)}" title="${esc(t.tip)}">`
    + `<span class="pc-tree">${miniHtml(t.mini)}</span><span class="pc-foot"><span class="pc-name">${esc(t.title)}</span>`
    + (t.badge ? `<span class="badge">${esc(t.badge)}</span>` : '')
    + (t.waiting ? `<span class="count" title="${esc(t.waitingTip)}">${t.waiting}</span>` : '')
    + `</span>${t.page ? `<span class="pc-page">${esc(t.page)}</span>` : ''}<span class="pc-meta">${esc(t.meta)}</span></button>`;
}

function shelfBand(start) {
  if (!start.shelf.length) return '';
  return '<section>' + bandHead('Saved for later', '', 'forest')
    + '<div class="shelf-row">' + start.shelf.map((t) =>
      treeCard(t, 'data-start="tree"')).join('') + '</div></section>';
}

function suggestedBand(start) {
  const suggested = S.startContext?.branchTree ? start.suggested.filter(s => s.kind === 'page') : start.suggested;
  if (!suggested.length) return '';
  return '<section>' + bandHead('Suggested', 'From your history', 'spark') + '<div class="sg-row">' + suggested.map((s) => {
    const g = s.glyph;
    const glyph = s.kind === 'tree' ? miniHtml(g.mini) : s.kind === 'path' ? fav(g.first, true, 14) + '<i>→</i>' + fav(g.second, true, 14) : fav(g.url, true, 16);
    return `<div class="sg" style="grid-column:${s.slot + 1}"><button class="sg-main" data-start="suggestion" data-id="${esc(s.key)}" title="${esc(s.tip)}"><span class="sg-glyph ${s.kind}">${glyph}</span><span class="sg-text"><span class="sg-title">${esc(s.title)}</span><span class="sg-why">${esc(s.why)}</span></span></button><span class="sg-actions"><button class="sg-act" data-start="keep" data-id="${esc(s.key)}" title="Keep" aria-label="Keep">${icon('bookmark')}</button><button class="sg-act" data-start="decline" data-id="${esc(s.key)}" title="Stop suggesting this" aria-label="Stop suggesting this">${icon('close')}</button></span></div>`;
  }).join('') + '</div></section>';
}

function renderBookmarkButton() {
  const btn = $('bookmark-button');
  if (!btn) return;
  const bm = S.frame?.bookmark;
  const show = S.surface === 'reading' && !!bm?.canBookmark;
  const changed = btn.hidden === show;
  btn.hidden = !show;
  const saved = !!bm?.current;
  btn.setAttribute('aria-pressed', String(saved));
  const label = saved ? 'Edit bookmark' : 'Bookmark this page';
  btn.setAttribute('aria-label', label);
  setTooltip(btn, shortcutTitle(label, 'bookmark'));
  if (changed) fitTabs();
}

function findBookmark(id) {
  const numeric = Number(id);
  const items = S.frame?.start?.bookmarks?.items;
  if (items) {
    const found = items.find((item) => item.id === numeric);
    if (found) return found;
  }
  const cur = S.frame?.bookmark?.current;
  if (cur && cur.id === numeric) return cur;
  return null;
}

function openBookmarkEditor(anchor, { mode, bookmark = null, showUrl = true, defaultFolder = '' }) {
  const token = ++nextBookmarkToken;
  const data = {
    token,
    mode,
    pending: false,
    showUrl: !!showUrl,
    id: bookmark?.id ?? null,
    original: bookmark ? { url: bookmark.url, title: bookmark.title, folder: bookmark.folder } : null,
    url: bookmark?.url ?? '',
    title: bookmark?.title ?? '',
    folder: bookmark?.folder ?? defaultFolder ?? '',
    error: '',
    errorField: null,
  };
  openPopover('bookmark-editor', anchor, data);
  const target = showUrl ? $('bm-url') : $('bm-title');
  if (target) {
    target.focus();
    if (!showUrl && target.value) target.select();
  }
}

function scheduleBookmarkFocusAfterRemove(id) {
  if (S.surface !== 'start') return;
  const cards = [...$('start-content').querySelectorAll('.bm-main[data-start="bookmark"]')];
  const idx = cards.findIndex((el) => Number(el.dataset.id) === Number(id));
  if (idx < 0) return;
  const next = cards[idx + 1] ?? cards[idx - 1];
  pendingBookmarkFocus = next ? { kind: 'bookmark', id: next.dataset.id } : { kind: 'add' };
}

function bookmarkCountLabel(count) {
  return count === 1 ? '1 bookmark' : `${count} bookmarks`;
}

function findBookmarkFolder(name) {
  return S.frame?.start?.bookmarks?.folders?.find((f) => f.name === name) ?? null;
}

function openFolderRename(anchor, folder) {
  const data = {
    token: ++nextBookmarkToken,
    pending: false,
    from: folder.name,
    count: folder.count,
    value: folder.name,
    error: '',
  };
  openPopover('folder-rename', anchor, data);
  const input = $('bm-folder-name');
  if (input) {
    input.focus();
    input.select();
  }
}

function bookmarkFilter(b) {
  const choice = S.bookmarkChoice;
  if (choice.kind === 'folder' && !b.folders.some((folder) => folder.name === choice.name)) {
    return { kind: 'all' };
  }
  if (choice.kind === 'unfiled' && b.folders.length === 0) {
    return { kind: 'all' };
  }
  return choice;
}

function bookmarksBand(start) {
  const b = start.bookmarks;
  const filter = bookmarkFilter(b);
  const manual = S.bookmarkManual;
  const count = b.total > 0 && !b.folders.length ? `<span class="bm-count">${b.total}</span>` : '';
  const sort = b.total > 1
    ? `<button class="bm-sort" data-start="sort-bookmarks" title="${manual ? 'Show newest bookmarks first' : 'Use your drag-and-drop order'}">${icon('sort')}${manual ? 'Custom order' : 'Newest first'}</button>`
    : '';
  const activeFolder = filter.kind === 'folder' ? b.folders.find((f) => f.name === filter.name) : null;
  const folderControls = activeFolder
    ? `<button class="bm-folder-btn" data-start="rename-folder" data-id="${esc(activeFolder.name)}" title="Rename folder" aria-label="Rename folder ${esc(activeFolder.name)}">${icon('pencil')}<span>Rename</span></button>`
      + `<button class="bm-folder-btn bm-folder-delete" data-start="delete-folder" data-id="${esc(activeFolder.name)}" title="Delete folder" aria-label="Delete folder ${esc(activeFolder.name)} and its ${bookmarkCountLabel(activeFolder.count)}">${icon('close')}<span>Delete folder</span></button>`
    : '';
  const head = `<div class="band-head">${icon('bookmark')}<span>Bookmarks</span>${count}<span class="grow"></span>${folderControls}${sort}`
    + `<button class="bm-add-btn" data-start="add-bookmark" aria-label="Add bookmark">${icon('plus')} Add</button></div>`;
  if (b.empty) {
    return '<section class="bm-band">' + head
      + `<div class="bookmark-hint">${esc(S.keyboard?.bookmarkHint)}</div></section>`;
  }
  let tabsHtml = '';
  if (b.folders.length > 0) {
    const tabs = [
      { kind: 'all', label: 'All', count: b.total },
      { kind: 'unfiled', label: 'Unfiled', count: b.unfiledCount },
    ];
    const visibleFolders = S.bookmarkFoldersExpanded ? b.folders : b.folders.slice(0, 10);
    if (filter.kind === 'folder' && !visibleFolders.some((f) => f.name === filter.name)) {
      const active = b.folders.find((f) => f.name === filter.name);
      if (active) visibleFolders.push(active);
    }
    for (const f of visibleFolders) tabs.push({ kind: 'folder', name: f.name, label: f.name, count: f.count });
    const isActive = (t) => t.kind === filter.kind && (t.kind !== 'folder' || t.name === filter.name);
    tabsHtml = '<div class="bm-folders" role="tablist" aria-label="Bookmark folders">'
      + tabs.map((t) => {
        const selected = isActive(t);
        const folderAttr = t.kind === 'folder' ? ` data-bm-folder="${esc(t.name)}"` : '';
        return `<button class="bm-folder-tab" role="tab" data-bm-filter="${t.kind}"${folderAttr} aria-selected="${selected}" tabindex="${selected ? 0 : -1}"><span>${esc(t.label)}</span><i>${t.count}</i></button>`;
      }).join('')
      + (b.folders.length > 10
        ? `<button class="bm-folder-more" data-start="toggle-bookmark-folders">${S.bookmarkFoldersExpanded ? 'Show fewer folders' : `Show all ${b.folders.length} folders`}</button>`
        : '')
      + '</div>';
  }
  const filtered = filter.kind === 'all' ? [...b.items]
    : filter.kind === 'unfiled' ? b.items.filter((r) => r.folder === null)
    : b.items.filter((r) => r.folder === filter.name);
  if (filter.kind === 'unfiled' && filtered.length === 0) {
    return `<section class="bm-band">${head}${tabsHtml}<div class="bm-folder-empty"><div class="hint-line">No unfiled bookmarks yet. Drag a bookmark here or click + Add.</div></div></section>`;
  }
  if (manual) filtered.sort((a, b) => a.order - b.order);
  const cards = filtered.map((r) => {
    const meta = filter.kind === 'all' && r.folder ? `${r.host} · ${r.folder}` : r.host;
    return `<div class="bm-card" data-bm-id="${r.id}">`
      + `<button class="bm-main" draggable="true" data-start="bookmark" data-id="${r.id}" title="${esc(r.label + '\n' + r.url)}">`
      + `<span class="bm-fav">${fav(r.url, true, 20, true)}</span>`
      + `<span class="bm-text"><span class="bm-title">${esc(r.label)}</span><span class="bm-meta">${esc(meta)}</span></span>`
      + '</button>'
      + '<span class="bm-actions">'
      + `<button class="bm-act" data-start="edit-bookmark" data-id="${r.id}" title="Edit bookmark" aria-label="Edit ${esc(r.label)}">${icon('pencil')}</button>`
      + `<button class="bm-act" data-start="remove-bookmark" data-id="${r.id}" title="Remove bookmark" aria-label="Remove ${esc(r.label)}">${icon('close')}</button>`
      + '</span></div>';
  }).join('');
  return `<section class="bm-band">${head}${tabsHtml}<div class="bm-grid" data-order="${manual ? 'manual' : 'recent'}">${cards}</div></section>`;
}

function continueBand({ continuations: cards }) {
  if (!cards?.length) return '';
  const tree = cards.find(t => t.id === S.continueTree) ?? cards[0];
  const head = `<div class="band-head">${icon('forest')}<span class="grow">Continue</span>
    <button class="continue-toggle" data-start="toggle-continue" aria-expanded="${!S.continueHidden}">${S.continueHidden ? 'Show' : 'Hide'} ${icon('chevron')}</button></div>`;
  if (S.continueHidden) return `<section>${head}</section>`;
  const meta = t => esc([t.device, t.when].filter(Boolean).join(' · '));
  const open = (p, cls, content) => `<button data-start="continue-page" data-tree="${tree.id}" data-id="${p.id}" class="${cls}" title="${esc(p.name)}">${content}</button>`;
  const page = (p, label) => open(p, 'continue-page' + (label === 'Last open' ? ' last' : ''),
    `${fav(p.url, label !== 'Waiting', 16)}<span>${esc(p.name)}</span><small>${label}</small>${icon('forward')}`);
  const root = tree.source ? page(tree.source, '') : page(tree.resume, 'Last open');
  const children = (tree.source ? page(tree.resume, 'Last open') : '') + tree.related.map(p => page(p, 'Waiting')).join('');
  const other = tree.other.length ? '<small class="continue-elsewhere">Elsewhere in this tree</small>' + tree.other.map(p => page(p, 'Waiting')).join('') : '';
  const more = tree.waiting - tree.related.length - tree.other.length;
  const rows = cards.filter(t => t !== tree).map(t =>
    `<button data-start="preview-continue" data-id="${t.id}" class="continue-preview" title="Preview ${esc(t.name)}">
      ${miniHtml(t.mini)}<span><b>${esc(t.name)}</b><small>${esc(t.resume.name)}</small></span>
      ${t.waiting ? `<small class="continue-count">${t.waiting} waiting</small>` : ''}<small>${meta(t)}</small>${icon('forward')}</button>`).join('');
  return `<section class="continue-band">${head}
    <div class="continue-card">
      <div class="continue-summary">
        <div><small>${meta(tree)}</small><b title="${esc(tree.name)}">${esc(tree.name)}</b></div>
        <button data-start="tree-note" class="continue-note" data-id="${tree.id}" title="${esc(tree.note || 'Add a note')}">${icon('file')}<span>${esc(tree.note || 'Add a note')}</span></button>
        ${open(tree.resume, 'continue-primary', (tree.device ? 'Continue here' : 'Resume') + icon('forward'))}
      </div>
      <div class="continue-fork">${root}
        ${tree.excerpt ? `<div class="continue-quote">“${esc(tree.excerpt)}”</div>` : ''}
        ${children ? `<div class="continue-children">${children}</div>` : ''}${other}
        ${more > 0 ? `<small class="continue-elsewhere">${more} more waiting</small>` : ''}
      </div>
    </div>${rows}</section>`;
}

const BANDS = [continueBand, bookmarksBand, shelfBand, suggestedBand];
const START = {
  'toggle-continue': { open: () => {
    S.continueHidden = !S.continueHidden;
    renderStart();
  } },
  'preview-continue': { open: id => {
    S.continueTree = id;
    renderStart();
    $('start-content').querySelector('.continue-primary')?.focus({ preventScroll: true });
  } },
  'continue-page': { open: (page, el) => {
    uncoverForPage();
    intent('continue-page', { tree: el.dataset.tree, page });
  } },
  'tree-note': { open: (id, el) => {
    const tree = S.frame.start.continuations.find(t => t.id === id);
    if (tree) openPopover('tree-note', el, { id, text: tree.note ?? '' });
  } },
  bookmark: { open: (id) => { openStartItem('open-bookmark', { id: Number(id) }); }, menu: 'bookmark' },
  'add-bookmark': { open: (_, el) => {
    const filter = S.frame?.start?.bookmarks ? bookmarkFilter(S.frame.start.bookmarks) : { kind: 'all' };
    const defaultFolder = filter.kind === 'folder' ? filter.name : '';
    openBookmarkEditor(el, { mode: 'add', showUrl: true, defaultFolder });
  } },
  'rename-folder': { open: (name, el) => {
    const folder = findBookmarkFolder(name);
    if (folder) openFolderRename(el, folder);
  } },
  'delete-folder': { open: (name) => {
    if (findBookmarkFolder(name)) intent('bookmark', { action: 'remove-folder', folder: name });
  } },
  'edit-bookmark': { open: (id, el) => {
    const bm = findBookmark(id);
    if (bm) openBookmarkEditor(el, { mode: 'edit', bookmark: bm, showUrl: true });
  } },
  'remove-bookmark': { open: (id) => {
    scheduleBookmarkFocusAfterRemove(Number(id));
    intent('bookmark', { action: 'remove', id: Number(id) });
  } },
  'sort-bookmarks': { open: () => {
    S.bookmarkManual = !S.bookmarkManual;
    S.startPaint = null;
    renderStart();
  } },
  'toggle-bookmark-folders': { open: () => {
    S.bookmarkFoldersExpanded = !S.bookmarkFoldersExpanded;
    S.startPaint = null;
    renderStart();
  } },
  tree: { open: (id) => openTree(id), menu: 'tree' },
  suggestion: { open: (key) => { openStartItem('open-suggestion', { key }); } },
  keep: { open: (key) => intent('keep-suggestion', { key }) },
  decline: { open: (key) => intent('decline-suggestion', { key }) },
};

function helpDrawing(kind) {
  const page = { url: 'canopy://page', live: false, dot: null };
  if (kind === 'waiting') return markedFav({ ...page, dot: 'queued' }, 16);
  if (kind === 'unread') return markedFav({ ...page, dot: 'queued', loaded: true }, 16);
  if (kind === 'live') return markedFav({ ...page, live: true }, 16);
  if (kind === 'row') {
    return '<svg width="62" height="22" viewBox="0 0 62 22" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round">'
      + '<rect x="1" y="5" width="14" height="12" rx="3.5" stroke-width="1.3"/>'
      + '<path d="M18 9l2.5 2-2.5 2" stroke-width="1.3"/>'
      + '<rect x="24" y="5" width="14" height="12" rx="3.5" stroke-width="1.3"/>'
      + '<path d="M41 9l2.5 2-2.5 2" stroke-width="1.3"/>'
      + '<rect x="47" y="5" width="14" height="12" rx="3.5" stroke="var(--green)" fill="var(--green-soft)" stroke-width="1.3"/>'
      + '</svg>';
  }
  if (kind === 'column') return icon('column');
  if (kind === 'menu') return icon('file');
  if (kind === 'settle') return icon('close');
  return miniHtml({ w: 62, h: 22, s: 14, cut: false,
    nodes: [{ x: 0, y: 4, url: page.url }, { x: 40, y: 4, url: page.url, last: true }],
    edges: [{ c: ['14 11', '25 11', '25 11', '40 11'] }] });
}

function renderHelp() {
  const box = $('trees-help');
  box.hidden = !S.frame?.treesHelp;
  const mode = S.layout?.mode ?? S.frame?.chromeMode ?? 'left';
  const raw = S.keyboard?.help;
  const help = raw?.[mode] ?? raw;
  if (!help) return;
  const paintKey = `${mode}:${S.keyboard?.revision ?? ''}`;
  if (box.__paintKey === paintKey && box.__paint === help) return;
  box.__paintKey = paintKey;
  box.__paint = help;
  const expanded = $('trees-help-title')?.getAttribute('aria-expanded') === 'true';
  box.innerHTML = `<div class="help-head"><button id="trees-help-title" aria-expanded="${expanded}" aria-controls="trees-help-body">${icon('chevron')}${esc(help.title)}</button><button id="trees-help-dismiss" aria-label="Dismiss tree help" title="Dismiss tree help">${icon('close')}</button></div>`
    + '<div id="trees-help-body"><ol>' + help.lines.map((line) => `<li><span class="help-drawing" aria-hidden="true">${helpDrawing(line.mark)}</span><span>${esc(line.text)}</span></li>`).join('') + '</ol>'
    + '<div class="help-legend" aria-label="Page marks">' + help.legend.map((group) => `<span class="help-legend-group">${group.map((item) => `<span class="help-legend-mark"><i aria-hidden="true">${helpDrawing(item.mark)}</i>${esc(item.text)}</span>`).join('')}</span>`).join('') + '</div></div>';
  $('trees-help-title').onclick = (event) => {
    const button = event.currentTarget;
    button.setAttribute('aria-expanded', String(button.getAttribute('aria-expanded') !== 'true'));
  };
  $('trees-help-dismiss').onclick = () => { intent('trees-help', { show: false }); focusStart(); };
}

function renderStart() {
  renderHelp();
  if (!S.frame?.start || S.surface !== 'start') return;
  const paint = JSON.stringify({
    start: S.frame.start,
    continueTree: S.continueTree,
    continueHidden: S.continueHidden,
    branch: !!S.startContext?.branchTree,
    effectiveFilter: bookmarkFilter(S.frame.start.bookmarks),
    manual: S.bookmarkManual,
    foldersExpanded: S.bookmarkFoldersExpanded,
  });
  if (S.startPaint === paint) return;
  S.startPaint = paint;
  const focused = document.activeElement?.closest('[data-start], [data-bm-filter]');
  const anchor = S.popover?.anchor.closest('[data-start], [data-bm-filter]');
  const find = (el) => el && [...$('start-content').querySelectorAll('[data-start]')].find((n) => n.dataset.start === el.dataset.start && n.dataset.id === el.dataset.id);
  const findTab = (el) => el?.dataset.bmFilter && [...$('start-content').querySelectorAll('[data-bm-filter]')].find(
    (n) => n.dataset.bmFilter === el.dataset.bmFilter && (n.dataset.bmFolder ?? '') === (el.dataset.bmFolder ?? '')
  );
  $('start-content').innerHTML = BANDS.map((band) => band(S.frame.start)).join('');
  if (pendingBookmarkFocus) {
    const want = pendingBookmarkFocus;
    pendingBookmarkFocus = null;
    const next = want.kind === 'bookmark'
      ? $('start-content').querySelector(`.bm-main[data-start="bookmark"][data-id="${want.id}"]`)
      : null;
    (next ?? $('start-content').querySelector('[data-start="add-bookmark"]') ?? $('start-search'))?.focus();
  } else if (focused) {
    const next = findTab(focused) ?? find(focused);
    if (next) next.focus(); else focusStart();
  }
  if (anchor) {
    const next = findTab(anchor) ?? find(anchor);
    if (next) {
      S.popover.anchor = next;
      setTooltip(next, next.getAttribute('title'));
    } else if (!S.popover.form) closePopover(false);
  }
}

// ---------- reader ----------

function showReader(html, list) {
  if (!S.reader) rememberFocus('reader');
  closePalette(false);
  closePopover(false);
  strip.dismissPreview();
  const box = $('reader-box');
  box.className = `reader-box${list ? ' list' : ''}`;
  box.innerHTML = html + `<button class="icon-button reader-close" aria-label="Close">${icon('close')}</button>`;
  box.querySelector('.reader-close').addEventListener('click', closeReader);
  S.reader = true;
  $('reader').hidden = false;
  post({ t: 'focus', target: 'chrome' });
  box.querySelector('.reader-close').focus();
  syncLayer();
}

function closeReader(restoreFocus = true) {
  if (!S.reader) return;
  S.reader = null;
  $('reader').hidden = true;
  if (restoreFocus) returnFocus('reader');
  syncLayer();
}
$('reader').querySelector('.scrim').addEventListener('mousedown', closeReader);

// ---------- keyboard shortcuts ----------

function shortcutEditorAct(action, detail = {}) {
  if (!S.keyboard) return;
  intent('shortcuts', { action, session: S.keyboard.editor?.session ?? null, revision: S.keyboard.revision, ...detail });
}

function shortcutQuery(text) {
  return text.toLowerCase().replace(/\bcontrol\b/g, 'ctrl').replace(/\+(?!\s*$)/g, ' ').replace(/\s+/g, ' ').trim();
}

function shortcutRow(row, phase) {
  const target = phase.command === row.id ? phase : null;
  const recording = target?.kind === 'recording';
  const label = (slot, fallback) => recording && target.slot === slot ? 'Press keys' : fallback;
  const recordName = (slot, fallback) => recording && target.slot === slot ? `Press keys for ${row.name}` : fallback;
  const keys = row.keys.map((key, index) => row.editable
    ? `<button class="shortcut-editor-key" data-key="key-${index}" data-shortcut-action="record" data-slot="${index}"${recording && target.slot === index ? ' data-capturing' : ''}
        aria-label="${esc(recordName(index, `Change ${key.text} for ${row.name}`))}">${kbd(label(index, key.chip))}</button>`
    : kbd(key.chip)).join('');
  const add = row.editable
    ? `<button class="action" data-key="add" data-shortcut-action="record"${recording && target.slot === null ? ' data-capturing' : ''} aria-label="${esc(recordName(null, `Add shortcut for ${row.name}`))}">${label(null, 'Add')}</button>`
    : '';
  const reset = row.changed
    ? `<button class="action" data-key="reset" data-shortcut-action="reset" aria-label="${esc(`Reset shortcuts for ${row.name}`)}">Reset</button>`
    : '';
  const status = recording
    ? `<div class="shortcut-editor-status" data-key="status" role="status">${esc(target.explanation ?? `${shortcut('escape', 'chip')} cancels.`)}</div>`
    : target?.kind === 'conflict'
      ? `<div class="shortcut-editor-status" data-key="status" role="group" aria-label="Shortcut conflict">
          <span data-key="message" role="status">${esc(`${target.key} is used by ${target.owner}.`)}</span>
          <button class="action" data-key="move" data-shortcut-action="move-here">Move it here</button>
          <button class="action" data-key="cancel" data-shortcut-action="cancel">Cancel</button>
        </div>`
      : '';
  const name = row.editable ? row.name : `${row.name}, ${row.keys[0].text}. Cannot be changed.`;
  return `<div class="shortcut-editor-row" role="group" aria-label="${esc(name)}" data-key="${row.id}" data-shortcut-row="${row.id}"${target ? ' data-pending' : ''}${row.editable ? '' : ' tabindex="0"'}>
    <span data-key="name">${esc(row.name)}</span>
    <div class="shortcut-editor-keys" data-key="keys">${keys || '<span class="shortcut-editor-note" data-key="note">Unassigned</span>'}${row.editable ? '' : '<span class="shortcut-editor-note" data-key="note">Cannot be changed</span>'}${add}${reset}</div>${status}
  </div>`;
}

function paintShortcutEditor(editor, before, restoreFocus) {
  const dialog = $('shortcut-editor');
  if (!editor) {
    if (dialog.hidden) return;
    dialog.hidden = true;
    if (restoreFocus) returnFocus('shortcuts');
    else focusReturns.delete('shortcuts');
    syncLayer();
    return;
  }
  const search = $('shortcut-editor-search');
  const opening = dialog.hidden;
  if (opening) {
    rememberFocus('shortcuts', $('settings-button'));
    closePopover(false);
    closePalette(false);
    closeReader(false);
    strip.dismissPreview();
    search.value = '';
    dialog.hidden = false;
    dialog.querySelector('.shortcut-editor-scroll').scrollTop = 0;
  }
  const focused = document.activeElement;
  const lastRow = focused?.closest('[data-shortcut-row]');
  const footer = $('shortcut-editor-footer');
  const wasInFooter = footer.contains(focused);
  const query = shortcutQuery(search.value);
  const html = editor.groups.map(group => {
    const rows = group.rows.filter(row => editor.phase.command === row.id
      || row.terms.some(term => shortcutQuery(term).includes(query)));
    return rows.length ? `<section class="shortcut-editor-group" data-key="${esc(group.name)}">
      <h3 class="menu-heading" data-key="name">${esc(group.name)}</h3>
      ${rows.map(row => shortcutRow(row, editor.phase)).join('')}
    </section>` : '';
  }).join('');
  patchChildren($('shortcut-editor-rows'), html);
  $('shortcut-editor-empty').hidden = !!html;
  const confirming = editor.phase.kind === 'confirm-reset-all';
  patchChildren(footer, confirming
    ? `<span role="status" data-key="question">Reset every shortcut to its default?</span>
       <button class="action" data-key="confirm" data-shortcut-action="confirm-reset-all">Reset all</button>
       <button class="action" data-key="cancel" data-shortcut-action="cancel">Cancel</button>`
    : `<button class="action" data-key="ask" data-shortcut-action="ask-reset-all"${editor.anyChanged ? '' : ' disabled'}>Reset all</button>`);
  for (const el of [search, $('shortcut-editor-close'), dialog.querySelector('.shortcut-editor-scroll')]) el.inert = confirming;

  let next;
  if (opening) next = search;
  else if (confirming && before?.phase.kind !== editor.phase.kind) next = footer.querySelector('[data-key="cancel"]');
  else if (editor.phase.kind === 'conflict' && before?.phase.kind !== editor.phase.kind) next = dialog.querySelector('[data-key="move"]');
  else if (before?.phase.kind === 'conflict' && editor.phase.kind === 'idle') {
    const slot = before.phase.slot;
    next = lastRow?.querySelector(slot === null ? '[data-key="add"]' : `[data-key="key-${slot}"]`);
  } else if (before?.phase.kind === 'recording' && editor.phase.kind === 'idle' && focused?.dataset.key === 'add') {
    const oldRow = before.groups.flatMap(group => group.rows).find(row => row.id === before.phase.command);
    next = lastRow?.querySelector(`[data-key="key-${oldRow.keys.length}"]`);
  }
  if (!next && (!dialog.contains(document.activeElement) || document.activeElement.disabled)) {
    if (lastRow?.isConnected) {
      const chips = lastRow.querySelectorAll('[data-slot]');
      next = (focused.dataset.key === 'reset' ? chips[0] : [...chips].at(-1)) ?? lastRow.querySelector('[data-key="add"]');
    } else if (wasInFooter && editor.anyChanged) next = footer.querySelector('[data-key="ask"]');
    else next = search;
  }
  if (next) (next.isConnected ? next : search).focus();
  if (opening) syncLayer();
}

const shortcutEditor = $('shortcut-editor');
$('shortcut-editor-close').innerHTML = icon('close');
$('shortcut-editor-search').addEventListener('input', () => {
  const editor = S.keyboard.editor;
  paintShortcutEditor(editor, editor, false);
});
shortcutEditor.querySelector('.scrim').addEventListener('mousedown', event => {
  if (event.button === 0) shortcutEditorAct('scrim');
});
shortcutEditor.addEventListener('click', event => {
  const button = event.target.closest('button[data-shortcut-action]');
  if (!button) return;
  button.focus({ preventScroll: true });
  const command = button.closest('[data-shortcut-row]')?.dataset.shortcutRow;
  const slot = button.hasAttribute('data-slot') ? Number(button.dataset.slot) : null;
  shortcutEditorAct(button.dataset.shortcutAction, { command, slot });
});
shortcutEditor.addEventListener('keydown', event => {
  const editor = S.keyboard.editor;
  const footer = $('shortcut-editor-footer');
  if (tabKey(event)) {
    const controls = controlsIn(editor.phase.kind === 'confirm-reset-all' ? footer : shortcutEditor);
    const index = controls.indexOf(document.activeElement);
    const next = index < 0 ? (event.shiftKey ? controls.length - 1 : 0) : (index + (event.shiftKey ? controls.length - 1 : 1)) % controls.length;
    controls[next]?.focus();
    event.preventDefault();
    return;
  }
  if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  const target = event.target;
  const row = target.closest('[data-shortcut-row]');
  if (['Delete', 'Backspace'].includes(event.key) && target.hasAttribute('data-slot')) {
    event.preventDefault();
    if (!event.repeat) shortcutEditorAct('remove', { command: row.dataset.shortcutRow, index: Number(target.dataset.slot) });
    return;
  }
  if (!['ArrowDown', 'ArrowUp', 'ArrowLeft', 'ArrowRight'].includes(event.key) || editor.phase.kind === 'confirm-reset-all') return;
  const rows = [...shortcutEditor.querySelectorAll('[data-shortcut-row]')];
  const rowControls = el => el.tabIndex === 0 ? [el] : controlsIn(el);
  let next;
  if (target === $('shortcut-editor-search')) {
    if (event.key === 'ArrowDown' && rows.length) next = rowControls(rows[0])[0];
  } else if (row) {
    const controls = rowControls(row);
    const column = controls.indexOf(target);
    if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
      next = controls[column + (event.key === 'ArrowLeft' ? -1 : 1)];
    } else {
      const other = rows[rows.indexOf(row) + (event.key === 'ArrowUp' ? -1 : 1)];
      if (other) {
        const choices = rowControls(other);
        next = choices[Math.min(column, choices.length - 1)];
      } else next = event.key === 'ArrowUp' ? $('shortcut-editor-search') : controlsIn(footer)[0];
    }
  } else if (event.key === 'ArrowUp' && footer.contains(target) && rows.length) {
    next = rowControls(rows.at(-1))[0];
  } else if (event.key === 'ArrowDown' && target === $('shortcut-editor-close')) next = $('shortcut-editor-search');
  if (next) {
    event.preventDefault();
    next.focus();
  }
});

const when = (at) => new Date(at).toLocaleString(undefined, { day: '2-digit', month: 'short', year: 'numeric', hour: '2-digit', minute: '2-digit' });

// ---------- passwords modal ----------

const passwordsModal = $('passwords-modal');
$('passwords-close').innerHTML = icon('close');

function passwordsSourceLabel(source) {
  if (!source || source === 'canopy') return '';
  if (source.startsWith('chrome')) return 'Imported from Chrome';
  return `Imported (${source})`;
}

function clearRevealedPassword(rerender = true) {
  const revealed = S.passwords.revealed;
  if (!revealed) return;
  clearTimeout(revealed.timer);
  S.passwords.revealed = null;
  for (const el of passwordsModal.querySelectorAll('.passwords-revealed')) el.textContent = '';
  if (rerender && S.passwords.open) renderPasswordsModal();
}

function openPasswordsModal() {
  rememberFocus('passwords', $('settings-button'));
  closePopover(false);
  closePalette(false);
  closeReader(false);
  strip.dismissPreview();
  S.passwords.open = true;
  S.passwords.query = '';
  S.passwords.form = null;
  S.passwords.exportConfirm = false;
  S.passwords.importPreview = null;
  clearRevealedPassword(false);
  $('passwords-search').value = '';
  passwordsModal.hidden = false;
  passwordsModal.querySelector('.passwords-scroll').scrollTop = 0;
  renderPasswordsModal();
  syncLayer();
  post({ t: 'focus', target: 'chrome' });
  post({ t: 'passwords', action: 'open' });
  $('passwords-search').focus();
}

function closePasswords(restoreFocus = true) {
  if (!S.passwords.open) return;
  S.passwords.open = false;
  S.passwords.form = null;
  S.passwords.exportConfirm = false;
  S.passwords.importPreview = null;
  clearRevealedPassword(false);
  $('passwords-form-password').value = '';
  passwordsModal.hidden = true;
  post({ t: 'passwords', action: 'close' });
  if (restoreFocus) returnFocus('passwords');
  else focusReturns.delete('passwords');
  syncLayer();
}

function openPasswordsForm(mode, entry = null) {
  S.passwords.exportConfirm = false;
  S.passwords.form = mode === 'edit' && entry
    ? { mode: 'edit', id: entry.id, origin: entry.origin, username: entry.username }
    : { mode: 'add', id: null, origin: '', username: '' };
  $('passwords-form-title').textContent = mode === 'edit' ? 'Edit login' : 'Add login';
  $('passwords-form-origin').value = S.passwords.form.origin;
  $('passwords-form-username').value = S.passwords.form.username;
  const pw = $('passwords-form-password');
  pw.value = '';
  pw.type = 'password';
  pw.placeholder = mode === 'edit' ? 'Leave empty to keep current password' : 'Password';
  $('passwords-form-toggle').textContent = 'Show';
  const err = $('passwords-form-error');
  err.textContent = '';
  err.hidden = true;
  renderPasswordsModal();
  $('passwords-form-origin').focus();
}

function closePasswordsForm() {
  if (!S.passwords.form) return;
  S.passwords.form = null;
  $('passwords-form-password').value = '';
  $('passwords-form-password').type = 'password';
  $('passwords-form-toggle').textContent = 'Show';
  $('passwords-form-error').hidden = true;
  renderPasswordsModal();
  $('passwords-search').focus();
}

function passwordSummary(settings) {
  if (!settings || settings.activeMode === 'unavailable') return 'Unavailable';
  if (settings.activeMode === 'off') return 'Off';
  return settings.activeName || 'Unavailable';
}

function renderPasswordsModal() {
  const st = S.passwords;
  const notice = $('passwords-notice');
  if (!st.available) {
    notice.textContent = 'Canopy vault is unavailable on this computer.';
    notice.hidden = false;
  } else if (st.activeMode === 'off' || (!st.providerIsVault && !st.provider)) {
    notice.textContent = 'This list manages Canopy vault. Autofill is off.';
    notice.hidden = false;
  } else if (!st.providerIsVault && st.provider) {
    notice.textContent = `This list manages Canopy vault. Autofill currently uses ${st.provider}.`;
    notice.hidden = false;
  } else if (st.held > 0) {
    notice.textContent = `${st.held} synced ${st.held === 1 ? 'item is' : 'items are'} waiting for your vault key.`;
    notice.hidden = false;
  } else {
    notice.hidden = true;
  }

  $('passwords-add-btn').disabled = !st.available;
  $('passwords-import-btn').disabled = !st.available;
  $('passwords-export-btn').disabled = !st.available;
  $('passwords-export-confirm').hidden = !st.exportConfirm;
  const preview = st.importPreview;
  const importBanner = $('passwords-import-confirm');
  if (preview) {
    const parts = [];
    if (preview.newCount > 0) parts.push(`${preview.newCount} new`);
    if (preview.conflictCount > 0) parts.push(`${preview.conflictCount} already exist`);
    if (preview.skippedInvalid > 0) parts.push(`${preview.skippedInvalid} invalid skipped`);
    $('passwords-import-summary').textContent = preview.totalRows > 0
      ? `${preview.fileName}: ${parts.join(', ')}.`
      : `No importable logins found in ${preview.fileName}${preview.skippedInvalid > 0 ? ` (${preview.skippedInvalid} invalid skipped)` : ''}.`;
    const skipBtn = $('passwords-import-skip-btn');
    const overwriteBtn = $('passwords-import-overwrite-btn');
    skipBtn.hidden = preview.totalRows === 0 || (preview.newCount === 0 && preview.conflictCount > 0);
    skipBtn.textContent = preview.conflictCount > 0 ? 'Import (keep existing)' : 'Import';
    overwriteBtn.hidden = preview.conflictCount === 0;
    overwriteBtn.textContent = preview.newCount > 0 ? 'Import & overwrite existing' : 'Overwrite existing';
    importBanner.hidden = false;
  } else {
    importBanner.hidden = true;
  }
  $('passwords-form').hidden = !st.form;

  const rowsHtml = st.entries.map((entry) => {
    const badge = passwordsSourceLabel(entry.source);
    const isRevealed = st.revealed && st.revealed.id === entry.id;
    return `<div class="passwords-row" role="listitem" data-key="pw-${entry.id}" data-pw-id="${entry.id}">`
      + '<div class="passwords-meta">'
      + `<div class="passwords-site-line"><span class="passwords-site" title="${esc(entry.origin)}">${esc(entry.site)}</span>`
      + (badge ? `<span class="passwords-badge">${esc(badge)}</span>` : '')
      + '</div>'
      + `<div class="passwords-user">${esc(loginLabel(entry.username))}</div>`
      + (isRevealed ? `<code class="passwords-revealed" data-pw-secret="${entry.id}">${esc(st.revealed.password)}</code>` : '')
      + '</div>'
      + '<div class="passwords-actions">'
      + `<button class="action" data-pw-action="copy-password" data-pw-id="${entry.id}">Copy password</button>`
      + `<button class="action" data-pw-action="${isRevealed ? 'hide' : 'reveal'}" data-pw-id="${entry.id}">${isRevealed ? 'Hide' : 'Reveal'}</button>`
      + `<button class="action" data-pw-action="edit" data-pw-id="${entry.id}">Edit</button>`
      + `<button class="action" data-pw-action="delete" data-pw-id="${entry.id}">Delete</button>`
      + '</div></div>';
  }).join('');
  patchChildren($('passwords-rows'), rowsHtml);
  const empty = $('passwords-empty');
  empty.hidden = st.entries.length > 0;
  empty.textContent = st.query.trim() ? 'No matching logins' : 'No saved logins';

  const neverSection = $('passwords-never');
  neverSection.hidden = st.neverSave.length === 0;
  const neverHtml = st.neverSave.map((item) => `<div class="passwords-never-row" data-key="never-${esc(item.origin)}">`
    + `<span title="${esc(item.origin)}">${esc(item.site)}</span>`
    + `<button class="action" data-pw-allow="${esc(item.origin)}">Remove</button>`
    + '</div>').join('');
  patchChildren($('passwords-never-rows'), neverHtml);
}

$('passwords-close').addEventListener('click', () => closePasswords(true));
passwordsModal.querySelector('.scrim').addEventListener('mousedown', (event) => {
  if (event.button === 0) closePasswords(true);
});
$('passwords-add-btn').addEventListener('click', () => openPasswordsForm('add'));
$('passwords-import-btn').addEventListener('click', () => {
  S.passwords.form = null;
  S.passwords.exportConfirm = false;
  renderPasswordsModal();
  post({ t: 'passwords', action: 'import-csv' });
});
$('passwords-import-skip-btn').addEventListener('click', () => {
  post({ t: 'passwords', action: 'confirm-import-csv', policy: 'skip' });
});
$('passwords-import-overwrite-btn').addEventListener('click', () => {
  post({ t: 'passwords', action: 'confirm-import-csv', policy: 'overwrite' });
});
$('passwords-import-cancel-btn').addEventListener('click', () => {
  post({ t: 'passwords', action: 'cancel-import-csv' });
});
$('passwords-export-btn').addEventListener('click', () => {
  S.passwords.form = null;
  S.passwords.exportConfirm = !S.passwords.exportConfirm;
  renderPasswordsModal();
  if (S.passwords.exportConfirm) $('passwords-export-cancel-btn').focus();
});
$('passwords-export-cancel-btn').addEventListener('click', () => {
  S.passwords.exportConfirm = false;
  renderPasswordsModal();
  $('passwords-export-btn').focus();
});
$('passwords-export-confirm-btn').addEventListener('click', () => {
  S.passwords.exportConfirm = false;
  renderPasswordsModal();
  post({ t: 'passwords', action: 'export-csv' });
});
$('passwords-form-toggle').addEventListener('click', () => {
  const input = $('passwords-form-password');
  const showing = input.type === 'text';
  input.type = showing ? 'password' : 'text';
  $('passwords-form-toggle').textContent = showing ? 'Show' : 'Hide';
});
$('passwords-form-cancel').addEventListener('click', () => closePasswordsForm());
$('passwords-form').addEventListener('submit', (event) => {
  event.preventDefault();
  const form = S.passwords.form;
  if (!form) return;
  const origin = $('passwords-form-origin').value;
  const username = $('passwords-form-username').value;
  const password = $('passwords-form-password').value;
  if (form.mode === 'add') {
    post({ t: 'passwords', action: 'add', origin, username, password });
  } else {
    post({ t: 'passwords', action: 'update', id: form.id, origin, username, password });
  }
});
$('passwords-search').addEventListener('input', () => {
  clearRevealedPassword(false);
  S.passwords.query = $('passwords-search').value;
  post({ t: 'passwords', action: 'search', query: S.passwords.query });
});
passwordsModal.addEventListener('click', (event) => {
  const allow = event.target.closest('button[data-pw-allow]');
  if (allow) {
    post({ t: 'passwords', action: 'allow-save', origin: allow.dataset.pwAllow });
    return;
  }
  const btn = event.target.closest('button[data-pw-action]');
  if (!btn) return;
  const id = Number(btn.dataset.pwId);
  const action = btn.dataset.pwAction;
  if (action === 'copy-password') post({ t: 'passwords', action: 'copy-password', id });
  else if (action === 'reveal') post({ t: 'passwords', action: 'reveal', id });
  else if (action === 'hide') clearRevealedPassword(true);
  else if (action === 'edit') {
    const entry = S.passwords.entries.find((e) => e.id === id);
    if (entry) openPasswordsForm('edit', entry);
  } else if (action === 'delete') {
    if (S.passwords.revealed?.id === id) clearRevealedPassword(false);
    post({ t: 'passwords', action: 'delete', id });
  }
});
passwordsModal.addEventListener('keydown', (event) => {
  if (tabKey(event)) {
    const controls = controlsIn(passwordsModal);
    const index = controls.indexOf(document.activeElement);
    const next = index < 0 ? (event.shiftKey ? controls.length - 1 : 0)
      : (index + (event.shiftKey ? controls.length - 1 : 1)) % controls.length;
    controls[next]?.focus();
    event.preventDefault();
  }
});
window.addEventListener('blur', () => clearRevealedPassword(true));
document.addEventListener('visibilitychange', () => { if (document.hidden) clearRevealedPassword(true); });

// ---------- find bar ----------

/// The count shows only for the query in the field; a newer edit dims the last one.
function renderFind() {
  const find = S.find;
  $('find-bar').hidden = !find;
  document.body.toggleAttribute('data-find', !!find);
  if (!find) return;
  const state = find.query === $('find-input').value ? find.matches.state : 'pending';
  $('find-bar').dataset.state = state;
  const count = $('find-count');
  if (state === 'position') count.textContent = `${find.matches.index} of ${find.matches.total}`;
  else if (state === 'none') count.textContent = 'No matches';
  else if (state === 'empty') count.textContent = '';
  for (const id of ['find-previous', 'find-next']) $(id).disabled = state === 'empty' || state === 'none';
}

const findIntent = (action, extra = {}) => { if (S.find) intent('find', { session: S.find.id, action, ...extra }); };

// ---------- Rust's side ----------

function renderPageScale() {
  const badge = $('page-scale');
  const value = S.pageScale;
  const shown = value && value.page === S.frame?.current && value.percent !== 100;
  const changed = badge.hidden === !!shown;
  badge.hidden = !shown;
  if (shown) badge.textContent = `${value.percent}%`;
  if (changed) fitTabs();
}

function safeRender(where, fn) {
  try {
    return fn();
  } catch (error) {
    console.error(`Canopy ${where} failed`, error);
    return undefined;
  }
}

let nextMoveRequest = 0;

window.canopy = {
  navigated() { uncoverForPage(); },
  leaveForPage(seq) { uncoverForPage(seq); },
  pagePress() { tabPreview.close(); sessionUi.closeDirectory(); closePopover(false); },
  directoryResults(seq, pages) { sessionUi.receive(seq, pages); },
  tabPreviewPointerLeftWindow() { tabPreview.leftWindow(); },
  tabPreviewPointerLeftChrome() { tabPreview.leave(); },
  tabPreviewBoundsApplied(layout, serial) { tabPreview.boundsApplied(layout, serial); },
  tabPreviewResult(update) { tabPreview.receive(update); },
  focusColumn(keyboard) { uncover(); sessionUi.focusCurrent(keyboard); syncLayer(); },
  forgetColumnFolds(removed, trees) { column.forget(removed, trees); },
  branchMoveChoices(reply) {
    if (pagePress?.request === reply.request && pagePress.head === reply.head) {
      pagePress.choices = { parents: new Set(reply.parents), trees: new Set(reply.trees.map(tree => tree.id)), ownTree: reply.ownTree, warning: reply.warning };
      return;
    }
    const picker = S.popover;
    if (picker?.kind !== 'move-tree' || picker.data.request !== reply.request || picker.data.head !== reply.head) return;
    picker.data.choices = reply;
    renderPopover();
    keepPopoverInside();
    controlsIn($('popover'))[0]?.focus();
    syncLayer();
  },
  pageScale(value) { S.pageScale = value; renderPageScale(); if (S.popover?.kind === 'settings') refreshPopover(); },
  layout(layout) {
    motion.frame({ tree: null }, () => {
      try {
        if (S.layout?.column.session !== layout.column.session) {
          cancelRailDwell?.();
          cancelRailDwell = null;
        }
        const prevCol = S.layout?.column;
        const nextCol = layout.column;
        const modeChanged = S.layout?.mode !== layout.mode;
        const settingsChanged = modeChanged
          || prevCol?.rest !== nextCol?.rest
          || prevCol?.restShown !== nextCol?.restShown
          || prevCol?.widthForcedRail !== nextCol?.widthForcedRail;
        S.layout = layout;
        S.windowHeight = layout.window[3];
        const root = document.documentElement;
        root.dataset.chromeMode = layout.mode;
        const style = root.style;
        style.setProperty('--window-height', `${S.windowHeight}px`);
        style.setProperty('--band-x', `${layout.band[0]}px`);
        style.setProperty('--band-y', `${layout.band[1]}px`);
        style.setProperty('--band-width', `${layout.band[2]}px`);
        style.setProperty('--band-height', `${layout.band[3]}px`);
        style.setProperty('--row1-height', `${layout.rows?.[0]?.[3] ?? layout.band[3]}px`);
        style.setProperty('--row2-height', `${layout.rows?.[1]?.[3] ?? 0}px`);
        for (const [i, key] of ['x', 'y', 'width', 'height'].entries()) {
          style.setProperty(`--page-${key}`, `${layout.content[i]}px`);
        }
        safeRender('session', () => sessionUi.present(S.frame?.session, layout));
        safeRender('top-controls', renderTopControls);
        if (modeChanged) safeRender('help', renderHelp);
        if (modeChanged && S.popover?.kind === 'session-overflow') safeRender('popover-close', () => closePopover(false));
        if (settingsChanged && S.popover?.kind === 'settings') safeRender('popover', refreshPopover);
        if (layout.mode === 'top') safeRender('tabs-fit', fitTabs);
        safeRender('tab-preview', () => tabPreview.position());
      } finally {
        syncLayer();
      }
    });
  },
  start(value, initial = false) {
    if (!S.frame || S.surface !== 'start') return;
    S.frame.start = value.start;
    const source = S.startContext?.scope;
    if (source && value.visits?.[source]) {
      S.frame.visits[source] = value.visits[source];
      renderPaletteContext();
    }
    renderStart();
    if (initial) requestAnimationFrame(() => requestAnimationFrame(() => { if (S.surface === 'start') post({ t: 'suggestions' }); }));
  },
  mapPicture(request, id, url) { receiveMapPicture(request, id, url); },
  forest(value, resetFind = false) {
    if (S.overlay !== 'forest') return;
    if (value.view === 'canopy' && !acceptCanopy(value.canopy)) return;
    const first = !S.forest || S.forest.view !== value.view;
    if (first) resetCanopy();
    $('forest').dataset.view = value.view;
    const spatial = S.frame.pageWindows && value.view === 'canopy';
    $('forest').setAttribute('role', spatial ? 'region' : 'dialog');
    if (spatial) $('forest').removeAttribute('aria-modal');
    else $('forest').setAttribute('aria-modal','true');
    if (spatial && !overview) startOverview();
    if (value.view !== 'canopy') endOverview();
    const field = $('forest-find');
    if (first || resetFind || document.activeElement !== field) field.value = value.query;
    delete $('forest').dataset.pending;
    S.forest = value;
    $('forest').hidden = false;
    renderForest();
    if (first) {
      focusForest();
      if (!spatial && value.view === 'canopy') playEntrance(nodeOfPage(current())?.el, 'forest-locate');
    }
    if (S.popover?.data?.source === 'forest') refreshPopover();
  },
  loading(value) {
    const wasBusy = currentLoading();
    S.loading = value;
    paintLoading();
    if (wasBusy !== currentLoading() && ['node', 'settings'].includes(S.popover?.kind)) {
      rebuild('loadingMenu', refreshPopover, []);
    }
  },
  present(frame) {
    const wasVeiled = !$('veil').hidden;
    // A background load can commit while the user is editing. Explicit navigation
    // clears the search and its source in uncoverForPage before its frame arrives.
    const keepSearch = !S.startContext?.branchTree && (S.startContext?.scope
      ? !!frame.visits[S.startContext.scope] : !!S.palette?.asked);
    const nextSurface = (() => {
      let surface = S.surface;
      const prev = current();
      const prevTree = S.frame?.tabs.find((tab) => tab.active)?.id;
      const prevNewTree = S.frame?.newTree?.url ?? null;
      if (frame.current !== prev) {
        const sameTree = prevTree && prevTree === frame.tabs.find((tab) => tab.active)?.id;
        if (surface !== 'reading' && !(surface === 'start' && (sameTree || keepSearch))) surface = 'reading';
      }
      if (S.leaveStartSeq && (frame.navSeq ?? 0) >= S.leaveStartSeq && !frame.newTree && surface === 'start') {
        surface = 'reading';
      }
      if (frame.newTree && frame.newTree.url !== prevNewTree && surface !== 'start') {
        surface = 'start';
      }
      if (!frame.newTree && S.startForNewTree && !keepSearch && surface === 'start' && frame.current) {
        surface = 'reading';
      }
      if (!frame.tabs.length && surface === 'reading') surface = 'start';
      return surface;
    })();
    const willBeVeiled = !!frame.pageArea && nextSurface === 'reading';
    const treeMotion = willBeVeiled && !wasVeiled ? null : CanopyMotionPlan.treeChange(S.frame, frame, S.surface);
    motion.frame({ tree: treeMotion }, () => {
      try {
        const previous = current();
        const previousTree = S.frame?.tabs.find((tab) => tab.active)?.id;
        const previousNewTree = S.frame?.newTree?.url ?? null;
        S.frame = { ...frame, start: frame.start ?? S.frame?.start };
        safeRender('mail', () => visibleMailAccounts(S.frame.mail));
        safeRender('strip', () => applyStrip(frame.strip));
        safeRender('loading', paintLoading);
        safeRender('theme', applyTheme);
        if (frame.current !== previous) {
          strip.dismissPreview();
          const sameTree = previousTree && previousTree === frame.tabs.find((tab) => tab.active)?.id;
          if (!sameTree) tabPreview.close();
          if (S.surface !== 'reading' && !(S.surface === 'start' && (sameTree || keepSearch))) setSurface('reading');
        }
        if (S.leaveStartSeq && (frame.navSeq ?? 0) >= S.leaveStartSeq) {
          S.leaveStartSeq = 0;
          if (!frame.newTree && S.surface === 'start') setSurface('reading');
        }
        if (frame.newTree && frame.newTree.url !== previousNewTree && S.surface !== 'start') {
          setSurface('start');
          S.startForNewTree = true;
        }
        if (!frame.newTree && S.startForNewTree) {
          S.startForNewTree = false;
          if (!keepSearch && S.surface === 'start' && current()) setSurface('reading');
        }
        if (!frame.tabs.length && S.surface === 'reading') setSurface('start');
        if (S.popover?.kind === 'rename' && !TREE_MENUS[S.popover.data.source](S.popover.data.id)) closePopover();
        document.documentElement.dataset.chromeMode = S.layout?.mode ?? frame.chromeMode ?? 'left';
        safeRender('tabs', renderTabs);
        safeRender('bookmark', renderBookmarkButton);
        safeRender('page-scale', renderPageScale);
        safeRender('start', renderStart);
        safeRender('placeholder', renderPlaceholder);
        safeRender('veil', renderVeil);
        safeRender('forest', renderForest);
        safeRender('session', () => sessionUi.present(frame.session, S.layout));
        safeRender('top-controls', renderTopControls);
        if (S.popover) safeRender('popover', refreshPopover);
        safeRender('palette', renderPaletteContext);
        if (frame.tabPreview) safeRender('tab-preview', () => tabPreview.receive(frame.tabPreview));
      } finally {
        syncLayer();
      }
    });
    flushQueuedPulses();
  },
  tabsFit(layout) {
    motion.frame({ tree: null }, () => {
      motion.change($('tab-row'), () => {
        if (S.frame) S.frame.tabFit = layout;
        for (const item of layout.items) {
          const tab = [...$('tab-row').children].find((el) => el.dataset.id === item.id);
          if (!tab) continue;
          tab.hidden = item.mode === 'hidden';
          tab.classList.toggle('icon-only', item.mode === 'icon');
          tab.classList.toggle('short', item.short);
          tab.style.width = `${item.width}px`;
        }
        $('tab-overflow').hidden = !layout.overflow;
        const tabs = [...$('tab-row').children];
        if (!tabs.some((tab) => !tab.hidden && tab.tabIndex === 0)) {
          const stop = tabs.find((tab) => !tab.hidden && tab.getAttribute('aria-selected') === 'true') ?? tabs.find((tab) => !tab.hidden);
          for (const tab of tabs) tab.tabIndex = tab === stop ? 0 : -1;
        }
        if (S.popover?.kind === 'trees') refreshPopover();
        tabPreview.position();
      });
    });
  },
  strip(value) {
    motion.frame({ tree: null }, () => {
      try {
        safeRender('strip', () => applyStrip(value));
        safeRender('loading', paintLoading);
        safeRender('tabs-fit', fitTabs);
      } finally {
        syncLayer();
      }
    });
    flushQueuedPulses();
  },
  session(value) {
    try {
      if (S.frame) S.frame.session = value;
      safeRender('session', () => sessionUi.present(value, S.layout));
      if (S.popover?.kind === 'session-overflow') {
        safeRender('session-overflow', () => {
          if (sessionUi.hasOverflow()) refreshPopover();
          else closePopover(false);
        });
      }
    } finally {
      syncLayer();
    }
  },
  icons(url, revision, mailSites) {
    if (mailSites) {
      S.mailIconRevision += 1;
      for (const img of document.querySelectorAll('.mail-tile img')) {
        const src = new URL(img.src);
        if (!mailSites.includes(src.searchParams.get('u'))) continue;
        src.searchParams.set('r', S.mailIconRevision);
        img.src = src.href;
      }
      return;
    }
    S.revisions.set(iconSite(url), revision);
    for (const img of document.querySelectorAll('.fav img')) {
      const src = new URL(img.src);
      if (iconSite(src.searchParams.get('u')) !== iconSite(url)) continue;
      src.searchParams.set('r', revision);
      img.src = src.href;
    }
  },
  logins(offer) {
    S.logins = offer.names.length ? offer : null;
    renderLoginChip();
  },
  passwordSettings(value) {
    S.passwordSettings = value;
    if (['passwords', 'settings'].includes(S.popover?.kind)) refreshPopover();
  },
  importProfiles(value) {
    S.importProfiles = Array.isArray(value) ? value : [];
    if (S.popover?.kind === 'import-export') refreshPopover();
  },
  passwords(value) {
    S.passwords.query = value.query ?? '';
    S.passwords.entries = value.entries ?? [];
    S.passwords.neverSave = value.neverSave ?? [];
    S.passwords.activeMode = value.activeMode ?? null;
    S.passwords.provider = value.provider ?? '';
    S.passwords.providerIsVault = value.providerIsVault === true;
    S.passwords.held = value.held ?? 0;
    S.passwords.available = value.available !== false;
    S.passwords.importPreview = value.importPreview ?? null;
    if (S.passwords.revealed && !S.passwords.entries.some((e) => e.id === S.passwords.revealed.id)) {
      clearRevealedPassword(false);
    }
    if (S.passwords.open) renderPasswordsModal();
  },
  passwordsRevealed(id, password) {
    if (!S.passwords.open) return;
    clearRevealedPassword(false);
    const timer = setTimeout(() => clearRevealedPassword(true), 30000);
    S.passwords.revealed = { id, password, timer };
    renderPasswordsModal();
  },
  passwordsFormReply(reply) {
    if (!S.passwords.open || !S.passwords.form) return;
    if (reply.ok) {
      closePasswordsForm();
      return;
    }
    const err = $('passwords-form-error');
    err.textContent = reply.error || 'Could not save login.';
    err.hidden = false;
    const focus = reply.field === 'origin' ? $('passwords-form-origin')
      : reply.field === 'username' ? $('passwords-form-username')
      : reply.field === 'password' ? $('passwords-form-password')
      : $('passwords-form-save');
    focus?.focus();
  },
  syncStatus(value) {
    S.sync = value;
    reconcileSyncUi(value);
    if (['sync', 'settings'].includes(S.popover?.kind)) refreshPopover();
  },
  loginsLocked(keeper) {
    S.locked = keeper;
    renderLoginChip();
  },
  saveLogin(offer) {
    S.save = offer;
    renderLoginChip();
    if (S.popover?.kind === 'save-login') refreshPopover();
  },
  fillLogin() { fillLogin(); },
  switcher(action, value) {
    if (action === 'show') { showSwitcher(value); return; }
    if (S.switcher?.opening !== value.opening) return;
    if (action === 'select') selectSwitcher(value.selected);
    else if (action === 'patch') rebuild('switcher', patchSwitcher, [value]);
    else if (action === 'layout') layoutSwitcher(value.layout);
    else if (action === 'picture') fillSwitcherPicture(value);
    else if (action === 'close') closeSwitcher(value.restoreFocus);
  },
  openPalette(options) { openPalette(options); },
  shortcuts(value) {
    const before = S.keyboard;
    if (before?.revision > value.revision) return;
    S.keyboard = value;
    paintShortcutEditor(value.editor, before?.editor, value.returnFocus);
    for (const el of document.querySelectorAll('[data-shortcut-title]')) {
      el.dataset.baseTitle ??= el.title;
      setTooltip(el, shortcutTitle(el.dataset.baseTitle, el.dataset.shortcutTitle));
    }
    for (const el of document.querySelectorAll('[data-shortcut-chip]')) {
      el.textContent = shortcut(el.dataset.shortcutChip, 'chip');
      el.hidden = !el.textContent;
    }
    for (const el of document.querySelectorAll('[data-shortcut-text]')) {
      el.textContent = shortcut(el.dataset.shortcutText);
    }
    renderHelp();
    if (!S.frame) return;
    renderTabs();
    renderLoginChip();
    renderTopControls();
    if (['settings', 'memory'].includes(S.popover?.kind)) refreshPopover();
    const bookmarkHint = $('start-content').querySelector('.bookmark-hint');
    if (bookmarkHint) bookmarkHint.textContent = value.bookmarkHint;
    renderBookmarkButton();
    const toast = $('toast');
    if (!toast.hidden && toast.classList.contains('settled')) {
      toast.lastChild.textContent = undoShortcut();
      $('toast-status').textContent = toast.textContent;
    }
  },
  openErrors() { openPopover('errors', $('settings-button')); },
  showTreesHelp() {
    closeReader(false);
    closePopover(false);
    strip.dismissPreview();
    this.newTree();
    renderHelp();
    $('trees-help-title')?.setAttribute('aria-expanded', 'true');
  },
  newTree() { showStart(); },
  toggleForest(view = 'canopy', fromChrome = true) { toggleForest(view, fromChrome); },
  tabSelected() { closePopover(false); setOverlay(null); },
  errors(value) {
    S.errors = value;
    $('settings-button').classList.toggle('has-errors', value.unread);
    $('settings-button').setAttribute('aria-label', value.unread ? 'Settings · unread errors' : 'Settings');
    if (['errors', 'settings'].includes(S.popover?.kind)) refreshPopover();
    if (S.popover?.kind === 'errors' && value.unread) post({ t: 'errors', action: 'read' });
  },
  siteDataResult(result) {
    if (!S.clearData || !S.clearData.busy || S.clearData.token !== result?.token) return;
    S.clearData.busy = false;
    S.clearData.token = null;
    if (result?.ok) {
      S.clearData = null;
      if (S.popover?.kind === 'clear-data') closePopover();
    } else {
      S.clearData.error = result?.message || 'Could not clear site data.';
      if (S.popover?.kind === 'clear-data') renderClearDataPopover($('popover'), S.popover.data);
    }
  },
  searchEngineResult(result) {
    const revision = typeof result?.revision === 'number' ? result.revision : 0;
    const form = S.searchEngineForm;
    const latestSubmitted = form?.submittedRevision || searchEngineSubmittedRevision;
    if (latestSubmitted > 0 && revision !== latestSubmitted) {
      return;
    }
    const editedSinceSubmit = form != null && form.draftRevision > revision;
    if (result?.ok) {
      if (result.engine && S.frame) {
        S.frame.searchEngine = result.engine;
      }
      if (form && !editedSinceSubmit) {
        form.error = null;
        form.dirty = false;
        if (result.engine?.kind === 'custom') {
          form.template = result.engine.template;
        }
      }
    } else if (form && !editedSinceSubmit) {
      form.error = result?.error || 'Could not save search engine.';
    }
    if (S.popover?.kind === 'search-engine') {
      refreshPopover();
      if (!result?.ok && !editedSinceSubmit) $('search-engine-custom-input')?.focus();
    }
  },
  queued({ id, from }) {
    queuedPulses.set(id, { from, at: performance.now() });
    flushQueuedPulses();
  },
  waiting(text, id) {
    rebuild(`waiting:${id}`, () => {
      if (laterVisible(id)) {
        $('toast-status').textContent = text;
      } else {
        this.toast('info', text);
        $('toast').dataset.waiting = id;
      }
    }, []);
  },
  editBookmark(bm) {
    if (!bm) return;
    openBookmarkEditor($('bookmark-button'), { mode: 'edit', bookmark: bm, showUrl: false });
  },
  bookmarkReply(reply) {
    if (!reply || !S.popover || S.popover.data?.token !== reply.token) return;
    if (S.popover.kind === 'folder-rename') {
      if (reply.ok) {
        S.bookmarkChoice = reply.folder == null ? { kind: 'unfiled' } : { kind: 'folder', name: reply.folder };
        S.startPaint = null;
        closePopover();
        renderStart();
        return;
      }
      const data = S.popover.data;
      data.pending = false;
      data.error = reply.error ?? 'Could not rename folder.';
      if ($('bm-folder-save')) $('bm-folder-save').disabled = false;
      const err = $('bm-folder-error');
      if (err) {
        err.textContent = data.error;
        err.hidden = false;
      }
      $('bm-folder-name')?.focus();
      positionPopover(S.popover.anchor, S.popover.anchor);
      syncLayer();
      return;
    }
    if (S.popover.kind !== 'bookmark-editor') return;
    if (reply.ok) {
      closePopover();
      return;
    }
    const data = S.popover.data;
    data.pending = false;
    data.error = reply.error ?? 'Could not save bookmark.';
    data.errorField = reply.field ?? 'form';
    if ($('bm-save')) $('bm-save').disabled = false;
    if ($('bm-remove')) $('bm-remove').disabled = false;
    const err = $('bm-error');
    if (err) {
      err.textContent = data.error;
      err.hidden = false;
    }
    const target = reply.field === 'url' ? $('bm-url')
      : reply.field === 'title' ? $('bm-title')
      : $('bm-save');
    if (target) {
      target.focus();
      if (target.select) target.select();
    }
    positionPopover(S.popover.anchor, S.popover.anchor);
    syncLayer();
  },
  toast(kind, text, undoId) {
    const toast = $('toast');
    delete toast.dataset.waiting;
    const undoable = kind === 'settled' || kind === 'deleted' || kind === 'bookmark-removed' || kind === 'login-removed';
    $('toast-status').textContent = text + (kind === 'settled' ? ` · Undo${undoShortcut()}` : undoable ? ' · Undo' : '');
    toast.textContent = text;
    if (undoable) {
      const button = document.createElement('button');
      button.textContent = 'Undo';
      toast.appendChild(document.createTextNode(' · '));
      button.onclick = () => {
        toast.hidden = true; syncLayer();
        if (kind === 'bookmark-removed') intent('bookmark', { action: 'undo-remove', id: undoId });
        else if (kind === 'login-removed') post({ t: 'passwords', action: 'undo-delete', token: Number(undoId) });
        else intent(kind === 'settled' ? 'undo-settle' : 'undo-delete', { id: undoId });
      };
      toast.appendChild(button);
      if (kind === 'settled') toast.appendChild(document.createTextNode(undoShortcut()));
    }
    toast.className = kind;
    toast.hidden = false;
    syncLayer();
    clearTimeout(timers.toast);
    timers.toast = setTimeout(() => {
      toast.classList.add('leaving');
      timers.toast = setTimeout(() => { toast.hidden = true; syncLayer(); }, 200);
    }, kind === 'login-removed' ? 10000 : undoable ? 6000 : 2600);
  },
  toggleFocus() {
    const active = document.activeElement;
    if (document.hasFocus() && active?.closest('#tabs, #session-sidebar, #session-top-row, #strip')) {
      strip.dismissPreview();
      post({ t: 'focus', target: 'page' });
      return;
    }
    post({ t: 'focus', target: 'chrome' });
    if (!sessionUi.focusCurrent(true)) {
      if (S.surface === 'start') focusStart();
      else $('search-pill').focus();
    }
  },
  /// Closes the topmost chrome layer.
  formReturn(open) {
    if (open && !S.formReturn) rememberFocus('formReturn');
    S.formReturn = open;
    $('form-return').hidden = !open;
    syncLayer();
    if (open) $('form-return-cancel').focus();
  },
  permissionPrompt(prompt) {
    const previousId = S.permissionPrompt?.id ?? null;
    S.permissionPrompt = prompt ?? null;
    renderPermissionPrompt(prompt && prompt.id !== previousId);
    syncLayer();
  },
  escape(surface) {
    switch (surface) {
      case 'pageDrag': cancelPageDrag(); break;
      case 'formReturn': answerFormReturn(false); break;
      case 'passwords':
        if (S.passwords.form) closePasswordsForm();
        else if (S.passwords.exportConfirm) { S.passwords.exportConfirm = false; renderPasswordsModal(); }
        else closePasswords(true);
        break;
      case 'reader': closeReader(); break;
      case 'palette':
        if (S.startContext) this.escape('start');
        else closePalette();
        break;
      case 'popover':
        if (S.popover?.kind === 'sync' && cancelSyncStep()) break;
        if (S.popover?.kind === 'clear-data' && cancelClearDataStep()) break;
        closePopover();
        break;
      case 'overlay': if (!playCanopyZoom(true)) closeOverlay(); break;
      case 'permissionPrompt': answerPermission('deny', false); break;
      case 'tabPreview': tabPreview.close(true); break;
      case 'sidebar': sessionUi.escape(); break;
      case 'start':
        if (document.activeElement && document.activeElement !== document.body) {
          document.activeElement.blur();
        }
        // Leaving a new tree that is still loading gives it up.
        if (S.frame?.newTree) {
          S.veilFocus = true;
          intent('stop');
        }
        if (S.surface === 'start') {
          const restore = !!S.startContext;
          setSurface('reading');
          if (restore) returnFocus('palette');
        } else if (!veiled() && !modalOpen()) {
          post({ t: 'focus', target: 'page' });
        }
        break;
    }
  },
  paletteResults(seq, { rows, first }) {
    if (!S.palette || seq !== S.palette.seq || S.palette.asked !== $('start-search').value) return;
    S.palette.shown = S.palette.asked;
    S.palette.rows = rows;
    S.palette.selected = Math.max(rows.findIndex((row) => row.item === first), 0);
    renderPalette();
  },
  previewResult(seq, preview) {
    strip.previewResult(seq, preview);
  },
  reader(c) {
    const source = c.source ? `<div class="reader-source" id="capture-source">${esc(`From ${c.source.url}\n${c.source.linkText}\n${c.source.excerpt}`.trim())}</div>` : '';
    showReader(`<div class="reader-title">${esc(c.title)}</div>`
      + `<div class="reader-meta">${c.kind} remembered on ${esc(when(c.at))} · ${esc(c.url)}</div>${source}`
      + '<div class="card-actions" style="margin-top:0">'
      + '<button class="action" data-act="live">Open the page</button>'
      + `<button class="action" data-act="source" id="capture-restore-source"${c.parent ? '' : ' disabled'}>${esc(c.returnLabel)}</button>`
      + `<button class="action" data-act="citation"${c.citation ? '' : ' disabled'}>Open source comment</button></div>`
      + `<div class="reader-text" id="capture-text">${esc(c.text)}</div>`, false);
    $('reader-box').querySelectorAll('[data-act]').forEach((button) => button.addEventListener('click', () => {
      const act = button.dataset.act;
      closeReader();
      if (act === 'live') intent('open-saved', { capture: c.capture });
      else if (act === 'source') activate(c.parent);
      else intent('open-citation', { id: c.visit });
    }));
  },
  readerList(captures) {
    showReader('<div class="reader-title">Saved text for this page</div><div class="reader-list">'
      + captures.map((c) => `<button class="menu-row" data-capture="${c.capture}"><span class="grow">${esc(`${when(c.at)} · ${c.title}`)}</span></button>`).join('')
      + '</div>', true);
    $('reader-box').querySelectorAll('[data-capture]').forEach((row) => row.addEventListener('click', () => {
      intent('read-capture', { capture: Number(row.dataset.capture) });
    }));
  },
  systemDark(dark) {
    S.systemDark = dark;
    applyTheme();
  },
  /// Shows a find session, or with null closes the bar: 'user' closed it and Rust gave
  /// the page the keyboard, 'context' means the page changed under it.
  find(value, kind) {
    const input = $('find-input');
    if (!value) {
      const focused = $('find-bar').contains(document.activeElement);
      S.find = null;
      renderFind();
      fitTabs();
      if (kind === 'context' && focused) post({ t: 'focus', target: 'page' });
      return;
    }
    if (kind === 'focus') {
      uncover();
      if (S.find?.id !== value.id) input.value = value.query;
    }
    const opening = !S.find;
    S.find = value;
    renderFind();
    if (opening) fitTabs();
    if (kind === 'focus') {
      input.focus();
      input.select();
    }
  },
  /// For tests: what the view shows, without reaching into the DOM. `deferred` names the
  /// calls held back while a button is down.
  state({ sampleMotion = false } = {}) {
    return {
      mail: S.frame?.mail ?? null,
      mailSettings: S.frame?.mailSettings ?? null,
      loading: S.loading,
      buttons: refresh.buttons, start: S.frame?.start, deferred: [...refresh.pending.keys()],
      surface: S.surface, overlay: S.overlay, layer: S.layer, palette: !!S.palette,
      veil: !$('veil').hidden, pageArea: S.frame?.pageArea ?? null,
      pageScale: S.pageScale,
      reader: !!S.reader, popover: S.popover?.kind ?? null, logins: loginNames(), save: S.save, locked: S.locked,
      permissionPrompt: S.permissionPrompt, permissions: S.frame?.permissions ?? [],
      dark: document.documentElement.classList.contains('dark'),
      chromeMode: S.layout?.mode ?? S.frame?.chromeMode ?? 'left',
      motion: motion.busy(sampleMotion),
      nodes: sessionUi.visiblePageIds(), rows: S.palette?.rows ?? [],
      waiting: [...(S.strip?.later.below ?? []), ...(S.strip?.later.elsewhere ?? [])], pins: [...$('pins').children].filter(el => !el.hidden).map(el => el.dataset.pin),
      find: S.find && { ...S.find, input: $('find-input').value, count: $('find-count').textContent, state: $('find-bar').dataset.state },
    };
  },
};

const queuedPulses = new Map();
const pulseWait = 1000;
let pulseTimer = null;

function pulse(el) {
  if (!el || reducedMotion.matches) return;
  playEntrance(el, 'waiting-pulse');
  el.onanimationend = () => el.classList.remove('waiting-pulse');
}

function flushQueuedPulses() {
  if (!queuedPulses.size) return;
  clearTimeout(pulseTimer);
  pulseTimer = null;
  const now = performance.now();
  const blocked = refresh.buttons || refresh.painting || nativeDrag;
  let next = Infinity;
  for (const [id, { from, at }] of queuedPulses) {
    const target = sessionUi.pageElement(id) ?? strip.pulseTarget(id);
    const left = at + pulseWait - now;
    if (left > 0 && (blocked || !target)) {
      next = Math.min(next, left);
      continue;
    }
    queuedPulses.delete(id);
    if (left <= 0 || !from) {
      pulse(target);
      continue;
    }
    let icon = target.querySelector('.fav');
    if (!icon && S.strip?.pages[id]) {
      const template = document.createElement('template');
      template.innerHTML = visitFav(S.strip.pages[id], 16);
      icon = template.content.firstElementChild;
    }
    motion.fly({
      from, page: id, icon,
      target: () => {
        const el = sessionUi.pageElement(id) ?? strip.pulseTarget(id);
        return el?.querySelector('.fav') ?? el;
      },
      land: () => pulse(sessionUi.pageElement(id) ?? strip.pulseTarget(id)),
    });
  }
  if (next !== Infinity) pulseTimer = setTimeout(flushQueuedPulses, Math.ceil(next));
}

// A release must finish dispatching its click before any pressed element is replaced.
const refresh = { buttons: 0, pending: new Map(), release: null, painting: false };
function rebuild(kind, apply, args) {
  if (!refresh.buttons && !nativeDrag) { apply(...args); return; }
  const key = kind === 'icons' ? `icons:${args[0]}` : kind;
  refresh.pending.delete(key);
  refresh.pending.set(key, { apply, args });
}
function releaseRefresh() {
  clearTimeout(refresh.release);
  refresh.release = setTimeout(() => {
    refresh.buttons = 0;
    if (nativeDrag) return;
    const pending = [...refresh.pending.values()];
    refresh.pending.clear();
    refresh.painting = true;
    try { for (const { apply, args } of pending) apply(...args); }
    finally { refresh.painting = false; }
    flushQueuedPulses();
  });
}
for (const kind of ['present', 'strip', 'session', 'icons', 'start', 'forest', 'logins', 'loginsLocked', 'saveLogin', 'paletteResults', 'previewResult', 'tabPreviewResult', 'reader', 'readerList']) {
  const apply = window.canopy[kind].bind(window.canopy);
  window.canopy[kind] = (...args) => rebuild(kind, apply, args);
}
for (const type of ['mousedown', 'mouseup', 'mousemove', 'mouseover']) {
  window.addEventListener(type, (event) => {
    if (event.buttons) {
      clearTimeout(refresh.release);
      refresh.buttons = event.buttons;
    } else if (refresh.buttons) releaseRefresh();
  }, true);
}
window.addEventListener('blur', () => { releaseRefresh(); if (!nativeDrag) strip.dismissPreview(); });
window.addEventListener('mouseup', () => { if (!nativeDrag) pagePress = null; }, true);
document.addEventListener('visibilitychange', () => {
  if (document.hidden) releaseRefresh();
});

// ---------- static wiring ----------

$('start-icon').innerHTML = icon('search');
$('start-clear').innerHTML = icon('close');
document.addEventListener('mousedown', (event) => {
  if (S.palette && !event.target.closest('#start-bar, #start-matches, #palette-context')) closePalette(false);
}, true);
for (const container of [$('start-content'), $('popover')]) {
  container.addEventListener('click', (event) => {
    const filterTab = event.target.closest('[data-bm-filter]');
    if (filterTab) {
      const kind = filterTab.dataset.bmFilter;
      S.bookmarkChoice = kind === 'folder' ? { kind: 'folder', name: filterTab.dataset.bmFolder } : { kind };
      S.startPaint = null;
      renderStart();
      return;
    }
    const el = event.target.closest('[data-start]');
    if (el) START[el.dataset.start]?.open(el.dataset.id, el);
  });
  container.addEventListener('contextmenu', (event) => {
    const folderTab = event.target.closest('.bm-folder-tab[data-bm-filter="folder"]');
    if (folderTab) {
      event.preventDefault();
      openPopover('bookmark-folder', folderTab, folderTab.dataset.bmFolder);
      post({ t: 'focus', target: 'chrome' });
      $('popover').querySelector('button')?.focus();
      return;
    }
    const el = event.target.closest('[data-start]');
    const menu = el && START[el.dataset.start]?.menu;
    if (!menu) return;
    event.preventDefault();
    openPopover(menu, el, menu === 'tree' ? { source: 'start', id: el.dataset.id } : el.dataset.id);
    post({ t: 'focus', target: 'chrome' });
    $('popover').querySelector('button')?.focus();
  });
}
$('start-content').addEventListener('keydown', (event) => {
  const tab = event.target.closest('[role="tab"][data-bm-filter]');
  if (tab && ['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) {
    const tabs = [...tab.parentElement.querySelectorAll('[role="tab"][data-bm-filter]')];
    const index = tabs.indexOf(tab);
    if (index < 0) return;
    event.preventDefault();
    const nextIdx = event.key === 'Home' ? 0
      : event.key === 'End' ? tabs.length - 1
      : (index + (event.key === 'ArrowRight' ? 1 : -1) + tabs.length) % tabs.length;
    const next = tabs[nextIdx];
    const kind = next.dataset.bmFilter;
    S.bookmarkChoice = kind === 'folder' ? { kind: 'folder', name: next.dataset.bmFolder } : { kind };
    S.startPaint = null;
    renderStart();
    const focused = $('start-content').querySelector('[role="tab"][aria-selected="true"]');
    focused?.focus();
    return;
  }
  if (tab?.dataset.bmFilter === 'folder' && !event.repeat && !event.ctrlKey && !event.altKey && !event.metaKey) {
    if (event.key === 'F2') {
      event.preventDefault();
      const folder = findBookmarkFolder(tab.dataset.bmFolder);
      if (folder) openFolderRename(tab, folder);
      return;
    }
    if (event.key === 'Delete') {
      event.preventDefault();
      openPopover('bookmark-folder', tab, tab.dataset.bmFolder);
      post({ t: 'focus', target: 'chrome' });
      $('popover').querySelector('[data-bm-folder-menu="delete"]')?.focus();
      return;
    }
  }
  const bmEl = event.target.closest('.bm-main[data-start="bookmark"]');
  if (bmEl && !event.ctrlKey && !event.altKey && !event.metaKey) {
    if (event.key === 'F2') {
      event.preventDefault();
      const bm = findBookmark(bmEl.dataset.id);
      if (bm) openBookmarkEditor(bmEl, { mode: 'edit', bookmark: bm, showUrl: true });
    } else if (event.key === 'Delete') {
      event.preventDefault();
      scheduleBookmarkFocusAfterRemove(Number(bmEl.dataset.id));
      intent('bookmark', { action: 'remove', id: Number(bmEl.dataset.id) });
    }
  }
});
document.addEventListener('keydown', (event) => {
  if (event.defaultPrevented || S.surface !== 'start' || S.palette || S.popover || S.reader || S.overlay
      || event.ctrlKey || event.altKey || event.metaKey || event.isComposing
      || event.target.closest('input, textarea, [contenteditable]') || [...event.key].length !== 1 || event.key === ' ') return;
  event.preventDefault();
  openPalette({ scope: null, text: event.key, typed: true });
});

$('new-tree').innerHTML = icon('plus');
$('new-tree-tab').querySelector('.mk').innerHTML = icon('forest');
$('new-tree-close').innerHTML = icon('close');
$('forest-button').innerHTML = brandHtml();
$('column-toggle').innerHTML = icon('column');
$('nav-back').innerHTML = icon('back');
$('nav-forward').innerHTML = icon('forward');
$('memory-dot').innerHTML = icon('file');
$('blocking-chip').innerHTML = icon('shield');
$('settings-button').innerHTML = icon('settings');
$('bookmark-button').innerHTML = icon('bookmark');
$('tab-overflow').innerHTML = icon('chevron');
$('search-pill').insertAdjacentHTML('afterbegin', icon('search'));
$('find-previous').innerHTML = icon('chevron');
$('find-next').innerHTML = icon('chevron');
$('find-close').innerHTML = icon('close');
$('find-input').addEventListener('input', () => {
  findIntent('query', { text: $('find-input').value });
  renderFind();
});
$('find-input').addEventListener('keydown', (event) => {
  if (event.key !== 'Enter') return;
  event.preventDefault();
  findIntent(event.shiftKey ? 'previous' : 'next');
});
// Buttons leave the keyboard in the field.
$('find-bar').addEventListener('mousedown', (event) => { if (event.target.closest('button')) event.preventDefault(); });
$('find-previous').addEventListener('click', () => findIntent('previous'));
$('find-next').addEventListener('click', () => findIntent('next'));
$('find-close').addEventListener('click', () => findIntent('close'));

const DRAG_TYPES = {
  tree: 'application/x-canopy-tree',
  page: 'application/x-canopy-page',
  bookmark: 'application/x-canopy-bookmark',
};
let pagePress = null;
let nativeDrag = null;

function pageElement(target, selector) {
  if (S.overlay || S.popover || S.palette || S.reader || S.formReturn
      || target.closest('button:not([data-strip-tab], [data-column-page], .page-main), input, textarea, [contenteditable]')) return null;
  const el = target.closest(selector);
  return el?.getClientRects().length ? el : null;
}

document.addEventListener('mousedown', event => {
  if (nativeDrag) return;
  pagePress = null;
  const source = event.button === 0 && pageElement(event.target, '[data-drag-source]');
  if (!source) return;
  const head = source.dataset.dragSource;
  pagePress = { kind: 'page', head, source, request: ++nextMoveRequest, choices: null };
  post({ t: 'branch-move-choices', request: pagePress.request, head });
}, true);

function clearDragCue() {
  $('tab-row').classList.remove('drop-target');
  $('tab-row').style.removeProperty('--tab-drop-x');
  for (const el of document.querySelectorAll('.page-drop-allowed, .page-drop-refused')) el.classList.remove('page-drop-allowed', 'page-drop-refused');
  for (const el of document.querySelectorAll('[data-drop]')) {
    delete el.dataset.drop;
    delete el.dataset.dropAxis;
  }
  for (const el of document.querySelectorAll('[data-tree-drop]')) delete el.dataset.treeDrop;
  $('page-drag-warning').hidden = true;
}

function finishNativeDrag() {
  clearDragCue();
  for (const el of document.querySelectorAll('.dragging')) el.classList.remove('dragging');
  nativeDrag?.image?.remove();
  nativeDrag = null;
  pagePress = null;
  // Native drag can finish outside chrome without delivering mouseup.
  releaseRefresh();
}

function tabDropAt(x, source) {
  const row = $('tab-row');
  const visible = [...row.children].filter(tab => !tab.hidden);
  const before = visible.find(tab => x < tab.getBoundingClientRect().left + tab.offsetWidth / 2);
  const anchor = before ?? visible[visible.length - 1];
  if (!anchor) return null;
  const r = anchor.getBoundingClientRect();
  const tabs = S.frame.tabs;
  const gap = tabs.findIndex(tab => tab.id === anchor.dataset.id) + (before ? 0 : 1);
  return {
    before: tabs.slice(gap).find(tab => tab.id !== source)?.id ?? null,
    x: (before ? r.left - 1 : r.right + 1) - row.getBoundingClientRect().left,
  };
}

function sidebarTreeDropAt(event, source) {
  const group = event.target.closest('.tree-rail, .session-sidebar-scroll');
  if (!group) return null;
  const blocks = [...group.querySelectorAll('.tree-block[data-tree-id]')];
  if (!blocks.length) return null;
  const before = blocks.find((block) => {
    const r = block.getBoundingClientRect();
    return event.clientY < r.top + r.height / 2;
  });
  const anchor = before ?? blocks[blocks.length - 1];
  const trees = S.frame?.tabs ?? [];
  const gap = trees.findIndex((t) => t.id === anchor.dataset.treeId) + (before ? 0 : 1);
  return {
    before: trees.slice(gap).find((t) => t.id !== source)?.id ?? null,
    element: anchor,
    edge: before ? 'before' : 'after',
  };
}

function paintGap(drop) {
  $('tab-row').style.setProperty('--tab-drop-x', `${drop.x}px`);
  $('tab-row').classList.add('drop-target');
}

function pageDropAt(event) {
  const choices = nativeDrag.choices;
  const tab = event.target.closest('#tab-row .tab');
  if (tab) return { element: tab, to: choices?.trees.has(tab.dataset.id) ? { kind: 'tree', id: tab.dataset.id } : null };
  const sidebarTree = event.target.closest('[data-session-tree]');
  if (sidebarTree) {
    const id = sidebarTree.dataset.sessionTree;
    return { element: sidebarTree, to: choices?.trees.has(id) ? { kind: 'tree', id } : null };
  }
  const page = pageElement(event.target, '[data-drop-page]');
  if (page) {
    const id = page.dataset.dropPage;
    return { element: page, to: choices?.parents.has(id) ? { kind: 'page', id } : null };
  }
  // Aggregates and controls must never fall through to the empty-strip target.
  const blankStrip = ['strip', 'strip-track'].includes(event.target.id);
  const blankTabs = event.target === $('tab-row');
  if (!blankStrip && !blankTabs) return { element: event.target.closest('.strip-tab, button'), to: null };
  if (!choices?.ownTree) return { element: blankTabs ? $('tab-row') : $('strip'), to: null };
  const reorder = choices.ownTree.kind === 'reorder';
  const alongTabs = blankTabs && reorder;
  const gap = tabDropAt(alongTabs ? event.clientX : Infinity, choices.ownTree.tree);
  const place = alongTabs && gap?.before ? { kind: 'before', tree: gap.before } : { kind: 'end' };
  return { to: { kind: 'own-tree', place }, gap };
}

function bookmarkDropAt(event) {
  const drag = nativeDrag;
  const tab = event.target.closest('.bm-folder-tab[data-bm-filter]');
  if (tab) {
    const kind = tab.dataset.bmFilter;
    if (kind === 'all') { drag.last = null; return null; }
    const drop = {
      kind: 'tab',
      element: tab,
      to: kind === 'unfiled' ? { end: null } : { end: tab.dataset.bmFolder },
    };
    drag.last = drop;
    return drop;
  }
  // A chronological list has no manual insertion points. Folder drops still work.
  if (event.target.closest('.bm-grid[data-order="recent"]')) return null;
  const card = event.target.closest('.bm-card[data-bm-id]');
  if (card) {
    const id = Number(card.dataset.bmId);
    if (id === drag.id) { drag.last = null; return null; }
    const grid = card.closest('.bm-grid');
    const cols = grid ? getComputedStyle(grid).gridTemplateColumns.trim().split(/\s+/).length : 1;
    const axis = cols > 1 ? 'x' : 'y';
    const rect = card.getBoundingClientRect();
    const after = axis === 'x'
      ? event.clientX >= rect.left + rect.width / 2
      : event.clientY >= rect.top + rect.height / 2;
    const drop = {
      kind: 'card',
      element: card,
      grid,
      axis,
      edge: after ? 'after' : 'before',
      to: after ? { after: id } : { before: id },
    };
    drag.last = drop;
    return drop;
  }
  if (event.target.closest('.bm-grid') && drag.last?.kind === 'card' && drag.last.element.isConnected) {
    return drag.last;
  }
  drag.last = null;
  return null;
}

function paintBookmarkDrop(drop) {
  if (drop.kind === 'tab') {
    drop.element.classList.add('page-drop-allowed');
  } else {
    drop.element.dataset.drop = drop.edge;
    drop.element.dataset.dropAxis = drop.axis;
  }
}

function localDrag(event) {
  return nativeDrag && [...event.dataTransfer.types].includes(DRAG_TYPES[nativeDrag.kind]);
}

document.addEventListener('dragstart', () => motion.finish(), true);
document.addEventListener('dragstart', event => {
  const tab = event.target.closest('#tab-row .tab');
  const sideTree = event.target.closest('#session-sidebar [data-session-tree]');
  const page = pageElement(event.target, '[data-drag-source]');
  const bmMain = !S.overlay && !S.popover && !S.palette && !S.reader && !S.formReturn
    ? event.target.closest('.bm-main[data-start="bookmark"]')
    : null;
  if (tab && !event.target.closest('[data-settle]')) {
    nativeDrag = { kind: 'tree', tree: tab.dataset.id, source: tab };
    pagePress = null;
    event.dataTransfer.setData(DRAG_TYPES.tree, nativeDrag.tree);
  } else if (sideTree) {
    nativeDrag = { kind: 'tree', tree: sideTree.dataset.sessionTree, source: sideTree.closest('.tree-block') ?? sideTree };
    pagePress = null;
    event.dataTransfer.setData(DRAG_TYPES.tree, nativeDrag.tree);
  } else if (page && pagePress?.source === page) {
    nativeDrag = pagePress;
    const image = document.createElement('div');
    image.className = 'page-drag-image';
    image.textContent = visit(nativeDrag.head).label;
    document.body.appendChild(image);
    nativeDrag.image = image;
    event.dataTransfer.setDragImage(image, 16, 16);
    event.dataTransfer.setData(DRAG_TYPES.page, JSON.stringify({ head: nativeDrag.head, gesture: nativeDrag.request }));
  } else if (bmMain) {
    const card = bmMain.closest('.bm-card');
    const id = Number(bmMain.dataset.id);
    const bm = findBookmark(id);
    nativeDrag = { kind: 'bookmark', id, source: card, last: null };
    pagePress = null;
    const image = document.createElement('div');
    image.className = 'page-drag-image';
    image.textContent = bm?.label ?? bmMain.querySelector('.bm-title')?.textContent ?? '';
    document.body.appendChild(image);
    nativeDrag.image = image;
    event.dataTransfer.setDragImage(image, 16, 16);
    event.dataTransfer.setData(DRAG_TYPES.bookmark, String(id));
  } else {
    event.preventDefault();
    return;
  }
  crossPress = null;
  strip.dismissPreview();
  clearTimeout(refresh.release);
  event.dataTransfer.effectAllowed = 'move';
  const drag = nativeDrag;
  requestAnimationFrame(() => { if (nativeDrag === drag) drag.source.classList.add('dragging'); });
});

function nativeDragOver(event) {
  if (!localDrag(event)) return;
  clearDragCue();
  event.stopPropagation();
  if (nativeDrag.kind === 'tree') {
    if (event.target.closest('#session-sidebar')) {
      const drop = sidebarTreeDropAt(event, nativeDrag.tree);
      if (!drop) { event.dataTransfer.dropEffect = 'none'; return; }
      event.preventDefault();
      event.dataTransfer.dropEffect = 'move';
      drop.element.dataset.treeDrop = drop.edge;
      return;
    }
    if (!event.target.closest('#tab-row')) { event.dataTransfer.dropEffect = 'none'; return; }
    const drop = tabDropAt(event.clientX, nativeDrag.tree);
    if (!drop) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = 'move';
    paintGap(drop);
    return;
  }
  if (nativeDrag.kind === 'bookmark') {
    const drop = bookmarkDropAt(event);
    if (!drop) { event.dataTransfer.dropEffect = 'none'; return; }
    event.preventDefault();
    event.dataTransfer.dropEffect = 'move';
    paintBookmarkDrop(drop);
    return;
  }
  const drop = pageDropAt(event);
  event.dataTransfer.dropEffect = drop.to ? 'move' : 'none';
  drop.element?.classList.add(drop.to ? 'page-drop-allowed' : 'page-drop-refused');
  if (!drop.to) return;
  event.preventDefault();
  if (drop.gap) paintGap(drop.gap);
  if (nativeDrag.choices.warning && drop.to.kind !== 'own-tree') {
    $('page-drag-warning').textContent = nativeDrag.choices.warning;
    $('page-drag-warning').hidden = false;
  }
}
document.addEventListener('dragenter', nativeDragOver);
document.addEventListener('dragover', nativeDragOver);
document.addEventListener('dragleave', event => {
  if (!nativeDrag) return;
  if (!event.relatedTarget || !document.body.contains(event.relatedTarget)) {
    if (nativeDrag.kind === 'bookmark') nativeDrag.last = null;
    clearDragCue();
  }
});
document.addEventListener('drop', event => {
  if (!localDrag(event)) return;
  event.preventDefault();
  event.stopPropagation();
  const drag = nativeDrag;
  if (drag.kind === 'tree') {
    const valid = event.dataTransfer.getData(DRAG_TYPES.tree) === drag.tree;
    const drop = !valid ? null
      : event.target.closest('#session-sidebar') ? sidebarTreeDropAt(event, drag.tree)
      : event.target.closest('#tab-row') ? tabDropAt(event.clientX, drag.tree) : null;
    finishNativeDrag();
    if (drop) intent('place-tree', { id: drag.tree, place: 'tabs', before: drop.before });
    return;
  }
  if (drag.kind === 'bookmark') {
    const valid = event.dataTransfer.getData(DRAG_TYPES.bookmark) === String(drag.id);
    const drop = valid ? bookmarkDropAt(event) : null;
    finishNativeDrag();
    if (drop?.to) intent('bookmark', { action: 'move', id: drag.id, to: drop.to });
    return;
  }
  let payload;
  try { payload = JSON.parse(event.dataTransfer.getData(DRAG_TYPES.page)); } catch { finishNativeDrag(); return; }
  const drop = payload.head === drag.head && payload.gesture === drag.request ? pageDropAt(event) : null;
  finishNativeDrag();
  if (drop?.to) intent('move-branch', { head: drag.head, to: drop.to });
});
document.addEventListener('dragend', finishNativeDrag);

let crossPress = null;
window.addEventListener('mousedown', (event) => {
  crossPress = null;
  const cross = event.target.closest('#tab-row [data-settle]');
  if (event.button !== 0 || !cross || event.detail > 1) return;
  const r = cross.getBoundingClientRect();
  if (getComputedStyle(cross).visibility === 'visible' && Number(getComputedStyle(cross).opacity) > 0
      && event.clientX >= r.left && event.clientX < r.right && event.clientY >= r.top && event.clientY < r.bottom) {
    crossPress = cross;
  }
}, true);
$('tab-row').addEventListener('click', (event) => {
  const pressed = crossPress;
  crossPress = null;
  const mute = event.target.closest('[data-mute-tree]');
  if (mute) {
    intent('set-tree-mute', { id: mute.dataset.muteTree, muted: mute.dataset.muted !== 'true' });
    return;
  }
  const close = event.target.closest('[data-settle]');
  if (close) {
    if (close === pressed && event.detail <= 1) treeAct(close.dataset.settle, 'settle');
    return;
  }
  const tab = event.target.closest('[data-id]');
  if (!tab) return;
  openTree(tab.dataset.id);
});
$('tab-row').addEventListener('focusin', (event) => {
  for (const tab of $('tab-row').children) tab.tabIndex = tab === event.target ? 0 : -1;
});
$('tab-row').addEventListener('keydown', (event) => {
  if (tabPreview.fromTabKey(event)) return;
  if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
  const tabs = [...$('tab-row').children].filter((tab) => !tab.hidden);
  const index = tabs.indexOf(document.activeElement);
  const next = event.key === 'Home' ? 0 : event.key === 'End' ? tabs.length - 1 : (index + (event.key === 'ArrowRight' ? 1 : tabs.length - 1)) % tabs.length;
  for (const tab of tabs) tab.tabIndex = tab === tabs[next] ? 0 : -1;
  tabs[next]?.focus();
  event.preventDefault();
});
$('tab-row').addEventListener('mousedown', (event) => {
  if (event.button === 1 && event.target.closest('[data-id]')) event.preventDefault();
});
$('tab-row').addEventListener('auxclick', (event) => {
  const tab = event.target.closest('[data-id]');
  if (event.button === 1 && tab) treeAct(tab.dataset.id, 'settle');
});
$('tab-row').addEventListener('contextmenu', (event) => {
  const tab = event.target.closest('[data-id]');
  if (!tab) return;
  event.preventDefault();
  openPopover('tree', tab, { source: 'tab', id: tab.dataset.id });
  post({ t: 'focus', target: 'chrome' });
  $('popover').querySelector('button')?.focus();
});
$('tab-overflow').addEventListener('click', (event) => {
  event.stopPropagation();
  if (S.popover?.kind === 'trees') closePopover();
  else openPopover('trees', $('tab-overflow'));
});
$('new-tree').addEventListener('click', () => window.canopy.newTree());
$('new-tree-close').addEventListener('click', (event) => {
  event.stopPropagation();
  window.canopy.escape('start');
});
$('new-tree-tab').addEventListener('click', focusStart);
$('new-tree-tab').addEventListener('keydown', (event) => {
  if (event.target === $('new-tree-tab') && ['Enter', ' '].includes(event.key)) {
    event.preventDefault();
    focusStart();
  }
});
$('forest-button').addEventListener('click', () => window.canopy.toggleForest());
$('column-toggle').addEventListener('click', () => intent('toggle-hidden-column'));
$('nav-back').addEventListener('click', () => goBack());
$('nav-forward').addEventListener('click', () => {
  if (S.strip?.steps?.next) intent('forward', { shown: S.strip.steps.current });
});
$('memory-dot').addEventListener('click', (event) => {
  event.stopPropagation();
  if (S.popover?.kind === 'memory') closePopover();
  else openPopover('memory', $('memory-dot'));
});
$('blocking-chip').addEventListener('click', () => {
  const site = S.frame?.blocking?.site;
  if (site) intent('block-site', { on: !site.on, origin: site.origin, document: site.document });
});
$('search-pill').addEventListener('click', () => openPalette({ scope: S.surface === 'start' ? null : current(), text: '' }));
$('bookmark-button').addEventListener('click', (event) => {
  event.stopPropagation();
  if (S.popover?.kind === 'bookmark-editor' && S.popover.anchor === $('bookmark-button')) {
    closePopover();
    return;
  }
  const cur = S.frame?.bookmark?.current;
  if (cur) openBookmarkEditor($('bookmark-button'), { mode: 'edit', bookmark: cur, showUrl: false });
  else intent('bookmark', { action: 'current' });
});
$('login-chip').addEventListener('click', (event) => {
  event.stopPropagation();
  if (!S.save) fillLogin();
  else if (S.popover?.kind === 'save-login') closePopover();
  else openPopover('save-login', $('login-chip'));
});
$('settings-button').addEventListener('click', (event) => {
  event.stopPropagation();
  if (S.popover?.kind === 'settings') closePopover();
  else openPopover('settings', $('settings-button'));
});
$('strip-track').addEventListener('click', (event) => {
  const dot = event.target.closest('#memory-dot');
  if (!dot) return;
  if (S.popover?.kind === 'memory') closePopover();
  else openPopover('memory', dot);
});

// A press outside an open popover closes it.
document.addEventListener('mousedown', (event) => {
  if (S.popover && !$('popover').contains(event.target) && !S.popover.anchor.contains(event.target)) closePopover();
});

document.addEventListener('focusin', syncLayer);
new ResizeObserver(() => fitTabs()).observe($('tabs'));
matchMedia('(prefers-color-scheme: dark)').addEventListener('change', applyTheme);

document.addEventListener('DOMContentLoaded', () => post({ t: 'ready' }));

function permissionsSummary() {
  const count = S.frame?.permissions?.length ?? 0;
  return count === 0 ? '' : count === 1 ? '1 site' : `${count} sites`;
}

function renderPermissionPrompt(resetRemember = false) {
  const banner = $('permission-prompt');
  const prompt = S.permissionPrompt;
  if (!prompt) {
    banner.hidden = true;
    return;
  }
  const canRemember = prompt.canRemember !== false;
  banner.querySelector('.permission-prompt-icon').innerHTML = icon('shield');
  $('permission-prompt-text').innerHTML = `<strong>${esc(prompt.site)}</strong> wants to ${esc(prompt.action)}`;
  const rememberLabel = banner.querySelector('.permission-remember');
  if (rememberLabel) rememberLabel.hidden = !canRemember;
  if (!canRemember) $('permission-remember').checked = false;
  else if (resetRemember) $('permission-remember').checked = true;
  banner.hidden = false;
}

function answerPermission(decision, remember = $('permission-remember').checked) {
  const prompt = S.permissionPrompt;
  if (!prompt) return;
  const shouldRemember = prompt.canRemember !== false && !!remember;
  S.permissionPrompt = null;
  renderPermissionPrompt();
  syncLayer();
  intent('answer-permission', { id: prompt.id, decision, remember: shouldRemember });
}

$('permission-allow').addEventListener('click', () => answerPermission('allow'));
$('permission-block').addEventListener('click', () => answerPermission('deny'));

function answerFormReturn(proceed, focusPage = true) {
  if (!S.formReturn) return;
  const question = S.formReturn;
  canopy.formReturn(null);
  post({ t: 'form-return', question, proceed });
  if (focusPage) { if (proceed) post({ t: 'focus', target: 'page' }); else returnFocus('formReturn'); }
}
$('form-return-cancel').addEventListener('click', () => answerFormReturn(false));
$('form-return-continue').addEventListener('click', () => answerFormReturn(true));
$('form-return').querySelector('.scrim').addEventListener('mousedown', () => answerFormReturn(false));
document.addEventListener('mousedown', (event) => {
  if (S.formReturn && !event.target.closest('.form-return-box')) {
    answerFormReturn(false, !!event.target.closest('#form-return .scrim'));
  }
}, true);
document.addEventListener('keydown', (event) => {
  if (!S.formReturn || !tabKey(event)) return;
  event.preventDefault();
  const cancel = $('form-return-cancel');
  const proceed = $('form-return-continue');
  (document.activeElement === cancel ? proceed : cancel).focus();
});

document.addEventListener('focusin', (event) => {
  if (S.formReturn && !event.target.closest('.form-return-box')) {
    $('form-return-cancel').focus();
  }
}, true);

const NODE_TARGETS = '[data-page-menu], #forest-canopy [data-page]';
document.addEventListener('keydown', (event) => {
  if (event.defaultPrevented || S.popover || !(event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10'))) return;
  const el = event.target.closest(NODE_TARGETS);
  const id = el?.dataset.pageMenu || el?.dataset.page;
  if (!id || !visit(id)) return;
  event.preventDefault();
  openPopover('node', el, id);
});

document.addEventListener('contextmenu', (event) => {
  const field = event.target.closest('input, textarea, [contenteditable="true"]');
  if (field || (event.target.closest('#capture-text') && !getSelection().isCollapsed)) return;
  if (event.defaultPrevented) return;
  event.preventDefault();
  const el = event.target.closest(NODE_TARGETS);
  const id = el?.dataset.pageMenu || el?.dataset.page;
  if (!id || !visit(id)) return;
  openPopover('node', el, id);
});

document.addEventListener('keydown', (event) => {
  if (event.defaultPrevented) return;
  if (event.key === 'ContextMenu' || (event.key === 'F10' && event.shiftKey)) {
    if (event.target.closest('input, textarea, [contenteditable]')) return;
    event.preventDefault();
    event.target.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
    return;
  }
  const root = S.popover ? $('popover') : S.reader ? $('reader') : S.overlay === 'forest' ? $('forest') : null;
  if (!root) return;
  const rows = controlsIn(root);
  let index = rows.indexOf(document.activeElement);
  if (tabKey(event)) index += event.shiftKey ? rows.length - 1 : 1;
  else if (S.popover && !event.target.matches('input') && ['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) {
    index = event.key === 'Home' ? 0 : event.key === 'End' ? rows.length - 1 : index + (event.key === 'ArrowDown' ? 1 : rows.length - 1);
  } else return;
  rows[index % rows.length]?.focus();
  event.preventDefault();
});
window.addEventListener('focus', () => {
  if (pageShows() && document.activeElement === document.body) {
    // GTK can focus chrome before pointerdown. Keep the pointed row under the cursor.
    controlsIn(document.body).at(-1)?.focus({ preventScroll: true });
  }
});

function openMail() {
  S.mailIconRevision += 1;
  openPopover('mail', $('mail-pin'));
  intent('mail-opened');
}
$('mail-pin').addEventListener('click', (event) => {
  event.stopPropagation();
  if (S.popover?.kind === 'mail') closePopover(); else openMail();
});
$('mail-pin').addEventListener('keydown', (event) => {
  if (event.key !== 'ArrowDown') return;
  event.preventDefault();
  openMail();
});
$('page-scale').addEventListener('click', () => intent('page-scale', { action: 'reset' }));
