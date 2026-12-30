((start, cancel) => {
    if (!isSecureContext || self !== top || self.origin !== location.origin ||
        !/^https?:$/.test(location.protocol) || !navigator.credentials) return;

    const container = navigator.credentials;
    const active = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(navigator.userActivation), 'isActive').get.bind(navigator.userActivation);
    const focused = document.hasFocus.bind(document);
    const visible = Object.getOwnPropertyDescriptor(Document.prototype, 'visibilityState').get.bind(document);
    const parse = JSON.parse, stringify = JSON.stringify;
    const PromiseType = Promise, Exception = DOMException;
    const min = Math.min, max = Math.max, trunc = Math.trunc;
    const from = Array.from, isView = ArrayBuffer.isView, iterator = Symbol.iterator;
    const assign = Object.assign, setPrototype = Object.setPrototypeOf;
    const Bytes = Uint8Array, Buffer = ArrayBuffer;
    const toBase64 = Function.call.bind(Bytes.prototype.toBase64), fromBase64 = Bytes.fromBase64;
    const apply = Reflect.apply;
    const denied = () => new Exception('Passkey request not completed.', 'NotAllowedError');
    const encode = (value, limit) => {
        if (isView(value)) value = new Bytes(value.buffer, value.byteOffset, value.byteLength);
        else if (value instanceof Buffer) value = new Bytes(value);
        else throw new TypeError('Expected a BufferSource');
        if (!value.length || value.length > limit) throw denied();
        return toBase64(value, {alphabet:'base64url', omitPadding:true});
    };
    const decode = value => fromBase64(value, {alphabet:'base64url'}).buffer;
    function sequence(list, convert) {
        if (typeof list?.[iterator] !== 'function') throw new TypeError('Expected a sequence');
        return from(list, convert);
    }
    const descriptors = (list = []) => sequence(list, ({type, id}, index) => {
        if (index >= 64 || type !== 'public-key') throw denied();
        return {type, id:encode(id, 1023)};
    });
    function serialize(op, key) {
        const ext = key.extensions;
        if (ext?.enforceCredentialProtectionPolicy || ext?.largeBlob?.support === 'required' ||
            ext?.appid !== undefined || ext?.appidExclude !== undefined || ext?.payment?.isPayment)
            throw denied();
        const common = {challenge:encode(key.challenge, 1024)};
        const rpId = op === 'get' ? key.rpId : key.rp?.id;
        if (rpId !== undefined && typeof rpId !== 'string') throw denied();
        if (op === 'get') return stringify({...common, rpId,
            allowCredentials:descriptors(key.allowCredentials)});
        const {rp, user, attestation = 'none', authenticatorSelection:selection} = key;
        const attachment = selection?.authenticatorAttachment;
        if ((attachment !== undefined && attachment !== 'cross-platform') ||
            (attestation !== 'none' && attestation !== 'direct' && attestation !== 'indirect')) throw denied();
        if (typeof rp?.name !== 'string' || typeof user?.name !== 'string' ||
            typeof user.displayName !== 'string' || key.pubKeyCredParams == null)
            throw new TypeError('Missing passkey information');
        const params = sequence(key.pubKeyCredParams, ({type, alg}) => {
            if (typeof type !== 'string' || typeof alg !== 'number') throw denied();
            return {type, alg};
        });
        if (params.length && !params.some(p => p.type === 'public-key' && p.alg === -7)) throw denied();
        return stringify({...common, rp:{name:rp.name, id:rpId},
            user:{name:user.name, displayName:user.displayName, id:encode(user.id, 64)},
            pubKeyCredParams:params, attestation, authenticatorSelection:{authenticatorAttachment:attachment},
            extensions:{credProps:ext?.credProps === true}, excludeCredentials:descriptors(key.excludeCredentials)});
    }

    function credential(op, raw) {
        const json = parse(raw);
        const data = json.response;
        const response = {clientDataJSON:decode(data.clientDataJSON)};
        if (op === 'create') {
            assign(response, {
                attestationObject:decode(data.attestationObject),
                getAuthenticatorData:() => decode(data.authenticatorData),
                getPublicKey:() => decode(data.publicKey),
                getPublicKeyAlgorithm:() => data.publicKeyAlgorithm,
                getTransports:() => [...data.transports],
            });
            setPrototype(response, self.AuthenticatorAttestationResponse.prototype);
        } else {
            assign(response, {authenticatorData:decode(data.authenticatorData),
                signature:decode(data.signature), userHandle:data.userHandle ? decode(data.userHandle) : null});
            setPrototype(response, self.AuthenticatorAssertionResponse.prototype);
        }
        return setPrototype({
            id:json.id, rawId:decode(json.rawId), type:json.type, response,
            authenticatorAttachment:json.authenticatorAttachment,
            getClientExtensionResults:() => parse(raw).clientExtensionResults, toJSON:() => parse(raw),
        }, self.PublicKeyCredential.prototype);
    }

    const dependent = AbortSignal.any.bind(AbortSignal);
    const check = Function.call.bind(AbortSignal.prototype.throwIfAborted);
    const reason = Function.call.bind(Object.getOwnPropertyDescriptor(AbortSignal.prototype, 'reason').get);
    const listen = Function.call.bind(EventTarget.prototype.addEventListener);
    const remove = Function.call.bind(EventTarget.prototype.removeEventListener);
    let pending;
    function finish(id, raw, error) {
        if (!pending || pending.id !== id) return;
        const request = pending;
        pending = undefined;
        if (request.signal) remove(request.signal, 'abort', request.abort);
        if (raw === 'security') return request.reject(new Exception('Invalid relying party.', 'SecurityError'));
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
            const key = options?.publicKey;
            if (this !== container || key == null) return apply(native, this, arguments);
            const {signal, mediation = 'optional'} = options;
            if (signal !== undefined) check(signal);
            if (!self.PublicKeyCredential ||
                !(op === 'create' ? self.AuthenticatorAttestationResponse : self.AuthenticatorAssertionResponse) ||
                options.password || options.federated || options.identity || options.otp || options.digital ||
                (mediation !== 'optional' && mediation !== 'required') ||
                !active() || !focused() || visible() !== 'visible' || pending) throw denied();
            const payload = serialize(op, key);
            const timeout = trunc(min(120000, max(1000, +key.timeout || 60000)));
            const watch = signal && dependent([signal]);
            if (watch) check(watch);
            if (pending || payload.length > 65536) throw denied();
            return new PromiseType((resolve, reject) => {
                const id = start(op, payload, timeout);
                if (!id) return reject(denied());
                const abort = () => stop(id, reason(watch));
                pending = {id, op, resolve, reject, signal:watch, abort};
                if (watch) listen(watch, 'abort', abort);
            });
        };
    }
    return finish;
})
