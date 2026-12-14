'use strict';

const CanopySession = (() => {
  const BRANCH_SVG = '<svg class="icon" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round"><circle cx="4" cy="4" r="1.8"/><circle cx="12" cy="4" r="1.8"/><circle cx="12" cy="12" r="1.8"/><path d="M4 5.8V10a2 2 0 0 0 2 2h4.2M4 5.8V6a2 2 0 0 1 2-2h4.2"/></svg>';

  const ROW_CLASS = {
    row: 'active-row',
    chip: 'top-page-chip',
    overflow: 'session-overflow-row',
  };

  const KEY_PREFIX = {
    row: 'l',
    chip: 'chip',
    overflow: 'overflow',
  };

  const SIDEBAR_PRIMARY_SELECTOR = '.tree-header-btn, .page-main, .whole-tree-btn, .directory-toggle, [data-jump], #session-new-branch';
  const TOP_PRIMARY_SELECTOR = '.back-chip, .page-main, #session-top-overflow, .whole-tree-btn';
  const ACTION_ROW = '[data-session-page], .tree-entry';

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

  function mount(sidebar, topRow, host) {
    const {
      esc, icon, fav, playingMark, patchChildren,
      trees: getTrees, brandHtml, goBack, post, visit, syncLayer, openPalette,
      intent, activate, treeAct, openTreeMenu,
      openArchive, openOverflow, isOverflowOpen, newTree, toggleForest,
      reducedMotion, surface, startLabel, shortcutTitle,
    } = host;

    const brandBtn = sidebar.querySelector('#session-brand-btn');
    const newTreeBtn = sidebar.querySelector('#session-new-tree');
    const railToggleBtn = sidebar.querySelector('#session-rail-toggle');
    const rail = sidebar.querySelector('.tree-rail');
    const scroll = sidebar.querySelector('.session-sidebar-scroll');
    const startHistory = document.getElementById('start-history');

    brandBtn.innerHTML = brandHtml();
    newTreeBtn.innerHTML = icon('plus') + '<span>New tree</span>';
    railToggleBtn.innerHTML = icon('column');
    for (const button of [sidebar.querySelector('#session-history'), startHistory]) {
      button.innerHTML = icon('history') + '<span>History</span>';
      button.addEventListener('click', () => {
        closeDirectory();
        toggleForest('history');
      });
    }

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

    // Let the middle shrink first. Sibling pages often differ only by a final name or number.
    function sidebarTitle(title) {
      const tail = /(?:\s.{1,9}|\S{8})$/u.exec(title);
      if (!tail || tail.index < 4) return esc(title);
      return `<span class="title-start">${esc(title.slice(0, tail.index))}</span><span class="title-end">${esc(tail[0])}</span>`;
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
      const label = page.shortTitle || page.title;
      const title = kind === 'row' ? sidebarTitle(label) : esc(label);
      const mainBody = `${page.guide ?? ''}${favHtml}${pinBadge}<span class="page-title">${title}</span>${dotHtml}${overflow && pinned ? '<span class="menu-detail">Pinned</span>' : ''}`;
      const skipped = page.skip ? `<button type="button" class="skipped" data-key="skipped" data-skip="${page.skip}" aria-label="Show ${page.skip} skipped ${page.skip === 1 ? 'page' : 'pages'}" title="Expand trail">+${page.skip}</button>` : '';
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
      return `<div ${wrapAttrs}><button ${btnAttrs}>${mainBody}</button>${skipped}${rowActionsHtml(treeId, page, overflow ? 0 : -1)}</div>`;
    }

    function backButtonHtml(open) {
      const back = open.back;
      if (!back) return '';
      return `<button class="back-chip" type="button" data-key="back" tabindex="-1" data-session-back="${back.id}" data-back-from="${back.from}" data-tree="${open.tree}" title="${esc(back.label)}" aria-label="${esc(back.label)}">`
        + `<span class="back-icon" aria-hidden="true">${icon('back')}</span>`
        + fav(back.url, true, 14)
        + `<span class="back-title">${esc(back.title)}</span>`
        + '</button>';
    }

    function wholeTreeButtonHtml(open) {
      const whole = open.whole;
      const cls = `whole-tree-btn inline-chip${pulsingArchive ? ' pulse' : ''}`;
      return `<button class="${cls}" type="button" data-key="whole" tabindex="-1" data-open-archive="${open.tree}" title="${esc(`${whole.label} · Open Canopy tree view`)}" aria-label="${esc(whole.label)}">`
        + `<span class="tree-archive-left">${BRANCH_SVG}<span class="tree-btn-label">Whole tree</span></span>`
        + `<span class="tree-count-badge">${whole.pages}</span>`
        + '</button>';
    }

    function primaryButton(target, selector) {
      return target.closest(selector) ?? target.closest(ACTION_ROW)?.querySelector(selector);
    }

    function syncRoving(container, selector) {
      const all = [...container.querySelectorAll(selector)];
      const visible = container.hidden ? all : all.filter((el) => el.getClientRects().length > 0);
      const items = visible.length ? visible : all;

      const active = document.activeElement;
      let stop = null;
      if (active && container.contains(active)) {
        stop = primaryButton(active, selector);
      }
      if (!stop || !items.includes(stop)) {
        stop = items.find((el) => el.matches('.page-main') && el.closest('[data-session-page]')?.dataset.current === 'true')
          ?? items.find((el) => el.matches('.page-main'))
          ?? items.find((el) => el.matches('.tree-header-btn[aria-current]'))
          ?? items[0]
          ?? null;
      }
      for (const el of all) el.tabIndex = el === stop ? 0 : -1;

      const focusedRow = active && container.contains(active) ? active.closest(ACTION_ROW) : null;
      for (const btn of container.querySelectorAll('.row-action')) {
        btn.tabIndex = focusedRow?.contains(btn) ? 0 : -1;
      }
    }

    const pinPage = document.getElementById('session-page-pin');
    const directoryHead = document.getElementById('directory-head');
    const back = document.getElementById('directory-back');
    const search = document.getElementById('directory-search');
    const preview = document.getElementById('session-preview');
    const narrow = matchMedia('(max-width: 540px)');
    back.innerHTML = icon('back');
    let directory = false;
    let whole = false;
    const revealed = new Set();
    let pinsOnly = false;
    let hits = [];
    let searching = false;
    let hitSeq = 0;
    let enterAfterSearch = null;
    let peekSeq = 0;
    let peek = null;
    let dwell, leave, debounce;
    let lastCurrent = null;

    function shape(tree) {
      let lines = '', dots = '';
      const chain = tree.shape;
      if (chain.length === 1 && !chain[0]) {
        return '<svg class="tree-shape" aria-hidden="true" viewBox="0 0 29 22"><circle cx="13" cy="11" r="5.5" fill="none" stroke="currentColor"/><circle class="rest-node" cx="13" cy="11" r="2.4"/></svg>';
      }
      const end = chain.length - 1;
      const y = chain.some(n => n > 1) ? 10 : chain.some(Boolean) ? 8 : 11;
      const step = Math.min(12, 24 / Math.max(1, end + Number(chain[end] > 0)));
      const start = (29 - step * (end + Number(chain[end] > 0))) / 2;
      chain.forEach((forks, i) => {
        const x = start + i * step;
        if (i) lines += `M${x - step} ${y}h${step}`;
        for (let j = 0; j < forks; j++) {
          const tip = j === 0 ? y + 6 : j === 1 ? y - 6 : y + 10;
          lines += `M${x} ${y}Q${x + 2} ${tip} ${x + step} ${tip}`;
          dots += `<circle cx="${x + step}" cy="${tip}" r="1.3"/>`;
        }
        dots += `<circle cx="${x}" cy="${y}" r="${i === end ? 2 : 1.4}"${i === end ? ' class="rest-node"' : ''}/>`;
      });
      return `<svg class="tree-shape" aria-hidden="true" viewBox="0 0 29 22"><path d="${lines}" fill="none" stroke="currentColor"/>${dots}</svg>`;
    }

    // The Rust frame supplies preorder. Walk backwards to retain only forks
    // leading to several visible pages, then attach rows to the nearest kept
    // ancestor. A long linear trail costs one row until expanded.
    function outline(open) {
      const pages = new Map([...open.pinned, ...open.list].map(p => [p.id, p]));
      const nodes = new Map();
      for (const id of open.outline) {
        const v = visit(id);
        if (!v) continue;
        const page = pages.get(id) ?? { ...v, title: v.label, label: v.name, current: id === open.current };
        const parent = nodes.get(v.parent);
        const keep = pinsOnly ? page.current || v.pinned
          : whole || revealed.has(id) || pages.has(id) || page.current || v.playing;
        nodes.set(id, { page, shortTitle: v.shortName, parent, keep, forks: 0, path: page.current });
      }
      const ordered = [...nodes.values()];
      for (let i = ordered.length - 1; i >= 0; i--) {
        const n = ordered[i];
        if (!pinsOnly && n.forks > 1) n.keep = true;
        if (n.parent && (n.keep || n.forks)) n.parent.forks++;
        if (n.parent && n.path) n.parent.path = true;
      }
      const root = { indent: -1 };
      const rows = [];
      for (const n of ordered) {
        const parent = n.parent ?? root;
        n.above = parent.keep ? parent : parent.above ?? root;
        n.skip = parent.keep || parent === root ? 0 : parent.skip + 1;
        if (!n.keep) continue;
        n.above.last = n;
        n.index = rows.length;
        if (n.path) n.above.route = n.index;
        n.indent = Math.min(3, n.above.indent + 1);
        // Keep the outside connectors continuous below the indentation cap.
        n.outer = n.above.indent === n.indent ? n.above.outer : n.above;
        rows.push(n);
      }
      const html = rows.map(n => {
        const x = 14 + 15 * n.indent;
        let guides = '', route = '';
        for (let a = n; a !== root; a = a.outer) {
          if (a.above.last === a) continue;
          const line = `M${14 + 15 * a.indent} 0v34`;
          if (a.index < a.above.route) route += line;
          else guides += line;
        }
        if (n.last && n.indent < 3) {
          const stem = `M${x + 15} 25v9`;
          if (n.route != null) route += stem;
          else guides += stem;
        }
        const guide = `<svg class="page-guide" aria-hidden="true" width="${x + 13}" height="34"><path d="${guides}"/><path class="reading-path" d="${route}"/>`
          + `<path d="M${x} 0v11q0 6 6 6h7" class="${n.path ? 'reading-path' : ''}"${n.skip ? ' stroke-dasharray="3 2"' : ''}/></svg>`;
        return pageRow('row', open.tree, { ...n.page, shortTitle: n.shortTitle, indent: n.indent, skip: pinsOnly ? 0 : n.skip, guide });
      }).join('');
      return { html, hidden: nodes.size - rows.length };
    }

    function revealTrail(button) {
      // The count belongs to the chain immediately above this row, up to the next visible fork.
      let id = button.closest('[data-session-page]').dataset.sessionPage;
      for (let i = 0; i < Number(button.dataset.skip); i++) {
        id = visit(id).parent;
        revealed.add(id);
      }
      updateSidebar();
      const first = scroll.querySelector(`[data-session-page="${id}"] .page-main`);
      first.focus({ preventScroll: true });
      first.scrollIntoView({ block: 'nearest' });
    }

    function treeSites(tree, detailed) {
      const [rest, ...others] = tree.sites;
      const small = !detailed;
      const size = small ? 15 : 18;
      const fork = others.length === 2 ? 'M0 9H2C6 9 3 1 8 1H10M2 9C6 9 3 17 8 17H10' : 'M0 9H10';
      const connector = others.length && detailed
        ? `<svg width="10" height="18" aria-hidden="true"><path d="${fork}" stroke="currentColor" fill="none"/></svg>` : '';
      return `<span class="tree-sites" aria-hidden="true">${fav(rest, true, size)}${connector}`
        + (others.length ? `<span class="other-sites">${others.map(url => fav(url, true, small ? 11 : 13)).join('')}</span>` : '')
        + '</span>';
    }

    function railButton(tree) {
      const wait = tree.waiting ? '<span class="wait-pill" aria-hidden="true"></span>' : '';
      const current = tree.active ? ' aria-current="true"' : '';
      return `<button type="button" class="tree-header-btn tree-block" data-key="rail-${tree.id}" data-tree-id="${tree.id}" data-session-tree="${tree.id}" tabindex="-1"${current} aria-label="${esc(tree.name)}">`
        + fav(tree.sites[0], true, 17) + wait + '</button>';
    }

    function treeCloseButton(tree, heading = false) {
      const label = 'Close tree · Keep in History';
      const title = tree.active ? shortcutTitle(label, 'settle-tree') : label;
      const attrs = heading ? 'id="session-close-tree" class="session-icon-btn"' : 'class="row-action" tabindex="-1"';
      return `<button ${attrs} type="button" data-key="close" data-close-tree="${tree.id}" aria-label="Close tree ${esc(tree.title)}" title="${esc(title)}">${icon('close')}</button>`;
    }

    function treeRow(tree, detailed = false) {
      const rootPage = tree.rest === tree.id && visit(tree.id);
      const resume = rootPage && rootPage.label !== tree.title ? rootPage.label : tree.line;
      const line = detailed ? `<small>${esc(resume)}</small>` : '';
      const current = tree.active ? ' aria-current="true"' : '';
      return `<div class="tree-block tree-entry" data-key="tree-${tree.id}" data-tree-id="${tree.id}" data-selected="${!!tree.active}">`
        + `<button type="button" class="tree-header-btn" data-key="header" data-session-tree="${tree.id}" tabindex="-1" aria-label="${esc(tree.name)}"${current}>`
        + treeSites(tree, detailed) + `<span class="tree-caption"><span>${esc(tree.title)}</span>${line}</span>`
        + (tree.pinned ? pinSvg(true) : '') + playingMark(tree.playing) + '</button>'
        + `<button type="button" class="peek-button" data-key="peek" tabindex="-1" aria-label="Preview ${esc(tree.title)}" title="Preview tree">${icon('forward')}</button>`
        + treeCloseButton(tree) + '</div>';
    }

    function openTrees(trees) {
      if (trees.length < 2) return '';
      return '<section class="open-trees" data-key="open-trees" aria-label="Open trees">'
        + `<button type="button" data-key="label" class="directory-toggle" tabindex="-1" title="Search all open trees and pages (/)">Open trees <span>${trees.length}</span>${icon('search')}</button>`
        + '<div class="tree-list" data-key="tree-list">'
        + trees.map(t => treeRow(t, true)).join('') + '</div></section>';
    }

    function jumpRow(page, detail = '') {
      return `<button type="button" class="page-jump" data-key="jump-${page.id}" data-jump="${page.id}" title="${esc(page.title)}" tabindex="-1">`
        + fav(page.url, true, 15) + `<span class="tree-caption"><span>${sidebarTitle(page.title)}</span>${detail ? `<small>${esc(detail)}</small>` : ''}</span></button>`;
    }

    function directoryHtml(trees) {
      if (!trees.length) return '<div class="session-empty-hint" data-key="empty">No open trees</div>';
      const q = search.value.trim().toLowerCase();
      const matches = trees.filter(t => t.title.toLowerCase().includes(q));
      let html = `<div class="directory-label" data-key="count"><b>${q ? 'Matching trees' : 'Open trees'}  ${matches.length}</b></div>`;
      html += matches.map(tree => treeRow(tree)).join('');
      if (q && hits.length) {
        html += '<div class="directory-label" data-key="results">Matching pages</div>';
        for (const page of hits) {
          const tree = trees.find(t => t.id === page.tree);
          if (tree) html += jumpRow(page, tree.title);
        }
      }
      if (q && !searching && !matches.length && !hits.length) html += '<div class="session-empty-hint" data-key="empty">No matching trees or pages. Try a shorter title or a site name.</div>';
      return html;
    }

    function readingHtml(trees, open) {
      const tree = trees.find(t => t.id === open.tree);
      if (!tree) return '';
      const count = open.pinned.length;
      const panel = `session-pages-${tree.id}`;
      const { html, hidden } = outline(open);
      const compact = whole || (!hidden && revealed.size > 0);
      const summary = `${tree.pages} ${tree.pages === 1 ? 'page' : 'pages'}${tree.waiting ? ` · ${tree.waiting} waiting` : ''}`;
      return openTrees(trees)
        + `<div class="tree-block reading-tree" data-key="reading" data-selected="true">`
        + `<div class="reading-head" data-key="head"><button type="button" class="tree-header-btn" data-key="header" data-session-tree="${tree.id}" aria-expanded="true" aria-controls="${panel}" tabindex="-1" title="Switch trees · ${esc(tree.title)}">${shape(tree)}<span class="tree-caption"><span>${esc(tree.title)}</span><small>${summary}</small></span></button>`
        + (count ? `<button class="pin-filter" data-key="filter" type="button" title="Show pinned pages and current page" aria-label="Filter to ${count} pinned pages and current page" aria-pressed="${pinsOnly}">${pinSvg(pinsOnly)}${count}</button>` : '')
        + `<button class="tree-options" data-key="menu" type="button" aria-label="Tree options" title="Tree options" aria-haspopup="menu">•••</button>`
        + treeCloseButton(tree, true) + '</div>'
        + `<div class="active-pages-wrap" id="${panel}" data-key="pages-${tree.id}"><div class="active-list" data-key="list" role="group" aria-label="Pages">${html}</div>`
        + `<button id="session-new-branch" data-key="branch" type="button" tabindex="-1">${icon('plus')}New branch</button>`
        + (hidden || compact || pinsOnly ? `<button class="whole-tree-btn" type="button" data-key="whole" tabindex="-1" data-compact="${compact}">${BRANCH_SVG}${pinsOnly ? 'Clear pin filter' : compact ? 'Compact tree' : 'Show whole tree'}${icon('forward')}</button>` : '')
        + '</div></div>';
    }

    function linkShortcut() {
      if (layout?.column.placement !== 'railOverlay') return;
      sidebar.querySelector('[data-linked]')?.removeAttribute('data-linked');
      const hovered = sidebar.querySelector('.tree-rail button:hover, .tree-entry .tree-header-btn:hover');
      if (!hovered) return;
      const shortcut = rail.contains(hovered);
      const group = shortcut ? '.tree-entry' : '.tree-rail';
      const match = sidebar.querySelector(`${group} [data-session-tree="${hovered.dataset.sessionTree}"]`);
      match?.setAttribute('data-linked', '');
      // Identify offscreen trees without scrolling the list away from the user's place.
      if (shortcut && !hovered.hasAttribute('aria-current')) {
        const row = match?.getBoundingClientRect();
        const view = match?.closest('.tree-list, .session-sidebar-scroll').getBoundingClientRect();
        if (!row || row.bottom <= view.top || row.top >= view.bottom) hovered.title = hovered.getAttribute('aria-label');
        else hovered.removeAttribute('title');
      }
    }
    sidebar.addEventListener('pointerover', linkShortcut);
    sidebar.addEventListener('pointerleave', linkShortcut);

    let railTree = null;
    function updateRail(trees, placement) {
      rail.hidden = placement !== 'rail' && placement !== 'railOverlay';
      if (rail.hidden) {
        if (rail.childElementCount) rail.replaceChildren();
        railTree = null;
        return;
      }
      // Only a change of active tree should scroll the rail, never hover or search.
      patchChildren(rail, trees.map(railButton).join(''));
      const selected = rail.querySelector('[aria-current]');
      if (selected?.dataset.sessionTree !== railTree) {
        selected?.scrollIntoView({ block: 'nearest' });
        railTree = selected?.dataset.sessionTree;
      }
      syncRoving(rail, '.tree-header-btn');
    }

    function syncRailIcons() {
      if (layout.column.placement !== 'railOverlay') return;
      const list = scroll.querySelector('.tree-list');
      if (list) list.toggleAttribute('data-aligned', list.scrollTop === rail.scrollTop);
    }
    rail.addEventListener('scroll', syncRailIcons);

    let lastTree = null;
    let listOffset = 0;
    function updateSidebar() {
      const placement = layout.column.placement;
      const collapsed = placement === 'rail';
      const trees = getTrees();
      updateRail(trees, placement);
      const onStart = surface() === 'start';
      if (onStart && (directory || search.value)) resetDirectory();
      const open = onStart ? null : session?.open;
      const listing = directory || !open;
      sidebar.dataset.listing = String(listing);
      directoryHead.hidden = onStart || !listing || collapsed;
      back.hidden = !open;
      if (!open?.pinned.length) pinsOnly = false;
      const oldList = scroll.querySelector('.tree-list');
      if (oldList) listOffset = oldList.scrollTop;
      scroll.hidden = collapsed;
      if (collapsed) {
        scroll.replaceChildren();
        lastCurrent = null;
        return;
      }
      patchChildren(scroll, listing ? directoryHtml(trees) : readingHtml(trees, open));
      const list = scroll.querySelector('.tree-list');
      if (list) {
        if (list.scrollTop !== listOffset) list.scrollTop = listOffset;
        if (lastTree !== open.tree) {
          list.querySelector('[aria-current="true"]')?.scrollIntoView({ block: 'nearest' });
          lastTree = open.tree;
        }
      }
      syncRailIcons();
      syncRoving(scroll, SIDEBAR_PRIMARY_SELECTOR);
      linkShortcut();
      if (!listing && lastCurrent !== open.current) {
        scroll.querySelector('[data-current="true"]')?.scrollIntoView({ block: 'nearest' });
      }
      lastCurrent = listing ? null : open.current;
    }

    function closePeek() {
      clearTimeout(dwell);
      clearTimeout(leave);
      peekSeq++;
      peek = null;
      scroll.querySelector('[data-peek]')?.removeAttribute('data-peek');
      preview.hidden = true;
      preview.replaceChildren();
    }

    function resetDirectory() {
      closePeek();
      clearTimeout(debounce);
      hitSeq++;
      search.value = '';
      hits = [];
      directory = false;
      searching = false;
    }

    function closeDirectory() {
      const refresh = directory || search.value;
      resetDirectory();
      if (refresh && !sidebar.hidden) updateSidebar();
      syncLayer();
    }

    function showDirectory() {
      if (surface() === 'start') return openPalette({ text: '' });
      closePeek();
      directory = true;
      updateSidebar();
      post({ t: 'focus', target: 'chrome' });
      search.focus();
      search.select();
      syncLayer();
    }

    function requestPeek(anchor, keyboard) {
      if (!anchor.isConnected || sidebar.inert || layout.column.placement === 'rail') return;
      closePeek();
      peek = { anchor, keyboard, tree: getTrees().find(t => t.id === anchor.dataset.sessionTree) };
      if (!peek.tree) { closePeek(); syncLayer(); return; }
      anchor.dataset.peek = '';
      post({ t: 'directory', tree: peek.tree.id, seq: `peek-${++peekSeq}` });
    }

    function drawPeek(pages) {
      const { anchor, tree, keyboard } = peek;
      const resume = pages.find(p => p.id === tree.rest);
      if (!resume || !anchor.isConnected) { closePeek(); syncLayer(); return; }
      const rest = pages.filter(p => p !== resume);
      const group = (title, items) => items.length
        ? `<div class="directory-label">${title}</div>${items.map(page => jumpRow(page)).join('')}` : '';
      const label = tree.pinned ? 'Unpin tree' : 'Pin tree';
      preview.innerHTML = `<div class="peek-head"><strong>${esc(tree.title)}</strong><button class="tree-pin" aria-label="${label}" title="${label}">${pinSvg(tree.pinned)}</button><button class="peek-close" aria-label="Close preview">${icon('close')}</button></div>`
        + group('Resume', [resume]) + group('Pinned pages', rest.filter(p => p.pinned))
        + group('Other pages', rest.filter(p => !p.pinned));
      preview.hidden = false;
      const rect = anchor.getBoundingClientRect();
      const left = Math.min(sidebar.getBoundingClientRect().right - 1, innerWidth - preview.offsetWidth - 8);
      preview.style.left = `${Math.max(4, left)}px`;
      preview.style.top = `${Math.max(4, Math.min(rect.top - 8, innerHeight - preview.offsetHeight - 8))}px`;
      preview.scrollTop = 0;
      if (keyboard) preview.querySelector('[data-jump]').focus({ preventScroll: true });
      syncLayer();
    }

    function receive(seq, pages) {
      if (seq === `peek-${peekSeq}` && peek) drawPeek(pages);
      if (seq === `hits-${hitSeq}` && !directoryHead.hidden) {
        searching = false;
        hits = pages;
        updateSidebar();
        if (enterAfterSearch === hitSeq && document.activeElement === search) scroll.querySelector('[data-jump]')?.click();
      }
    }

    function escape() {
      if (peek) {
        const anchor = peek.anchor;
        closePeek();
        anchor.focus({ preventScroll: true });
        syncLayer();
      } else if (search.value) {
        search.value = '';
        search.dispatchEvent(new Event('input'));
        search.focus();
      } else {
        closeDirectory();
        if (surface() !== 'start') post({ t: 'focus', target: 'page' });
      }
    }

    function renderSidebar() {
      const col = layout?.column;
      const show = layout?.mode === 'left' && !layout.fullscreen && !!col?.rect;
      startHistory.hidden = layout?.mode !== 'left' || layout.fullscreen || surface() !== 'start'
        || (show && col.placement !== 'rail');
      sidebar.hidden = !show;
      pinPage.hidden = layout?.mode !== 'left' || layout.fullscreen || surface() !== 'reading' || !session?.open?.current;
      if (!pinPage.hidden) {
        const open = session.open;
        const pinned = open.pinned.some(p => p.current);
        pinPage.dataset.tree = open.tree;
        pinPage.dataset.sessionPin = open.current;
        pinPage.dataset.pinned = String(pinned);
        pinPage.title = pinned ? 'Unpin page' : 'Pin page';
        pinPage.setAttribute('aria-label', pinPage.title);
        pinPage.setAttribute('aria-pressed', String(pinned));
        pinPage.innerHTML = pinSvg(pinned) + `<span>${pinned ? 'Pinned' : 'Pin page'}</span>`;
      }
      if (!show || col.placement === 'rail') {
        if (directory || peek || search.value) resetDirectory();
      }
      if (!show) return;

      sidebar.dataset.placement = col.placement;
      const [left, top, width, height] = col.rect;
      if (sidebar.style.height !== `${height}px`) lastTree = lastCurrent = null;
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

      updateSidebar();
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

      let html = backButtonHtml(open);
      html += visible.map((page) => pageRow('chip', open.tree, page)).join('');

      if (overflowCount > 0) {
        const expanded = Boolean(isOverflowOpen?.());
        html += `<button id="session-top-overflow" class="session-overflow-btn" type="button" data-key="overflow" tabindex="-1" aria-haspopup="menu" aria-controls="popover" aria-expanded="${expanded}" title="${overflowCount} more pages in this tree" aria-label="${overflowCount} more pages">+${overflowCount}</button>`;
      }

      html += wholeTreeButtonHtml(open);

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

    // The preview and rail are separate elements in one native input region.
    // Moving between them must not retract the rail underneath the pointer.
    sidebar.addEventListener('pointerenter', () => pointerPresence(true));
    sidebar.addEventListener('pointerleave', event => pointerPresence(preview.contains(event.relatedTarget)));
    window.addEventListener('pointermove', (event) => {
      if (!event.buttons && !sidebar.hidden) pointerPresence(sidebar.contains(event.target) || preview.contains(event.target));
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

    back.addEventListener('click', () => {
      closeDirectory();
      post({ t: 'focus', target: 'page' });
    });
    pinPage.addEventListener('click', event => handleSessionClick(event, false));
    search.addEventListener('input', () => {
      closePeek();
      clearTimeout(debounce);
      const q = search.value.trim();
      const seq = `hits-${++hitSeq}`;
      hits = [];
      searching = !!q;
      scroll.scrollTop = 0;
      updateSidebar();
      if (q) debounce = setTimeout(() => post({ t: 'directory', q, seq }), 60);
      syncLayer();
    });
    search.addEventListener('keydown', event => {
      const row = scroll.querySelector('.tree-header-btn, [data-jump]');
      if (event.key === 'Enter' && !event.isComposing) {
        if (row) row.click();
        else if (searching) enterAfterSearch = hitSeq;
      }
      else if (event.key === 'ArrowDown') row?.focus();
      else if (event.key === 'ArrowRight' && row?.dataset.sessionTree && !search.value) requestPeek(row, true);
      else return;
      event.preventDefault();
    });
    document.addEventListener('keydown', event => {
      if (event.key !== '/' || event.ctrlKey || event.altKey || event.metaKey || event.defaultPrevented
        || sidebar.hidden || sidebar.inert || menuOpen || layout.column.placement === 'rail'
        || event.target.closest('input, textarea, [contenteditable], #popover')) return;
      event.preventDefault();
      showDirectory();
    });

    function delayClose() {
      clearTimeout(dwell);
      clearTimeout(leave);
      if (peek) leave = setTimeout(() => { closePeek(); syncLayer(); }, 180);
    }
    window.addEventListener('resize', () => {
      if (peek) { closePeek(); syncLayer(); }
    });
    scroll.addEventListener('pointerover', event => {
      const row = event.target.closest('.tree-entry [data-session-tree]');
      if (!row || narrow.matches || layout.column.placement === 'rail' || row.contains(event.relatedTarget) || menuOpen) return;
      if (row.closest('.tree-list') && row.hasAttribute('aria-current')) return;
      clearTimeout(leave);
      clearTimeout(dwell);
      if (row !== peek?.anchor) dwell = setTimeout(() => requestPeek(row, false), 230);
    });
    scroll.addEventListener('pointerout', event => {
      const row = event.target.closest('.tree-entry [data-session-tree]');
      if (row && !row.contains(event.relatedTarget)) delayClose();
    });
    scroll.addEventListener('scroll', event => {
      if (event.target !== scroll && !event.target.matches('.tree-list')) return;
      syncRailIcons();
      clearTimeout(dwell);
      if (peek && !peek.keyboard) { closePeek(); syncLayer(); }
    }, true);
    preview.addEventListener('pointerenter', () => {
      clearTimeout(leave);
      pointerPresence(true);
    });
    preview.addEventListener('pointerleave', event => {
      delayClose();
      pointerPresence(sidebar.contains(event.relatedTarget));
    });
    preview.addEventListener('click', event => {
      if (event.target.closest('.peek-close')) escape();
      else if (event.target.closest('.tree-pin')) {
        const { tree } = peek;
        closePeek();
        treeAct(tree.id, tree.pinned ? 'unpin' : 'pin');
        syncLayer();
      } else handleSessionClick(event, true);
    });
    preview.addEventListener('keydown', event => {
      const rows = [...preview.querySelectorAll('button')];
      const index = rows.indexOf(event.target);
      if (event.key === 'ArrowLeft') escape();
      else if (event.key === 'ArrowDown') rows[index + 1]?.focus();
      else if (event.key === 'ArrowUp') rows[index - 1]?.focus();
      else return;
      event.preventDefault();
    });

    function closeTree(id) {
      if (!getTrees().some(tree => tree.id === id)) return;
      closeDirectory();
      treeAct(id, 'settle');
    }

    function handleSessionClick(event, inSidebar) {
      const peekButton = event.target.closest('.peek-button');
      if (peekButton) {
        requestPeek(peekButton.previousElementSibling, true);
        return;
      }
      const jump = event.target.closest('[data-jump]');
      if (jump) {
        pinsOnly = false;
        closeDirectory();
        intent('column-row-activated');
        activate(jump.dataset.jump);
        return;
      }
      if (event.target.closest('.directory-toggle, .reading-head .tree-header-btn')) {
        showDirectory();
        return;
      }
      const menu = event.target.closest('.tree-options');
      if (menu) {
        openTreeMenu(menu, session.open.tree);
        return;
      }
      if (event.target.closest('.pin-filter')) {
        pinsOnly = !pinsOnly;
        updateSidebar();
        return;
      }
      if (event.target.closest('#session-new-branch')) {
        pinsOnly = false;
        openPalette({ branchTree: session.open.tree, scope: null, text: '' });
        return;
      }
      const closeButton = event.target.closest('[data-close-tree]');
      if (closeButton) {
        if (event.detail <= 1) closeTree(closeButton.dataset.closeTree);
        return;
      }
      const skipped = event.target.closest('.skipped');
      if (skipped) {
        revealTrail(skipped);
        return;
      }
      const toggle = event.target.closest('.active-pages-wrap .whole-tree-btn');
      if (toggle) {
        if (pinsOnly) pinsOnly = false;
        else {
          whole = toggle.dataset.compact !== 'true';
          revealed.clear();
        }
        lastCurrent = null;
        updateSidebar();
        return;
      }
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
        closeDirectory();
        if (inSidebar) intent('column-row-activated');
        treeAct(treeBtn.dataset.sessionTree, 'open');
        return;
      }
      const pageMain = event.target.closest('.page-main[data-session-page-main]');
      if (pageMain) {
        if (!isOpenTree(pageMain)) return;
        pinsOnly = false;
        if (pageMain.closest('[data-standing="archived"]')) {
          whole = false;
          revealed.clear();
        }
        const keepFocus = inSidebar && layout?.column?.placement === 'docked'
          && event.detail === 0 && document.activeElement === pageMain;
        if (inSidebar) updateSidebar();
        if (inSidebar && !keepFocus) intent('column-row-activated');
        activate(pageMain.dataset.sessionPageMain, { keepFocus });
      }
    }

    sidebar.addEventListener('click', (event) => handleSessionClick(event, true));
    topRow.addEventListener('click', (event) => handleSessionClick(event, false));

    function bindRovingFocus(container, selector) {
      container.addEventListener('focusin', () => syncRoving(container, selector));
      container.addEventListener('focusout', (event) => {
        const next = event.relatedTarget;
        if (!next || !container.contains(next)) {
          for (const btn of container.querySelectorAll('.row-action')) btn.tabIndex = -1;
          return;
        }
        const prevRow = event.target.closest?.(ACTION_ROW);
        const nextRow = next.closest?.(ACTION_ROW);
        if (prevRow && prevRow !== nextRow) {
          for (const btn of prevRow.querySelectorAll('.row-action')) btn.tabIndex = -1;
        }
      });
    }
    bindRovingFocus(rail, '.tree-header-btn');
    bindRovingFocus(scroll, SIDEBAR_PRIMARY_SELECTOR);
    bindRovingFocus(topRow, TOP_PRIMARY_SELECTOR);

    function handleAuxMouseDown(event) {
      if (event.button !== 1) return;
      if (event.target.closest('[data-session-tree], [data-close-tree], .page-main')) {
        event.preventDefault();
      }
    }

    function handleAuxClick(event) {
      if (event.button !== 1) return;
      const treeBtn = event.target.closest('[data-session-tree], [data-close-tree]');
      if (treeBtn) {
        event.preventDefault();
        closeTree(treeBtn.dataset.sessionTree ?? treeBtn.dataset.closeTree);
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
    sidebar.addEventListener('mousedown', handleAuxMouseDown);
    topRow.addEventListener('mousedown', handleAuxMouseDown);
    sidebar.addEventListener('auxclick', handleAuxClick);
    topRow.addEventListener('auxclick', handleAuxClick);

    sidebar.addEventListener('contextmenu', (event) => {
      const treeBtn = event.target.closest('[data-session-tree]');
      if (!treeBtn) return;
      event.preventDefault();
      event.stopPropagation();
      openTreeMenu(treeBtn, treeBtn.dataset.sessionTree);
    });

    sidebar.addEventListener('keydown', (event) => {
      if (event.defaultPrevented || event.ctrlKey || event.altKey || event.metaKey) return;
      if (event.key === 'ArrowRight' && event.target.closest('.tree-entry') && event.target.dataset.sessionTree) {
        event.preventDefault();
        requestPeek(event.target, true);
        return;
      }
      if (!directoryHead.hidden && event.key === 'ArrowUp' && event.target === scroll.querySelector('.tree-header-btn, [data-jump]')) {
        event.preventDefault();
        search.focus();
        return;
      }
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
      if (!['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(event.key)) return;
      const group = rail.contains(event.target) ? rail : scroll;
      const items = [...group.querySelectorAll(SIDEBAR_PRIMARY_SELECTOR)]
        .filter((el) => el.getClientRects().length > 0);
      const current = primaryButton(event.target, SIDEBAR_PRIMARY_SELECTOR);
      if (!current || !items.includes(current)) return;
      const target = event.key === 'Home' ? items[0] : event.key === 'End' ? items.at(-1)
        : items[items.indexOf(current) + (event.key === 'ArrowDown' ? 1 : -1)];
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
      closeDirectory, receive, escape,
      directoryOpen: () => !sidebar.hidden && (directory || !!peek || (!directoryHead.hidden && !!search.value)),
      present(nextSession, nextLayout) {
        if (nextLayout && layout?.column?.session !== nextLayout.column?.session) {
          presence = false;
          pointerInside = false;
        }
        if (nextLayout) layout = nextLayout;
        if (nextSession !== undefined) {
          if (nextSession?.open?.tree !== session?.open?.tree) {
            whole = pinsOnly = false;
            revealed.clear();
            resetDirectory();
          }
          updateArchivePulse(nextSession);
          session = nextSession;
        }
        render();
      },
      setInteractive(interactive, holdingMenu) {
        if (!interactive) reportPresence(false);
        else if (menuOpen && !holdingMenu) reportPresence(pointerInside);
        if (!interactive || holdingMenu) closePeek();
        menuOpen = holdingMenu;
        sidebar.inert = !interactive;
      },
      focusCurrent(keyboard = false) {
        const container = activeContainer();
        if (container.hidden) return false;
        if (directory) closeDirectory();
        if (container === sidebar) sidebar.toggleAttribute('data-keyboard-focus', !!keyboard);
        const target = container.querySelector('[data-session-page][data-current="true"] .page-main')
          ?? container.querySelector('[data-session-page] .page-main')
          ?? container.querySelector('.tree-rail [aria-current]')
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
