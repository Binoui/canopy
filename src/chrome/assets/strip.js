'use strict';

const CanopyStrip = {
  item(el) {
    const { key, role, page } = el.dataset;
    const kept = el.querySelector('.strip-keep')?.getAttribute('aria-pressed');
    return {
      key, role, page, hidden: el.hidden,
      signature: JSON.stringify([el.className, el.style.cssText, el.hidden, role, page, kept, page ? null : el.textContent]),
    };
  },

  mount(track, card, host) {
    const { esc, icon, pageIcon, patchChildren, intent, activate, focusPage, syncLayer, requestPreview } = host;
    let frame = null;
    let hovered = null;
    let timer = null;
    let sequence = 0;
    const tabs = () => [...track.querySelectorAll('[data-strip-tab]')];
    const current = () => track.querySelector('[aria-current="page"]');
    const named = (text) => `<span class="strip-name">${esc(text)}</span>`;
    const count = (key, length, label, pulsing = false) => length ? `<button class="strip-count${pulsing ? ' waiting-pulse' : ''}" data-key="${key}" data-strip-action="show-column" style="--digits:${String(length).length}" title="${esc(label)}" aria-label="${esc(label)}">+${length}</button>` : '';

    function tab(id, role, { label, hasName = true, historyTitle = null, pulsing = false } = {}) {
      const page = frame.pages[id];
      if (!page) return '';
      const key = historyTitle == null ? id : 'history-back';
      const title = historyTitle ?? page.title;
      const selected = role === 'current';
      const later = role === 'later';
      const state = page.state === 'kept' ? ', kept for later' : page.state === 'queued' ? ', waiting' : '';
      const isMuted = !page.playing && !!page.muted;
      const audio = page.playing ? ', playing sound' : isMuted ? ', muted' : '';
      const direction = role === 'previous' ? 'Back: ' : role === 'next' ? 'Forward: ' : '';
      const spoken = `${direction}${title}${state}${audio}`;
      const chevron = '<span class="strip-chevron" aria-hidden="true">' + icon('chevron') + '</span>';
      const content = (role === 'previous' ? chevron : '') + pageIcon(page, id)
        + (selected ? `<span class="strip-current-text">${named(label)}<span class="strip-site">${esc(page.site)}</span></span>` : hasName ? named(label ?? page.shortName) : '')
        + (role === 'next' ? chevron : '');
      return `<div data-key="${key}" class="strip-tab strip-${role}${hasName ? '' : ' icon-only'}${page.playing ? ' playing' : ''}${isMuted ? ' muted' : ''}" data-page="${id}" data-role="${role}" data-drop-page="${id}">
        <button data-key="page" class="strip-page${pulsing ? ' waiting-pulse' : ''}" data-strip-tab data-id="${id}" data-page-menu="${id}" aria-label="${esc(spoken)}"${selected ? ' aria-current="page"' : ' tabindex="-1"'}${later ? ' draggable="true" data-drag-source="' + id + '"' : ''}>${content}</button>
        ${selected ? `<button data-key="keep" class="strip-keep" data-strip-action="set-kept" aria-pressed="${page.state === 'kept'}"${frame.steps.canKeep ? '' : ' disabled'}>Later</button>
          <button data-key="memory" id="memory-dot" aria-haspopup="menu" aria-expanded="false" aria-label="Saved text">${icon('file')}</button>` : ''}
        ${later ? `<button data-key="cross" class="strip-cross" data-strip-action="drop-later" tabindex="-1" aria-label="${esc((page.state === 'kept' ? 'Remove dot from ' : 'Dismiss ') + title)}">${icon('close')}</button>` : ''}
      </div>`;
    }

    function dismissPreview() {
      clearTimeout(timer);
      hovered = null;
      if (card.hidden) return;
      card.hidden = true;
      syncLayer();
    }

    function positionPreview() {
      if (!hovered?.el.isConnected || card.hidden) return;
      const left = hovered.el.getBoundingClientRect().left;
      card.style.left = `${Math.max(8, Math.min(left, window.innerWidth - card.offsetWidth - 8))}px`;
    }

    function showPreview(target) {
      const { el, id } = target;
      const page = frame?.pages[id];
      if (!page || !el.isConnected || !host.canPreview()) return;
      const title = el.parentElement.dataset.role === 'previous' ? frame.steps.previousTitle ?? page.title : page.title;
      const site = page.site + (page.state === 'kept' ? ' · Kept for later' : '');
      card.innerHTML = `<b>${esc(title)}</b><span>${esc(site)}</span><p hidden></p>`;
      card.hidden = false;
      positionPreview();
      syncLayer();
      requestPreview(id, target.seq);
    }

    function present(value, column) {
      frame = value;
      const { steps, fit, later } = frame;
      track.style.setProperty('--step-min', `${fit.stepWidth}px`);
      track.style.setProperty('--current-min', `${fit.currentWidth}px`);
      track.style.setProperty('--later-named', `${fit.namedWidth}px`);
      track.toggleAttribute('data-named-later', fit.named > 0);
      const pages = later.below.concat(later.elsewhere);
      const active = document.activeElement;
      const oldTabs = tabs();
      const pulses = new Set([...track.querySelectorAll('.waiting-pulse')].map(el => el.dataset.id ?? el.dataset.key));
      const oldTab = active?.closest('.strip-tab');
      const openedLater = oldTab?.dataset.role === 'later' && oldTab.dataset.page === steps?.current;
      const index = oldTabs.indexOf(oldTab?.querySelector('[data-strip-tab]'));
      const ownsFocus = document.hasFocus() && track.contains(active);
      let html = '';
      if (column && ['hidden', 'hiddenOverlay'].includes(column.placement)) {
        html += `<button id="column-toggle" data-key="column" data-strip-action="toggle-hidden-column" aria-label="Show the tree" aria-controls="tree-column" aria-expanded="${column.placement === 'hiddenOverlay'}" title="Show the tree">${icon('column')}</button>`;
      }
      if (steps) {
        const visibleLater = pages.slice(0, fit.visible);
        const current = frame.pages[steps.current];
        const previous = steps.previousTitle == null ? frame.pages[steps.previous]
          : { title: steps.previousTitle, shortName: steps.previousTitle };
        const next = frame.pages[steps.next?.id];
        const [currentName, ...labels] = pageNames([
          { ...current, shortName: current.title },
          ...[previous, next].filter(Boolean),
          ...visibleLater.slice(0, fit.named).map(id => frame.pages[id]),
        ]);
        if (steps.previous) html += tab(steps.previous, 'previous', {
          label: labels.shift(), historyTitle: steps.previousTitle,
        });
        html += tab(steps.current, 'current', { label: currentName });
        if (steps.next) {
          html += tab(steps.next.id, 'next', { label: labels.shift() });
          html += count('other-read', steps.next.otherRead, `${steps.next.otherRead} other read ${steps.next.otherRead === 1 ? 'page' : 'pages'} · Click to show the tree`);
        }
        for (const [i, id] of visibleLater.entries()) {
          if (i > 0 && i === later.below.length) html += '<i class="strip-divider" data-key="divider" aria-hidden="true"></i>';
          html += tab(id, 'later', { label: labels[i], hasName: i < fit.named, pulsing: pulses.has(id) });
        }
        const hidden = pages.length - fit.visible;
        html += count('more-later', hidden, `${hidden} more Later ${hidden === 1 ? 'page' : 'pages'} · Click to show the tree`, pulses.has('more-later'));
      }
      patchChildren(track, html);
      const remaining = tabs();
      const focused = oldTabs.includes(active) && remaining.includes(active) ? active : null;
      const stop = focused ?? current();
      for (const button of remaining) button.tabIndex = button === stop ? 0 : -1;
      if (ownsFocus && openedLater) {
        current()?.focus({ preventScroll: true });
      } else if (ownsFocus && (!active.isConnected || active.disabled || document.activeElement !== active)) {
        const replacement = active.isConnected && !active.disabled ? active
          : remaining[index] ?? remaining.filter((el) => el.closest('.strip-later')).at(-1)
            ?? track.querySelector('[data-key="more-later"]') ?? current();
        replacement?.focus();
      }
      if (hovered && (!hovered.el.isConnected || hovered.el.dataset.id !== hovered.id)) dismissPreview();
      positionPreview();
    }

    track.addEventListener('pointermove', (event) => {
      const el = event.target.closest('[data-strip-tab]');
      if (hovered?.el === el) return;
      dismissPreview();
      if (!el || event.buttons || !host.canPreview(true)) return;
      const target = hovered = { el, id: el.dataset.id, seq: ++sequence };
      timer = setTimeout(() => showPreview(target), 300);
    });
    track.addEventListener('pointerleave', dismissPreview);
    track.addEventListener('scroll', dismissPreview);

    track.addEventListener('click', (event) => {
      dismissPreview();
      const mute = event.target.closest('[data-mute-page]');
      if (mute) {
        intent('set-page-mute', { id: mute.dataset.mutePage, muted: mute.dataset.muted !== 'true' });
        return;
      }
      const button = event.target.closest('button');
      const action = button?.dataset.stripAction;
      const tab = button?.closest('.strip-tab');
      if (action === 'set-kept') {
        intent(action, { id: tab.dataset.page, kept: button.getAttribute('aria-pressed') !== 'true' });
      } else if (action === 'drop-later') {
        intent(action, { id: tab.dataset.page });
      } else if (action === 'show-column') {
        intent(action, { keyboard: event.detail === 0 });
      } else if (action === 'toggle-hidden-column') {
        intent(action);
      } else if (button?.hasAttribute('data-strip-tab')) {
        if (tab.dataset.role === 'previous') intent('back', { shown: frame.steps.current });
        else if (tab.dataset.role === 'next') intent('forward', { shown: frame.steps.current });
        else if (tab.dataset.role === 'current') focusPage();
        else activate(tab.dataset.page, { keepFocus: event.detail === 0 && document.activeElement === button });
      }
    });
    track.addEventListener('auxclick', (event) => {
      const tab = event.target.closest('.strip-later [data-strip-tab]');
      if (tab && event.button === 1) intent('drop-later', { id: tab.dataset.id });
    });
    track.addEventListener('focusin', (event) => {
      if (!event.target.hasAttribute('data-strip-tab')) return;
      for (const button of tabs()) button.tabIndex = button === event.target ? 0 : -1;
    });
    track.addEventListener('keydown', (event) => {
      const tab = event.target.closest('[data-strip-tab]');
      if (!tab || event.ctrlKey || event.altKey || event.metaKey) return;
      if (event.key === 'Delete' && tab.closest('.strip-later')) {
        event.preventDefault();
        if (!event.repeat) intent('drop-later', { id: tab.dataset.id });
        return;
      }
      if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
      const row = tabs();
      const previous = row.indexOf(tab);
      const next = event.key === 'Home' ? 0 : event.key === 'End' ? row.length - 1
        : Math.max(0, Math.min(row.length - 1, previous + (event.key === 'ArrowRight' ? 1 : -1)));
      row[next].focus();
      event.preventDefault();
    });

    return {
      present,
      columnPlacement(column) {
        track.querySelector('#column-toggle')?.setAttribute('aria-expanded', String(column.placement === 'hiddenOverlay'));
      },
      focusCurrent() { current()?.focus(); },
      dismissPreview,
      previewResult(seq, preview) {
        if (!hovered || seq !== hovered.seq || preview.id !== hovered.id || card.hidden) return;
        const snippet = card.querySelector('p');
        snippet.textContent = preview.snippet;
        snippet.hidden = !preview.snippet;
        syncLayer();
      },
      pulseTarget(id) {
        if (!frame || ![...frame.later.below, ...frame.later.elsewhere].includes(id)) return null;
        return tabs().find((tab) => tab.dataset.id === id) ?? track.querySelector('[data-key="more-later"]');
      },
    };
  },
};
