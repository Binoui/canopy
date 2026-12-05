'use strict';

const CanopyMotionPlan = (() => {
  /**
   * @typedef {object} ItemFacts
   * @property {string} key
   * @property {string|null} [role]
   * @property {string|null} [page]
   * @property {boolean} [hidden]
   * @property {boolean} [shown]
   * @property {boolean} [selected]
   * @property {boolean} [current]
   * @property {string} [width]
   * @property {boolean} [unfitted]
   * @property {string} signature
   */

  /**
   * @typedef {object} LaneFacts
   * @property {boolean} visible
   * @property {{w: number, h: number}} box
   * @property {ItemFacts[]} items
   * @property {Set<string>} dots
   * @property {Set<string>} leavers
   * @property {boolean} [placeholder]
   */

  /** @typedef {{tree: null|{direction: -1|0|1}}} Cause */
  /** @typedef {'still'|'swap'|'move'} Policy */
  /** @typedef {'stay'|'enter'|'leave'|'morph'|'return'|'instant'} ItemKind */

  /**
   * @typedef {'unavailable'|'hidden'|'hiddenOverlay'|'rail'|'railOverlay'|'docked'} Placement
   * @typedef {object} PanelFacts
   * @property {Placement} placement
   * @property {'hidden'|'rail'|'open'} rest
   * @property {boolean} visible
   * @property {{left: number, right: number, width: number, height: number}} box
   * @property {number|null} edge The right edge on screen during a sweep.
   *
   * @typedef {{kind: 'still'}
   *   | {kind: 'unfold', edge: [number, number], icons: boolean}
   *   | {kind: 'fold', edge: [number, number]}} PanelPlan
   */

  /**
   * @typedef {object} ListPlan
   * @property {Policy} policy
   * @property {Map<string, {kind: ItemKind, from?: string}>} items
   * @property {Set<string>} movers
   * @property {string[]} pops
   * @property {null|{from: string, to: string}} travel
   * @property {-1|0|1} [direction]
   */

  /** @typedef {{x: number, y: number, width: number, height: number}} Box */
  /**
   * @typedef {object} FlightPlan
   * @property {'drop'|'travel'} kind
   * @property {string} page
   * @property {Box} from
   * @property {{lane: 'strip'|'rows', key: string}} to
   * @property {'ring'|null} land
   */

  const out = 80;
  const TIMINGS = Object.freeze({
    size: 170, pop: 120, out, fly: 300, swap: 150, dwell: 90, fold: out + 50, ring: 460, flights: 6,
    move: 'cubic-bezier(.2,.8,.25,1)', leave: 'cubic-bezier(.4,0,1,1)',
    flightEase: 'cubic-bezier(.6,0,.3,1)', flyLead: 65, flyLeadPixels: 4,
    opaqueBy: 0.55, clearBy: 0.7, hiddenFor: 0.25, slideOut: 24, slideIn: 36, rise: 5,
  });

  /** @returns {Policy} */
  function policy({ reduced, dragging, first, before, after, box = before.box, spec, cause }) {
    if (reduced || dragging || first) return 'still';
    if (before.visible && after.visible && (box.w !== after.box.w || box.h !== after.box.h)) return 'still';
    if (cause.tree && spec.swap && after.visible) return 'swap';
    if (!before.visible || !after.visible) return 'still';
    if (spec.travel === 'mark') {
      // Until the new tab is fitted, the live row can paint past its flex box.
      const awaitingFit = facts => facts.items.some(item => item.selected && item.unfitted);
      if (before.placeholder && !after.placeholder || awaitingFit(before) || awaitingFit(after)) return 'still';
      if (!after.items.some(item => item.selected) && before.items.length === after.items.length
        && before.items.every((item, index) => item.key === after.items[index].key)) return 'still';
    }
    return 'move';
  }

  /**
   * @param {PanelFacts|null} before
   * @param {PanelFacts} after
   * @param {{reduced: boolean, dragging: boolean, resizing?: boolean}} env
   * @returns {PanelPlan}
   */
  function planPanel(before, after, { reduced, dragging, resizing }) {
    if (reduced || dragging || resizing || !before || !after.visible || before.rest !== after.rest) {
      return { kind: 'still' };
    }
    if (before.placement === 'hidden' && after.placement === 'hiddenOverlay') {
      return { kind: 'unfold', edge: [after.box.left, after.box.right], icons: false };
    }
    if (before.visible) {
      const edge = [before.edge ?? before.box.right, after.box.right];
      if (before.placement === 'rail' && after.placement === 'railOverlay') {
        return { kind: 'unfold', edge, icons: true };
      }
      if (before.placement === 'railOverlay' && after.placement === 'rail') {
        return { kind: 'fold', edge };
      }
    }
    return { kind: 'still' };
  }

  function treeChange(before, after, surface) {
    const from = before?.tabs.find(tab => tab.active)?.id;
    const to = after.tabs.findIndex(tab => tab.active);
    if (to < 0 || from === after.tabs[to].id) return null;
    const at = after.tabs.findIndex(tab => tab.id === from);
    return { direction: surface === 'start' || at < 0 ? 0 : Math.sign(to - at) };
  }

  function movers(stay) {
    // Maximize the number kept in order first, then prefer keeping unchanged roles.
    const weight = item => stay.length + Number(item.sameRole);
    const best = stay.map(item => ({ score: weight(item), from: -1 }));
    let end = -1;
    for (let i = 0; i < stay.length; i++) {
      for (let j = 0; j < i; j++) {
        const score = best[j].score + weight(stay[i]);
        if (stay[j].to < stay[i].to && score > best[i].score) best[i] = { score, from: j };
      }
      if (end < 0 || best[i].score > best[end].score) end = i;
    }
    const moving = new Set(stay.map(item => item.key));
    for (let i = end; i >= 0; i = best[i].from) moving.delete(stay[i].key);
    return moving;
  }

  function backGaps(items, stays) {
    const gaps = new Map();
    let previous = null;
    for (const item of items) {
      if (stays.has(item.key)) previous = item.key;
      else if (!item.hidden && item.role === 'previous') gaps.set(item.key, previous);
    }
    return gaps;
  }

  function tabGeometryChanged(before, after) {
    const was = before.items.filter(item => !item.hidden);
    const now = after.items.filter(item => !item.hidden);
    return was.length !== now.length || was.some((item, index) => {
      return item.key !== now[index].key || item.width !== now[index].width;
    });
  }

  /** @returns {ListPlan} */
  function planList(spec, before, after, policy, cause = { tree: null }) {
    const plan = { policy, items: new Map(), movers: new Set(), pops: [], travel: null };
    if (policy === 'still') return plan;
    if (policy === 'swap') return { ...plan, direction: cause.tree.direction };

    const was = new Map(before.items.map(item => [item.key, item]));
    const now = new Map(after.items.map((item, index) => [item.key, { item, index }]));
    const shared = before.items.filter(item => !item.hidden && now.has(item.key) && !now.get(item.key).item.hidden);
    if (spec.reorder === 'reappear') {
      plan.movers = movers(shared.map(({ key, role }) => ({ key, to: now.get(key).index, sameRole: role === now.get(key).item.role })));
    }
    const staying = new Set(shared.map(item => item.key).filter(key => !plan.movers.has(key)));
    const oldBack = backGaps(before.items, staying);
    const newBack = backGaps(after.items, staying);
    const morphed = new Set();
    for (const item of after.items) {
      const { key } = item;
      const old = was.get(key);
      const replacesPlaceholder = !old && item.selected && before.placeholder && !after.placeholder;
      if (item.hidden || old?.hidden || item.unfitted || old?.unfitted || replacesPlaceholder) {
        plan.items.set(key, { kind: 'instant' });
      } else if (staying.has(key)) plan.items.set(key, { kind: 'stay' });
      else if (before.leavers.has(key) && !old) plan.items.set(key, { kind: 'return' });
      else {
        const from = newBack.has(key) && [...oldBack].find(([k, gap]) => !now.has(k) && !morphed.has(k)
          && gap === newBack.get(key) && (key === 'history-back' || k === 'history-back'))?.[0];
        if (from) {
          plan.items.set(key, { kind: 'morph', from });
          morphed.add(from);
        } else plan.items.set(key, { kind: 'enter' });
      }
    }
    for (const { key, hidden } of before.items) {
      if (!hidden && !now.has(key) && !morphed.has(key)) plan.items.set(key, { kind: 'leave' });
    }
    if (!cause.tree) plan.pops = [...after.dots].filter(page => !before.dots.has(page));
    if (spec.travel) {
      const marked = item => spec.travel === 'mark' ? item.selected : item.current;
      const from = before.items.find(marked), to = after.items.find(marked);
      const shown = item => item && !item.hidden && item.shown !== false;
      if (shown(from) && shown(to) && from.key !== to.key) plan.travel = { from: from.key, to: to.key };
    }
    return plan;
  }

  /**
   * @param {{strip?: {before: LaneFacts, after: LaneFacts, plan: ListPlan, origins: Map<string, Box>},
   *          rows?: LaneFacts}} lists
   * @param {Cause} cause
   * @returns {FlightPlan[]}
   */
  function planFlights({ strip, rows }, cause) {
    if (cause.tree || strip?.plan.policy !== 'move') return [];
    const { before, after, plan, origins } = strip;
    const stayed = new Set(after.items.map(item => item.page));
    const visibleRows = new Map(rows?.visible ? rows.items
      .filter(item => item.page && !item.hidden && item.shown !== false)
      .map(item => [item.page, item]) : []);
    const current = after.items.find(item => item.role === 'current');
    const flights = [];
    for (const { key, role, page } of before.items) {
      const from = origins.get(key);
      if (!from || !page) continue;
      const row = visibleRows.get(page);
      const left = role === 'current' && current && current.page !== page;
      const undotted = role === 'later' && before.dots.has(page) && !rows?.dots.has(page);
      if (!stayed.has(page) && row && (left || undotted)) {
        flights.push({ kind: 'drop', page, from, to: { lane: 'rows', key: row.key }, land: 'ring' });
      } else if (plan.movers.has(key)) {
        flights.push({ kind: 'travel', page, from, to: { lane: 'strip', key }, land: null });
      }
    }
    return flights;
  }

  function canFly({ reduced, modal, from, viewport: [width, height], inFlight }) {
    return !reduced && !modal && !!from && from[0] >= 0 && from[1] >= 0
      && from[0] < width && from[1] < height && inFlight < TIMINGS.flights;
  }

  const literal = /\/\*[\s\S]*?\*\/|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'/g;
  const selectorToken = new RegExp(`${literal.source}|:root\\b|:(hover|focus-visible|focus-within|focus)(?![\\w-])`, 'g');
  const compoundToken = new RegExp(`${literal.source}|[()\\[\\]\\s,>+~{]`, 'g');

  function hostSelector(selector) {
    let result = '', start = 0;
    for (const match of selector.matchAll(selectorToken)) {
      if (match.index < start || !match[0].startsWith(':')) continue;
      result += selector.slice(start, match.index);
      start = match.index + match[0].length;
      if (match[1]) {
        result += `:is(${match[0]}, [data-m-${match[1]}])`;
        continue;
      }
      compoundToken.lastIndex = start;
      let depth = 0, token;
      while ((token = compoundToken.exec(selector))) {
        if (token[0] === '(' || token[0] === '[') depth++;
        else if (token[0] === ')' || token[0] === ']') {
          if (depth === 0) break;
          depth--;
        } else if (depth === 0 && token[0].length === 1) break;
      }
      const end = token?.index ?? selector.length;
      let tail = selector.slice(start, end);
      tail = tail.replace(selectorToken, (value, mark) => mark ? `:is(${value}, [data-m-${mark}])` : value);
      result += tail ? `:host(${tail})` : ':host';
      start = end;
    }
    return result + selector.slice(start);
  }

  function hostRules(cssText) {
    // CSSOM text has balanced rule blocks. Only rewrite the prelude of style rules.
    const tokens = new RegExp(`${literal.source}|[{}]`, 'g');
    const groups = [true];
    let result = '', start = 0;
    for (const { 0: token, index } of cssText.matchAll(tokens)) {
      if (token === '{') {
        const prelude = cssText.slice(start, index);
        const atRule = prelude.replace(literal, '').trimStart().startsWith('@');
        result += (groups.at(-1) && !atRule ? hostSelector(prelude) : prelude) + token;
        groups.push(atRule && /^\s*@(media|supports|layer|container)\b/.test(prelude));
      } else if (token === '}') {
        result += cssText.slice(start, index + 1);
        groups.pop();
      } else continue;
      start = index + 1;
    }
    return result + cssText.slice(start);
  }

  return { TIMINGS, policy, planPanel, planList, movers, treeChange, tabGeometryChanged, hostRules, planFlights, canFly };
})();
