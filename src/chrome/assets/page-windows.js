'use strict';

const gripDots = '<svg width="16" height="20" viewBox="0 0 16 20" fill="currentColor" aria-hidden="true">'
  + [4,10,16].map(y => `<circle cx="5" cy="${y}" r="1.55"/><circle cx="11" cy="${y}" r="1.55"/>`).join('') + '</svg>';
const gripName = page => 'Move ' + page.label + ' to the left, right or a separate window';
const mainPage = () => S.frame?.panes?.left ?? S.frame?.committed ?? current();
const inlinePair = () => S.frame?.panes && !S.frame.panes.detached;
const halfPage = () => ['left', 'right'].includes(S.frame?.unpaired);
const vacantSide = () => S.frame.unpaired === 'left' ? 'right' : 'left';
const pageDrop = $('page-drop');
let pageDrag = null;

// On Wayland, WebKit clears the chrome outside moving previews unless the whole layer repaints.
function repaintChrome(timing) {
  return document.body.animate([{opacity:.998}, {opacity:1}], timing);
}

function windowGrip(page) {
  return `<span class="window-grip" data-grip="${esc(page.id)}" title="${esc(gripName(page))}">${gripDots}</span>`;
}

function readingPages() {
  const shape = S.layout;
  if (inlinePair()) return [[S.frame.panes.left, shape.split[0]], [S.frame.panes.right, shape.split[1]]];
  if (halfPage()) return [[mainPage(), shape.split[S.frame.unpaired === 'left' ? 0 : 1]]];
  return S.frame?.unpaired === 'window' ? [] : [[mainPage(), shape.content]];
}

function pageBox(el, [x, y, w, h]) {
  Object.assign(el.style, { left: x+'px', top: y+'px', width: w+'px', height: h+'px' });
}

function renderPageWindows() {
  const grip = $('page-grip'), bars = $('page-bars'), picker = $('page-picker');
  const reading = S.frame?.pageWindows && S.layout && !S.layout.fullscreen && S.surface === 'reading' && !veiled() && visit(mainPage());
  if (pageDrag && !samePageLayout(pageDrag)) cancelPageDrag();
  const split = inlinePair() || halfPage();
  bars.hidden = !reading || !split;
  picker.hidden = !reading || !S.frame.unpaired;
  grip.hidden = !reading || split || S.frame.unpaired === 'window';
  if (!grip.hidden) {
    grip.dataset.grip = mainPage();
    grip.title = gripName(reading);
    grip.setAttribute('aria-label', grip.title);
  }
  if (!bars.hidden) {
    const [x,y,w] = S.layout.content;
    const h = S.layout.split[0][1] - y;
    pageBox(bars, [x,y,w,h]);
    const html = readingPages().map(([id, [left, , width]]) => {
      const page = visit(id);
      if (!page) return '';
      return `<div class="page-bar" style="left:${left-x}px;width:${width}px" data-active="${current() === id}">
        <button class="window-grip" data-grip="${id}" title="${esc(gripName(page))}" aria-label="${esc(gripName(page))}">${gripDots}</button>
        <button class="page-address" data-address="${id}" title="${esc(page.label+'\n'+page.url)}">${fav(page.url,true,15)}<span>${esc(page.url)}</span></button>
        <button class="icon-button" data-detach="${id}" title="Pop out this page" aria-label="Pop out this page">${icon('popOut')}</button>
      </div>`;
    }).join('');
    if (bars._html !== html) { bars.innerHTML = html; bars._html = html; }
  }
  if (!picker.hidden) {
    const [x,y,w,h] = S.layout.content;
    const area = halfPage() ? S.layout.split[vacantSide() === 'left' ? 0 : 1] : S.layout.content;
    pageBox(picker, [area[0],y,area[2],h]);
    const pages = Object.values(S.frame.visits).filter(v => v.canPair && v.id !== current());
    const html = pages.map(v => `<button data-choose="${v.id}">${fav(v.url, v.live, 18)}
      <span><b>${esc(v.label)}</b><small>${esc(v.url)}</small></span>${v.dot === 'queued' ? '<em>Waiting</em>' : ''}</button>`).join('');
    const list = $('pane-choices');
    if (list._html !== html) { list.innerHTML = html; list._html = html; }
  } else $('pane-url').value = '';
}

function placePage(id, target) {
  const source = current();
  if (S.overlay === 'forest') closeOverlay();
  intent('place-page', { source, id, target });
}

