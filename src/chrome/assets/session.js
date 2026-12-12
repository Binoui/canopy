'use strict';

const CanopySession = (() => {
  const BRANCH_SVG = '<svg class="icon" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round"><circle cx="4" cy="4" r="1.8"/><circle cx="12" cy="4" r="1.8"/><circle cx="12" cy="12" r="1.8"/><path d="M4 5.8V10a2 2 0 0 0 2 2h4.2M4 5.8V6a2 2 0 0 1 2-2h4.2"/></svg>';

  const ROW_CLASS = {
    card: 'grid-card',
    row: 'active-row',
    chip: 'top-page-chip',
    overflow: 'session-overflow-row',
  };

  const KEY_PREFIX = {
    card: 'p',
    row: 'l',
    chip: 'chip',
    overflow: 'overflow',
  };

  const SIDEBAR_PRIMARY_SELECTOR = '.tree-header-btn, .page-main, .back-row, .whole-tree-btn';
  const TOP_PRIMARY_SELECTOR = '.back-chip, .page-main, #session-top-overflow, .whole-tree-btn';

  function pinSvg(pinned) {
    return `<svg class="icon pin-icon" viewBox="0 0 16 16" fill="${pinned ? 'currentColor' : 'none'}" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M9.5 2.5L13.5 6.5L11 9L11.5 11.5L9.5 13.5L6.5 10.5L3 14L6.5 10.5L2.5 6.5L4.5 4.5L7 5L9.5 2.5Z"/></svg>`;
  }

  function isWaitingPage(page) {
    return typeof page.waiting === 'boolean'
      ? page.waiting
      : page.standing === 'waiting' || (page.standing === 'pinned' && page.unread);
  }

  function pageAriaLabel(page) {
    if (page.label) return page.label;
    const parts = [page.title];
    if (page.standing === 'pinned') parts.push('pinned');
    if (isWaitingPage(page)) parts.push(page.loaded ? 'waiting, loaded' : 'waiting, not loaded');
    if (page.playing) parts.push('playing sound');
    return parts.join(', ');
  }

  function nextSidebarTarget(items, current, key) {
    if (!items.length) return null;
    if (key === 'Home') return items[0];
    if (key === 'End') return items[items.length - 1];
    const from = current.getBoundingClientRect();
    const fromCenter = (from.left + from.right) / 2;

    if (key === 'ArrowLeft' || key === 'ArrowRight') {
      const sameRow = items
        .filter((el) => {
          if (el === current) return false;
          const r = el.getBoundingClientRect();
          const overlapY = Math.min(from.bottom, r.bottom) - Math.max(from.top, r.top);
          if (overlapY <= 4) return false;
          return key === 'ArrowRight' ? r.left > from.left + 2 : r.right < from.right - 2;
        })
        .sort((a, b) => {
          const ra = a.getBoundingClientRect();
          const rb = b.getBoundingClientRect();
          return key === 'ArrowRight' ? ra.left - rb.left : rb.right - ra.right;
        });
      return sameRow[0] ?? null;
    }

    const down = key === 'ArrowDown';
    const candidates = items
      .filter((el) => {
        if (el === current) return false;
        const r = el.getBoundingClientRect();
        return down ? r.top >= from.bottom - 2 : r.bottom <= from.top + 2;
      })
      .map((el) => {
        const r = el.getBoundingClientRect();
        const dy = down ? Math.max(0, r.top - from.bottom) : Math.max(0, from.top - r.bottom);
        const overlapX = Math.max(0, Math.min(from.right, r.right) - Math.max(from.left, r.left));
        const dx = Math.abs((r.left + r.right) / 2 - fromCenter);
        return { el, dy, overlapX, dx };
      });
    if (!candidates.length) return null;
    const minDy = Math.min(...candidates.map((c) => c.dy));
    const nearestRow = candidates.filter((c) => c.dy <= minDy + 6);
    nearestRow.sort((a, b) => (b.overlapX - a.overlapX) || (a.dx - b.dx));
    return nearestRow[0].el;
  }

  function mount(sidebar, topRow, host) {
    const {
      esc, icon, fav, playingMark, patchChildren,
      trees: getTrees, treeMark, brandHtml, goBack,
      intent, activate, treeAct, openTreeMenu,
      openArchive, openOverflow, isOverflowOpen, newTree, toggleForest,
      reducedMotion, surface, startLabel,
    } = host;

    const brandBtn = sidebar.querySelector('#session-brand-btn');
    const newTreeBtn = sidebar.querySelector('#session-new-tree');
    const railToggleBtn = sidebar.querySelector('#session-rail-toggle');
    const scroll = sidebar.querySelector('.session-sidebar-scroll');

    brandBtn.innerHTML = brandHtml();
    newTreeBtn.innerHTML = icon('plus');
    railToggleBtn.innerHTML = icon('column');

    let session = null;
    let layout = null;
    let presence = false;
    let pointerInside = false;
    let menuOpen = false;
    let archiveTracker = { tree: null, count: 0 };
    let pulseTimer = null;
    let pulsingArchive = false;
    const renderErrors = [];

    function isOpenTree(el) {
      const openTree = session?.open?.tree;
      return !!openTree && el?.dataset?.tree === openTree;
    }

    function fallbackElement() {
      const box = document.createElement('div');
      box.className = 'session-render-error';
      box.setAttribute('role', 'status');
      box.appendChild(document.createTextNode("Couldn't show this tree's pages."));
      const tree = session?.open?.tree;
      if (tree) {
        box.appendChild(document.createTextNode(' '));
        const btn = document.createElement('button');
        btn.type = 'button';
        btn.className = 'session-render-error-action';
        btn.dataset.openArchive = tree;
        btn.textContent = 'Whole tree';
        box.appendChild(btn);
      }
      return box;
    }

    function guarded(surfaceName, hostEl, rowsEl, draw) {
      try {
        draw();
        hostEl.removeAttribute('data-render-error');
      } catch (error) {
        renderErrors.push({ surface: surfaceName, message: String(error?.message ?? error) });
        if (renderErrors.length > 20) renderErrors.shift();
        console.error(`Canopy ${surfaceName} failed to draw`, error);
        hostEl.setAttribute('data-render-error', '');
        rowsEl.replaceChildren(fallbackElement());
      }
    }

    function sessionFav(url, opened, size, playing) {
      return `<span class="session-fav-wrap${playing ? ' playing' : ''}">${fav(url, opened, size)}${playingMark(playing)}</span>`;
    }

    function rowActionsHtml(treeId, page, tabIndex = -1) {
      const pinned = page.standing === 'pinned';
      const pinLabel = pinned ? 'Unpin page' : 'Pin page';
      return '<span class="row-actions" data-key="actions">'
        + `<button class="row-action" type="button" data-key="pin" tabindex="${tabIndex}" data-session-pin="${page.id}" data-tree="${treeId}" data-pinned="${pinned}" title="${pinLabel}" aria-label="${esc(`${pinLabel}: ${page.title}`)}">${pinSvg(pinned)}</button>`
        + `<button class="row-action" type="button" data-key="put-away" tabindex="${tabIndex}" data-session-archive="${page.id}" data-tree="${treeId}" title="Put away · stays in Whole tree" aria-label="${esc(`Put away ${page.title}`)}">${icon('close')}</button>`
        + '</span>';
    }

    function waitingDot(page) {
      if (!isWaitingPage(page)) return '';
      return `<span class="dot-waiting${page.loaded ? '' : ' unloaded'}" title="${page.loaded ? 'Waiting (loaded)' : 'Waiting'}" aria-hidden="true"></span>`;
    }

    function pageRow(kind, treeId, page) {
      const overflow = kind === 'overflow';
      const pinned = page.standing === 'pinned';
      const favSize = kind === 'chip' || overflow ? 15 : 16;
      const favHtml = sessionFav(page.url, !page.unread || page.loaded, favSize, page.playing);
      const dotHtml = waitingDot(page);
      const pinBadge = kind === 'chip' && pinned
        ? `<span class="chip-pin-badge" aria-hidden="true">${pinSvg(true)}</span>`
        : '';
      const mainBody = kind === 'card'
        ? `<span class="grid-card-icons">${favHtml}${dotHtml}</span><span class="page-title">${esc(page.title)}</span>`
        : `${favHtml}${pinBadge}${dotHtml}<span class="page-title">${esc(page.title)}</span>${overflow && pinned ? '<span class="menu-detail">Pinned</span>' : ''}`;
      const indent = kind === 'row' ? (page.indent ?? 0) : 0;
      const nested = kind === 'chip' && Boolean(page.nested);
      const wrapAttrs = `class="${ROW_CLASS[kind]}" data-key="${KEY_PREFIX[kind]}-${page.id}"`
        + (overflow ? '' : ` data-session-page="${page.id}" data-drop-page="${page.id}"`)
        + ` data-tree="${treeId}" data-standing="${page.standing}" data-pinned="${pinned}" data-current="${page.current}" data-indent="${indent}" data-nested="${nested}" data-page-menu="${page.id}"`;
      const btnAttrs = `class="page-main" type="button" data-key="main"`
        + (overflow
          ? ` data-overflow-open="${page.id}" data-tree="${treeId}"`
          : ` draggable="true" data-drag-source="${page.id}" data-session-page-main="${page.id}" data-tree="${treeId}" tabindex="-1"`)
        + ` aria-label="${esc(pageAriaLabel(page))}" title="${esc(page.title)}"`
        + (page.current ? ' aria-current="page"' : '');
      return `<div ${wrapAttrs}><button ${btnAttrs}>${mainBody}</button>${rowActionsHtml(treeId, page, overflow ? 0 : -1)}</div>`;
    }

    function backButtonHtml(open, inline) {
      const back = open.back;
      if (!back) return '';
      const cls = inline ? 'back-chip' : 'back-row';
      return `<button class="${cls}" type="button" data-key="back" tabindex="-1" data-session-back="${back.id}" data-back-from="${back.from}" data-tree="${open.tree}" title="${esc(back.label)}" aria-label="${esc(back.label)}">`
        + `<span class="back-icon" aria-hidden="true">${icon('back')}</span>`
        + fav(back.url, true, 14)
        + `<span class="back-title">${esc(back.title)}</span>`
        + '</button>';
    }

    function wholeTreeButtonHtml(open, inline) {
      const whole = open.whole;
      const cls = `whole-tree-btn${inline ? ' inline-chip' : ''}${pulsingArchive ? ' pulse' : ''}`;
      return `<button class="${cls}" type="button" data-key="whole" tabindex="-1" data-open-archive="${open.tree}" title="${esc(`${whole.label} · Open Canopy tree view`)}" aria-label="${esc(whole.label)}">`
        + `<span class="tree-archive-left">${BRANCH_SVG}<span class="tree-btn-label">Whole tree</span></span>`
        + `<span class="tree-count-badge">${whole.pages}</span>`
        + '</button>';
    }

    function syncRoving(container, selector) {
      const all = [...container.querySelectorAll(selector)];
      const visible = container.hidden ? all : all.filter((el) => el.getClientRects().length > 0);
      const items = visible.length ? visible : all;

      const active = document.activeElement;
      let stop = null;
      if (active && container.contains(active)) {
        stop = active.closest(selector) ?? active.closest('[data-session-page]')?.querySelector('.page-main') ?? null;
      }
      if (!stop || !items.includes(stop)) {
        stop = items.find((el) => el.matches('.page-main') && el.closest('[data-session-page]')?.dataset.current === 'true')
          ?? items.find((el) => el.matches('.page-main'))
          ?? items.find((el) => el.matches('.tree-header-btn') && el.closest('.tree-block')?.dataset.selected === 'true')
          ?? items[0]
          ?? null;
      }
      for (const el of all) el.tabIndex = el === stop ? 0 : -1;

      const focusedRow = active && container.contains(active) ? active.closest('[data-session-page]') : null;
      const allowActions = !!focusedRow && !(container === scroll && layout?.column?.placement === 'rail');
      for (const btn of container.querySelectorAll('.row-action')) {
        btn.tabIndex = allowActions && focusedRow.contains(btn) ? 0 : -1;
      }
    }

    function renderSidebar() {
      const col = layout?.column;
      const show = layout?.mode === 'left' && !layout.fullscreen && !!col?.rect;
      sidebar.hidden = !show;
      if (!show) return;

      sidebar.dataset.placement = col.placement;
      const [left, top, width, height] = col.rect;
      Object.assign(sidebar.style, {
        left: `${left}px`,
        top: `${top}px`,
        width: `${width}px`,
        height: `${height}px`,
      });

      const minPx = col.openMinWidth ?? 900;
      const toggleLabel = col.placement === 'docked'
        ? 'Collapse to rail'
        : col.widthForcedRail
          ? `Dock sidebar open (rail below ${minPx} px)`
          : 'Dock sidebar open';
      railToggleBtn.title = toggleLabel;
      railToggleBtn.setAttribute('aria-label', toggleLabel);
      railToggleBtn.dataset.nextRest = col.placement === 'docked' ? 'rail' : 'open';

      const onStart = surface() === 'start';
      const trees = getTrees();
      const open = onStart ? null : session?.open;

      if (!trees.length) {
        patchChildren(scroll, '<div class="session-empty-hint" data-key="empty">No open trees</div>');
        return;
      }

      const html = trees.map((tree) => {
        const selected = !!tree.active && !onStart;
        const expanded = selected && open && open.tree === tree.id;
        const panelId = `session-pages-${tree.id}`;
        const tabMuted = !tree.playing && !!tree.muted;
        const playing = tree.playing ? ', playing sound' : tabMuted ? ', muted' : '';
        const sub = tree.lineKind === 'page' ? tree.line : null;
        const waiting = tree.waiting ?? 0;

        let expandedHtml = '';
        if (expanded) {
          const pinnedHtml = open.pinned.length
            ? '<div class="section-kicker" data-key="k-pinned">Pinned</div>'
              + '<div class="pinned-grid" data-key="pinned-grid">'
              + open.pinned.map((page) => pageRow('card', open.tree, page)).join('')
              + '</div>'
            : '';

          const backHtml = backButtonHtml(open, false);

          const listHtml = '<div class="section-kicker" data-key="k-active">Pages</div>'
            + `<div class="active-list" data-key="active-list" role="group" aria-label="${esc(open.listLabel ?? 'Pages')}">`
            + open.list.map((page) => pageRow('row', open.tree, page)).join('')
            + '</div>';

          expandedHtml = `<div class="active-pages-wrap" id="${panelId}" data-key="open-${open.tree}">${pinnedHtml}${backHtml}${listHtml}${wholeTreeButtonHtml(open, false)}</div>`;
        }

        const waitHtml = waiting > 0
          ? `<span class="wait-pill" aria-hidden="true">${waiting}</span>`
          : '';
        return `<div class="tree-block" data-key="tree-${tree.id}" data-tree-id="${tree.id}" data-selected="${selected}">`
          + `<button class="tree-header-btn${tree.playing ? ' playing' : ''}${tabMuted ? ' muted' : ''}" type="button" data-key="header" tabindex="-1" draggable="true" data-session-tree="${tree.id}" title="${esc(`${tree.title}${sub ? ` · ${sub}` : ''}`)}" aria-label="${esc(tree.name + playing)}" aria-expanded="${expanded}"${expanded ? ` aria-controls="${panelId}"` : ''}>`
          + treeMark(tree, { size: 16 })
          + `<span class="tree-name-text">${esc(tree.title)}</span>`
          + waitHtml
          + '</button>'
          + expandedHtml
          + '</div>';
      }).join('');

      patchChildren(scroll, html);
      syncRoving(scroll, SIDEBAR_PRIMARY_SELECTOR);
    }

    function renderTopRow() {
      const row2 = layout?.mode === 'top' && !layout.fullscreen ? layout.rows?.[1] : null;
      topRow.hidden = !row2;
      if (!row2) return;

      const [left, top, width, height] = row2;
      Object.assign(topRow.style, {
        left: `${left}px`,
        top: `${top}px`,
        width: `${width}px`,
        height: `${height}px`,
      });

      const onStart = surface() === 'start';
      const open = onStart ? null : session?.open;
      if (!open) {
        patchChildren(topRow, `<div class="session-top-placeholder" data-key="placeholder">+ <span>${startLabel()}</span></div>`);
        return;
      }

      const allChips = [...open.pinned, ...open.list];
      const visibleCount = open.fit?.visible ?? allChips.length;
      const overflowCount = open.fit?.overflow ?? Math.max(0, allChips.length - visibleCount);
      const visible = allChips.slice(0, visibleCount);

      let html = backButtonHtml(open, true);
      html += visible.map((page) => pageRow('chip', open.tree, page)).join('');

      if (overflowCount > 0) {
        const expanded = Boolean(isOverflowOpen?.());
        html += `<button id="session-top-overflow" class="session-overflow-btn" type="button" data-key="overflow" tabindex="-1" aria-haspopup="menu" aria-controls="popover" aria-expanded="${expanded}" title="${overflowCount} more pages in this tree" aria-label="${overflowCount} more pages">+${overflowCount}</button>`;
      }

      html += wholeTreeButtonHtml(open, true);

      patchChildren(topRow, html);
      syncRoving(topRow, TOP_PRIMARY_SELECTOR);
    }

    function triggerArchivePulse() {
      if (reducedMotion.matches) return;
      clearTimeout(pulseTimer);
      pulsingArchive = true;
      for (const btn of document.querySelectorAll('.whole-tree-btn')) {
        btn.classList.add('pulse');
      }
      pulseTimer = setTimeout(() => {
        pulsingArchive = false;
        for (const btn of document.querySelectorAll('.whole-tree-btn')) {
          btn.classList.remove('pulse');
        }
      }, 420);
    }

    function updateArchivePulse(nextSession) {
      const open = nextSession?.open;
      if (!open) {
        archiveTracker = { tree: null, count: 0 };
        return;
      }
      const hidden = open.whole?.hidden ?? 0;
      if (archiveTracker.tree === open.tree && hidden > archiveTracker.count) {
        triggerArchivePulse();
      }
      archiveTracker = { tree: open.tree, count: hidden };
    }

    function render() {
      guarded('sidebar', sidebar, scroll, renderSidebar);
      guarded('top', topRow, topRow, renderTopRow);
    }

    function reportPresence(inside) {
      const col = layout?.column;
      if (sidebar.hidden || !col || !['rail', 'railOverlay'].includes(col.placement) || presence === inside) return;
      presence = inside;
      intent('rail-presence', { inside, session: col.session });
    }

    function pointerPresence(inside) {
      pointerInside = inside;
      if (!sidebar.inert && !menuOpen) reportPresence(inside);
    }

    sidebar.addEventListener('pointerenter', () => pointerPresence(true));
    sidebar.addEventListener('pointerleave', () => pointerPresence(false));
    window.addEventListener('pointermove', (event) => {
      if (!event.buttons && !sidebar.hidden) pointerPresence(sidebar.contains(event.target));
    });

    const clearKeyboardFocus = () => sidebar.removeAttribute('data-keyboard-focus');
    document.addEventListener('pointerdown', clearKeyboardFocus, true);
    window.addEventListener('blur', clearKeyboardFocus);

    brandBtn.addEventListener('click', () => toggleForest());
    newTreeBtn.addEventListener('click', () => newTree());
    railToggleBtn.addEventListener('click', () => {
      const rest = railToggleBtn.dataset.nextRest || 'rail';
      intent('set-column-rest', { rest });
    });

    function handleSessionClick(event, inSidebar) {
      const pinBtn = event.target.closest('[data-session-pin]');
      if (pinBtn) {
        event.stopPropagation();
        if (!isOpenTree(pinBtn)) return;
        const pinned = pinBtn.dataset.pinned === 'true';
        intent('session-pin', {
          tree: pinBtn.dataset.tree,
          page: pinBtn.dataset.sessionPin,
          pinned: !pinned,
        });
        return;
      }
      const archiveBtn = event.target.closest('[data-session-archive]');
      if (archiveBtn) {
        event.stopPropagation();
        if (!isOpenTree(archiveBtn)) return;
        intent('session-archive', {
          tree: archiveBtn.dataset.tree,
          page: archiveBtn.dataset.sessionArchive,
        });
        return;
      }
      const backBtn = event.target.closest('[data-session-back]');
      if (backBtn) {
        event.stopPropagation();
        const back = session?.open?.back;
        if (!isOpenTree(backBtn) || !back || back.id !== backBtn.dataset.sessionBack || back.from !== backBtn.dataset.backFrom) return;
        if (inSidebar) intent('column-row-activated');
        goBack(back.from);
        return;
      }
      const archiveOpen = event.target.closest('[data-open-archive]');
      if (archiveOpen) {
        event.stopPropagation();
        openArchive(archiveOpen.dataset.openArchive);
        return;
      }
      const overflowBtn = event.target.closest('#session-top-overflow');
      if (overflowBtn) {
        event.stopPropagation();
        openOverflow(overflowBtn);
        return;
      }
      const treeBtn = event.target.closest('[data-session-tree]');
      if (treeBtn) {
        if (inSidebar) intent('column-row-activated');
        treeAct(treeBtn.dataset.sessionTree, 'open');
        return;
      }
      const pageMain = event.target.closest('.page-main[data-session-page-main]');
      if (pageMain) {
        if (!isOpenTree(pageMain)) return;
        const keepFocus = inSidebar && layout?.column?.placement === 'docked'
          && event.detail === 0 && document.activeElement === pageMain;
        if (inSidebar && !keepFocus) intent('column-row-activated');
        activate(pageMain.dataset.sessionPageMain, { keepFocus });
      }
    }

    scroll.addEventListener('click', (event) => handleSessionClick(event, true));
    topRow.addEventListener('click', (event) => handleSessionClick(event, false));

    function bindRovingFocus(container, selector) {
      container.addEventListener('focusin', () => syncRoving(container, selector));
      container.addEventListener('focusout', (event) => {
        const next = event.relatedTarget;
        if (!next || !container.contains(next)) {
          for (const btn of container.querySelectorAll('.row-action')) btn.tabIndex = -1;
          return;
        }
        const prevRow = event.target.closest?.('[data-session-page]');
        const nextRow = next.closest?.('[data-session-page]');
        if (prevRow && prevRow !== nextRow) {
          for (const btn of prevRow.querySelectorAll('.row-action')) btn.tabIndex = -1;
        }
      });
    }
    bindRovingFocus(scroll, SIDEBAR_PRIMARY_SELECTOR);
    bindRovingFocus(topRow, TOP_PRIMARY_SELECTOR);

    function handleAuxMouseDown(event) {
      if (event.button !== 1) return;
      if (event.target.closest('[data-session-tree], .page-main')) {
        event.preventDefault();
      }
    }

    function handleAuxClick(event) {
      if (event.button !== 1) return;
      const treeBtn = event.target.closest('[data-session-tree]');
      if (treeBtn) {
        event.preventDefault();
        return;
      }
      if (event.target.closest('.row-action')) {
        event.preventDefault();
        return;
      }
      const pageMain = event.target.closest('.page-main[data-session-page-main]');
      if (!pageMain) return;
      event.preventDefault();
      if (!isOpenTree(pageMain)) return;
      intent('session-archive', { tree: pageMain.dataset.tree, page: pageMain.dataset.sessionPageMain });
    }
    scroll.addEventListener('mousedown', handleAuxMouseDown);
    topRow.addEventListener('mousedown', handleAuxMouseDown);
    scroll.addEventListener('auxclick', handleAuxClick);
    topRow.addEventListener('auxclick', handleAuxClick);

    scroll.addEventListener('contextmenu', (event) => {
      const treeBtn = event.target.closest('[data-session-tree]');
      if (!treeBtn) return;
      event.preventDefault();
      event.stopPropagation();
      openTreeMenu(treeBtn, treeBtn.dataset.sessionTree);
    });

    scroll.addEventListener('keydown', (event) => {
      if (event.defaultPrevented || event.ctrlKey || event.altKey || event.metaKey) return;
      if (event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10')) {
        const treeBtn = event.target.closest('[data-session-tree]');
        if (treeBtn) {
          event.preventDefault();
          event.stopPropagation();
          openTreeMenu(treeBtn, treeBtn.dataset.sessionTree);
          return;
        }
      }
      const pageMain = event.target.closest('.page-main[data-session-page-main]');
      if (pageMain && event.target === pageMain && event.key === 'Delete' && !event.repeat) {
        event.preventDefault();
        if (!isOpenTree(pageMain)) return;
        intent('session-archive', { tree: pageMain.dataset.tree, page: pageMain.dataset.sessionPageMain });
        return;
      }
      if (!['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
      if ((event.key === 'ArrowLeft' || event.key === 'ArrowRight') && event.target.closest('.row-action')) return;
      const items = [...scroll.querySelectorAll(SIDEBAR_PRIMARY_SELECTOR)]
        .filter((el) => el.getClientRects().length > 0);
      const current = event.target.closest(SIDEBAR_PRIMARY_SELECTOR)
        ?? event.target.closest('[data-session-page]')?.querySelector('.page-main');
      if (!current || !items.includes(current)) return;
      const target = nextSidebarTarget(items, current, event.key);
      if (target) {
        sidebar.setAttribute('data-keyboard-focus', '');
        target.focus({ preventScroll: true });
        target.scrollIntoView({ block: 'nearest' });
        event.preventDefault();
      }
    });

    topRow.addEventListener('keydown', (event) => {
      if (event.defaultPrevented || event.ctrlKey || event.altKey || event.metaKey) return;
      const pageMain = event.target.closest('.page-main[data-session-page-main]');
      if (pageMain && event.target === pageMain && event.key === 'Delete' && !event.repeat) {
        event.preventDefault();
        if (!isOpenTree(pageMain)) return;
        intent('session-archive', { tree: pageMain.dataset.tree, page: pageMain.dataset.sessionPageMain });
        return;
      }
      if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
      if (event.target.closest('.row-action')) return;
      const items = [...topRow.querySelectorAll(TOP_PRIMARY_SELECTOR)]
        .filter((el) => el.getClientRects().length > 0);
      const current = event.target.closest(TOP_PRIMARY_SELECTOR);
      const index = items.indexOf(current);
      if (index < 0) return;
      const next = event.key === 'Home' ? 0
        : event.key === 'End' ? items.length - 1
        : Math.max(0, Math.min(items.length - 1, index + (event.key === 'ArrowRight' ? 1 : -1)));
      items[next]?.focus({ preventScroll: true });
      event.preventDefault();
    });

    function overflowItems() {
      const open = session?.open;
      if (!open) return [];
      const all = [...open.pinned, ...open.list];
      const visible = open.fit?.visible ?? all.length;
      return all.slice(visible).map((page) => ({ tree: open.tree, page }));
    }

    function renderOverflowPopover(popover) {
      const items = overflowItems();
      if (!items.length) return false;
      patchChildren(
        popover,
        '<div class="menu-heading" data-key="heading">More pages in this tree</div>'
          + items.map(({ tree, page }) => pageRow('overflow', tree, page)).join(''),
      );
      for (const btn of popover.querySelectorAll('[data-overflow-open]')) {
        btn.onclick = () => {
          if (!isOpenTree(btn)) return;
          host.closePopover(false);
          activate(btn.dataset.overflowOpen);
        };
      }
      for (const btn of popover.querySelectorAll('[data-session-pin]')) {
        btn.onclick = (event) => {
          event.stopPropagation();
          if (!isOpenTree(btn)) return;
          intent('session-pin', {
            tree: btn.dataset.tree,
            page: btn.dataset.sessionPin,
            pinned: btn.dataset.pinned !== 'true',
          });
        };
      }
      for (const btn of popover.querySelectorAll('[data-session-archive]')) {
        btn.onclick = (event) => {
          event.stopPropagation();
          if (!isOpenTree(btn)) return;
          intent('session-archive', {
            tree: btn.dataset.tree,
            page: btn.dataset.sessionArchive,
          });
        };
      }
      return true;
    }

    function activeContainer() {
      return layout?.mode === 'top' ? topRow : sidebar;
    }

    function pageElementById(id) {
      const container = activeContainer();
      if (container.hidden) return null;
      return container.querySelector(`[data-session-page="${id}"]`);
    }

    return {
      present(nextSession, nextLayout) {
        if (nextLayout && layout?.column?.session !== nextLayout.column?.session) {
          presence = false;
          pointerInside = false;
        }
        if (nextLayout) layout = nextLayout;
        if (nextSession !== undefined) {
          updateArchivePulse(nextSession);
          session = nextSession;
        }
        render();
      },
      setInteractive(interactive, holdingMenu) {
        if (!interactive) reportPresence(false);
        else if (menuOpen && !holdingMenu) reportPresence(pointerInside);
        menuOpen = holdingMenu;
        sidebar.inert = !interactive;
      },
      focusCurrent(keyboard = false) {
        const container = activeContainer();
        if (container.hidden) return false;
        if (container === sidebar) sidebar.toggleAttribute('data-keyboard-focus', !!keyboard);
        const target = container.querySelector('[data-session-page][data-current="true"] .page-main')
          ?? container.querySelector('[data-session-page] .page-main')
          ?? container.querySelector('.tree-block[data-selected="true"] .tree-header-btn')
          ?? container.querySelector('.tree-header-btn');
        if (!target) return false;
        target.focus({ preventScroll: true });
        target.scrollIntoView?.({ block: 'nearest' });
        return true;
      },
      pageElement(id) {
        return pageElementById(id);
      },
      visiblePageIds() {
        const container = activeContainer();
        if (container.hidden) return [];
        return [...container.querySelectorAll('[data-session-page]')].map((el) => el.dataset.sessionPage);
      },
      renderOverflowPopover,
      hasOverflow: () => overflowItems().length > 0,
      renderErrors: () => renderErrors.slice(),
    };
  }

  return { mount, pinSvg };
})();
