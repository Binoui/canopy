'use strict';

const CanopyColumnRows = {
  mount({ esc, icon, pageIcon }) {
    return {
      forTree(tree) {
        const pages = new Map((tree?.nodes ?? []).flatMap(node => [node, ...(node.putAway ?? [])].map(page => [page.id, page])));
        const foldDot = '<i class="pending-dot loaded column-fold-dot" aria-hidden="true"></i>';

        function renderColumn(row, name) {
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

        function siblingNames(rows) {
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
          return names;
        }

        return { siblingNames, renderColumn };
      },
    };
  },
};
