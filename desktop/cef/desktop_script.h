#pragma once

constexpr char desktopScript[] = R"js(((prompt, send) => {
    if (!isSecureContext || self !== top || self.origin !== location.origin ||
        !/^https?:$/.test(location.protocol)) return;
    const origin = self.origin;
    // A site can select a temporary textarea, copy it and blur it in one click.
    // Snapshot the selection during copy, then let page handlers cancel the default.
    let click;
    const phase = Object.getOwnPropertyDescriptor(Event.prototype, 'eventPhase').get;
    const eventPhase = Function.call.bind(phase);
    addEventListener('click', event => {
        if (event.isTrusted) click = new WeakRef(event);
    }, true);
    addEventListener('copy', event => {
        const trigger = click?.deref();
        if (!event.isTrusted || !trigger || !eventPhase(trigger)) return;
        click = undefined;
        if (document.activeElement?.type === 'password') return;
        const text = getSelection()?.toString();
        if (text) queueMicrotask(() => {
            if (!event.defaultPrevented) send(origin, 'copy', text);
        });
    }, true);
    // Chromium writes to the private compositor's clipboard. Forward plain text to the desktop,
    // and reject what the desktop would not receive so the page does not report a copy.
    const clipboard = navigator.clipboard;
    const activation = navigator.userActivation;
    const isActive = Function.call.bind(
        Object.getOwnPropertyDescriptor(UserActivation.prototype, 'isActive').get, activation);
    function forward(name, plain) {
        if (!clipboard?.[name]) return;
        const write = clipboard[name].bind(clipboard);
        clipboard[name] = async (...args) => {
            if (!isActive()) throw new DOMException('Copy needs a click or key press', 'NotAllowedError');
            await write(...args);
            const text = await plain(...args);
            if (text && send(origin, 'copy', text) === undefined)
                throw new DOMException('Text is too long to copy', 'NotAllowedError');
        };
    }
    forward('writeText', String);
    forward('write', async items => {
        const item = [...items].find(item => item.types.includes('text/plain'));
        return item && (await item.getType('text/plain')).text();
    });
    let pendingPrompt = Promise.resolve();
    function ask(site, kind) {
        pendingPrompt = pendingPrompt.then(() => prompt(site, kind));
        return pendingPrompt;
    }
    const notifications = new Map();
    const installNotifications = () => {
        const Native = self.Notification;
        if (!Native) return false;
        self.Notification = class Notification extends EventTarget {
            static get permission() { return Native.permission; }
            static async requestPermission(callback) {
                const allow = await ask(origin, 'notifications');
                const result = allow ? await Native.requestPermission() : 'denied';
                if (typeof callback === 'function') callback(result);
                return result;
            }
            constructor(title, options = {}) {
                super();
                this.title = String(title);
                this.body = String(options?.body ?? '');
                this.tag = String(options?.tag ?? '');
                this.data = options?.data ?? null;
                if (notifications.size >= 64) {
                    queueMicrotask(() => signal(this, 'error'));
                    return;
                }
                const id = send(origin, 'notify', this.title.slice(0, 512),
                    this.body.slice(0, 4096), this.tag.slice(0, 256));
                notifications.set(id, this);
                this.close = () => {
                    if (notifications.has(id)) send(origin, 'close', id);
                };
            }
        };
        const Notification = self.Notification;
        if (self.ServiceWorkerRegistration) {
            ServiceWorkerRegistration.prototype.showNotification = async function (title, options) {
                if (!this.active) throw new TypeError('No active worker');
                const {port1, port2} = new MessageChannel();
                this.active.postMessage({canopy: 'showNotification', title: String(title), options}, [port2]);
                return new Promise((resolve, reject) => {
                    const timer = setTimeout(() => {
                        port1.close();
                        reject(new DOMException('Worker unavailable', 'AbortError'));
                    }, 12000);
                    port1.onmessage = ({data}) => {
                        clearTimeout(timer);
                        port1.close();
                        if (data) reject(new DOMException('Notification unavailable', data));
                        else resolve();
                    };
                });
            };
        }
        navigator.serviceWorker?.addEventListener('message', event => {
            const [port] = event.ports;
            if (!event.isTrusted || event.origin !== origin || !(event.source instanceof ServiceWorker) ||
                event.data?.canopy !== 'notify' || !port) return;
            event.stopImmediatePropagation();
            const {id, title, body, tag} = event.data;
            const worker = event.source;
            const notification = new Notification(title, {body, tag});
            let clicked = false;
            port.onmessage = () => notification.close?.();
            for (const type of ['show', 'click', 'error', 'close']) {
                notification.addEventListener(type, () => {
                    if (!clicked) worker.postMessage({canopy: 'notification', id, type});
                    if (type === 'click') clicked = true;
                    if (type === 'error' || type === 'close') port.close();
                });
            }
        });
        return true;
    };
    if (!installNotifications()) {
        const observer = new MutationObserver(() => {
            observer.disconnect();
            installNotifications();
        });
        observer.observe(document, {childList:true});
    }
    function signal(notification, type) {
        const event = new Event(type);
        notification.dispatchEvent(event);
        notification['on' + type]?.(event);
    }
    const geo = navigator.geolocation;
    const calls = new Map();
    let next = 0, pending, session, precise;
    function clear(id) {
        const call = calls.get(id);
        if (!call) return;
        clearTimeout(call.timer);
        calls.delete(id);
        if (session && ![...calls.values()].some(call => call.ready)) {
            send(origin, 'clear', session);
            session = undefined;
        }
    }
    function fail(id, code) {
        const call = calls.get(id);
        clear(id);
        const message = ['','Location permission denied','Location unavailable','Location timed out'][code];
        if (typeof call?.error === 'function')
            queueMicrotask(() => call.error({code, message, PERMISSION_DENIED:1, POSITION_UNAVAILABLE:2, TIMEOUT:3}));
    }
    function locate(watch, success, error, options) {
        if (typeof success !== 'function') throw new TypeError('Expected a location callback');
        const id = ++next;
        const high = !!options?.enableHighAccuracy;
        const timeout = Number(options?.timeout ?? Infinity);
        calls.set(id, {watch, success, error});
        if (document.featurePolicy && !document.featurePolicy.allowsFeature('geolocation')) {
            fail(id, 1);
            return id;
        }
        pending ??= Promise.resolve().then(() => calls.size && ask(origin, 'geolocation'))
            .finally(() => { pending = undefined; });
        pending.then(allow => {
            const call = calls.get(id);
            if (!call) return;
            if (!allow) return fail(id, 1);
            call.ready = true;
            if (timeout <= 0) return fail(id, 3);
            if (timeout <= 2147483647) call.timer = setTimeout(() => fail(id, 3), timeout);
            if (!session || (high && !precise)) {
                if (session) send(origin, 'clear', session);
                session = send(origin, 'locate', high);
                precise = high;
            }
        });
        return id;
    }
    if (geo) {
        geo.getCurrentPosition = (ok, error, options) => { locate(false, ok, error, options); };
        geo.watchPosition = (ok, error, options) => locate(true, ok, error, options);
        geo.clearWatch = id => {
            const key = Number(id);
            if (calls.get(key)?.watch) clear(key);
        };
    }
    return (id, json) => {
        if (id === undefined) {
            session = undefined;
            for (const key of calls.keys()) fail(key, 1);
            const closed = [...notifications.values()];
            notifications.clear();
            for (const notification of closed) queueMicrotask(() => signal(notification, 'close'));
            return;
        }
        const value = JSON.parse(json);
        if (id === session) {
            for (const [key, call] of calls) {
                if (!call.ready) continue;
                if (typeof value === 'string') {
                    fail(key, value === 'denied' ? 1 : 2);
                    continue;
                }
                clearTimeout(call.timer);
                if (!call.watch) clear(key);
                queueMicrotask(() => {
                    if (!call.watch || calls.has(key)) call.success(value);
                });
            }
            return;
        }
        const notification = notifications.get(id);
        if (!notification) return;
        if (value !== 'show' && value !== 'click') notifications.delete(id);
        signal(notification, value === 'denied' ? 'error' : value);
    };
}))js";
