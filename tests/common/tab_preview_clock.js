(() => {
    const log = [];
    const watches = [];
    const rect = { x: 10, y: 42, left: 10, bottom: 42, width: 300, height: 100 };
    const element = id => ({
        dataset: { id }, style: {}, hidden: false, isConnected: true,
        getBoundingClientRect: () => rect,
        setAttribute() {}, removeAttribute() {}, getAttribute: () => 'Tree, 1 page',
        querySelectorAll: () => [], querySelector: () => null,
        contains(other) { return other === this; },
        addEventListener() {},
    });
    const a = element('a'), b = element('b'), card = element(), tabRow = element(), head = element(), body = element();
    card.closest = () => null;
    a.closest = () => a;
    b.closest = () => b;
    tabRow.contains = target => target === a || target === b;
    const outside = { closest: () => null };
    card.querySelector = selector => selector.endsWith('head') ? head : body;
    card.hidden = true;
    card.offsetWidth = 300;
    head.offsetHeight = 48;
    const handlers = {};
    globalThis.document = { addEventListener: (event, handler) => { handlers[event] = handler; } };
    globalThis.getComputedStyle = () => ({ getPropertyValue: () => '28px' });

    let elapsed = 0, nextTimer = 0;
    const timers = new Map();
    const clock = {
        setTimeout(fn, delay) {
            const key = ++nextTimer;
            timers.set(key, { fn, when: elapsed + delay });
            return key;
        },
        clearTimeout(key) { timers.delete(key); },
        advance(ms) {
            const end = elapsed + ms;
            for (const [key, timer] of timers) {
                if (timer.when > end) continue;
                elapsed = timer.when;
                timers.delete(key);
                timer.fn();
            }
            elapsed = end;
        },
    };
    const host = {
        esc: text => text, fav: () => '', shortcut: () => '',
        rowView: { forTree: () => ({ siblingNames: () => new Map(), renderPreview: () => '' }) },
        layout: () => ({ id: '1', window: [0, 0, 640, 480] }),
        eligible: () => true, patchChildren() {}, syncLayer() {}, dismissStrip() {},
        watch(ticket, tree) { watches.push([ticket, tree]); },
    };
    const preview = CanopyTabPreview.mount(tabRow, card, {}, host, clock);
    let x = 0;
    const point = (target, screenX = ++x) => handlers.pointermove({ target, screenX, screenY: 0 });
    const expect = (condition, step) => { if (!condition) throw new Error(step); log.push(step); };
    const data = tree => ({
        title: tree, waiting: 0,
        column: { tree, here: tree, nodes: [{ id: tree, shownRank: 0, children: [], face: { state: 'read' } }] },
    });

    point(a);
    clock.advance(299);
    if (watches.length) throw new Error('opened before dwell');
    clock.advance(1);
    expect(watches[0].join('/') === '1/a', 'dwell');

    preview.receive({ ticket: '1', tree: 'a', frameRevision: '1', card: data('a') });
    const first = preview.reconcile().geometry;
    preview.boundsApplied('0', first.serial);
    if (Object.hasOwn(card.dataset, 'ready')) throw new Error('accepted stale layout');
    preview.boundsApplied(first.layout, first.serial);
    expect(Object.hasOwn(card.dataset, 'ready'), 'confirmed');

    point(b);
    preview.receive({ ticket: '1', tree: 'a', frameRevision: '2', card: data('a') });
    preview.receive({ ticket: '2', tree: 'b', frameRevision: '1', card: data('b') });
    const second = preview.reconcile().geometry;
    preview.boundsApplied(first.layout, first.serial);
    if (Object.hasOwn(card.dataset, 'ready')) throw new Error('accepted stale geometry');
    preview.boundsApplied(second.layout, second.serial);
    expect(watches.at(-1).join('/') === '2/b' && card.dataset.tree === 'b', 'retarget');

    point(outside);
    clock.advance(199);
    if (card.hidden) throw new Error('closed before grace');
    point(card);
    clock.advance(1);
    expect(!card.hidden, 'grace');
    point(outside);
    clock.advance(200);
    expect(card.hidden && watches.at(-1)[0] === '2' && watches.at(-1)[1] === null, 'clear');
    const drop = { target: a, screenX: x + 1, screenY: 0 };
    handlers.dragover(drop);
    handlers.pointermove(drop);
    clock.advance(300);
    if (watches.at(-1)[1] !== null) throw new Error('stationary pointer reopened after drag');
    point(a, x + 2);
    clock.advance(300);
    expect(watches.at(-1).join('/') === '3/a', 'motion after drag');
    return log;
})()
