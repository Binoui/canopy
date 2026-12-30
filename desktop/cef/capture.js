((request, ack, stop, enumerate, share, ackShare, stopShare) => {
    if (!isSecureContext || self !== top || self.origin !== location.origin ||
        !/^https?:$/.test(location.protocol) || !navigator.mediaDevices) return;
    const origin = self.origin;
    const sessions = new Map();
    const cameraAllowed = document.featurePolicy.allowsFeature('camera');
    const micAllowed = document.featurePolicy.allowsFeature('microphone');
    const displayAllowed = document.featurePolicy.allowsFeature('display-capture');
    const activation = navigator.userActivation;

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
        if (video.advanced) throw new TypeError('Screen sharing does not support advanced constraints');
        for (const name of ['width', 'height', 'frameRate', 'aspectRatio']) {
            const value = video[name];
            if (value?.min != null || value?.exact != null)
                throw new TypeError('Screen sharing does not support min or exact ' + name);
            const limit = typeof value === 'number' ? value
                : Math.min(value?.ideal ?? Infinity, value?.max ?? Infinity);
            if (name !== 'aspectRatio' && limit > 0 && Number.isFinite(limit))
                limits[name] = Math.min(Math.ceil(limit), 1e4);
        }
        return limits;
    }

    navigator.mediaDevices.getDisplayMedia = async options => {
        const video = options?.video ?? true;
        if (!video) throw new TypeError('Screen sharing needs video');
        const limits = displayLimits(video);
        if (!displayAllowed)
            throw new DOMException('Screen sharing blocked by Permissions Policy', 'NotAllowedError');
        if (!activation.isActive)
            throw new DOMException('Screen sharing needs a click or key press', 'InvalidStateError');
        const id = share(origin, JSON.stringify(limits));
        return new Promise((resolve, reject) => {
            const tracks = new Map();
            let stream, writer, format;
            const end = error => {
                if (!sessions.delete(id)) return;
                stopShare(id, true);
                writer?.close().catch(() => {});
                for (const [track, stopTrack] of tracks) {
                    if (track.readyState === 'ended') continue;
                    stopTrack();
                    track.dispatchEvent(new Event('ended'));
                }
                reject(new DOMException('Screen sharing ended', error));
            };
            const adopt = track => {
                const stopTrack = track.stop.bind(track), clone = track.clone.bind(track);
                const {width, height, frameRate} = format.format;
                track.getSettings = () => ({width, height, frameRate, aspectRatio: width / height,
                    displaySurface: format.surface});
                Object.defineProperty(track, 'label',
                    {value: format.surface === 'window' ? 'Window' : 'Screen'});
                track.stop = () => {
                    stopTrack();
                    if (tracks.delete(track) && !tracks.size) end('AbortError');
                };
                track.clone = () => adopt(clone());
                tracks.set(track, stopTrack);
                return track;
            };
            sessions.set(id, async (kind, detail, bytes) => {
                if (kind === 'format') {
                    format = JSON.parse(detail);
                    const track = new MediaStreamTrackGenerator({kind: 'video'});
                    track.contentHint = 'detail';
                    writer = track.writable.getWriter();
                    stream = new MediaStream([adopt(track)]);
                    stream.clone = () => new MediaStream(stream.getTracks().map(item => item.clone()));
                    return;
                }
                if (detail || !writer) return end(detail || 'NotReadableError');
                if (![...tracks.keys()].some(track => track.readyState === 'live')) return end('AbortError');
                let frame;
                try {
                    frame = new VideoFrame(bytes, {format: 'I420', codedWidth: format.format.width,
                        codedHeight: format.format.height, timestamp: Math.round(performance.now() * 1000),
                        colorSpace: {matrix: 'bt709', primaries: 'bt709', transfer: 'bt709', fullRange: false}});
                    await writer.write(frame);
                    ackShare(id, false);
                    resolve(stream);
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
