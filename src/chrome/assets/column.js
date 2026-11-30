'use strict';

const CanopyColumn = {
  mount(root, { esc, icon, intent, activate, pageIcon, patchChildren }) {
    const heading = root.querySelector('.column-heading');
    const size = heading.querySelector('b');
    const awayAll = heading.querySelector('.column-away-all');
    const tidy = heading.querySelector('.column-tidy');
    const tidyPreview = root.querySelector('#column-tidy-preview');
    const viewport = root.querySelector('.column-rows');
    const openedBranches = new Set();
    const openedEarlier = new Set();
    const openedAway = new Set();
    let tree, layout, pages, awayParents;
    let presence = false;
    let pointerInside = false;
    let menuOpen = false;
    let currentIndex = -1;
    let lastCrossPoint = null;

    heading.insertAdjacentHTML('afterbegin', icon('forest'));

    const foldDot = '<i class="pending-dot loaded column-fold-dot" aria-hidden="true"></i>';

    function rowHtml(row, name) {
      const indent = depth => Math.min(depth, 8);
      const guide = (kind, depth) => `<i class="column-guide ${kind}" data-key="${kind}-${depth}" style="--level:${indent(depth)}" aria-hidden="true"></i>`;
      const guides = row.through.map(depth => guide('through', depth)).join('')
        + (row.elbow ? guide(row.elbow, row.depth) : row.chain ? guide('chain', row.depth) : '');
      const lead = `<div class="column-row" data-key="${row.id}" data-column-row="${row.id}"
        style="--indent:${indent(row.depth)}"${row.onPath ? ' data-path' : ''}>${guides}`;
      const menuPage = pages.get(row.page ?? row.id);
      const title = menuPage.face.title;
      const state = row.description ?? [
        row.current ? 'current' : row.onPath ? 'on the path' : '',
        { queued: 'waiting', kept: 'kept for later', putAway: 'put away', dismissed: 'dismissed' }[menuPage.face.state],
        `depth ${menuPage.depth}`,
      ].filter(Boolean).join(', ');
      const menu = `data-page-menu="${menuPage.id}"`;
      if (row.kind === 'earlier') {
        const label = `${row.count} earlier pages`;
        return lead + `<button class="column-page${row.dotted ? ' column-earlier-dotted' : ''}" data-key="earlier" data-column-earlier ${menu} tabindex="-1" aria-label="Show ${label} from ${esc(title)}, ${state}">
          <span class="mk" aria-hidden="true"><span class="column-ellipsis">···</span>${row.dotted ? foldDot : ''}</span><span class="column-name">${label}</span>
        </button></div>`;
      }
      if (row.kind === 'away') {
        const label = `${row.count} put away`;
        return lead + `<button class="column-page column-away" data-key="away" data-column-away="${row.page}"
          ${menu} aria-label="${label} under ${esc(title)}, depth ${menuPage.depth + 1}" aria-expanded="false" tabindex="-1">
          <span class="column-ellipsis" aria-hidden="true">${icon('folder')}</span><span class="column-name">${label}</span>
        </button></div>`;
      }
      const page = pages.get(row.page);
      const { face } = page;
      const marked = face.state === 'queued' || face.state === 'kept';
      const fold = row.kind === 'branch'
        ? `<button class="column-fold${row.dotted ? ' dotted' : ''}" data-key="fold" data-column-fold="${row.id}" aria-label="Show all ${row.count + 1} pages in this branch">+${row.count}</button>`
        : '';
      const closed = row.kind === 'putAway';
      const folder = closed ? `<span class="column-closed-folder" aria-hidden="true">${icon('folder')}</span>` : '';
      const reopen = closed ? `<span class="column-reopen">${row.count ? `+${row.count} ` : ''}reopen</span>` : '';
      const drag = `data-drop-page="${row.page}" draggable="true" data-drag-source="${row.page}"`;
      const head = pages.get(row.id);
      const dismiss = head.face.state === 'queued';
      const closeLabel = dismiss ? `Dismiss ${head.face.title}`
        : row.kind === 'branch' ? `Put away ${row.count + 1} pages` : `Put away ${head.face.title}`;
      const cross = closed || row.id === tree.tree ? '' : `<button class="column-cross" data-key="cross" data-column-close="${row.id}"
        data-expected="${dismiss ? 'dismiss' : 'putAway'}" aria-label="${esc(closeLabel)}">${icon('close')}</button>`;
      return lead + `<button class="column-page${marked ? ' dotted' : ''}${closed ? ' column-closed' : ''}" data-key="page" data-column-page="${row.page}" ${menu} ${drag} tabindex="-1"
        aria-label="${esc(face.title)}, ${state}"${row.current ? ' aria-current="page"' : ''}>
        ${pageIcon(face, (row.dotted && !marked ? foldDot : '') + folder)}<span class="column-name">${esc(name)}</span>${reopen}
      </button>${fold}${cross}</div>`;
    }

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
      const siblings = new Map();
      for (const row of rows) {
        if (row.kind === 'earlier' || row.kind === 'away') continue;
        if (!siblings.has(row.parent)) siblings.set(row.parent, []);
        siblings.get(row.parent).push(row);
      }
      const names = new Map();
      for (const group of siblings.values()) {
        const labels = pageNames(group.map(row => pages.get(row.page).face));
        group.forEach((row, i) => names.set(row.id, labels[i]));
      }
      patchChildren(viewport, rows.map(row => rowHtml(row, names.get(row.id))).join(''));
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
          pages = new Map((tree?.nodes ?? []).flatMap(node => [node, ...node.putAway].map(page => [page.id, page])));
          awayParents = tree?.nodes.filter(node => node.putAway.length) ?? [];
          for (const id of openedAway) if (!pages.get(id)?.putAway?.length) openedAway.delete(id);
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
