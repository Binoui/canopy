'use strict';

const CanopyColumn = {
  mount(root, { icon, intent, activate, rowView, patchChildren }) {
    const heading = root.querySelector('.column-heading');
    const size = heading.querySelector('b');
    const awayAll = heading.querySelector('.column-away-all');
    const tidy = heading.querySelector('.column-tidy');
    const tidyPreview = root.querySelector('#column-tidy-preview');
    const viewport = root.querySelector('.column-rows');
    const openedBranches = new Set();
    const openedEarlier = new Set();
    const openedAway = new Set();
    let tree, layout, rowsView, awayParents;
    let presence = false;
    let pointerInside = false;
    let menuOpen = false;
    let currentIndex = -1;
    let lastCrossPoint = null;

    heading.insertAdjacentHTML('afterbegin', icon('forest'));

    function renderHeading() {
      size.textContent = tree.nodes.length;
      const count = awayParents.reduce((sum, node) => sum + node.putAway.reduce(
        (pages, head) => pages + head.descendants + 1, 0), 0);
      awayAll.hidden = count === 0;
      awayAll.textContent = `${count} put away`;
      awayAll.setAttribute('aria-expanded', String(awayParents.length > 0 && awayParents.every(node => openedAway.has(node.id))));
      const pages = tree.tidyPages;
      tidy.disabled = pages === 0;
      tidyPreview.textContent = tidy.disabled ? 'Nothing to put away'
        : `Put away ${pages} ${pages === 1 ? 'page' : 'pages'}`;
    }

    const currentButton = () => viewport.querySelector('[aria-current="page"]');

    function scrollTo(button) {
      const row = button?.closest('[data-column-row]');
      if (!row) return;
      const top = row.offsetTop, bottom = top + row.offsetHeight;
      if (top < viewport.scrollTop) viewport.scrollTop = top;
      else if (bottom > viewport.scrollTop + viewport.clientHeight) viewport.scrollTop = bottom - viewport.clientHeight;
    }

    function paint(reveal = false) {
      if (root.hidden) return;
      const style = getComputedStyle(viewport);
      const pitch = parseFloat(style.getPropertyValue('--column-row-height'));
      const height = viewport.clientHeight - parseFloat(style.paddingTop) - parseFloat(style.paddingBottom);
      const rows = CanopyColumnOutline.outline(tree, Math.floor(Math.max(0, height) / pitch), {
        branches: openedBranches, earlier: openedEarlier.has(tree.tree), away: openedAway,
      });
      const nextIndex = rows.findIndex(row => row.current);
      const active = document.activeElement;
      const activeRow = active?.closest('[data-column-row]');
      const oldIndex = activeRow ? [...viewport.children].indexOf(activeRow) : -1;
      const names = rowsView.siblingNames(rows);
      patchChildren(viewport, rows.map(row => rowsView.renderColumn(row, names.get(row.id))).join(''));
      renderHeading();
      if (reveal || currentIndex !== nextIndex) scrollTo(currentButton());
      if (oldIndex >= 0 && document.activeElement !== active) {
        const sameRow = [...viewport.children].find(row => row.dataset.columnRow === activeRow.dataset.columnRow);
        const nearby = viewport.children[Math.min(oldIndex, viewport.children.length - 1)];
        const next = active.isConnected && active.getClientRects().length ? active
          : (sameRow ?? nearby)?.querySelector('.column-page') ?? currentButton();
        next?.focus({ preventScroll: true });
        scrollTo(next);
      }
      currentIndex = nextIndex;
    }

    function reportPresence(inside) {
      if (root.hidden || !['rail', 'railOverlay'].includes(layout.placement) || presence === inside) return;
      presence = inside;
      intent('rail-presence', { inside, session: layout.session });
    }

    function pointerPresence(inside) {
      pointerInside = inside;
      if (!root.inert && !menuOpen) reportPresence(inside);
    }
    root.addEventListener('pointerenter', () => pointerPresence(true));
    root.addEventListener('pointerleave', () => pointerPresence(false));

    const clearKeyboardFocus = () => root.removeAttribute('data-keyboard-focus');
    document.addEventListener('pointerdown', clearKeyboardFocus, true);
    window.addEventListener('blur', clearKeyboardFocus);

    viewport.addEventListener('keydown', event => {
      const row = event.target.closest('[data-column-row]');
      if (!row || event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
      if (event.key === 'Delete') {
        if (!event.repeat) row.querySelector('[data-column-close]')?.click();
      } else {
        const next = {
          ArrowUp: row.previousElementSibling,
          ArrowDown: row.nextElementSibling,
          Home: viewport.firstElementChild,
          End: viewport.lastElementChild,
        };
        if (!Object.hasOwn(next, event.key)) return;
        const button = next[event.key]?.querySelector('.column-page');
        button?.focus({ preventScroll: true });
        scrollTo(button);
      }
      event.preventDefault();
    });
    awayAll.addEventListener('click', () => {
      if (awayParents.every(node => openedAway.has(node.id))) openedAway.clear();
      else for (const node of awayParents) openedAway.add(node.id);
      paint(true);
    });
    tidy.addEventListener('click', () => intent('tidy', { tree: tree.tree, here: tree.here }));
    window.addEventListener('pointermove', event => {
      if (!event.buttons) pointerPresence(root.contains(event.target));
      if (lastCrossPoint && (event.clientX !== lastCrossPoint.x || event.clientY !== lastCrossPoint.y)) {
        lastCrossPoint = null;
      }
    });
    viewport.addEventListener('click', event => {
      const button = event.target.closest('button');
      if (!button) return;
      if (button.dataset.columnClose) {
        if (event.detail > 0) {
          const { clientX: x, clientY: y } = event;
          if (lastCrossPoint?.x === x && lastCrossPoint.y === y) return;
          lastCrossPoint = { x, y };
        }
        intent('close-column-page', { id: button.dataset.columnClose, expected: button.dataset.expected });
      } else if (button.dataset.columnAway) {
        openedAway.add(button.dataset.columnAway);
        paint(true);
      } else if (button.dataset.columnFold) {
        openedBranches.add(button.dataset.columnFold);
        paint(true);
      } else if (button.hasAttribute('data-column-earlier')) {
        openedEarlier.add(tree.tree);
        paint(true);
      } else if (button.dataset.columnPage) {
        const keepFocus = layout.placement === 'docked' && event.detail === 0 && document.activeElement === button;
        if (!keepFocus) intent('column-row-activated');
        activate(button.dataset.columnPage, { keepFocus });
      }
    });
    new ResizeObserver(() => paint(true)).observe(viewport);

    return {
      present(next, placement) {
        const rect = placement?.rect;
        const reveal = layout?.placement !== placement?.placement || tree?.here !== next?.here || tree?.tree !== next?.tree;
        if (layout?.session !== placement?.session) {
          presence = false;
          pointerInside = false;
        }
        if (tree !== next) {
          if (tree?.tree !== next?.tree) openedAway.clear();
          tree = next;
          rowsView = rowView.forTree(tree);
          awayParents = tree?.nodes.filter(node => node.putAway.length) ?? [];
          for (const id of openedAway) if (!awayParents.some(node => node.id === id)) openedAway.delete(id);
        }
        layout = placement;
        root.hidden = !rect || !tree;
        if (root.hidden) return;
        root.dataset.placement = placement.placement;
        const [left, top, width, height] = rect;
        Object.assign(root.style, { left: `${left}px`, top: `${top}px`, width: `${width}px`, height: `${height}px` });
        size.textContent = tree.nodes.length;
        paint(reveal);
      },
      focusCurrent(keyboard) {
        // GTK handles the shortcut before WebKit can update :focus-visible.
        root.toggleAttribute('data-keyboard-focus', keyboard);
        const current = currentButton();
        current?.focus({ preventScroll: true });
        scrollTo(current);
      },
      setInteractive(interactive, holdingMenu) {
        if (!interactive) reportPresence(false);
        else if (menuOpen && !holdingMenu) reportPresence(pointerInside);
        menuOpen = holdingMenu;
        root.inert = !interactive;
      },
      forget(removed, trees) {
        for (const id of removed) {
          openedAway.delete(id);
          openedBranches.delete(id);
          openedEarlier.delete(id);
        }
        for (const tree of trees) openedEarlier.delete(tree);
      },
    };
  },
};
