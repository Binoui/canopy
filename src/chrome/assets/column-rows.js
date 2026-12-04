'use strict';

const CanopyColumnRows = {
  item(el) {
    const button = el.querySelector('.column-page');
    const current = button?.getAttribute('aria-current') === 'page';
    const page = button?.dataset.columnPage;
    return {
      key: el.dataset.key, role: button?.dataset.key, page, current, hidden: el.hidden,
      signature: JSON.stringify([el.className, el.style.cssText, el.hidden, current, button?.className]),
    };
  },

  mount({ esc, icon, pageIcon }) {
    return {
      forTree(tree) {
        const pages = new Map((tree?.nodes ?? []).flatMap(node => [node, ...(node.putAway ?? [])].map(page => [page.id, page])));
        const foldDot = '<i class="pending-dot loaded column-fold-dot" aria-hidden="true"></i>';

        function rowParts(row, name) {
          const indent = depth => Math.min(depth, 8);
          const guide = (kind, depth) => `<i class="column-guide ${kind}" data-key="${kind}-${depth}" style="--level:${indent(depth)}" aria-hidden="true"></i>`;
          const guides = row.through.map(depth => guide('through', depth)).join('')
            + (row.elbow ? guide(row.elbow, row.depth) : row.chain ? guide('chain', row.depth) : '');
          const lead = `style="--indent:${indent(row.depth)}"${row.onPath ? ' data-path' : ''}>${guides}`;
          const page = pages.get(row.page ?? row.id);
          const { face, depth } = page;
          const state = row.description ?? [
            row.current ? 'current' : row.onPath ? 'on the path' : '',
            { queued: 'waiting', kept: 'kept for later', putAway: 'put away', dismissed: 'dismissed' }[face.state],
            `depth ${depth}`,
          ].filter(Boolean).join(', ');
          const title = esc(face.title);
          const label = text => `<span class="column-name">${text}</span>`;
          if (row.kind === 'earlier') {
            const text = `${row.count} earlier pages`;
            return { lead, page,
              style: row.dotted ? ' column-earlier-dotted' : '',
              label: `Show ${text} from ${title}, ${state}`,
              content: `<span class="mk" aria-hidden="true"><span class="column-ellipsis">···</span>${row.dotted ? foldDot : ''}</span>${label(text)}`,
            };
          }
          if (row.kind === 'away') {
            const text = `${row.count} put away`;
            return { lead, page, style: ' column-away', label: `${text} under ${title}, depth ${depth + 1}`,
              content: `<span class="column-ellipsis" aria-hidden="true">${icon('folder')}</span>${label(text)}`,
            };
          }
          const marked = face.state === 'queued' || face.state === 'kept';
          const closed = row.kind === 'putAway';
          const folder = closed ? `<span class="column-closed-folder" aria-hidden="true">${icon('folder')}</span>` : '';
          const reopen = closed ? `<span class="column-reopen">${row.count ? `+${row.count} ` : ''}reopen</span>` : '';
          return { lead, page,
            style: (marked ? ' dotted' : '') + (closed ? ' column-closed' : ''),
            label: `${title}, ${state}`,
            content: pageIcon(face, (row.dotted && !marked ? foldDot : '') + folder) + label(esc(name)) + reopen,
            fold: row.kind === 'branch' ? `column-fold${row.dotted ? ' dotted' : ''}` : null,
          };
        }

        function wrapRow(row, parts, attribute, control) {
          return `<div class="column-row" data-key="${row.id}" ${attribute} ${parts.lead}${control}</div>`;
        }

        function renderColumn(row, name) {
          const parts = rowParts(row, name);
          const wrap = control => wrapRow(row, parts, `data-column-row="${row.id}"`, control);
          const attrs = `class="column-page${parts.style}" data-page-menu="${parts.page.id}" tabindex="-1" aria-label="${parts.label}"`;
          if (row.kind === 'earlier') {
            return wrap(`<button ${attrs} data-key="earlier" data-column-earlier>${parts.content}</button>`);
          }
          if (row.kind === 'away') {
            return wrap(`<button ${attrs} data-key="away" data-column-away="${row.page}" aria-expanded="false">${parts.content}</button>`);
          }
          const fold = parts.fold
            ? `<button class="${parts.fold}" data-key="fold" data-column-fold="${row.id}" aria-label="Show all ${row.count + 1} pages in this branch">+${row.count}</button>`
            : '';
          const drag = `data-drop-page="${row.page}" draggable="true" data-drag-source="${row.page}"`;
          const head = pages.get(row.id);
          const dismiss = head.face.state === 'queued';
          const closeLabel = dismiss ? `Dismiss ${head.face.title}`
            : row.kind === 'branch' ? `Put away ${row.count + 1} pages` : `Put away ${head.face.title}`;
          const cross = row.kind === 'putAway' || row.id === tree.tree ? '' : `<button class="column-cross" data-key="cross" data-column-close="${row.id}"
            data-expected="${dismiss ? 'dismiss' : 'putAway'}" aria-label="${esc(closeLabel)}">${icon('close')}</button>`;
          return wrap(`<button ${attrs} data-key="page" data-column-page="${row.page}" ${drag}${row.current ? ' aria-current="page"' : ''}>${parts.content}</button>${fold}${cross}`);
        }

        function renderPreview(row, name) {
          const parts = rowParts(row, name);
          const attrs = `class="column-page${parts.style}" tabindex="-1" aria-label="${parts.label}"`;
          const badge = parts.fold ? `<span class="${parts.fold}" aria-hidden="true">+${row.count}</span>` : '';
          const control = row.kind === 'earlier'
            ? `<div ${attrs} role="group">${parts.content}</div>`
            : `<button ${attrs} data-preview-page="${row.page}"${row.current ? ' aria-current="page"' : ''}>${parts.content}${badge}</button>`;
          return wrapRow(row, parts, 'data-preview-row', control);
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

        return { siblingNames, renderColumn, renderPreview };
      },
    };
  },
};