$('page-grip').innerHTML = gripDots;
$('cancel-picker').innerHTML = icon('close');
$('cancel-picker').onclick = () => intent('single-pane');
$('page-bars').onclick = e => {
  const data = e.target.closest('button')?.dataset;
  if (data?.detach) placePage(data.detach, 'window');
  if (data?.address) {
    if (data.address !== current()) intent('restore', {id:data.address});
    else openPalette({scope: data.address, text: visit(data.address).url});
  }
};
$('pane-choices').onclick = e => {
  const id = e.target.closest('[data-choose]')?.dataset.choose;
  if (id) placePage(id, vacantSide());
};
$('fill-pane').onsubmit = e => {
  e.preventDefault();
  const field = $('pane-url'), raw = field.value.trim();
  try {
    const url = new URL(/^[a-z][a-z0-9+.-]*:\/\//i.test(raw) ? raw : 'https://' + raw);
    if (!['https:','http:'].includes(url.protocol)) throw new Error();
    intent('fill-pane', {source: current(), url:url.href, target:vacantSide()});
  } catch {
    field.setCustomValidity('Enter a web address starting with http or https.');
    field.reportValidity();
  }
};
$('pane-url').oninput = e => e.target.setCustomValidity('');
$('pane-url').onfocus = () => post({t:'focus',target:'chrome'});

for (const [index,label] of ['Left','Right','Pop out'].entries()) {
  const box = pageDrop.querySelectorAll('[data-destination]')[index];
  box.innerHTML = icon(index === 2 ? 'popOut' : 'panes') + label;
}

function arrangementKey() {
  const pair = S.frame?.panes;
  return [S.layout?.id, current(), pair?.left, pair?.right, pair?.detached, S.frame?.unpaired].join('/');
}
function samePageLayout(drag) {
  return drag.key === arrangementKey() && visit(drag.id)?.canPair;
}
function cancelPageDrag() {
  if (!pageDrag) return;
  const {pointer, repaint} = pageDrag;
  pageDrag = null;
  repaint.cancel();
  if (pointer != null && pageDrop.hasPointerCapture(pointer)) pageDrop.releasePointerCapture(pointer);
  pageDrop.hidden = true;
  delete pageDrop.dataset.target;
  syncLayer();
}
function movePageDrag(e) {
  const drag = pageDrag;
  if (drag?.pointer !== e.pointerId) return;
  if (Math.hypot(e.clientX-drag.x, e.clientY-drag.y) > 4) drag.moved = true;
  const target = document.elementFromPoint(e.clientX,e.clientY)?.closest('[data-destination]');
  pageDrop.dataset.target = target?.dataset.destination ?? '';
  const [x,y,w,h] = S.layout.content;
  const card = pageDrop.querySelector('.dragged-page');
  const px = clamp(e.clientX-x+14, 6, w-card.offsetWidth-6);
  const py = clamp((target?.getBoundingClientRect().bottom ?? e.clientY)-y+18, 6, h-card.offsetHeight-6);
  card.style.transform = `translate(${px}px,${py}px)`;
  card.hidden = !drag.moved;
}
function beginPageDrag(grip, event) {
  const id = grip.dataset.grip, page = visit(id);
  if (!S.frame?.pageWindows || !page?.canPair || !S.layout || S.popover) return;
  cancelPageDrag();
  if (mapView) { settleMotion(); hideTip(); untrace(); }
  const repaint = repaintChrome(event ? {duration:300, iterations:Infinity, direction:'alternate'} : 150);
  pageDrag = {id, key:arrangementKey(), pointer:event?.pointerId, x:event?.clientX, y:event?.clientY, moved:false, repaint};
  const card = pageDrop.querySelector('.dragged-page');
  card.innerHTML = fav(page.url, page.live || page.loaded, 16) + '<span>' + esc(page.label) + '</span>';
  card.hidden = true;
  pageDrop.hidden = false;
  syncLayer();
  if (event) pageDrop.setPointerCapture(event.pointerId);
  else pageDrop.querySelector('button').focus();
}
function finishPageDrop(target) {
  const drag = pageDrag;
  cancelPageDrag();
  if (target && drag && samePageLayout(drag)) placePage(drag.id, target);
}
document.addEventListener('pointerdown', e => {
  if (e.button !== 0 || !e.isPrimary) return;
  if (pageDrag && !e.target.closest('[data-destination]')) { cancelPageDrag(); return; }
  const grip = e.target.closest('[data-grip]');
  if (!grip) return;
  e.stopPropagation();
  e.preventDefault();
  beginPageDrag(grip, e);
}, true);
pageDrop.addEventListener('pointermove', movePageDrag);
pageDrop.addEventListener('pointerup', e => {
  if (!pageDrag || e.pointerId !== pageDrag.pointer) return;
  movePageDrag(e);
  if (pageDrag.moved) finishPageDrop(pageDrop.dataset.target);
  else {
    pageDrag.pointer = null;
    pageDrag.repaint.cancel();
    pageDrag.repaint = repaintChrome(150);
    pageDrop.querySelector('button').focus();
    post({t:'focus',target:'chrome'});
  }
});
pageDrop.addEventListener('lostpointercapture', e => {
  if (e.pointerId === pageDrag?.pointer) cancelPageDrag();
});
pageDrop.addEventListener('pointercancel', cancelPageDrag);
pageDrop.addEventListener('click', e => {
  const target = e.target.closest('[data-destination]');
  if (target) finishPageDrop(target.dataset.destination);
});
document.addEventListener('click', e => {
  const grip = e.target.closest('[data-grip]');
  if (!grip) return;
  e.preventDefault();
  e.stopPropagation();
  if (!e.detail) beginPageDrag(grip);
}, true);
window.addEventListener('blur', cancelPageDrag);
