((request, ack, stop, enumerate, share, ackShare, stopShare) => {
    if (!isSecureContext || self !== top || self.origin !== location.origin ||
        !/^https?:$/.test(location.protocol) || !navigator.mediaDevices) return;
    const origin = self.origin;
    const sessions = new Map();
    const cameraAllowed = document.featurePolicy.allowsFeature('camera');
    const micAllowed = document.featurePolicy.allowsFeature('microphone');
    const displayAllowed = document.featurePolicy.allowsFeature('display-capture');
    const activation = navigator.userActivation;
    const active = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(activation), 'isActive').get.bind(activation);
    const focused = document.hasFocus.bind(document);
    const visible = Object.getOwnPropertyDescriptor(Document.prototype, 'visibilityState').get.bind(document);
    const trackPrototype = MediaStreamTrack.prototype;
    const readyState = Function.prototype.call.bind(Object.getOwnPropertyDescriptor(trackPrototype, 'readyState').get);
    const stopTrack = Function.prototype.call.bind(trackPrototype.stop);
    const cloneTrack = Function.prototype.call.bind(trackPrototype.clone);
    const dispatch = Function.prototype.call.bind(trackPrototype.dispatchEvent);
    const TrackEvent = Event;

    let pendingDevices;
    function devices() {
        return pendingDevices ??= new Promise((resolve, reject) => {
            const id = enumerate(origin);
            const timer = setTimeout(() => {
                sessions.delete(id);
                reject(new DOMException('Inputs unavailable', 'NotReadableError'));
            }, 6000);
            sessions.set(id, (_, json) => {
                sessions.delete(id);
                clearTimeout(timer);
                const {inputs, hd} = JSON.parse(json);
                const allowed = inputs.filter(device =>
                    device.kind === 'videoinput' ? cameraAllowed : micAllowed);
                resolve({inputs: allowed, hd});
            });
        }).finally(() => pendingDevices = null);
    }

    navigator.mediaDevices.enumerateDevices = async () => (await devices()).inputs.map(info => {
        const device = Object.create(MediaDeviceInfo.prototype);
        for (const [key, value] of Object.entries(info))
            Object.defineProperty(device, key, {value, enumerable: true});
        Object.defineProperty(device, 'toJSON', {value: () => ({...info})});
        return device;
    });

    function unsupported(name) {
        throw new OverconstrainedError(name, 'No input satisfies the requested ' + name);
    }

    function choose(inputs, kind, options) {
        const available = inputs.filter(device => device.kind === kind + 'input');
        if (!available.length) throw new DOMException('No ' + kind + ' input', 'NotFoundError');
        const ids = options.deviceId;
        const matches = values => [values].flat().map(id => id === 'default'
            ? available[0] : available.find(device => device.deviceId === id)).filter(Boolean);
        const exact = ids?.exact;
        const candidates = exact == null || (Array.isArray(exact) && !exact.length)
            ? available : matches(exact);
        if (!candidates.length) unsupported('deviceId');
        return matches(ids?.ideal ?? ids).find(device => candidates.includes(device)) ?? candidates[0];
    }

    function range(options, name, min, max, fallback, step = 1) {
        const value = options[name];
        const lower = Math.ceil(Math.max(min, value?.min ?? min, value?.exact ?? min) / step) * step;
        const upper = Math.floor(Math.min(max, value?.max ?? max, value?.exact ?? max) / step) * step;
        if (!(lower <= upper)) unsupported(name);
        const ideal = value?.exact ?? value?.ideal ?? (typeof value === 'number' ? value : fallback);
        return Math.min(upper, Math.max(lower, Math.round(ideal / step) * step));
    }

    function videoSettings(options, hd) {
        if (options.facingMode?.exact) unsupported('facingMode');
        const ratio = options.aspectRatio;
        const ideal = ratio?.ideal ?? (typeof ratio === 'number' ? ratio : 16 / 9);
        const target = ratio?.exact ?? Math.max(ratio?.min ?? 0, Math.min(ideal, ratio?.max ?? Infinity));
        if (!(target > 0) || !Number.isFinite(target)) unsupported('aspectRatio');
        let width = range(options, 'width', 2, hd ? 1280 : 640, 640, 2);
        const height = range(options, 'height', 2, hd ? 720 : 360, width / target, 2);
        if (options.width == null && (options.height != null || ratio != null))
            width = range(options, 'width', 2, hd ? 1280 : 640, height * target, 2);
        const aspectRatio = width / height;
        if (aspectRatio < ratio?.min || aspectRatio > ratio?.max ||
            (ratio?.exact != null && Math.abs(aspectRatio - ratio.exact) > 1e-6))
            unsupported('aspectRatio');
        return {width, height, aspectRatio, frameRate: range(options, 'frameRate', 1, 30, 24)};
    }

    function audioSettings(options) {
        for (const name of ['echoCancellation', 'autoGainControl', 'noiseSuppression'])
            if (options[name]?.exact === true) unsupported(name);
        return {channelCount: range(options, 'channelCount', 1, 2, 1),
            sampleRate: range(options, 'sampleRate', 8000, 48000, 48000, 50),
            sampleSize: range(options, 'sampleSize', 16, 16, 16),
            echoCancellation: false, autoGainControl: false, noiseSuppression: false};
    }

    navigator.mediaDevices.getUserMedia = async constraints => {
        const requested = {video: constraints?.video, audio: constraints?.audio};
        const video = !!requested.video, audio = !!requested.audio;
        if (!video && !audio) throw new TypeError('Request audio or video');
        if ((video && !cameraAllowed) || (audio && !micAllowed))
            throw new DOMException('Capture blocked by Permissions Policy', 'NotAllowedError');
        const available = await devices();
        const settings = {};
        for (const [kind, options] of Object.entries(requested)) {
            if (!options) continue;
            const {deviceId} = choose(available.inputs, kind, options);
            settings[kind] = kind === 'video' ? videoSettings(options, available.hd) : audioSettings(options);
            settings[kind].deviceId = deviceId;
        }
        const inputs = new Map();
        for (const [kind, format] of Object.entries(settings)) {
            const track = new MediaStreamTrackGenerator({kind});
            track.getSettings = () => ({...format});
            inputs.set(kind, {track, format, writer: track.writable.getWriter(),
                stop: track.stop.bind(track), started: false});
        }
        const stream = new MediaStream([...inputs.values()].map(input => input.track));
        const id = request(origin, video, audio, JSON.stringify(settings));
        return new Promise((resolve, reject) => {
            let ready = false;
            const end = (kind, error) => {
                const input = inputs.get(kind);
                if (!input) return;
                inputs.delete(kind);
                stop(id, kind === 'video');
                input.writer.close().catch(() => {});
                if (input.track.readyState !== 'ended') {
                    input.stop();
                    input.track.dispatchEvent(new Event('ended'));
                }
                if (!inputs.size) sessions.delete(id);
                if (!ready) {
                    reject(new DOMException('Could not start media capture', error));
                    for (const other of inputs.keys()) end(other, error);
                }
            };
            for (const [kind, input] of inputs) {
                input.track.stop = () => {
                    input.stop();
                    end(kind, 'AbortError');
                };
            }
            sessions.set(id, async (kind, error, bytes) => {
                const input = inputs.get(kind);
                if (!input) return;
                if (error || input.track.readyState === 'ended') return end(kind, error || 'AbortError');
                let frame;
                try {
                    const timestamp = Math.round(performance.now() * 1000);
                    const {width, height, sampleRate, channelCount} = input.format;
                    frame = kind === 'video'
                        ? new VideoFrame(bytes, {format: 'I420', codedWidth: width,
                            codedHeight: height, colorSpace: {matrix: 'smpte170m'}, timestamp})
                        : new AudioData({data: bytes, format: 's16', numberOfChannels: channelCount,
                            sampleRate, numberOfFrames: sampleRate / 50, timestamp});
                    await input.writer.write(frame);
                    ack(id, kind === 'video');
                    if (input.started) return;
                    input.started = true;
                    if ([...inputs.values()].every(item => item.started)) {
                        const {inputs: labels} = await devices();
                        for (const {track, format} of inputs.values()) {
                            const device = labels.find(item => item.deviceId === format.deviceId);
                            Object.defineProperty(track, 'label', {value: device?.label ?? ''});
                        }
                        ready = true;
                        resolve(stream);
                    }
                } catch {
                    end(kind, 'NotReadableError');
                } finally {
                    frame?.close();
                }
            });
        });
    };

    function displayLimits(video) {
        const limits = {};
        if (typeof video !== 'object') return limits;
        if (video.advanced !== undefined)
            throw new TypeError('Screen sharing does not support advanced constraints');
        const minimum = {width: 16, height: 4, frameRate: 1};
        for (const name of new Set([...Object.keys(video), ...Object.keys(minimum), 'aspectRatio', 'displaySurface'])) {
            const value = video[name];
            if (value?.min !== undefined || value?.exact !== undefined)
                throw new TypeError('Screen sharing does not support min or exact ' + name);
            const max = value?.max === undefined ? Infinity : Number(value.max);
            if (!(max > 0) || max < minimum[name]) unsupported(name);
            if (name === 'aspectRatio') {
                if (max < Infinity) limits.aspectRatio = max;
                continue;
            }
            if (!Object.hasOwn(minimum, name)) {
                if (max < Infinity) unsupported(name);
                continue;
            }
            const ideal = typeof value === 'number' ? value : value?.ideal;
            const bound = Math.min(max, ideal > 0 ? ideal : Infinity);
            if (bound < Infinity)
                limits[name] = Math.max(minimum[name], Math.floor(Math.min(bound, 1e4)));
        }
        return limits;
    }

    navigator.mediaDevices.getDisplayMedia = async options => {
        const video = options?.video ?? true;
        if (!video) throw new TypeError('Screen sharing needs video');
        const limits = displayLimits(video);
        if (!displayAllowed)
            throw new DOMException('Screen sharing blocked by Permissions Policy', 'NotAllowedError');
        if (!active() || !focused() || visible() !== 'visible')
            throw new DOMException('Share from a focused page with a user gesture', 'InvalidStateError');
        return new Promise((resolve, reject) => {
            const tracks = new Set();
            let stream, generator, writer, format, ready = false;
            const id = share(origin, JSON.stringify(limits));
            const end = error => {
                if (!sessions.delete(id)) return;
                stopShare(id, true);
                if (!ready) reject(new DOMException('Screen sharing ended', error));
                for (const track of tracks) {
                    if (readyState(track) === 'ended') continue;
                    stopTrack(track);
                    dispatch(track, new TrackEvent('ended'));
                }
                tracks.clear();
                if (generator) stopTrack(generator);
                writer?.abort().catch(() => {});
            };
            const adopt = track => {
                const {width, height, frameRate} = format.format;
                track.getSettings = () => ({width, height, frameRate, aspectRatio: width / height,
                    displaySurface: format.surface});
                Object.defineProperty(track, 'label',
                    {value: format.surface === 'window' ? 'Window' : 'Screen'});
                track.stop = () => {
                    stopTrack(track);
                    if (tracks.delete(track) && !tracks.size) end('AbortError');
                };
                track.clone = () => adopt(cloneTrack(track));
                if (readyState(track) === 'live') tracks.add(track);
                return track;
            };
            const makeStream = items => {
                const copy = new MediaStream(items);
                copy.clone = () => makeStream(copy.getTracks().map(item => item.clone()));
                return copy;
            };
            sessions.set(id, async (kind, detail, bytes) => {
                let frame;
                try {
                    if (kind === 'format' && !writer) {
                        format = JSON.parse(detail);
                        const {width, height, frameRate} = format.format;
                        if (!(width >= 16 && width <= 1920 && width % 8 === 0 &&
                            height >= 4 && height <= 1080 && height % 2 === 0 &&
                            frameRate >= 1 && frameRate <= 30 && Number.isInteger(frameRate)) ||
                            !['window', 'monitor'].includes(format.surface))
                            return end('NotReadableError');
                        if (width > limits.width || height > limits.height || frameRate > limits.frameRate ||
                            width / height > limits.aspectRatio) return end('OverconstrainedError');
                        generator = new MediaStreamTrackGenerator({kind: 'video'});
                        generator.contentHint = 'detail';
                        writer = generator.writable.getWriter();
                        stream = makeStream([adopt(cloneTrack(generator))]);
                        return;
                    }
                    if (kind !== 'screen' || !writer || detail) return end(detail || 'NotReadableError');
                    if (![...tracks].some(track => readyState(track) === 'live')) return end('AbortError');
                    const {width, height} = format.format;
                    if (bytes?.byteLength !== width * height * 3 / 2) return end('NotReadableError');
                    frame = new VideoFrame(bytes, {format: 'I420', codedWidth: width,
                        codedHeight: height, timestamp: Math.round(performance.now() * 1000),
                        colorSpace: {matrix: 'bt709', primaries: 'bt709', transfer: 'bt709', fullRange: false}});
                    await writer.write(frame);
                    if (!sessions.has(id)) return;
                    ackShare(id, false);
                    if (!ready) {
                        ready = true;
                        resolve(stream);
                    }
                } catch {
                    end('NotReadableError');
                } finally {
                    frame?.close();
                }
            });
        });
    };
    return (id, ...args) => sessions.get(id)?.(...args);
})
