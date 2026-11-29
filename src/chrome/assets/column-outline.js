'use strict';

const CanopyColumnOutline = {
  outline(tree, budget, { branches = new Set(), earlier = false, away = new Set() } = {}) {
    const nodes = tree.nodes;
    const index = new Map(nodes.map((node, i) => [node.id, i]));
    const recent = new Set(nodes.filter(node => node.shownRank !== null)
      .sort((a, b) => b.shownRank - a.shownRank).slice(0, 5).map(node => node.id));

    const hasDot = node => node.face.state === 'queued' || node.face.state === 'kept';
    const protectedPage = node => recent.has(node.id) || node.face.playing || branches.has(node.id)
      || (node.putAway?.length > 0 && away.has(node.id));
    const info = nodes.map((node, i) => ({
      parent: -1, depth: 0, through: [], elbow: null, end: i + 1,
      newest: node.shownRank === null ? -1 : i,
      dotted: hasDot(node),
      protected: protectedPage(node),
      insideOpen: branches.has(node.id),
      awayRows: node.putAway?.length ? (away.has(node.id) ? node.putAway.length : 1) : 0,
    }));
    for (const [i, node] of nodes.entries()) {
      const row = info[i];
      const fork = node.children.length > 1;
      const through = row.elbow === 'mid' ? [...row.through, row.depth] : row.through;
      for (const [position, id] of node.children.entries()) {
        const child = info[index.get(id)];
        child.parent = i;
        child.depth = row.depth + Number(fork);
        child.through = through;
        child.elbow = fork ? position === node.children.length - 1 ? 'last' : 'mid' : null;
        child.insideOpen ||= row.insideOpen;
      }
    }

    const path = [];
    for (let i = index.get(tree.here) ?? -1; i >= 0; i = info[i].parent) path.push(i);
    path.reverse();
    const onPath = new Set(path);
    const rank = (i) => i < 0 ? -1 : nodes[i].shownRank;
    for (let i = nodes.length - 1; i > 0; i--) {
      const row = info[i], parent = info[row.parent];
      parent.end = Math.max(parent.end, row.end);
      if (rank(row.newest) > rank(parent.newest)) parent.newest = row.newest;
      parent.dotted ||= row.dotted;
      parent.protected ||= row.protected;
    }

    let count = nodes.length + info.reduce((sum, row) => sum + row.awayRows, 0);
    const folds = new Map();
    const next = Array.from({ length: nodes.length + 1 }, (_, i) => i);
    // A later fold can contain an earlier one. Count only rows still visible.
    function visibleFrom(i) {
      let root = i;
      while (next[root] !== root) root = next[root];
      while (next[i] !== root) {
        const step = next[i];
        next[i] = root;
        i = step;
      }
      return root;
    }
    if (count > budget) {
      const candidates = info.map((_, i) => i).filter(i =>
        i !== 0 && !onPath.has(i) && info[i].end > i + 1 && !info[i].protected && !info[i].insideOpen);
      candidates.sort((a, b) => rank(info[a].newest) - rank(info[b].newest) || a - b);
      for (const i of candidates) {
        if (count <= budget) break;
        if (visibleFrom(i) !== i) continue;
        const row = info[i];
        count -= row.awayRows;
        for (let child = visibleFrom(i + 1); child < row.end; child = next[child]) {
          next[child] = visibleFrom(child + 1);
          count -= 1 + (folds.has(child) ? 0 : info[child].awayRows);
        }
        folds.set(i, {
          kind: 'branch', page: nodes[row.newest < 0 ? i : row.newest].id,
          count: row.end - i - 1, dotted: row.dotted,
        });
      }
    }

    if (count > budget && !earlier) {
      const covered = [];
      let total = 0, rowsCovered = 0, dotted = false;
      for (const i of path.slice(1, -4)) {
        const branches = nodes[i].children.map(id => index.get(id)).filter(child => !onPath.has(child));
        if (protectedPage(nodes[i]) || info[i].insideOpen || branches.some(child => info[child].protected)) continue;
        covered.push(i);
        rowsCovered += 1 + info[i].awayRows;
        total++;
        dotted ||= hasDot(nodes[i]);
        for (const child of branches) {
          const branch = info[child];
          total += branch.end - child;
          dotted ||= branch.dotted;
          for (let j = child; j < branch.end; j = visibleFrom(j + 1)) {
            covered.push(j);
            rowsCovered += 1 + (folds.has(j) ? 0 : info[j].awayRows);
          }
        }
        if (covered.length > 1 && rowsCovered - 1 >= count - budget) break;
      }
      if (covered.length > 1) {
        const first = covered.shift();
        for (const i of covered) next[i] = visibleFrom(i + 1);
        folds.set(first, { kind: 'earlier', count: total, dotted });
      }
    }

    const rows = [];
    const groups = [];
    function finishGroups(nextIndex) {
      while (groups.length && info[groups.at(-1)].end <= nextIndex) {
        const parent = groups.pop();
        const node = nodes[parent];
        const { depth, through, elbow } = info[parent];
        const geometry = { depth: depth + 1, through: elbow === 'mid' ? [...through, depth] : through };
        if (away.has(node.id)) {
          for (const head of node.putAway) {
            rows.push({ ...geometry, id: head.id, kind: 'putAway', page: head.id, count: head.descendants });
          }
        } else {
          const count = node.putAway.reduce((sum, head) => sum + head.descendants + 1, 0);
          rows.push({ ...geometry, id: `away:${node.id}`, kind: 'away', page: node.id, count });
        }
      }
    }
    for (let i = 0; i < nodes.length; i = visibleFrom(i + 1)) {
      finishGroups(i);
      if (info[i].awayRows && !folds.has(i)) groups.push(i);
      const id = nodes[i].id;
      const { depth, elbow, through, parent } = info[i];
      const geometry = { id, depth, elbow, through, chain: parent >= 0 && !elbow, onPath: onPath.has(i) };
      if (folds.has(i)) {
        rows.push({ ...geometry, ...folds.get(i) });
      } else {
        rows.push({ ...geometry, kind: 'page', page: id, current: id === tree.here });
      }
    }
    finishGroups(nodes.length);
    return rows;
  },
};
