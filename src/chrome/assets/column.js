'use strict';

const CanopyColumn = {
  mount(root, { esc, icon, intent, activate, pageIcon, patchChildren }) {
    const heading = root.querySelector('.column-heading');
    const size = heading.querySelector('b');
    const viewport = root.querySelector('.column-rows');
    const openedBranches = new Set();
    const openedEarlier = new Set();
    let tree, layout, pages;
    let presence = false;
    let currentIndex = -1;

    heading.insertAdjacentHTML('afterbegin', icon('forest'));

    const foldDot = '<i class="pending-dot loaded column-fold-dot" aria-hidden="true"></i>';

    function rowHtml(row) {
      const indent = depth => Math.min(depth, 8);
      const guide = (kind, depth) => `<i class="column-guide ${kind}" data-key="${kind}-${depth}" style="--level:${indent(depth)}" aria-hidden="true"></i>`;
      const guides = row.through.map(depth => guide('through', depth)).join('')
        + (row.elbow ? guide(row.elbow, row.depth) : row.chain ? guide('chain', row.depth) : '');
      const lead = `<div class="column-row" data-key="${row.id}" data-column-row="${row.id}"
        style="--indent:${indent(row.depth)}"${row.onPath ? ' data-path' : ''}>${guides}`;
      if (row.kind === 'earlier') {
        const label = `${row.count} earlier pages`;
        return lead + `<button class="column-page${row.dotted ? ' column-earlier-dotted' : ''}" data-key="earlier" data-column-earlier aria-label="Show ${label}">
          <span class="mk" aria-hidden="true"><span class="column-ellipsis">···</span>${row.dotted ? foldDot : ''}</span><span class="column-name">${label}</span>
        </button></div>`;
      }
      const face = pages.get(row.page).face;
      const marked = face.state === 'queued' || face.state === 'kept';
      const fold = row.kind === 'branch'
        ? `<button class="column-fold${row.dotted ? ' dotted' : ''}" data-key="fold" data-column-fold="${row.id}" aria-label="Show all ${row.count + 1} pages in this branch">+${row.count}</button>`
        : '';
      return lead + `<button class="column-page${marked ? ' dotted' : ''}" data-key="page" data-column-page="${row.page}" tabindex="-1"
        aria-label="${esc(face.title)}"${row.current ? ' aria-current="page"' : ''}>
        ${pageIcon(face, row.dotted && !marked ? foldDot : '')}<span class="column-name">${esc(face.shortName)}</span>
      </button>${fold}</div>`;
    }

    function scrollToCurrent() {
      const row = viewport.querySelector('[aria-current="page"]')?.parentElement;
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
        branches: openedBranches, earlier: openedEarlier.has(tree.tree),
      });
      const nextIndex = rows.findIndex(row => row.current);
      patchChildren(viewport, rows.map(rowHtml).join(''));
      if (reveal || currentIndex !== nextIndex) scrollToCurrent();
      currentIndex = nextIndex;
    }

    function reportPresence(inside) {
      if (root.hidden || !['rail', 'railOverlay'].includes(layout.placement) || presence === inside) return;
      presence = inside;
      intent('rail-presence', { inside, session: layout.session });
    }

    root.addEventListener('pointerenter', () => { if (!root.inert) reportPresence(true); });
    root.addEventListener('pointermove', event => { if (!root.inert && !event.buttons) reportPresence(true); });
    root.addEventListener('pointerleave', () => reportPresence(false));
    viewport.addEventListener('click', event => {
      const button = event.target.closest('button');
      if (!button) return;
      if (button.dataset.columnFold) {
        openedBranches.add(button.dataset.columnFold);
        paint(true);
      } else if (button.hasAttribute('data-column-earlier')) {
        openedEarlier.add(tree.tree);
        paint(true);
      } else if (button.dataset.columnPage) {
        intent('column-row-activated');
        activate(button.dataset.columnPage);
      }
    });
    new ResizeObserver(() => paint(true)).observe(viewport);

    return {
      present(next, placement) {
        const rect = placement?.rect;
        const reveal = layout?.placement !== placement?.placement || tree?.here !== next?.here || tree?.tree !== next?.tree;
        if (layout?.session !== placement?.session) presence = false;
        if (tree !== next) {
          tree = next;
          pages = new Map((tree?.nodes ?? []).map(node => [node.id, node]));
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
      focusCurrent() {
        viewport.querySelector('[aria-current="page"]')?.focus({ preventScroll: true });
        scrollToCurrent();
      },
      setInteractive(interactive) {
        if (!interactive) reportPresence(false);
        root.inert = !interactive;
      },
      forget(removed, trees) {
        for (const id of removed) {
          openedBranches.delete(id);
          openedEarlier.delete(id);
        }
        for (const tree of trees) openedEarlier.delete(tree);
      },
    };
  },
};
