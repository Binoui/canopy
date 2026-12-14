// ---------- forest view ----------

function toggleForest(view = 'canopy', fromChrome = true) {
  if (S.overlay !== 'forest') {
    S.forestWants = view;
    if (!S.frame) return;
    intent('cancel');
    closePalette(false);
    setOverlay('forest');
    if (!fromChrome && S.overlay === 'forest') rememberFocus('overlay', document.body);
  } else if (!S.forest) closeOverlay();
  else if (view === 'canopy' && S.forest.view === view && playCanopyZoom(true)) return;
  else post({ t: 'forest', do: 'toggle', view });
}
function focusForest() {
  post({ t: 'focus', target: 'chrome' });
  const target = S.forest?.view === 'canopy' ? canopyFocus() : forestHistoryFocus();
  (target ?? $('forest-close')).focus({preventScroll:true});
  if (S.forest?.view !== 'canopy') target?.scrollIntoView({ block: 'nearest' });
}
function renderForest() {
  const f = S.forest;
  if (!f || S.overlay !== 'forest') return;
  const within = $('forest').contains(document.activeElement);
  $('forest-undo').hidden = !f.undo;
  patchChildren($('forest-undo'), f.undo ? `<span data-key="text">${esc(f.undo.text)}</span><button data-key="undo" data-delete-id="${f.undo.id}">${esc(f.undo.label)}</button>` : '');
  $('forest-count').toggleAttribute('data-finding', !!f.canopy?.find);
  $('forest-count').textContent = f.canopy?.find?.count ?? f.canopy?.hint ?? f.count;
  for (const b of $('forest-views').children) b.setAttribute('aria-pressed', String(b.dataset.view === f.view));
  $('forest-canopy').hidden = f.view !== 'canopy';
  for (const id of ['canopy-layout','canopy-zoom','canopy-fit','canopy-legend']) $(id).hidden = f.view !== 'canopy';
  $('canopy-back').hidden = f.view !== 'canopy' || !f.canopy?.back;
  const find = $('forest-find');
  find.hidden = false;
  if (f.view === 'canopy') {
    const toolbar = $('forest').querySelector('.forest-toolbar');
    if (find.parentElement !== toolbar) toolbar.insertBefore(find, $('forest-close'));
    if (f.canopy?.field) {
      find.placeholder = f.canopy.field.placeholder;
      find.setAttribute('aria-label', f.canopy.field.label);
    }
  }
  $('forest-history').hidden = f.view !== 'history';
  const elsewhere = $('forest-elsewhere');
  const groups = f.view === 'canopy' ? (f.elsewhere ?? []) : [];
  elsewhere.hidden = !groups.length;
  if (groups.length) renderElsewhere(elsewhere, groups);
  if (f.view === 'canopy') renderCanopy(f.canopy);
  else renderHistory(f.history);
  const empty = f.view === 'canopy' ? null : f.history.empty;
  $('forest-empty').hidden = !empty;
  $('forest-empty').textContent = empty ?? '';
  if (within && (!$('forest').contains(document.activeElement) || !document.activeElement.getClientRects().length)) focusForest();
}
function renderElsewhere(container, groups) {
  patchChildren(container, groups.map(g =>
    `<div class="elsewhere-group" data-key="dev-${g.device}">`
      + `<div class="elsewhere-head"><span>${esc(g.heading)}</span>${g.lastSeen ? `<small>${esc(g.lastSeen)}</small>` : ''}</div>`
      + `<div class="elsewhere-list">`
      + g.trees.map(t =>
        `<div class="elsewhere-row" data-key="tree-${t.id}" data-id="${t.id}" data-tree-menu>`
          + `<button class="elsewhere-open" data-elsewhere-open="${t.id}">`
          + `<b>${esc(t.title)}</b><span class="elsewhere-meta">${esc(t.pages)}</span>`
          + (t.saved ? '<span class="badge">Saved</span>' : '')
          + (t.waiting ? `<span class="elsewhere-waiting">${t.waiting} waiting</span>` : '')
          + `</button>`
          + `<button class="elsewhere-continue" data-elsewhere-continue="${t.id}">Continue here</button>`
          + (t.waitingPages?.length
            ? `<div class="elsewhere-pages">${t.waitingPages.map(p => `<button class="elsewhere-page" data-elsewhere-page="${p.id}">Read: ${esc(p.title)}</button>`).join('')}</div>`
            : '')
          + `</div>`
      ).join('')
      + `</div></div>`
  ).join(''));
}
function openForestTree(id) { treeAct(id, 'open'); }
$('forest').addEventListener('click', e => {
  const cont = e.target.closest('[data-elsewhere-continue]');
  if (cont) { post({ t: 'forest', do: 'continue', tree: cont.dataset.elsewhereContinue }); return; }
  const page = e.target.closest('[data-elsewhere-page]');
  if (page) { post({ t: 'forest', do: 'elsewhere-page', id: page.dataset.elsewherePage }); return; }
  const open = e.target.closest('[data-elsewhere-open]');
  if (open) { treeAct(open.dataset.elsewhereOpen, 'open'); return; }
  if (S.forest?.view === 'canopy') canopyClick(e); else forestHistoryClick(e);
});
$('forest').addEventListener('contextmenu', (e) => {
  const el = e.target.closest('[data-tree-menu]');
  if (!el) return;
  e.preventDefault();
  openPopover('tree', el, { source: 'forest', id: el.dataset.id });
  post({ t: 'focus', target: 'chrome' });
  $('popover').querySelector('button')?.focus();
});
$('forest-views').addEventListener('click', (e) => {
  const b = e.target.closest('[data-view]');
  if (b) post({ t: 'forest', do: 'show', view: b.dataset.view });
});
$('forest-find').addEventListener('input', () => post({t:'forest',do:'find',query:$('forest-find').value}));
$('forest-close').addEventListener('click', () => { if (!playCanopyZoom(true)) closeOverlay(); });
$('forest').querySelector('.scrim').addEventListener('mousedown', closeOverlay);
$('forest').addEventListener('keydown', (e) => {
  if (S.popover || e.ctrlKey || e.altKey || e.metaKey || e.isComposing) return;
  if (S.forest?.view === 'canopy') canopyKey(e); else forestHistoryKey(e);

});

$('forest-undo').addEventListener('click', e => { const b=e.target.closest('[data-delete-id]'); if(b) post({t:'forest',do:'undo',id:b.dataset.deleteId}); });

function forestFindKey(e, action) {
  const field=e.target===$('forest-find');
  if(!field && [...e.key].length===1 && e.key!==' ') {
    $('forest-find').focus();$('forest-find').value+=e.key;
    post({t:'forest',do:action,query:$('forest-find').value});return true;
  }
  if(field && e.key==='ArrowDown') {focusForest();return true;}
  return false;
}

function forestMenu(id) {
  if (S.forest?.view === 'canopy') {
    const item = S.forest.canopy.items.find(i => i.id === id);
    if (item?.menu) return item.menu;
    for (const g of S.forest.elsewhere ?? []) {
      const t = g.trees.find(t => t.id === id);
      if (t?.menu) return t.menu;
    }
    return null;
  }
  return forestHistoryMenu(id);
}
