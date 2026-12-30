((start, cancel) => {
    if (!isSecureContext || self !== top || self.origin !== location.origin ||
        !/^https?:$/.test(location.protocol) || !navigator.credentials || !self.PublicKeyCredential) return;

    const container = navigator.credentials;
    const active = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(navigator.userActivation), 'isActive').get.bind(navigator.userActivation);
    const focused = document.hasFocus.bind(document);
    const visible = Object.getOwnPropertyDescriptor(Document.prototype, 'visibilityState').get.bind(document);
    const parse = JSON.parse, stringify = JSON.stringify;
    const encode = value => {
        if (ArrayBuffer.isView(value)) value = new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
        else if (value instanceof ArrayBuffer) value = new Uint8Array(value);
        else throw new TypeError('Expected a BufferSource');
        if (value.length > 4096) throw new TypeError('Buffer too large');
        return value.toBase64({alphabet:'base64url', omitPadding:true});
    };
    const decode = value => Uint8Array.fromBase64(value, {alphabet:'base64url'}).buffer;
    const descriptors = list => Array.from(list ?? [], item => ({type:item.type, id:encode(item.id)}));
    function serialize(op, key) {
        const common = {challenge:encode(key.challenge), extensions:key.extensions};
        if (op === 'get') return stringify({...common, rpId:key.rpId,
            userVerification:key.userVerification, allowCredentials:descriptors(key.allowCredentials)});
        return stringify({...common, rp:{name:key.rp.name, id:key.rp.id},
            user:{name:key.user.name, displayName:key.user.displayName, id:encode(key.user.id)},
            pubKeyCredParams:Array.from(key.pubKeyCredParams, ({type,alg}) => ({type,alg})),
            authenticatorSelection:key.authenticatorSelection, attestation:key.attestation,
            excludeCredentials:descriptors(key.excludeCredentials)});
    }

    function credential(op, raw) {
        const json = parse(raw);
        const data = json.response;
        const response = {clientDataJSON:decode(data.clientDataJSON)};
        if (op === 'create') {
            Object.assign(response, {
                attestationObject:decode(data.attestationObject),
                getAuthenticatorData:() => decode(data.authenticatorData),
                getPublicKey:() => decode(data.publicKey),
                getPublicKeyAlgorithm:() => data.publicKeyAlgorithm,
                getTransports:() => [...data.transports],
            });
            Object.setPrototypeOf(response, AuthenticatorAttestationResponse.prototype);
        } else {
            Object.assign(response, {authenticatorData:decode(data.authenticatorData),
                signature:decode(data.signature), userHandle:data.userHandle ? decode(data.userHandle) : null});
            Object.setPrototypeOf(response, AuthenticatorAssertionResponse.prototype);
        }
        return Object.setPrototypeOf({
            id:json.id, rawId:decode(json.rawId), type:json.type, response,
            authenticatorAttachment:json.authenticatorAttachment,
            getClientExtensionResults:() => parse(raw).clientExtensionResults, toJSON:() => parse(raw),
        }, PublicKeyCredential.prototype);
    }

    const denied = () => new DOMException('Passkey request not completed.', 'NotAllowedError');
    const schedule = setTimeout.bind(self), clear = clearTimeout.bind(self);
    const check = Function.call.bind(AbortSignal.prototype.throwIfAborted);
    const reason = Function.call.bind(Object.getOwnPropertyDescriptor(AbortSignal.prototype, 'reason').get);
    const listen = Function.call.bind(EventTarget.prototype.addEventListener);
    const remove = Function.call.bind(EventTarget.prototype.removeEventListener);
    let pending;
    function finish(id, raw, error) {
        if (!pending || pending.id !== id) return;
        const request = pending;
        pending = undefined;
        clear(request.timer);
        if (request.signal) remove(request.signal, 'abort', request.abort);
        if (raw === 'security') return request.reject(new DOMException('Invalid relying party.', 'SecurityError'));
        if (!raw) return request.reject(error ?? denied());
        try {
            if (!focused() || visible() !== 'visible') throw denied();
            request.resolve(credential(request.op, raw));
        } catch { request.reject(denied()); }
    }
    function stop(id, error) {
        if (pending?.id !== id) return;
        cancel(id);
        finish(id, '', error);
    }
    addEventListener('pagehide', () => { if (pending) stop(pending.id); }, true);
    for (const op of ['create', 'get']) {
        const native = container[op];
        container[op] = async function(options) {
            if (this !== container || !options?.publicKey || options.password || options.federated ||
                options.identity || options.otp || options.digital || options.mediation === 'conditional' ||
                options.mediation === 'silent') return native.apply(this, arguments);
            const {publicKey:key, signal} = options;
            if (signal !== undefined) check(signal);
            if (!active() || !focused() || visible() !== 'visible' || pending) throw denied();
            const payload = serialize(op, key);
            const timeout = Math.min(120000, Math.max(1000, Number(key.timeout) || 60000));
            if (signal) check(signal);
            if (pending || payload.length > 65536) throw denied();
            return new Promise((resolve, reject) => {
                const id = start(op, payload);
                if (!id) return reject(denied());
                const abort = () => stop(id, reason(signal));
                pending = {id, op, resolve, reject, signal, abort, timer:schedule(() => stop(id), timeout)};
                if (signal) listen(signal, 'abort', abort, {once:true});
            });
        };
    }
    return finish;
})
