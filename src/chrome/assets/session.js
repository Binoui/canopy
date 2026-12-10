'use strict';

const CanopySession = (() => {
  const BRANCH_SVG = '<svg class="icon" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round"><circle cx="4" cy="4" r="1.8"/><circle cx="12" cy="4" r="1.8"/><circle cx="12" cy="12" r="1.8"/><path d="M4 5.8V10a2 2 0 0 0 2 2h4.2M4 5.8V6a2 2 0 0 1 2-2h4.2"/></svg>';

  function pinSvg(pinned) {
    return `<svg class="icon pin-icon" viewBox="0 0 16 16" fill="${pinned ? 'currentColor' : 'none'}" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M9.5 2.5L13.5 6.5L11 9L11.5 11.5L9.5 13.5L6.5 10.5L3 14L6.5 10.5L2.5 6.5L4.5 4.5L7 5L9.5 2.5Z"/></svg>`;
  }

  function mount(sidebar, topRow, host) {
    const {
      esc, icon, fav, playingMark, patchChildren,
      intent, activate, treeAct, openTreeMenu,
      openArchive, openOverflow, newTree, toggleForest,
      reducedMotion, visit, surface,
    } = host;

    const brandBtn = sidebar.querySelector('#session-brand-btn');
    const newTreeBtn = sidebar.querySelector('#session-new-tree');
    const railToggleBtn = sidebar.querySelector('#session-rail-toggle');
    const scroll = sidebar.querySelector('.session-sidebar-scroll');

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

    function rowActionsHtml(treeId, page) {
      const pinned = page.standing === 'pinned';
      const pinLabel = pinned ? 'Unpin page' : 'Pin page';
      return '<span class="row-actions">'
        + `<button class="row-action" type="button" data-session-pin="${page.id}" data-tree="${treeId}" data-pinned="${pinned}" title="${pinLabel}" aria-label="${esc(`${pinLabel}: ${page.title}`)}">${pinSvg(pinned)}</button>`
        + `<button class="row-action" type="button" data-session-archive="${page.id}" data-tree="${treeId}" title="Put away · stays in Whole tree" aria-label="${esc(`Put away ${page.title}`)}">${icon('close')}</button>`
        + '</span>';
    }

    function waitingDot(page) {
      if (page.standing !== 'waiting' && !(page.standing === 'pinned' && page.unread)) return '';
      return `<span class="dot-waiting${page.loaded ? '' : ' unloaded'}" title="${page.loaded ? 'Waiting (loaded)' : 'Waiting'}" aria-hidden="true"></span>`;
    }

    function treeIconUrl(tree) {
      const v = visit(tree.icon);
      return v?.url ?? '';
    }

    function archiveButtonHtml(open, inline) {
      const cls = `tree-archive-btn${inline ? ' inline-chip' : ''}${pulsingArchive ? ' pulse' : ''}`;
      return `<button class="${cls}" type="button" data-key="archive" data-open-archive="${open.tree}" title="${esc(`${open.archive.label} · Open Canopy tree view`)}" aria-label="${esc(open.archive.label)}">`
        + `<span class="tree-archive-left">${BRANCH_SVG}<span class="tree-btn-label">Tree archive</span></span>`
        + `<span class="tree-count-badge">${open.archived}</span>`
        + '</button>';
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

      const toggleLabel = col.placement === 'docked' ? 'Collapse to rail' : 'Dock sidebar open';
      railToggleBtn.title = toggleLabel;
      railToggleBtn.setAttribute('aria-label', toggleLabel);
      railToggleBtn.dataset.nextRest = col.placement === 'docked' ? 'rail' : 'open';

      const onStart = surface() === 'start';
      const trees = session?.trees ?? [];
      const open = onStart ? null : session?.open;

      if (!trees.length) {
        patchChildren(scroll, '<div class="session-empty-hint" data-key="empty">No open trees</div>');
        return;
      }

      const html = trees.map((tree) => {
        const selected = !!tree.selected && !onStart;
        const iconUrl = treeIconUrl(tree);
        let expandedHtml = '';
        if (selected && open && open.tree === tree.id) {
          const pinnedHtml = open.pinned.length
            ? '<div class="section-kicker" data-key="k-pinned">Pinned</div>'
              + '<div class="pinned-grid" data-key="pinned-grid">'
              + open.pinned.map((page) => `<div class="grid-card" draggable="true" data-drag-source="${page.id}" data-drop-page="${page.id}" data-key="p-${page.id}" data-session-page="${page.id}" data-tree="${open.tree}" data-standing="pinned" data-pinned="true" data-current="${page.current}" data-page-menu="${page.id}" role="button" tabindex="0" aria-current="${page.current ? 'page' : 'false'}" title="${esc(page.title)}">`
                + `<div class="grid-card-top"><span class="grid-card-icons">${sessionFav(page.url, !page.unread || page.loaded, 16, page.playing)}${waitingDot(page)}</span>${rowActionsHtml(open.tree, page)}</div>`
                + `<div class="active-title">${esc(page.title)}</div>`
                + '</div>').join('')
              + '</div>'
            : '';

          const listHtml = '<div class="section-kicker" data-key="k-active">' + esc(`Active (${open.list.length})`) + '</div>'
            + '<div class="active-list" data-key="active-list">'
            + open.list.map((page) => `<div class="active-row" draggable="true" data-drag-source="${page.id}" data-drop-page="${page.id}" data-key="l-${page.id}" data-session-page="${page.id}" data-tree="${open.tree}" data-standing="${page.standing}" data-pinned="false" data-current="${page.current}" data-page-menu="${page.id}" role="button" tabindex="0" aria-current="${page.current ? 'page' : 'false'}" title="${esc(page.title)}">`
              + sessionFav(page.url, !page.unread || page.loaded, 16, page.playing)
              + waitingDot(page)
              + `<span class="active-title">${esc(page.title)}</span>`
              + rowActionsHtml(open.tree, page)
              + '</div>').join('')
            + '</div>';

          expandedHtml = `<div class="active-pages-wrap" data-key="open-${open.tree}">${pinnedHtml}${listHtml}${archiveButtonHtml(open, false)}</div>`;
        }

        const waitHtml = tree.waiting > 0
          ? `<span class="wait-pill" title="${tree.waiting} waiting">${tree.waiting}</span>`
          : '';
        return `<div class="tree-block" data-key="tree-${tree.id}" data-tree-id="${tree.id}" data-selected="${selected}">`
          + `<button class="tree-header-btn" type="button" draggable="true" data-session-tree="${tree.id}" title="${esc(tree.title)}" aria-expanded="${selected}">`
          + (iconUrl ? sessionFav(iconUrl, true, 16, tree.playing) : '')
          + `<span class="tree-name-text">${esc(tree.title)}</span>`
          + `<span class="tree-meta">${waitHtml}<span class="tree-active-count" title="${tree.activeCount} active">${tree.activeCount}</span></span>`
          + '</button>'
          + expandedHtml
          + '</div>';
      }).join('');

      patchChildren(scroll, html);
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
        patchChildren(topRow, '<div class="session-top-placeholder" data-key="placeholder">+ <span>A new tree starts here</span></div>');
        return;
      }

      const allChips = [...open.pinned, ...open.list];
      const visibleCount = open.fit?.visible ?? allChips.length;
      const overflowCount = open.fit?.overflow ?? Math.max(0, allChips.length - visibleCount);
      const visible = allChips.slice(0, visibleCount);

      let html = archiveButtonHtml(open, true);
      html += visible.map((page) => {
        const pinned = page.standing === 'pinned';
        const pinBadge = pinned ? `<span class="chip-pin-badge" aria-hidden="true">${pinSvg(true)}</span>` : '';
        return `<div class="top-page-chip" draggable="true" data-drag-source="${page.id}" data-drop-page="${page.id}" data-key="chip-${page.id}" data-session-page="${page.id}" data-tree="${open.tree}" data-standing="${page.standing}" data-pinned="${pinned}" data-current="${page.current}" data-page-menu="${page.id}" role="button" tabindex="0" aria-current="${page.current ? 'page' : 'false'}" title="${esc(page.title)}">`
          + sessionFav(page.url, !page.unread || page.loaded, 15, page.playing)
          + pinBadge
          + waitingDot(page)
          + `<span class="top-page-title">${esc(page.title)}</span>`
          + rowActionsHtml(open.tree, page)
          + '</div>';
      }).join('');

      if (overflowCount > 0) {
        html += `<button id="session-top-overflow" class="session-overflow-btn" type="button" data-key="overflow" aria-haspopup="menu" aria-expanded="false" title="${overflowCount} more pages in this tree" aria-label="${overflowCount} more pages">+${overflowCount}</button>`;
      }

      patchChildren(topRow, html);
    }

    function triggerArchivePulse() {
      if (reducedMotion.matches) return;
      clearTimeout(pulseTimer);
      pulsingArchive = true;
      for (const btn of document.querySelectorAll('.tree-archive-btn')) {
        btn.classList.add('pulse');
      }
      pulseTimer = setTimeout(() => {
        pulsingArchive = false;
        for (const btn of document.querySelectorAll('.tree-archive-btn')) {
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
      if (archiveTracker.tree === open.tree && open.archived > archiveTracker.count) {
        triggerArchivePulse();
      }
      archiveTracker = { tree: open.tree, count: open.archived };
    }

    function render() {
      guarded('sidebar', sidebar, scroll, renderSidebar);
      guarded('top', topRow, topRow, renderTopRow);
    }

    // Rail hover presence for Left sidebar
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

    // Header actions
    brandBtn.addEventListener('click', () => toggleForest());
    newTreeBtn.addEventListener('click', () => newTree());
    railToggleBtn.addEventListener('click', () => {
      const rest = railToggleBtn.dataset.nextRest || 'rail';
      intent('set-column-rest', { rest });
    });

    // Shared click handler for sidebar and top row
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
      const pageEl = event.target.closest('[data-session-page]');
      if (pageEl) {
        if (!isOpenTree(pageEl)) return;
        const keepFocus = inSidebar && layout?.column?.placement === 'docked'
          && event.detail === 0 && document.activeElement === pageEl;
        if (inSidebar && !keepFocus) intent('column-row-activated');
        activate(pageEl.dataset.sessionPage, { keepFocus });
      }
    }

    scroll.addEventListener('click', (event) => handleSessionClick(event, true));
    topRow.addEventListener('click', (event) => handleSessionClick(event, false));

    function handleAuxMouseDown(event) {
      if (event.button !== 1) return;
      if (event.target.closest('[data-session-tree], [data-session-page]')) {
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
      const pageEl = event.target.closest('[data-session-page]');
      if (!pageEl) return;
      event.preventDefault();
      if (!isOpenTree(pageEl)) return;
      intent('session-archive', { tree: pageEl.dataset.tree, page: pageEl.dataset.sessionPage });
    }
    scroll.addEventListener('mousedown', handleAuxMouseDown);
    topRow.addEventListener('mousedown', handleAuxMouseDown);
    scroll.addEventListener('auxclick', handleAuxClick);
    topRow.addEventListener('auxclick', handleAuxClick);

    // Right-click on a tree header opens tree context menu
    scroll.addEventListener('contextmenu', (event) => {
      const treeBtn = event.target.closest('[data-session-tree]');
      if (!treeBtn) return;
      event.preventDefault();
      event.stopPropagation();
      openTreeMenu(treeBtn, treeBtn.dataset.sessionTree);
    });

    // Keyboard navigation for sidebar and top row
    scroll.addEventListener('keydown', (event) => {
      if (event.defaultPrevented || event.ctrlKey || event.altKey || event.metaKey) return;
      const pageEl = event.target.closest('[data-session-page]');
      if (pageEl && event.target === pageEl) {
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault();
          pageEl.click();
          return;
        }
        if (event.key === 'Delete' && !event.repeat) {
          event.preventDefault();
          if (!isOpenTree(pageEl)) return;
          intent('session-archive', { tree: pageEl.dataset.tree, page: pageEl.dataset.sessionPage });
          return;
        }
      }
      if (!['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(event.key)) return;
      const items = [...scroll.querySelectorAll('.tree-header-btn, [data-session-page], .tree-archive-btn')]
        .filter((el) => el.getClientRects().length);
      const index = items.indexOf(event.target.closest('.tree-header-btn, [data-session-page], .tree-archive-btn'));
      if (index < 0) return;
      const next = event.key === 'Home' ? 0
        : event.key === 'End' ? items.length - 1
        : Math.max(0, Math.min(items.length - 1, index + (event.key === 'ArrowDown' ? 1 : -1)));
      items[next]?.focus({ preventScroll: true });
      items[next]?.scrollIntoView({ block: 'nearest' });
      event.preventDefault();
    });

    topRow.addEventListener('keydown', (event) => {
      if (event.defaultPrevented || event.ctrlKey || event.altKey || event.metaKey) return;
      const pageEl = event.target.closest('[data-session-page]');
      if (pageEl && event.target === pageEl) {
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault();
          pageEl.click();
          return;
        }
        if (event.key === 'Delete' && !event.repeat) {
          event.preventDefault();
          if (!isOpenTree(pageEl)) return;
          intent('session-archive', { tree: pageEl.dataset.tree, page: pageEl.dataset.sessionPage });
          return;
        }
      }
      if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
      const items = [...topRow.querySelectorAll('.tree-archive-btn, [data-session-page], #session-top-overflow')]
        .filter((el) => el.getClientRects().length);
      const index = items.indexOf(event.target.closest('.tree-archive-btn, [data-session-page], #session-top-overflow'));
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
      popover.innerHTML = '<div class="menu-heading">More pages in this tree</div>'
        + items.map(({ tree, page }) => {
          const pinned = page.standing === 'pinned';
          return `<div class="session-overflow-row" data-current="${page.current}" data-page-menu="${page.id}">`
            + `<button class="session-overflow-main" type="button" data-overflow-open="${page.id}" data-tree="${tree}">`
            + sessionFav(page.url, !page.unread || page.loaded, 15, page.playing)
            + waitingDot(page)
            + `<span class="active-title">${esc(page.title)}</span>`
            + (pinned ? '<span class="menu-detail">Pinned</span>' : '')
            + '</button>'
            + rowActionsHtml(tree, page)
            + '</div>';
        }).join('');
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
        const target = container.querySelector('[data-session-page][data-current="true"]')
          ?? container.querySelector('[data-session-page]')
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
