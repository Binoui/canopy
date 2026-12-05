'use strict';

const CanopyMotion = (() => {
  const { TIMINGS, policy, planPanel, planList, hostRules, planFlights, canFly } = CanopyMotionPlan;
  const noTree = { tree: null };
  // Sampled by tests. A patch or a group of related writes is one mutation batch.
  const counts = { layoutReads: 0, domWrites: 0 };
  const px = n => n + 'px';
  const layout = read => { counts.layoutReads++; return read(); };
  const rectOf = el => layout(() => el.getBoundingClientRect());
  const styleOf = (el, pseudo) => layout(() => getComputedStyle(el, pseudo));
  const scrollOf = el => layout(() => [el.scrollLeft, el.scrollTop]);
  const keyOf = el => el.dataset.key || el.dataset.id;
  const motionMarks = ['hover', 'focus-visible', 'focus-within', 'focus'];
  const attrFor = mark => 'data-m-' + mark;
  const markSelector = motionMarks.map(mark => '[' + attrFor(mark) + ']').join(',');
  const horizontalEdges = ['borderLeftWidth', 'borderRightWidth', 'paddingLeft', 'paddingRight'];

  function styles() {
    const sheet = new CSSStyleSheet();
    const sources = [...document.styleSheets];
    const liveMotion = sources.find(source => source.href?.endsWith('/motion.css'));
    const vars = liveMotion.cssRules[0].style;
    vars.setProperty('--motion-pop', TIMINGS.pop + 'ms');
    vars.setProperty('--motion-size', TIMINGS.size + 'ms');
    vars.setProperty('--motion-ease', TIMINGS.move);
    const css = sources.flatMap(source => [...source.cssRules].map(rule => rule.cssText)).join('\n');
    sheet.replaceSync(hostRules(css) + `
      :host { position: fixed; pointer-events: none; overflow: clip; }
      * { pointer-events: none !important; }
      .m-context { display: contents !important; }
      .m-twin #column-tidy-preview { display: none; }
      .m-twin { position: absolute !important; left: 0; top: 0; margin: 0 !important; flex: none !important; }
      [data-m-clip] { overflow: hidden; }
      .m-twin, [data-m-clip] { opacity: var(--motion-opacity, 1); }
      .m-flight {
        position: absolute; top: 0; left: 0;
        display: grid; place-items: center;
        offset-rotate: 0deg; offset-anchor: center;
      }
      .m-travel { position: absolute; top: 0; left: 0; }
      .m-travel.mark { background: var(--green); border-radius: 2px; }
      .m-travel.highlight { background: var(--green-soft); border-radius: 6px; }
      .m-travel.highlight::before {
        content: ""; position: absolute; inset: 0 auto 0 0;
        width: 2px; border-radius: 1px; background: var(--green);
      }
    `);
    return sheet;
  }

  const attrsOf = el => [...el.attributes].map(({ name, value }) => [name, value]);
  function copyAttrs(el, attrs) {
    for (const attr of [...el.attributes]) {
      if (!attrs.some(([name]) => name === attr.name)) el.removeAttribute(attr.name);
    }
    for (const [name, value] of attrs) {
      if (el.getAttribute(name) !== value) el.setAttribute(name, value);
    }
  }

  function covers(view, rect) {
    return rect.width > 0 && rect.height > 0 && rect.right > view.left && rect.left < view.right
      && rect.bottom > view.top && rect.top < view.bottom;
  }

  function facts({ live, surface, spec }) {
    return {
      box: spec.box(),
      visible: !live.hidden && !surface.hidden,
      attrs: attrsOf(live),
      items: [...live.children].map(spec.item).filter(Boolean),
      dots: spec.dots?.() ?? new Set(),
      placeholder: spec.placeholder ? !spec.placeholder.hidden : false,
    };
  }

  function viewOf({ live, surface }) {
    const rect = rectOf(live);
    const scroll = scrollOf(live);
    const surfaceStyle = styleOf(surface);
    const zIndex = surfaceStyle.zIndex;
    let background = surfaceStyle.backgroundColor;
    for (let el = surface.parentElement; el && background === 'rgba(0, 0, 0, 0)'; el = el.parentElement) {
      background = styleOf(el).backgroundColor;
    }
    return { rect, scroll, background, zIndex };
  }

  function changed(before, after) {
    return before.visible !== after.visible || before.attrs.length !== after.attrs.length
      || before.attrs.some(([key, value]) => !after.attrs.some(attr => attr[0] === key && attr[1] === value))
      || before.items.length !== after.items.length
      || before.items.some(({ key, signature }, index) => {
        const item = after.items[index];
        return item.key !== key || item.signature !== signature;
      });
  }

  function place(stage, view) {
    counts.domWrites++;
    const { host, context } = stage;
    const { left, top, width, height } = view.rect;
    host.className = document.documentElement.className;
    Object.assign(host.style, { left: px(left), top: px(top), width: px(width), height: px(height),
      zIndex: view.zIndex, backgroundColor: view.background });
    for (const { live, copy } of context) {
      copyAttrs(copy, attrsOf(live).filter(([attr]) => attr !== 'inert'));
      copy.classList.add('m-context');
    }
  }

  function sizeTwin(twin, facts, view) {
    counts.domWrites++;
    copyAttrs(twin, facts.attrs);
    twin.classList.add('m-twin');
    twin.style.width = px(view.rect.width);
    twin.style.height = px(view.rect.height);
  }

  function twinNode(stage, live, node) {
    const path = [];
    while (node && node !== live) {
      const parent = node.parentElement;
      if (!parent) return null;
      if (parent === live) {
        const root = [...stage.twin.children].find(el => keyOf(el) === keyOf(node) && !stage.leavers.has(el));
        return path.reduceRight((el, index) => el?.children[index], root);
      }
      path.push([...parent.children].indexOf(node));
      node = parent;
    }
    return null;
  }

  function mirrorMarks(lane, hovered = [...lane.live.querySelectorAll(':hover')].at(-1)) {
    const { live, stage } = lane;
    counts.domWrites++;
    for (const element of stage.marked) {
      for (const mark of motionMarks) element.removeAttribute(attrFor(mark));
    }
    stage.marked.clear();
    const set = (node, mark) => {
      const copy = twinNode(stage, live, node);
      if (!copy) return;
      copy.setAttribute(attrFor(mark), '');
      stage.marked.add(copy);
    };
    for (let el = hovered; el && el !== live && live.contains(el); el = el.parentElement) set(el, 'hover');
    const active = document.activeElement;
    if (document.hasFocus() && live.contains(active)) {
      set(active, 'focus');
      if (active.matches(':focus-visible')) set(active, 'focus-visible');
      for (let el = active; el && el !== live; el = el.parentElement) set(el, 'focus-within');
    }
    for (const { live, copy } of stage.context) copy.toggleAttribute('data-keyboard-focus', live.hasAttribute('data-keyboard-focus'));
  }

  function openStage({ live, surface }, before, view, sheet, endOnly) {
    const host = document.createElement('div');
    host.dataset.motionStage = '';
    host.inert = true;
    host.setAttribute('aria-hidden', 'true');
    const root = host.attachShadow({ mode: 'closed' });

    const ancestors = [];
    for (let el = live.parentElement; el && el !== document.documentElement; el = el.parentElement) ancestors.unshift(el);
    const context = [];
    let parent = root;
    for (const el of ancestors) {
      const copy = el.cloneNode(false);
      parent.append(copy);
      context.push({ live: el, copy });
      parent = copy;
    }
    const twin = live.cloneNode(endOnly);
    if (!endOnly) twin.innerHTML = before.html ?? live.innerHTML;
    parent.append(twin);

    const stage = { host, context, twin, runs: new Set() };
    place(stage, view);
    sizeTwin(twin, before, view);
    surface.after(host);
    // WebKit can measure an unstyled shadow tree if the sheet was adopted before attachment.
    root.adoptedStyleSheets = [sheet];
    return stage;
  }

  function openLane(lane, before, view, sheet, endOnly) {
    const { live } = lane;
    const listeners = new AbortController();
    const options = { signal: listeners.signal };
    const stage = lane.stage = Object.assign(openStage(lane, before, view, sheet, endOnly), {
      listeners, frozen: new Map(), leavers: new Map(), marked: new Set(),
      outgoing: new Map(), travel: null, arrival: null, sliding: false, scroll: [0, 0],
    });
    live.addEventListener('mouseover', event => mirrorMarks(lane, event.target), options);
    live.addEventListener('mouseout', event => mirrorMarks(lane, event.relatedTarget), options);
    for (const name of ['focusin', 'focusout']) live.addEventListener(name, () => mirrorMarks(lane), options);
    window.addEventListener('blur', () => mirrorMarks(lane), options);
    live.addEventListener('scroll', () => scrollWithLive(lane), options);
    live.addEventListener('animationstart', event => {
      if (event.animationName !== 'waiting-pulse') return;
      const copy = twinNode(stage, live, event.target);
      if (!copy) return;
      counts.domWrites++;
      copy.classList.remove('waiting-pulse');
      layout(() => copy.offsetWidth);
      copy.classList.add('waiting-pulse');
    }, options);
    live.addEventListener('animationend', event => {
      if (event.animationName !== 'waiting-pulse') return;
      const copy = twinNode(stage, live, event.target);
      if (copy) {
        counts.domWrites++;
        copy.classList.remove('waiting-pulse');
      }
    }, options);
  }

  function scrollTwin(stage, scroll) {
    for (const [i, side] of ['scrollLeft', 'scrollTop'].entries()) {
      if (stage.scroll[i] === scroll[i]) continue;
      counts.domWrites++;
      stage.twin[side] = scroll[i];
    }
    stage.scroll = scroll;
  }

  function scrollWithLive({ live, stage }) {
    scrollTwin(stage, scrollOf(live));
  }

  function closeLane(lane) {
    const stage = lane.stage;
    if (!stage) return;
    stage.listeners.abort();
    counts.domWrites++;
    stage.host.remove();
    for (const run of stage.runs) run.cancel();
    lane.stage = null;
  }

  function play(stage, el, frames, duration, easing = 'linear') {
    counts.domWrites++;
    const run = el.animate(frames, { duration, easing, fill: 'both' });
    run.startTime = document.timeline.currentTime;
    stage.runs.add(run);
    return run;
  }

  function remaining(run) {
    if (run.playState === 'finished' || run.playState === 'idle' || !run.effect.target.isConnected) return 0;
    return Math.max(0, run.effect.getComputedTiming().endTime - (run.currentTime ?? 0));
  }

  function unmark(el) {
    for (const node of [el, ...el.querySelectorAll(markSelector)]) {
      for (const mark of motionMarks) node.removeAttribute(attrFor(mark));
    }
  }

  function clearList(stage) {
    counts.domWrites++;
    const ongoing = new Set(stage.outgoing.values());
    if (stage.arrival) ongoing.add(stage.arrival);
    for (const run of stage.runs) {
      if (ongoing.has(run) || run.playState === 'paused') continue;
      run.cancel();
      stage.runs.delete(run);
    }
    for (const [el, style] of stage.frozen) {
      if (style === null) el.removeAttribute('style');
      else el.setAttribute('style', style);
      el.removeAttribute('data-m-clip');
      el.removeAttribute('data-m-fixed');
    }
    stage.frozen.clear();
    stage.leavers.clear();
    stage.travel?.remove();
    stage.travel = null;
    stage.twin.removeAttribute('data-m-travel');
  }

  function measure(el, axis) {
    const rect = rectOf(el), css = styleOf(el);
    const dimension = axis === 'x' ? 'width' : 'height';
    const parts = [...el.children].map(child => styleOf(child).position === 'absolute' ? null : rectOf(child)[dimension]);
    const edges = axis === 'x' ? horizontalEdges.map(edge => parseFloat(css[edge])) : [];
    return { rect, parts, opacity: Number(css.opacity), edges, marginRight: css.marginRight };
  }

  function freeze(stage, el, { parts, edges }, axis, clip) {
    counts.domWrites++;
    stage.frozen.set(el, el.getAttribute('style'));
    if (clip) el.setAttribute('data-m-clip', '');
    if (axis === 'x') {
      el.style.flex = 'none';
      el.style.minWidth = '0px';
      el.style.maxWidth = 'none';
      el.style.width = 'var(--motion-width)';
      // A border-box cannot shrink below its borders and padding.
      const edgeWidth = edges.reduce((total, width) => total + width, 0);
      for (const [i, edge] of horizontalEdges.entries()) {
        const width = edges[i];
        el.style[edge] = width === 0 ? '0px' : `min(${px(width)}, calc(var(--motion-width) * ${width / edgeWidth}))`;
      }
      el.setAttribute('data-m-fixed', '');
    }
    for (const [i, child] of [...el.children].entries()) {
      if (parts[i] == null) continue;
      stage.frozen.set(child, child.getAttribute('style'));
      if (axis === 'x') {
        child.style.flex = 'none';
        child.style.width = px(parts[i]);
      } else child.style.height = px(parts[i]);
    }
  }

  function sizing(box, axis) {
    const height = px(box.rect.height);
    if (axis === 'y') return { height };
    const width = px(box.rect.width);
    return { '--motion-width': width, height, marginRight: box.marginRight };
  }

  function closed(box, axis, gap) {
    if (axis === 'y') return { height: '0px' };
    return {
      '--motion-width': '0px', height: px(box.rect.height),
      marginRight: px(-gap),
    };
  }

  function sizeAndFade(from, to, start, end, fadeAt, easing = 'linear') {
    return [
      { ...from, offset: 0, easing: TIMINGS.move },
      { '--motion-opacity': start, offset: 0, easing },
      { '--motion-opacity': end, offset: fadeAt },
      { ...to, '--motion-opacity': end, offset: 1 },
    ];
  }

  function leave(stage, el, from, axis, gap, duration, anchor) {
    unmark(el);
    freeze(stage, el, from, axis, true);
    stage.twin.insertBefore(el, anchor);
    const start = sizing(from, axis);
    const end = closed(from, axis, gap);
    // Cancel the outgoing flex gap so only the tile's width occupies the slot.
    if (axis === 'x') start.marginRight = end.marginRight;
    const frames = sizeAndFade(start, end, from.opacity, 0, TIMINGS.clearBy, TIMINGS.leave);
    stage.leavers.set(el, play(stage, el, frames, duration));
  }

  function relative(rect, view) {
    return { x: rect.left - view.rect.left + view.scroll[0], y: rect.top - view.rect.top + view.scroll[1],
      width: rect.width, height: rect.height };
  }

  function markBox(el, view, kind, rect) {
    const box = relative(rect, view);
    if (kind === 'mark') {
      const css = styleOf(el, '::before');
      const left = parseFloat(css.left), right = parseFloat(css.right);
      box.x += left;
      box.width = Math.max(0, box.width - left - right);
      box.height = parseFloat(css.height);
    }
    return box;
  }

  function travel(stage, kind, from, to) {
    counts.domWrites++;
    const mark = document.createElement('i');
    mark.className = 'm-travel ' + kind;
    stage.twin.dataset.mTravel = kind;
    if (kind === 'highlight') stage.twin.prepend(mark);
    else stage.twin.append(mark);
    stage.travel = mark;
    play(stage, mark, [from, to].map(box => ({
      left: px(box.x), top: px(box.y), width: px(box.width), height: px(box.height),
    })), TIMINGS.size, TIMINGS.move);
  }

  function prepareMove(lane, before, after, view, plan, patch, popping, opened) {
    const { stage, live, spec } = lane;
    const { twin } = stage;
    const { axis } = spec;
    const beforeItems = new Map(before.items.map(item => [item.key, item]));
    const afterItems = new Map(after.items.map(item => [item.key, item]));
    const oldView = { rect: rectOf(twin), scroll: scrollOf(twin) };
    const shots = [];
    for (const el of twin.children) {
      const key = keyOf(el), run = stage.leavers.get(el), time = run ? remaining(run) : TIMINGS.size;
      if ((!key && !run) || beforeItems.get(key)?.hidden || time <= 0) continue;
      const copy = plan.movers.has(key) ? el.cloneNode(true) : null;
      if (copy) copy.removeAttribute('data-key');
      shots.push({ key, el, box: measure(el, axis), time, copy });
    }
    const from = new Map(shots.filter(shot => shot.key).map(shot => [shot.key, shot]));
    const targets = new Map([...live.children].filter(el => {
      const item = afterItems.get(keyOf(el));
      return item && !item.hidden;
    }).map(el => [keyOf(el), { el, box: measure(el, axis) }]));
    const gap = axis === 'x' ? parseFloat(styleOf(live).columnGap) || 0 : 0;
    const chosen = item => spec.travel === 'mark' ? item.selected : item.current;
    const target = targets.get(plan.travel?.to ?? (stage.travel && after.items.find(chosen)?.key));
    const origin = plan.travel && from.get(plan.travel.from);
    const startMark = stage.travel && target ? relative(rectOf(stage.travel), oldView)
      : origin && covers(oldView.rect, origin.box.rect) && markBox(origin.el, oldView, spec.travel, origin.box.rect);
    const endMark = target && covers(view.rect, target.box.rect) && markBox(target.el, view, spec.travel, target.box.rect);
    const pops = popping(lane, targets, plan.pops, view);

    return () => {
      const stale = [...stage.leavers.keys()].filter(el => !keyOf(el) || !shots.some(shot => shot.el === el));
      const leavers = new Set(stage.leavers.keys());
      clearList(stage);
      for (const el of stale) el.remove();
      patch(twin, live.cloneNode(true));
      if (!opened) place(stage, view);
      sizeTwin(twin, after, view);
      const nodes = new Map([...twin.children].map(el => [keyOf(el), el]));
      const size = axis === 'x' ? ['width', 'height'] : ['height'];
      const moves = [];
      for (const [key, { box: to }] of targets) {
        const el = nodes.get(key);
        const { kind, from: replaced } = plan.items.get(key);
        if (kind === 'instant') continue;
        const start = from.get(replaced ?? key)?.box;
        const enter = kind === 'enter' || !start;
        const delta = enter || size.some(side => Math.abs(start.rect[side] - to.rect[side]) > 0.1);
        moves.push({ el, to, start, enter, delta });
      }
      const exits = shot => shot.copy || plan.items.get(shot.key)?.kind === 'leave' || leavers.has(shot.el) && !nodes.has(shot.key);
      if (shots.some(exits) || moves.some(move => move.delta || move.start.opacity < 1)) {
        for (const { el, to, start, enter, delta } of moves) {
          if (delta || axis === 'x') {
            freeze(stage, el, to, axis, delta || start.opacity < 1);
            if (axis === 'x' && !delta) el.style.setProperty('--motion-width', px(to.rect.width));
          }
          const opacity = enter ? 0 : start.opacity;
          const end = sizing(to, axis);
          const initial = enter ? closed(to, axis, gap) : sizing(start, axis);
          if (opacity < 1) play(stage, el, sizeAndFade(initial, end, opacity, 1, TIMINGS.opaqueBy), TIMINGS.size);
          else if (delta) play(stage, el, [initial, end], TIMINGS.size, TIMINGS.move);
        }
        const replacements = new Map([...plan.items].filter(([, item]) => item.kind === 'morph')
          .map(([key, item]) => [item.from, nodes.get(key)]));
        let anchor = null;
        for (const shot of shots.reverse()) {
          const { key, el, box, time, copy } = shot;
          const node = nodes.get(key) ?? replacements.get(key);
          if (exits(shot)) {
            leave(stage, copy ?? el, box, axis, gap, time, anchor);
            anchor = copy ?? el;
          } else if (node && plan.items.get(key)?.kind !== 'instant') anchor = node;
        }
      }
      if (startMark && endMark) travel(stage, spec.travel, startMark, endMark);
      pops(nodes);
      if (spec.reorder !== 'slide') return;
      const oldOrder = shots.filter(shot => targets.has(shot.key)).map(shot => shot.key);
      const newOrder = [...targets.keys()].filter(key => from.has(key));
      const slide = stage.sliding || oldOrder.some((key, index) => key !== newOrder[index]);
      stage.sliding = false;
      if (!slide) return;
      return () => {
        const landing = rectOf(twin);
        const offsets = moves.filter(move => !move.enter).map(({ el, start }) =>
          [el, start.rect.left - oldView.rect.left - (rectOf(el).left - landing.left)]);
        for (const [el, dx] of offsets) {
          if (Math.abs(dx) <= 0.1) continue;
          play(stage, el, [{ left: px(dx) }, { left: '0px' }], TIMINGS.size, TIMINGS.move);
          stage.sliding = true;
        }
      };
    };
  }

  function prepareSwap(lane, before, after, view, direction, opened, endOnly) {
    const { stage, live, spec } = lane;
    const old = stage.twin;
    const outgoing = spec.swap === 'slide' && before.visible;
    const style = outgoing && !opened ? styleOf(old) : null;
    const opacity = style?.opacity ?? 1, left = style?.left ?? '0px';
    return () => {
      if (!endOnly) {
        counts.domWrites++;
        const twin = live.cloneNode(true);
        if (outgoing) {
          stage.arrival?.cancel();
          for (const run of stage.runs) {
            if (run.effect.target !== old && old.contains(run.effect.target) && remaining(run)) run.pause();
          }
          unmark(old);
          const frames = [{ '--motion-opacity': opacity, left },
            { '--motion-opacity': 0, left: px(-direction * TIMINGS.slideOut) }];
          stage.outgoing.set(old, play(stage, old, frames, TIMINGS.out, TIMINGS.leave));
          old.after(twin);
        } else old.replaceWith(twin);
        stage.twin = twin;
        stage.scroll = [0, 0];
        stage.frozen.clear();
        stage.leavers.clear();
        stage.marked.clear();
        stage.travel = null;
        if (!opened) place(stage, view);
        sizeTwin(twin, after, view);
      }
      const side = spec.swap === 'slide' ? 'left' : 'top';
      const offset = spec.swap === 'slide' ? direction * TIMINGS.slideIn : TIMINGS.rise;
      const frames = [
        { [side]: px(offset), offset: 0, easing: TIMINGS.move },
        { '--motion-opacity': 0, offset: 0 },
        ...(spec.swap === 'slide' ? [{ '--motion-opacity': 0, offset: TIMINGS.hiddenFor }] : []),
        { [side]: '0px', '--motion-opacity': 1, offset: 1 },
      ];
      stage.arrival = play(stage, stage.twin, frames, TIMINGS.swap);
    };
  }

  function panelFacts(layout, visible) {
    if (!layout) return null;
    const [left, , width, height] = layout.column.rect ?? [0, 0, 0, 0];
    return {
      placement: layout.fullscreen ? 'unavailable' : layout.column.placement,
      rest: layout.column.rest,
      visible: visible && height > 0,
      box: { left, right: left + width, width, height },
      edge: null,
    };
  }

  function panelEdge({ sweep, edge: [from, to] }) {
    return from + (to - from) * (sweep.effect.getComputedTiming().progress ?? 0);
  }

  function panelIcons(rows) {
    const icons = new Map();
    for (const row of rows.children) {
      const icon = row.querySelector('.column-page > :is(.mk, .column-ellipsis)');
      if (icon) icons.set(keyOf(row), icon);
    }
    return icons;
  }

  function iconPositions(icons) {
    return new Map([...icons].map(([key, icon]) => [key, rectOf(icon).left]));
  }

  const center = box => [box.x + box.width / 2, box.y + box.height / 2];

  function visibleIcon(el, clip) {
    if (!el?.isConnected) return null;
    const rect = rectOf(el);
    if (!rect.width || !rect.height) return null;
    const [x, y] = center(rect);
    if (x < clip.left || x >= clip.right || y < clip.top || y >= clip.bottom) return null;
    return rect;
  }

  function flightPath([x, y], [endX, endY]) {
    const dx = endX - x, dy = endY - y;
    const bend = Math.min(0.18, 30 / (Math.hypot(dx, dy) || 1));
    return `path("M ${x} ${y} Q ${x + dx / 2 - dy * bend} ${y + dy / 2 + dx * bend} ${endX} ${endY}")`;
  }

  function flightLayer({ sheet, reduced, modal, viewport, schedule }) {
    const active = new Set();
    const rings = new Map();
    let layer = null;

    function positioned(target, clip) {
      const [width, height] = viewport();
      if (!target?.isConnected || !clip?.isConnected) return null;
      const rect = visibleIcon(target, rectOf(clip));
      const [x, y] = rect ? center(rect) : [-1, -1];
      return x >= 0 && x < width && y >= 0 && y < height ? [x, y] : null;
    }

    function playFlight(flight, from, to, duration) {
      counts.domWrites++;
      flight.to = to;
      flight.carrier.style.offsetPath = flightPath(from, to);
      const lead = Math.min(duration, Math.max(0, flight.leadsUntil - performance.now()));
      const frames = [{ offsetDistance: '0%', easing: lead ? 'linear' : TIMINGS.move }];
      if (lead && lead < duration) {
        const distance = Math.hypot(to[0] - from[0], to[1] - from[1]);
        const fraction = Math.min(1, TIMINGS.flyLeadPixels / distance);
        frames.push({ offsetDistance: fraction * 100 + '%', offset: lead / duration, easing: TIMINGS.flightEase });
      }
      frames.push({ offsetDistance: '100%' });
      flight.run = flight.carrier.animate(frames, { duration, fill: 'both' });
    }

    function remove(flight) {
      counts.domWrites++;
      active.delete(flight);
      flight.carrier.remove();
      flight.run.cancel();
      if (!active.size) {
        layer.listeners.abort();
        layer.host.remove();
        layer = null;
      }
    }

    function retarget() {
      for (const flight of active) {
        const to = positioned(flight.target(), flight.clip);
        if (!to) {
          remove(flight);
          continue;
        }
        const duration = remaining(flight.run);
        if (!duration || to.every((value, i) => value === flight.to[i])) continue;
        const from = center(rectOf(flight.carrier));
        flight.run.cancel();
        playFlight(flight, from, to, duration);
      }
    }

    function start({ from, page, icon, target, clip, land, fallback }) {
      if (!canFly({ reduced: reduced.matches, modal: modal(), from, viewport: viewport(), inFlight: active.size })
        || !icon) {
        fallback?.();
        return;
      }
      const to = positioned(target(), clip);
      if (!to) {
        fallback?.();
        return;
      }

      counts.domWrites++;
      if (!layer) {
        const host = document.createElement('div');
        host.dataset.motionFlights = '';
        host.inert = true;
        host.setAttribute('aria-hidden', 'true');
        host.className = document.documentElement.className;
        Object.assign(host.style, { inset: '0', zIndex: '2147483647' });
        const root = host.attachShadow({ mode: 'closed' });
        document.body.append(host);
        root.adoptedStyleSheets = [sheet];
        const listeners = new AbortController();
        window.addEventListener('scroll', retarget, { capture: true, signal: listeners.signal });
        layer = { host, root, listeners };
      }
      const carrier = document.createElement('i');
      carrier.className = 'm-flight';
      carrier.append(icon.cloneNode(true));
      layer.root.append(carrier);
      const flight = { carrier, from, page, target, clip, land, fallback, leadsUntil: performance.now() + TIMINGS.flyLead };
      active.add(flight);
      playFlight(flight, from, to, TIMINGS.fly);
      schedule(TIMINGS.fly);
    }

    function ring(el) {
      counts.domWrites++;
      rings.get(el)?.cancel();
      const effect = el.animate([
        { boxShadow: '0 0 0 1px var(--green)' },
        { boxShadow: '0 0 0 5px transparent' },
      ], { duration: TIMINGS.ring, easing: TIMINGS.move });
      rings.set(el, effect);
    }

    function settle() {
      let latest = 0;
      for (const flight of active) {
        const end = remaining(flight.run);
        latest = Math.max(latest, end);
        if (end) continue;
        const target = flight.target();
        remove(flight);
        if (positioned(target, flight.clip)) flight.land?.(target);
      }
      for (const [el, effect] of rings) {
        const end = remaining(effect);
        latest = Math.max(latest, end);
        if (!end) { effect.cancel(); rings.delete(el); }
      }
      return latest;
    }

    function finish() {
      for (const flight of active) {
        remove(flight);
        flight.fallback?.();
      }
      for (const effect of rings.values()) effect.cancel();
      rings.clear();
    }

    return {
      start, ring, retarget, settle, finish,
      sample: () => Array.from(active, ({ from, to, page, carrier }) =>
        ({ from, to, page, at: center(carrier.getBoundingClientRect()) })),
    };
  }

  function prepareFlights(jobs, rowLane, cause) {
    const job = jobs.find(({ lane }) => lane.spec.name === 'strip');
    if (!job || cause.tree || job.plan.policy !== 'move') return [];
    const { before, after, plan, lane } = job;
    const { twin, leavers } = lane.stage;
    const origins = new Map(), icons = new Map();
    const candidates = new Set(before.items.filter(({ key, role, page }) => page &&
      (plan.movers.has(key) || plan.items.get(key)?.kind === 'leave'
        && (role === 'current' || role === 'later' && before.dots.has(page)))).map(item => item.key));
    if (!candidates.size) return [];
    const clip = rectOf(lane.stage.host);
    for (const el of twin.children) {
      const key = keyOf(el);
      if (!candidates.has(key) || leavers.has(el)) continue;
      const icon = el.querySelector('.fav');
      const box = visibleIcon(icon, clip);
      if (!box || !covers(rectOf(el), box)) continue;
      origins.set(key, box);
      icons.set(box, icon.cloneNode(true));
    }
    const rows = rowLane && facts(rowLane);
    return planFlights({ strip: { before, after, plan, origins }, rows }, cause)
      .map(flight => ({ ...flight, icon: icons.get(flight.from) }));
  }

  function mount({ reduced, dragging, modal, viewport, patch: patchInto }) {
    const lanes = new Map();
    const livePops = new Map();
    const waits = new Set();
    const sheet = styles();
    let panelLane = null;
    let transaction = null;
    let timer = null, settlesAt = Infinity;
    const flights = flightLayer({ sheet, reduced, modal, viewport, schedule: scheduleSettle });

    function scheduleSettle(delay) {
      const at = performance.now() + delay;
      if (at >= settlesAt) return;
      clearTimeout(timer);
      settlesAt = at;
      timer = setTimeout(settle, Math.ceil(delay));
    }

    function laneNamed(name) {
      return [...lanes.values()].find(lane => lane.spec.name === name);
    }

    function playFlights(plans) {
      for (const { page, from, to, icon, land } of plans) {
        const lane = laneNamed(to.lane);
        const target = () => {
          const el = [...lane.live.children].find(child => {
            const item = lane.spec.item(child);
            return item && item.page === page && item.key === to.key;
          });
          return el?.querySelector('.fav');
        };
        flights.start({ from: center(from), page, icon, target, clip: lane.live,
          land: land === 'ring' ? flights.ring : null });
      }
    }

    function fly({ from, page, icon, target, land }) {
      const clip = laneNamed('strip').live;
      flights.start({ from, page, icon, target, clip, land, fallback: land });
    }

    function patch(twin, fresh) {
      counts.domWrites++;
      patchInto(twin, fresh);
    }

    function ringTransitions(root, selector) {
      if (!selector) return [];
      return layout(() => root.getAnimations({ subtree: true })).filter(run => run.transitionProperty
        && run.effect.target.matches(selector));
    }

    function settle() {
      const scheduled = timer !== null;
      clearTimeout(timer);
      timer = null;
      settlesAt = Infinity;
      let latest = flights.settle();
      for (const lane of lanes.values()) {
        const { stage, live, spec } = lane;
        if (stage) {
          for (const [el, run] of stage.outgoing) {
            if (remaining(run)) continue;
            counts.domWrites++;
            el.remove();
            stage.outgoing.delete(el);
          }
          const runs = [...stage.runs].filter(run => run.playState !== 'paused');
          const end = Math.max(0, ...[...runs, ...ringTransitions(stage.twin, spec.transitions)].map(remaining));
          if (!end) closeLane(lane);
          latest = Math.max(latest, end);
        }
        if (stage || scheduled) latest = Math.max(latest, ...ringTransitions(live, spec.transitions).map(remaining));
      }
      for (const [el, run] of livePops) {
        const end = remaining(run);
        if (!end) { run.cancel(); livePops.delete(el); }
        latest = Math.max(latest, end);
      }
      if (latest) scheduleSettle(latest);
    }

    function finish() {
      clearTimeout(timer);
      timer = null;
      finishPanel();
      settlesAt = Infinity;
      flights.finish();
      for (const lane of lanes.values()) {
        closeLane(lane);
        for (const run of ringTransitions(lane.live, lane.spec.transitions)) run.cancel();
      }
      for (const run of livePops.values()) run.cancel();
      livePops.clear();
    }

    let width = window.innerWidth;
    window.addEventListener('resize', () => {
      if (width === window.innerWidth) { flights.retarget(); return; }
      width = window.innerWidth;
      finish();
    });
    reduced.addEventListener('change', () => {
      finish();
      if (reduced.matches) {
        for (const fire of [...waits]) fire();
        return;
      }
      for (const lane of lanes.values()) lane.last = facts(lane);
    });

    function later(name, fn) {
      if (reduced.matches) {
        fn();
        return () => {};
      }
      const fire = () => { cancel(); fn(); };
      const timeout = setTimeout(fire, TIMINGS[name]);
      const cancel = () => { clearTimeout(timeout); waits.delete(fire); };
      waits.add(fire);
      return cancel;
    }

    function finishPanel() {
      const motion = panelLane?.motion;
      if (!motion) return;
      if (motion.cover) {
        counts.domWrites++;
        motion.cover.host.remove();
      }
      for (const run of motion.runs) run.cancel();
      panelLane.motion = null;
    }

    function panel(live, rows) {
      const lane = panelLane = { live, rows, layout: null, motion: null };
      return (layout, mutate) => {
        const previous = lane.layout;
        lane.layout = layout;
        if (!transaction || !layout || layout === previous) return mutate();
        const before = panelFacts(previous, !live.hidden);
        const after = panelFacts(layout, true);
        const resizing = previous?.window.some((value, i) => value !== layout.window[i]);
        if (before?.placement === after.placement && before.rest === after.rest && !resizing) return mutate();
        if (lane.motion && before) before.edge = panelEdge(lane.motion);
        const plan = planPanel(before, after, { reduced: reduced.matches, dragging: dragging(), resizing });
        const source = lane.motion?.rows ?? rows;
        const from = plan.kind === 'fold' || plan.icons ? iconPositions(panelIcons(source)) : null;
        const fold = plan.kind === 'fold' ? {
          view: viewOf({ live, surface: live }), attrs: attrsOf(live), html: live.innerHTML, scroll: scrollOf(rows),
        } : null;
        transaction.panel = { plan, after, from, fold };
        return mutate();
      };
    }

    function playPanel({ plan, after, from, fold }) {
      const { live, rows } = panelLane;
      const ends = from && iconPositions(panelIcons(rows));
      const cover = fold && openStage({ live, surface: live }, fold, fold.view, sheet, false);
      const target = cover?.twin ?? live;
      const paintedRows = fold ? target.querySelector('#' + rows.id) : rows;
      if (fold) {
        counts.domWrites++;
        Object.assign(target.style, { left: '0px', top: '0px' });
        target.removeAttribute('data-keyboard-focus');
        [paintedRows.scrollLeft, paintedRows.scrollTop] = fold.scroll;
      }

      const duration = fold ? TIMINGS.fold : TIMINGS.size;
      const easing = fold ? TIMINGS.leave : TIMINGS.move;
      const right = fold ? fold.view.rect.right : after.box.right;
      const motion = { cover, rows: paintedRows, runs: cover?.runs ?? new Set(), icons: new Map(), edge: plan.edge,
        html: fold ? rows.innerHTML : null, sweep: null };
      const animate = (element, frames) => {
        counts.domWrites++;
        const run = element.animate(frames, { duration, easing, fill: 'both' });
        motion.runs.add(run);
        return run;
      };
      const clip = edge => ({ clipPath: `inset(0 ${px(right - edge)} 0 0)` });
      // Let WebKit start the sweep and icon shifts on their first render.
      motion.sweep = animate(cover?.host ?? live, plan.edge.map(clip));
      if (from) {
        const icons = panelIcons(paintedRows);
        const positions = fold ? iconPositions(icons) : ends;
        for (const [key, icon] of icons) {
          const start = from.get(key), end = ends.get(key), left = positions.get(key);
          if (start === undefined || end === undefined || start === left && end === left) continue;
          const offset = x => ({ position: 'relative', left: px(x - left) });
          motion.icons.set(key, animate(icon, [offset(start), offset(end)]));
        }
      }
      panelLane.motion = motion;
      motion.sweep.onfinish = () => {
        if (panelLane.motion === motion) finishPanel();
      };
    }

    function commitPanel(tx) {
      if (!panelLane) return;
      const { live, rows, motion } = panelLane;
      if (tx.panel || live.hidden) {
        finishPanel();
        if (tx.panel && tx.panel.plan.kind !== 'still' && !live.hidden) {
          closeLane(lanes.get(rows));
          playPanel(tx.panel);
        }
        return;
      }
      if (!motion || !tx.touched.has(lanes.get(rows))) return;
      if (motion.cover) {
        const html = rows.innerHTML;
        if (motion.html !== html) {
          patch(motion.rows, rows.cloneNode(true));
          motion.html = html;
        }
      }
      const icons = panelIcons(motion.rows);
      for (const [key, run] of motion.icons) {
        const icon = icons.get(key);
        if (icon && run.effect.target !== icon) {
          counts.domWrites++;
          run.effect.target = icon;
        }
      }
    }

    function popping(lane, targets, pages, view) {
      const gains = new Set(pages);
      const dots = [];
      if (gains.size || livePops.size) {
        for (const [key, { el, box }] of targets) {
          const item = lane.spec.item(el);
          const selector = '.pending-dot:not(.column-fold-dot)';
          const dot = el.querySelector(selector);
          if (!dot || !covers(view.rect, box.rect) || !layout(() => dot.getClientRects().length)) continue;
          const gain = gains.has(item.page);
          const run = livePops.get(dot);
          if (gain || run) dots.push({ key, selector, dot, gain, run });
        }
      }
      return nodes => {
        for (const { key, selector, dot, gain, run: prior } of dots) {
          let run = prior;
          if (gain) {
            counts.domWrites++;
            run = dot.animate([{ transform: 'scale(0)' }, { transform: 'scale(1)' }],
              { duration: TIMINGS.pop, easing: TIMINGS.move, fill: 'backwards' });
            livePops.set(dot, run);
          }
          const copy = nodes.get(key)?.querySelector(selector);
          if (copy && remaining(run)) {
            play(lane.stage, copy, [{ '--motion-scale': 0 }, { '--motion-scale': 1 }], TIMINGS.pop, TIMINGS.move).currentTime = run.currentTime ?? 0;
          }
        }
      };
    }

    function commit(tx) {
      transaction = null;
      commitPanel(tx);
      const jobs = [], closing = [];
      let retarget = false;
      for (const [lane, before] of tx.before) {
        const { spec, last } = lane;
        if (!tx.touched.has(lane) && !last) continue;
        const after = facts(lane);
        const mode = policy({ reduced: reduced.matches, dragging: dragging(), first: !last,
          before, after, box: last?.box, spec, cause: tx.cause });
        const dots = last?.dots ?? before.dots;
        const updated = changed(before, after);
        if (spec.name === 'strip' || spec.name === 'rows') {
          retarget ||= updated || last?.box.w !== after.box.w || last?.box.h !== after.box.h;
        }
        if (tx.touched.has(lane) || updated) lane.last = after;
        if (mode === 'still' || panelLane?.motion && lane.live === panelLane.rows) {
          if (lane.stage) closing.push(lane);
          continue;
        }
        if (mode === 'swap' ? !before.items.length && !after.items.length
          : !updated && ![...after.dots].some(page => !dots.has(page))) continue;
        const leavers = new Set(lane.stage ? [...lane.stage.leavers].filter(([el, run]) => keyOf(el) && remaining(run) > 0)
          .map(([el]) => keyOf(el)) : []);
        const plan = planList(spec, { ...before, dots, leavers }, after, mode, tx.cause);
        if (!lane.stage && spec.geometryChanged && !plan.travel && !spec.geometryChanged(before, after)) continue;
        jobs.push({ lane, before, after, view: viewOf(lane), plan, opened: !lane.stage });
      }
      for (const lane of closing) closeLane(lane);
      for (const job of jobs) {
        const { lane, before, after, view, plan, opened } = job;
        job.endOnly = opened && plan.policy === 'swap' && (!before.visible || lane.spec.swap !== 'slide');
        if (opened) openLane(lane, job.endOnly ? after : before, view, sheet, job.endOnly);
      }
      const plans = prepareFlights(jobs, laneNamed('rows'), tx.cause);
      const plays = jobs.map(({ lane, before, after, view, plan, opened, endOnly }) => plan.policy === 'swap'
        ? prepareSwap(lane, before, after, view, plan.direction, opened, endOnly)
        : prepareMove(lane, before, after, view, plan, patch, popping, opened));
      const slides = plays.map(play => play());
      for (const slide of slides) slide?.();
      for (const { lane, view } of jobs) {
        scrollTwin(lane.stage, view.scroll);
        mirrorMarks(lane);
      }
      if (retarget) flights.retarget();
      playFlights(plans);
      if (jobs.length) scheduleSettle(TIMINGS.pop);
    }

    function frame(cause, fn) {
      if (reduced.matches) return fn();
      if (transaction) {
        if (cause.tree) transaction.cause = cause;
        return fn();
      }
      const tx = transaction = { cause, before: new Map(), touched: new Set() };
      for (const lane of lanes.values()) tx.before.set(lane, facts(lane));
      try { return fn(); }
      finally { commit(tx); }
    }

    function change(el, mutate) {
      const lane = lanes.get(el);
      if (!lane || reduced.matches) return mutate();
      if (!transaction) {
        const tx = transaction = { cause: noTree, before: new Map(), touched: new Set() };
        queueMicrotask(() => commit(tx));
      }
      const tx = transaction;
      if (!tx.touched.has(lane)) {
        const before = tx.before.get(lane) ?? facts(lane);
        before.html = el.innerHTML;
        tx.before.set(lane, before);
        tx.touched.add(lane);
      }
      return mutate();
    }

    return {
      lane(live, spec) { lanes.set(live, { live, surface: live.parentElement, spec, last: null, stage: null }); },
      change, frame, finish, later, panel, fly,
      busy(sample) {
        const active = [...lanes.values()].filter(lane => lane.stage);
        const strip = sample ? active.find(({ spec }) => spec.name === 'strip')?.stage : null;
        const flightSample = sample && flights.sample();
        return { busy: !!panelLane?.motion || active.length > 0 || timer !== null, ...(sample && {
          panelEdge: panelLane?.motion ? panelEdge(panelLane.motion) : null,
          flights: flightSample.length,
          flightSample,
          counts: { ...counts },
          stripLeavingWidths: strip ? [...strip.leavers.keys()].map(el => el.getBoundingClientRect().width) : [],
          sample: Object.fromEntries(active.map(({ spec, stage }) => {
            const { twin, host } = stage;
            const view = host.getBoundingClientRect();
            const items = [...twin.children].filter(el => keyOf(el) && !stage.leavers.has(el)).map(el => {
              const box = el.getBoundingClientRect();
              const clipped = spec.axis === 'y' && getComputedStyle(el).overflowY === 'hidden'
                && [...el.children].some(child => child.getBoundingClientRect().height > box.height);
              const visibleWidth = covers(view, box) ? Math.min(view.right, box.right) - Math.max(view.left, box.left) : 0;
              return { key: keyOf(el), x: box.x, y: box.y, w: box.width, h: box.height, visibleWidth, clipped };
            });
            return [spec.name, items];
          })),
        }) };
      },
    };
  }

  return { mount };
})();
