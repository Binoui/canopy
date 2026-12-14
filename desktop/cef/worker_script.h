#pragma once

constexpr char workerScript[] = R"js((() => {
    if (!(self instanceof ServiceWorkerGlobalScope) || !isSecureContext) return;
    // CEF pauses a new worker before self.registration is available.
    const prototype = ServiceWorkerRegistration.prototype;
    const installed = Symbol.for('canopy.workerNotifications');
    if (prototype[installed]) return;
    const pending = new Map();
    self.addEventListener('message', message => {
        if (!message.isTrusted || message.origin !== self.origin) return;
        if (message.data?.canopy === 'showNotification' && message.source?.frameType === 'top-level') {
            const [port] = message.ports;
            if (!port) return;
            message.stopImmediatePropagation();
            const {title, options} = message.data;
            message.waitUntil(show(self.registration, title, options, message.source).then(
                () => port.postMessage(''), error => port.postMessage(error.name)));
            return;
        }
        if (message.data?.canopy !== 'notification') return;
        const {id, type} = message.data;
        const request = pending.get(id);
        if (!request || request.client !== message.source?.id) return;
        message.stopImmediatePropagation();
        clearTimeout(request.timer);
        if (type === 'show') {
            request.timer = undefined;
            request.resolve();
            return;
        }
        pending.delete(id);
        if (type !== 'click' && type !== 'close') {
            request.reject(new DOMException('Notification denied', 'NotAllowedError'));
            return;
        }
        if (request.timer !== undefined) {
            request.reject(new DOMException('Notification closed before display', 'AbortError'));
            return;
        }
        const event = new ExtendableEvent('notification' + type);
        event.notification = request.notification;
        event.action = '';
        event.waitUntil = message.waitUntil.bind(message);
        self.dispatchEvent(event);
    }, true);

    prototype.showNotification = function (title, options) {
        return show(this, title, options);
    };
    async function show(registration, title, options, caller) {
        const notification = {
            title: String(title).slice(0, 512),
            body: String(options?.body ?? '').slice(0, 4096),
            tag: String(options?.tag ?? '').slice(0, 256),
            data: structuredClone(options?.data ?? null)
        };
        const windows = await self.clients.matchAll({type: 'window', includeUncontrolled: true});
        const pages = windows.filter(window => window.frameType === 'top-level');
        const client = caller ?? pages.find(page => page.url.startsWith(registration.scope)) ?? pages[0];
        if (!client) throw new DOMException('No open document', 'InvalidStateError');
        for (const [id, request] of pending) {
            if (pages.some(page => page.id === request.client)) continue;
            clearTimeout(request.timer);
            request.reject(new DOMException('Document closed', 'AbortError'));
            pending.delete(id);
        }
        if (pending.size >= 64) throw new DOMException('Too many notifications', 'QuotaExceededError');
        const id = crypto.randomUUID();
        const {port1, port2} = new MessageChannel();
        notification.close = () => port1.postMessage('close');
        client.postMessage({canopy: 'notify', id, title: notification.title,
            body: notification.body, tag: notification.tag}, [port2]);
        return new Promise((resolve, reject) => {
            const timer = setTimeout(() => {
                pending.delete(id);
                notification.close();
                reject(new DOMException('Notification unavailable', 'AbortError'));
            }, 10000);
            pending.set(id, {client: client.id, notification, resolve, reject, timer});
        });
    };
    prototype[installed] = true;
})())js";
