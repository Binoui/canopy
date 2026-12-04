'use strict';

const CanopyMotion = (() => {
  const { TIMINGS, policy, planList, tabGeometryChanged, hostRules } = CanopyMotionPlan;
  const noTree = { tree: null };
  const px = n => n + 'px';
  const keyOf = el => el.dataset.key || el.dataset.id;
  const motionMarks = ['hover', 'focus-visible', 'focus-within', 'focus'];
  const attrFor = mark => 'data-m-' + mark;
  const markSelector = motionMarks.map(mark => '[' + attrFor(mark) + ']').join(',');
  const horizontalEdges = ['marginRight', 'borderLeftWidth', 'borderRightWidth', 'paddingLeft', 'paddingRight'];

  function styles() {
    const sheet = new CSSStyleSheet();
    const sources = [...document.styleSheets];
    const liveMotion = sources.find(source => source.href?.endsWith('/motion.css'));
    liveMotion.cssRules[0].style.setProperty('--motion-pop', TIMINGS.pop + 'ms');
    const css = sources.flatMap(source => [...source.cssRules].map(rule => rule.cssText)).join('\n');
    sheet.replaceSync(hostRules(css) + `
      :host { position: fixed; inset: 0; pointer-events: none; overflow: clip; }
      * { pointer-events: none !important; }
      .m-context {
        position: absolute !important; display: block !important;
        margin: 0 !important; padding: 0 !important; border: 0 !important;
        background: none !important; box-shadow: none !important; overflow: visible !important;
        min-width: 0 !important; min-height: 0 !important; max-width: none !important; max-height: none !important;
        transform: none !important; z-index: auto !important;
      }
      .m-twin { position: absolute !important; margin: 0 !important; flex: none !important; }
      [data-m-clip] { overflow: clip; }
      .m-twin .strip-tab { transition: border-color ${TIMINGS.size}ms ${TIMINGS.move}, box-shadow ${TIMINGS.size}ms ${TIMINGS.move}; }
      .column-row .column-cross::after { display: none; }
      .m-travel { position: absolute; top: 0; left: 0; }
      [data-m-travel="mark"] .tab[aria-selected="true"]::before { visibility: hidden; }
      [data-m-travel="highlight"] .column-row:has([aria-current="page"]) { background: transparent; }
      [data-m-travel="highlight"] .column-row[data-m-hover]:has([aria-current="page"]) { background: var(--hover); }
      [data-m-travel="highlight"] .column-row:has([aria-current="page"])::before { visibility: hidden; }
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

  function read(lane, before) {
    const { live, spec, stage } = lane;
    const rect = live.getBoundingClientRect();
    const box = spec.governing?.getBoundingClientRect() ?? rect;
    const items = [...live.children].map(el => {
      const item = spec.item(el);
      if (item?.current || item?.selected) item.shown = covers(rect, el.getBoundingClientRect());
      return item;
    }).filter(Boolean);
    return {
      box: { w: box.width, h: box.height },
      visible: rect.height > 0 && getComputedStyle(live).visibility === 'visible',
      items, rect, attrs: attrsOf(live), dots: spec.dots?.() ?? new Set(),
      leavers: new Set(stage ? [...stage.leavers].filter(([el, run]) => keyOf(el) && remaining(run) > 0)
        .map(([el]) => keyOf(el)) : []),
      ...(before ? { html: live.innerHTML, scroll: [live.scrollLeft, live.scrollTop] } : {}),
    };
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

  function position(el, rect, outer) {
    Object.assign(el.style, {
      left: px(rect.left - outer.left), top: px(rect.top - outer.top),
      width: px(rect.width), height: px(rect.height),
    });
  }

  function place(stage, facts) {
    stage.host.className = document.documentElement.className;
    let outer = { left: 0, top: 0 };
    for (const { live, copy } of stage.context) {
      copyAttrs(copy, attrsOf(live).filter(([attr]) => attr !== 'inert'));
      copy.classList.add('m-context');
      const rect = live.getBoundingClientRect();
      position(copy, rect, outer);
      outer = rect;
    }
    copyAttrs(stage.twin, facts.attrs);
    stage.twin.classList.add('m-twin');
    position(stage.twin, facts.rect, outer);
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

  function openLane(lane, before, sheet) {
    const { live } = lane;
    const host = document.createElement('div');
    host.dataset.motionStage = '';
    host.inert = true;
    host.setAttribute('aria-hidden', 'true');
    const root = host.attachShadow({ mode: 'closed' });

    let surface = null;
    const ancestors = [];
    for (let el = live.parentElement; el; el = el.parentElement) {
      ancestors.unshift(el);
      if (el === document.body) break;
      if (!surface && getComputedStyle(el).position !== 'static') surface = el;
    }
    const context = [];
    let parent = root;
    for (const el of ancestors) {
      const copy = el.cloneNode(false);
      parent.append(copy);
      context.push({ live: el, copy });
      parent = copy;
    }
    const twin = live.cloneNode(false);
    twin.innerHTML = before.html;
    parent.append(twin);
    surface ??= live;
    host.style.zIndex = getComputedStyle(surface).zIndex;
    surface.after(host);
    // WebKit can measure an unstyled shadow tree if the sheet was adopted before attachment.
    root.adoptedStyleSheets = [sheet];

    const listeners = new AbortController();
    const options = { signal: listeners.signal };
    const stage = {
      host, context, twin, listeners,
      mask: live.animate({ opacity: [0, 0] }, { duration: TIMINGS.size, iterations: Infinity, fill: 'both' }),
      runs: new Set(), frozen: new Map(), leavers: new Map(), marked: new Set(),
      outgoing: new Map(), travel: null, arrival: [],
    };
    lane.stage = stage;
    place(stage, before);
    [twin.scrollLeft, twin.scrollTop] = before.scroll;
    live.addEventListener('mouseover', event => mirrorMarks(lane, event.target), options);
    live.addEventListener('mouseout', event => mirrorMarks(lane, event.relatedTarget), options);
    for (const name of ['focusin', 'focusout']) live.addEventListener(name, () => mirrorMarks(lane), options);
    window.addEventListener('blur', () => mirrorMarks(lane), options);
    live.addEventListener('scroll', () => scrollWithLive(lane), options);
    live.addEventListener('animationstart', event => {
      if (event.animationName !== 'waiting-pulse') return;
      const copy = twinNode(stage, live, event.target);
      if (!copy) return;
      copy.classList.remove('waiting-pulse');
      void copy.offsetWidth;
      copy.classList.add('waiting-pulse');
    }, options);
    live.addEventListener('animationend', event => {
      if (event.animationName === 'waiting-pulse') twinNode(stage, live, event.target)?.classList.remove('waiting-pulse');
    }, options);
    mirrorMarks(lane);
    return stage;
  }

  function scrollWithLive({ live, stage }) {
    stage.twin.scrollLeft = live.scrollLeft;
    stage.twin.scrollTop = live.scrollTop;
  }

  function closeLane(lane) {
    const stage = lane.stage;
    if (!stage) return;
    stage.listeners.abort();
    for (const run of stage.runs) run.cancel();
    stage.mask.cancel();
    stage.host.remove();
    lane.stage = null;
  }

  function play(stage, el, frames, duration, easing = 'linear') {
    const run = el.animate(frames, { duration, easing, fill: 'both' });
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
    const ongoing = new Set([...stage.outgoing.values(), ...stage.arrival]);
    for (const run of stage.runs) {
      if (ongoing.has(run) || run.playState === 'paused') continue;
      run.cancel();
      stage.runs.delete(run);
    }
    for (const [el, style] of stage.frozen) {
      if (style === null) el.removeAttribute('style');
      else el.setAttribute('style', style);
      el.removeAttribute('data-m-clip');
    }
    stage.frozen.clear();
    stage.leavers.clear();
    stage.travel?.remove();
    stage.travel = null;
    stage.twin.removeAttribute('data-m-travel');
  }

  function measure(el, axis) {
    const rect = el.getBoundingClientRect(), css = getComputedStyle(el);
    const dimension = axis === 'x' ? 'width' : 'height';
    const parts = [...el.children].map(child => getComputedStyle(child).position === 'absolute' ? null : child.getBoundingClientRect()[dimension]);
    return { rect, parts, opacity: Number(css.opacity), edges: Object.fromEntries(horizontalEdges.map(edge => [edge, css[edge]])) };
  }

  function freeze(stage, el, parts, axis, clip) {
    stage.frozen.set(el, el.getAttribute('style'));
    if (clip) el.setAttribute('data-m-clip', '');
    if (axis === 'x') {
      el.style.flex = 'none';
      if (el.classList.contains('strip-tab')) el.style.justifyContent = el.dataset.role === 'previous' ? 'flex-end' : 'flex-start';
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
    return { width, minWidth: width, maxWidth: width, height, ...box.edges };
  }

  function closed(box, axis, gap) {
    if (axis === 'y') return { height: '0px' };
    return {
      width: '0px', minWidth: '0px', maxWidth: '0px', height: px(box.rect.height),
      marginRight: px(-gap), borderLeftWidth: '0px', borderRightWidth: '0px', paddingLeft: '0px', paddingRight: '0px',
    };
  }

  function leave(stage, el, from, axis, gap, duration, anchor) {
    unmark(el);
    freeze(stage, el, from.parts, axis, true);
    stage.twin.insertBefore(el, anchor);
    const run = play(stage, el, [sizing(from, axis), closed(from, axis, gap)], duration, TIMINGS.move);
    stage.leavers.set(el, run);
    play(stage, el, [{ opacity: from.opacity }, { opacity: 0, offset: TIMINGS.clearBy }, { opacity: 0 }], duration);
  }

  function relative(rect, container) {
    const base = container.getBoundingClientRect();
    return { x: rect.left - base.left + container.scrollLeft, y: rect.top - base.top + container.scrollTop,
      width: rect.width, height: rect.height };
  }

  function markBox(el, container, kind) {
    const box = relative(el.getBoundingClientRect(), container);
    if (kind === 'mark') {
      const css = getComputedStyle(el, '::before');
      const left = parseFloat(css.left), right = parseFloat(css.right);
      box.x += left;
      box.width = Math.max(0, box.width - left - right);
      box.height = parseFloat(css.height);
    }
    return box;
  }

  function travel(stage, kind, from, to) {
    const mark = document.createElement('i');
    mark.className = 'm-travel ' + kind;
    stage.twin.dataset.mTravel = kind;
    if (kind === 'highlight') stage.twin.prepend(mark);
    else stage.twin.append(mark);
    stage.travel = mark;
    play(stage, mark, [from, to].map(box => ({
      transform: `translate(${px(box.x)}, ${px(box.y)})`, width: px(box.width), height: px(box.height),
    })), TIMINGS.size, TIMINGS.move);
  }

  function moveList(lane, before, after, plan, patch, popping) {
    const { stage, live, spec } = lane;
    const { twin } = stage;
    const { axis } = spec;
    const oldByKey = new Map([...twin.children].filter(el => keyOf(el)).map(el => [keyOf(el), el]));
    const beforeItems = new Map(before.items.map(item => [item.key, item]));
    const afterItems = new Map(after.items.map(item => [item.key, item]));
    const chosen = item => spec.travel === 'mark' ? item.selected : item.current;
    const target = plan.travel?.to ?? (stage.travel && after.items.find(item => chosen(item) && item.shown)?.key);
    const origin = plan.travel && oldByKey.get(plan.travel.from);
    const startMark = stage.travel && target ? relative(stage.travel.getBoundingClientRect(), twin)
      : origin && markBox(origin, twin, spec.travel);
    const shots = [];
    for (const el of twin.children) {
      const key = keyOf(el), run = stage.leavers.get(el), time = run ? remaining(run) : TIMINGS.size;
      if ((!key && !run) || beforeItems.get(key)?.hidden || time <= 0) continue;
      const copy = plan.movers.has(key) ? el.cloneNode(true) : null;
      if (copy) copy.removeAttribute('data-key');
      shots.push({ key, el, box: measure(el, axis), run, time, copy });
    }
    const from = new Map(shots.filter(shot => shot.key).map(shot => [shot.key, shot.box]));
    const stale = [...stage.leavers.keys()].filter(el => !keyOf(el) || !shots.some(shot => shot.el === el));
    clearList(stage);
    for (const el of stale) el.remove();
    patch(twin, live.cloneNode(true));
    place(stage, after);
    const nodes = new Map([...twin.children].map(el => [keyOf(el), el]));
    const visible = [...nodes].filter(([key]) => afterItems.has(key) && !afterItems.get(key).hidden);
    const measures = new Map(visible.map(([key, el]) => [key, measure(el, axis)]));
    const gap = axis === 'x' ? parseFloat(getComputedStyle(twin).columnGap) || 0 : 0;
    scrollWithLive(lane);
    const endMark = target && nodes.has(target) && markBox(nodes.get(target), twin, spec.travel);
    const size = axis === 'x' ? ['width', 'height'] : ['height'];
    const moves = [];
    for (const [key, el] of visible) {
      const { kind, from: replaced } = plan.items.get(key);
      if (kind === 'instant') continue;
      const to = measures.get(key), start = from.get(replaced ?? key);
      const enter = kind === 'enter' || !start;
      const delta = enter || size.some(side => Math.abs(start.rect[side] - to.rect[side]) > 0.1);
      moves.push({ el, to, start, enter, delta });
    }
    const exits = shot => shot.copy || plan.items.get(shot.key)?.kind === 'leave' || shot.run && !nodes.has(shot.key);
    if (shots.some(exits) || moves.some(move => move.delta || move.start.opacity < 1)) {
      for (const { el, to, start, enter, delta } of moves) {
        if (delta || axis === 'x') {
          freeze(stage, el, to.parts, axis, delta);
          if (axis === 'x') Object.assign(el.style, sizing(to, axis));
        }
        if (delta) play(stage, el, [enter ? closed(to, axis, gap) : sizing(start, axis), sizing(to, axis)], TIMINGS.size, TIMINGS.move);
        const opacity = enter ? 0 : start.opacity;
        if (opacity < 1) play(stage, el, [{ opacity }, { opacity: 1, offset: TIMINGS.opaqueBy }, { opacity: 1 }], TIMINGS.size);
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
    scrollWithLive(lane);
    if (spec.reorder === 'slide') {
      const landing = twin.getBoundingClientRect();
      for (const { el, start, enter } of moves) {
        if (enter) continue;
        const left = start.rect.left - before.rect.left;
        const dx = left - (el.getBoundingClientRect().left - landing.left);
        if (Math.abs(dx) > 0.1) play(stage, el, [{ transform: `translateX(${px(dx)})` }, { transform: 'none' }], TIMINGS.size, TIMINGS.move);
      }
    }
    if (startMark && endMark) travel(stage, spec.travel, startMark, endMark);
    popping(lane, nodes, plan.pops);
    mirrorMarks(lane);
  }

  function swapList(lane, before, after, direction, patch) {
    const { stage, live, spec } = lane;
    const old = stage.twin;
    const twin = live.cloneNode(false);
    if (spec.swap === 'slide' && before.visible) {
      const { opacity, transform } = getComputedStyle(old);
      for (const run of stage.arrival) run.cancel();
      for (const run of stage.runs) {
        if (run.effect.target !== old && old.contains(run.effect.target) && remaining(run)) run.pause();
      }
      unmark(old);
      const run = play(stage, old, [{ opacity, transform },
        { opacity: 0, transform: `translateX(${px(-direction * TIMINGS.slideOut)})` }], TIMINGS.out, TIMINGS.leave);
      stage.outgoing.set(old, run);
      old.after(twin);
    } else old.replaceWith(twin);
    stage.twin = twin;
    stage.frozen.clear();
    stage.leavers.clear();
    stage.marked.clear();
    stage.travel = null;
    patch(twin, live.cloneNode(true));
    place(stage, after);
    scrollWithLive(lane);
    const distance = spec.swap === 'slide' ? `translateX(${px(direction * TIMINGS.slideIn)})` : `translateY(${px(TIMINGS.rise)})`;
    const opacity = spec.swap === 'slide' ? [{ opacity: 0 }, { opacity: 0, offset: TIMINGS.hiddenFor }, { opacity: 1 }]
      : [{ opacity: 0 }, { opacity: 1 }];
    stage.arrival = [
      play(stage, twin, [{ transform: distance }, { transform: 'none' }], TIMINGS.swap, TIMINGS.move),
      play(stage, twin, opacity, TIMINGS.swap),
    ];
    mirrorMarks(lane);
  }

  function mount({ reduced, dragging, patch }) {
    const lanes = new Map();
    const livePops = new Map();
    const sheet = styles();
    let transaction = null;
    let timer = null;

    function ringTransitions(root) {
      return root.getAnimations({ subtree: true }).filter(run => run.transitionProperty
        && run.effect.target.matches('.strip-keep, .strip-tab'));
    }

    function settle() {
      const scheduled = timer !== null;
      clearTimeout(timer);
      timer = null;
      let latest = 0;
      for (const lane of lanes.values()) {
        const { stage, live } = lane;
        if (stage) {
          for (const [el, run] of stage.outgoing) {
            if (remaining(run)) continue;
            el.remove();
            stage.outgoing.delete(el);
          }
          const runs = [...stage.runs].filter(run => run.playState !== 'paused');
          const end = Math.max(0, ...[...runs, ...ringTransitions(stage.twin)].map(remaining));
          if (!end) closeLane(lane);
          latest = Math.max(latest, end);
        }
        if (lane.spec.name === 'strip' && (stage || scheduled)) latest = Math.max(latest, ...ringTransitions(live).map(remaining));
      }
      for (const [el, run] of livePops) {
        const end = remaining(run);
        if (!end) { run.cancel(); livePops.delete(el); }
        latest = Math.max(latest, end);
      }
      if (latest) timer = setTimeout(settle, Math.ceil(latest));
    }

    function finish() {
      clearTimeout(timer);
      timer = null;
      for (const lane of lanes.values()) {
        closeLane(lane);
        if (lane.spec.name === 'strip') for (const run of ringTransitions(lane.live)) run.cancel();
      }
      for (const run of livePops.values()) run.cancel();
      livePops.clear();
    }

    let width = window.innerWidth;
    window.addEventListener('resize', () => {
      if (width === window.innerWidth) return;
      width = window.innerWidth;
      finish();
    });
    reduced.addEventListener('change', () => {
      finish();
      if (reduced.matches) return;
      for (const lane of lanes.values()) {
        const { box, dots } = read(lane, false);
        lane.last = { box, dots };
      }
    });

    function popping(lane, nodes, pages) {
      const gains = new Set(pages);
      if (!gains.size && !livePops.size) return;
      const frames = [{ transform: 'scale(0)' }, { transform: 'scale(1)' }];
      const viewport = lane.live.getBoundingClientRect();
      for (const el of lane.live.children) {
        const item = lane.spec.item(el);
        if (!item?.page || item.hidden) continue;
        const selector = '.pending-dot:not(.column-fold-dot)';
        const dot = el.querySelector(selector);
        if (!dot?.getClientRects().length || !covers(viewport, el.getBoundingClientRect())) continue;
        if (gains.has(item.page)) livePops.set(dot, dot.animate(frames, { duration: TIMINGS.pop, easing: TIMINGS.move, fill: 'backwards' }));
        const run = livePops.get(dot);
        const copy = nodes.get(item.key)?.querySelector(selector);
        if (copy && run && remaining(run)) {
          play(lane.stage, copy, frames, TIMINGS.pop, TIMINGS.move).currentTime = run.currentTime ?? 0;
        }
      }
    }

    function commit(tx) {
      transaction = null;
      for (const [lane, before] of tx.before) {
        if (!tx.touched.has(lane) && !lane.last) continue;
        const after = read(lane, false);
        const mode = policy({ reduced: reduced.matches, dragging: dragging(), first: !lane.last,
          before, after, box: lane.last?.box, spec: lane.spec, cause: tx.cause });
        const dots = lane.last?.dots ?? before.dots;
        const updated = changed(before, after);
        if (tx.touched.has(lane) || updated) lane.last = { box: after.box, dots: after.dots };
        if (mode === 'still') { closeLane(lane); continue; }
        if (mode !== 'swap' && !updated && ![...after.dots].some(page => !dots.has(page))) continue;
        const plan = planList(lane.spec, { ...before, dots }, after, mode, tx.cause);
        if (mode === 'swap' && !before.items.length && !after.items.length) continue;
        if (lane.spec.name === 'tabs' && !lane.stage && !plan.travel && !tabGeometryChanged(before, after)) continue;
        if (!lane.stage) openLane(lane, before, sheet);
        if (mode === 'swap') swapList(lane, before, after, plan.direction, patch);
        else moveList(lane, before, after, plan, patch, popping);
      }
      settle();
    }

    function frame(cause, fn) {
      if (reduced.matches) return fn();
      if (transaction) {
        if (cause.tree) transaction.cause = cause;
        return fn();
      }
      const tx = transaction = { cause, before: new Map(), touched: new Set() };
      for (const lane of lanes.values()) tx.before.set(lane, read(lane, true));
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
      tx.touched.add(lane);
      if (!tx.before.has(lane)) tx.before.set(lane, read(lane, true));
      return mutate();
    }

    return {
      lane(live, spec) { lanes.set(live, { live, spec, last: null, stage: null }); },
      change, frame, finish,
      busy(sample) {
        const active = [...lanes.values()].filter(lane => lane.stage);
        return { busy: active.length > 0 || timer !== null, ...(sample && {
          sample: Object.fromEntries(active.map(({ spec, stage }) => [spec.name,
            [...stage.twin.children].filter(el => keyOf(el) && !stage.leavers.has(el)).map(el => {
              const { x, y, width, height } = el.getBoundingClientRect();
              return { key: keyOf(el), x, y, w: width, h: height };
            })])),
        }) };
      },
    };
  }

  return { mount };
})();
