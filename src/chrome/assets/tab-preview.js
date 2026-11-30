'use strict';

const CanopyTabPreview = {
  mount(tabRow, card, status, host, clock = window) {
    const picture = card.querySelector('.tab-preview-picture');
    const caption = picture.querySelector('.tab-preview-caption');
    const head = card.querySelector('.tab-preview-head');
    const body = card.querySelector('.tab-preview-rows');
    const tabAt = target => target?.closest('#tab-row .tab[data-id]');
    const eligible = tab => tab?.isConnected && !tab.hidden && host.eligible(tab);
    const restingRow = () => body.querySelector('[aria-current="page"]');
    const controls = () => [...body.querySelectorAll('[data-preview-row] .column-page')];
    let state = { phase: 'closed' };
    let nextTicket = 0;
    let nextGeometry = 0;
    let pointerPosition;

    const phase = () => state.phase === 'leaving' ? state.returnTo : state.phase;
    function setPhase(next) {
      if (state.phase === 'leaving') state.returnTo = next;
      else state.phase = next;
    }

    function close(restoreFocus = false, sync = true) {
      if (state.phase === 'closed') return;
      const before = state;
      const hadFocus = card.contains(document.activeElement) || before.focus != null;
      before.picture?.image?.remove();
      picture.hidden = true;
      state = { phase: 'closed' };
      clock.clearTimeout(before.dwell);
      clock.clearTimeout(before.grace);
      if (before.ticket) host.watch(before.ticket, null);
      before.anchor.removeAttribute('aria-controls');
      card.hidden = true;
      delete card.dataset.tree;
      delete card.dataset.ready;
      status.textContent = '';
      if (restoreFocus && hadFocus) {
        const fallback = tabRow.querySelector('.tab[tabindex="0"]:not([hidden])');
        const tab = before.anchor.isConnected && !before.anchor.hidden ? before.anchor : fallback;
        tab?.focus({ preventScroll: true });
      }
      if (sync) host.syncLayer();
    }

    function request(anchor, keyboard) {
      close(false, false);
      if (!eligible(anchor)) {
        host.syncLayer();
        return;
      }
      const ticket = String(++nextTicket);
      state = { phase: 'resting', anchor, ticket, focus: keyboard ? {} : null };
      host.dismissStrip();
      host.watch(ticket, anchor.dataset.id);
      host.syncLayer();
    }

    function stay() {
      if (state.phase !== 'leaving') return;
      clock.clearTimeout(state.grace);
      state.phase = state.returnTo;
    }

    function leave() {
      if (state.phase === 'closed' || state.phase === 'leaving') return;
      if (!state.ticket) {
        close();
        return;
      }
      state = { ...state, phase: 'leaving', returnTo: state.phase,
        grace: clock.setTimeout(() => close(), 200) };
    }

    function rememberPointer(event) {
      const { screenX: x, screenY: y } = event;
      if (pointerPosition && pointerPosition.x === x && pointerPosition.y === y) return false;
      pointerPosition = { x, y };
      return true;
    }

    function pointerMove(event) {
      if (event.pointerType === 'touch' || !rememberPointer(event) || event.buttons) return;
      const anchor = tabAt(event.target);
      if (anchor && !eligible(anchor)) {
        close();
      } else if (anchor && anchor !== state.anchor) {
        if (state.ticket) request(anchor, false);
        else {
          close(false, false);
          state = { phase: 'resting', anchor, dwell: clock.setTimeout(() => request(anchor, false), 300) };
          host.dismissStrip();
          host.syncLayer();
        }
      } else if (tabRow.contains(event.target) || card.contains(event.target)) {
        stay();
        if (!anchor && state.dwell) close();
      } else leave();
    }

    function focusedRow() {
      const rows = controls();
      const index = rows.indexOf(document.activeElement);
      return index < 0 ? null : { key: rows[index].closest('[data-preview-row]').dataset.key, index };
    }

    function focusRow(focus) {
      const rows = controls();
      const button = rows.find(row => row.closest('[data-preview-row]').dataset.key === focus.key)
        ?? rows[Math.min(focus.index, rows.length - 1)] ?? restingRow();
      button?.focus({ preventScroll: true });
    }

    function preparePicture() {
      const { picture: ref, column } = state.value;
      if (ref?.src === state.picture?.src && column.here === state.picture?.rest) return;
      state.picture?.image?.remove();
      state.picture = null;
      if (!ref) return;
      const pending = { src: ref.src, rest: column.here };
      state.picture = pending;
      const image = new Image();
      image.alt = '';
      image.draggable = false;
      image.src = ref.src;
      image.decode().then(() => host.applyPicture(() => {
        if (state.picture !== pending) return;
        pending.image = image;
        picture.prepend(image);
        if (!draw()) close(true);
        else host.syncLayer();
      }), () => {});
    }

    function draw() {
      const layout = host.layout();
      if (!layout || !eligible(state.anchor)) return false;
      const { title, waiting, sites, column } = state.value;
      const root = column.nodes[0].face;
      const count = column.nodes.length;
      const pages = `${count} page${count === 1 ? '' : 's'}`;
      const siteList = sites?.top.map(site =>
        `<span aria-label="${host.esc(site.name)}, ${site.pages} pages">${host.fav(site.url, site.opened, 12)}${site.pages}</span>`).join('') ?? '';
      const key = host.shortcut(state.anchor);
      const tab = state.anchor.getBoundingClientRect();
      state.position = [layout.id, tab.left, tab.bottom, key];
      const html = `<span class="tab-preview-root">${host.fav(root.url, root.loaded, 16)}</span>`
        + `<b class="tab-preview-title">${host.esc(title)}</b>`
        + `<span class="tab-preview-stats"><small>${pages}${waiting ? ` · <em>${waiting} waiting</em>` : ''}</small>`
        + (siteList ? `<span class="tab-preview-sites">${siteList}${sites.remaining ? `<span>+${sites.remaining}</span>` : ''}</span>` : '')
        + '</span>' + (key ? `<kbd>${host.esc(key)}</kbd>` : '');
      if (head.innerHTML !== html) host.patchChildren(head, html);
      card.setAttribute('aria-label', `${title}, ${pages}`);
      card.hidden = false;

      const top = tab.bottom + 4;
      const left = Math.max(8, Math.min(tab.left, layout.window[2] - card.offsetWidth - 8));
      card.style.left = `${left}px`;
      card.style.top = `${top}px`;
      const rowHeight = parseFloat(getComputedStyle(card).getPropertyValue('--column-row-height'));
      const available = layout.window[3] - top - head.offsetHeight - 6;
      const showPicture = !!state.picture?.image && card.offsetWidth === 300 && available >= 150 + 3 * rowHeight;
      picture.hidden = !showPicture;
      if (showPicture) {
        const face = column.nodes.find(node => node.id === column.here).face;
        const site = state.value.picture.site;
        const label = face.title;
        picture.setAttribute('aria-label', `Open ${label}`);
        const html = host.fav(face.url, face.loaded, 14)
          + `<span><b>${host.esc(label)}</b><small>${host.esc(site)}</small></span>`;
        if (caption.innerHTML !== html) caption.innerHTML = html;
      }
      const budget = showPicture
        ? Math.min(7, Math.floor((available - 150) / rowHeight))
        : Math.min(10, Math.floor(available / rowHeight));
      if (budget < 3) return false;

      const focus = focusedRow();
      const folded = CanopyColumnOutline.outline(column, budget);
      const rows = host.rowView.forTree(column);
      const names = rows.siblingNames(folded);
      const { above, shown, below } = CanopyColumnOutline.windowAroundCurrent(folded, budget);
      const cut = (key, text) => `<div class="tab-preview-cut" data-key="${key}"><span aria-hidden="true">···</span>${text}</div>`;
      host.patchChildren(body, (above ? cut('above', `${above} row${above === 1 ? '' : 's'} above`) : '')
        + shown.map(row => rows.renderPreview(row, names.get(row.id))).join('')
        + (below ? cut('below', `${below} more row${below === 1 ? '' : 's'}`) : ''));

      const rect = card.getBoundingClientRect();
      const bounds = [rect.x, rect.y, rect.width, rect.height];
      const prior = state.geometry;
      if (prior?.layout !== layout.id || bounds.some((side, i) => side !== prior.bounds[i])) {
        state.focus ??= focus;
        state.geometry = { layout: layout.id, serial: String(++nextGeometry), bounds };
        setPhase('staged');
        card.inert = true;
        delete card.dataset.ready;
        state.anchor.removeAttribute('aria-controls');
      } else if (phase() === 'open' && focus && !card.contains(document.activeElement)) {
        focusRow(focus);
      }
      return true;
    }

    function reconcile() {
      if (state.phase !== 'closed' && !eligible(state.anchor)) {
        close(!state.anchor.isConnected || state.anchor.hidden, false);
      }
      return state.ticket
        ? { geometry: state.geometry?.layout === host.layout().id ? state.geometry : null }
        : null;
    }

    document.addEventListener('pointermove', pointerMove);
    document.addEventListener('pointerout', event => { if (!event.relatedTarget) leave(); });
    document.addEventListener('pointerdown', event => { if (!card.contains(event.target)) close(); }, true);
    document.addEventListener('dragstart', () => close(), true);
    // WebKit can send a move at the stationary drop point when a native drag releases.
    document.addEventListener('dragover', rememberPointer, true);
    card.addEventListener('click', event => {
      if (phase() !== 'open') return;
      const tree = state.anchor.dataset.id;
      if (!picture.hidden && event.target.closest('.tab-preview-picture')) {
        close();
        host.openTree(tree);
      } else {
        const row = event.target.closest('[data-preview-page]');
        if (!row) return;
        close();
        host.openRow(tree, row.dataset.previewPage);
      }
    });
    card.addEventListener('contextmenu', event => event.preventDefault());
    card.addEventListener('keydown', event => {
      if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
      const rows = controls();
      const index = rows.indexOf(event.target);
      const next = { ArrowUp: index - 1, ArrowDown: index + 1, Home: 0, End: rows.length - 1 };
      if (!Object.hasOwn(next, event.key)) return;
      rows[next[event.key]]?.focus({ preventScroll: true });
      event.preventDefault();
    });

    return {
      busy: () => state.phase !== 'closed',
      close,
      leave,
      leftWindow() {
        pointerPosition = undefined;
        close();
      },
      reconcile,
      position() {
        if (state.value && eligible(state.anchor)) {
          const tab = state.anchor.getBoundingClientRect();
          const position = [host.layout().id, tab.left, tab.bottom, host.shortcut(state.anchor)];
          if (position.some((part, i) => part !== state.position?.[i]) && !draw()) close(true, false);
        }
        host.syncLayer();
      },
      fromTabKey(event) {
        if (['ArrowLeft', 'ArrowRight'].includes(event.key)) close();
        if (event.key === 'Escape' && state.phase !== 'closed') {
          close(true);
          event.preventDefault();
          return true;
        }
        if (event.key !== 'ArrowDown' || event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return false;
        const anchor = tabAt(event.target);
        if (!eligible(anchor)) return false;
        if (state.anchor === anchor && state.ticket) {
          stay();
          if (phase() === 'open') focusRow({});
          else state.focus = {};
        } else request(anchor, true);
        event.preventDefault();
        return true;
      },
      receive(update) {
        if (!state.ticket || update.ticket !== state.ticket || update.tree !== state.anchor.dataset.id) return;
        const revision = BigInt(update.frameRevision);
        if (state.revision >= revision) return;
        if (!update.card) {
          close(true);
          return;
        }
        state.revision = revision;
        state.value = update.card;
        preparePicture();
        card.dataset.tree = update.tree;
        if (!draw()) close(true);
        else host.syncLayer();
      },
      boundsApplied(layout, serial) {
        if (phase() !== 'staged' || layout !== host.layout().id || layout !== state.geometry.layout || serial !== state.geometry.serial) return;
        if (!reconcile()) {
          host.syncLayer();
          return;
        }
        setPhase('open');
        card.inert = false;
        card.dataset.ready = '';
        state.anchor.setAttribute('aria-controls', card.id);
        const focus = state.focus;
        state.focus = null;
        if (focus) focusRow(focus);
        else if (!status.textContent) status.textContent = card.getAttribute('aria-label');
      },
    };
  },
};
