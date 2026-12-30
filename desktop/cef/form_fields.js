(() => {
    const parts = new Map();
    for (const [part, ...aliases] of [
        ['name', 'fullname', 'yourname'],
        ['given-name', 'firstname', 'fname', 'first'],
        ['family-name', 'lastname', 'lname', 'surname', 'last'],
        ['organization', 'company', 'companyname', 'organisation'],
        ['email', 'emailaddress'],
        ['tel', 'phone', 'telephone', 'phonenumber', 'mobile', 'mobilephone'],
        ['address-line1', 'street-address', 'address', 'address1', 'street', 'street1'],
        ['address-line2', 'address2', 'street2', 'apartment', 'apt'],
        ['address-level2', 'city', 'town', 'locality'],
        ['address-level1', 'state', 'region', 'province', 'county'],
        ['postal-code', 'zip', 'zipcode', 'postcode'],
        ['country-name', 'country'],
    ]) {
        for (const alias of [part, ...aliases]) parts.set(alias.replaceAll('-', ''), part);
    }

    const compact = s => s.toLowerCase().replace(/[^a-z0-9]/g, '');
    const sensitive = /pass|pwd|username|userid|login|signin|webauthn|otp|onetime|pin|secret|token|key|auth|verif|captcha|security|card|credit|debit|payment|cvc|cvv|csc|expiry|expiration|iban|bank|routing|account|ssn|socialsecurity|taxid|nationalid|identity|birth|bday|recovery|mnemonic|seedphrase|code|number|^(cc|pan|user|uid|dob)/;
    const hint = field => (field?.getAttribute('autocomplete') || '').toLowerCase().trim().split(/\s+/);
    const controls = field => field.form ? Array.from(field.form.elements) : [field];
    function credentialForm(field) {
        const form = field.form;
        const fields = form ? controls(field) : Array.from(field.getRootNode().querySelectorAll('input'));
        return hint(form).includes('off') || /(?:log|sign)[-_]?(?:in|on)|\bauth\b|\bsso\b/i.test(
            [location.hostname, location.pathname, location.hash, form?.id, form?.name, form?.getAttribute('action')].join(' ')) ||
            fields.some(el => el.form === form && (el.type === 'password' || hint(el).some(t =>
                ['username', 'webauthn', 'current-password', 'new-password'].includes(t))));
    }

    function classify(field, submitting = false) {
        if (!(field instanceof HTMLInputElement) || !['text', 'search', 'email', 'tel', 'url'].includes(field.type) ||
            !field.isConnected || field.ownerDocument !== document || field.readOnly || field.matches(':disabled') ||
            field.closest('[hidden], [inert], [aria-hidden="true"]') ||
            !field.checkVisibility({opacityProperty: true, visibilityProperty: true, contentVisibilityAuto: true}) ||
            /disc|circle|square/.test(getComputedStyle(field).webkitTextSecurity)) return;
        const {left, top, right, bottom, width, height} = field.getBoundingClientRect();
        if (width < 2 || height < 2 || right <= 0 || left >= innerWidth || bottom + scrollY <= 0) return;
        if (top >= innerHeight || bottom <= 0) {
            if (!submitting) return;
        } else {
            const x = (Math.max(0, left) + Math.min(innerWidth, right)) / 2;
            const y = (Math.max(0, top) + Math.min(innerHeight, bottom)) / 2;
            if (field.getRootNode().elementFromPoint(x, y) !== field) return;
        }

        const tokens = hint(field);
        if (tokens.includes('off')) return;
        const section = tokens.filter(t => t.startsWith('section-') || t === 'shipping' || t === 'billing');
        const kind = tokens.filter(t => !section.includes(t) && !['home', 'work', 'mobile', 'on', ''].includes(t));
        const declared = parts.get(compact(kind[0] || ''));
        if (kind.length && (!declared || kind.length > 1)) return;

        const hints = [field.name, field.id, field.placeholder, field.getAttribute('aria-label') || '',
            ...Array.from(field.labels, label => label.textContent)];
        const names = hints.map(s => compact(s).replace(/^(shipping|billing)/, ''));
        if (names.some(s => !parts.has(s) && sensitive.test(s))) return;
        const name = (field.name || field.id).toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');
        const group = compact(name).match(/^(shipping|billing)/)?.[0] || '';
        const part = declared || parts.get(field.type) || names.map(s => parts.get(s)).find(Boolean);
        if (!part && (!name || name.length > 64)) return;
        return {field, form: field.form, section: section.join(' ') || group, key: part || 'field:' + name,
            type: field.type, rect: [left / innerWidth, top / innerHeight, right / innerWidth, bottom / innerHeight]};
    }

    function safe(key, value, prefix = false) {
        if (typeof value !== 'string' || value.length > 256 || /[\p{Cc}\u2028\u2029]/u.test(value)) return false;
        const digits = value.replace(/[\s.()+/-]/g, '');
        if (/^\p{N}{3,}$/u.test(digits))
            return (key === 'postal-code' && digits.length <= 10) ||
                (key === 'tel' && (prefix || digits.length >= 7) && digits.length <= (value.startsWith('+') ? 15 : 12));
        return !/(?:bearer\s|PRIVATE KEY|-----BEGIN|(?:password|secret|token|api[-_]?key)\s*[:=]|[a-z0-9_+/-]{24,})/i.test(value);
    }

    const edits = new WeakMap();
    const nonce = crypto.randomUUID();
    let serial = 0;
    let pending;
    function hide() {
        if (pending) send('form', {action: 'hide'});
        pending = undefined;
    }

    function passwordTarget(field) {
        return globalThis.canopyLoginsEnabled && document.hasFocus() &&
            field.getRootNode().activeElement === field && field === globalThis.__canopyLogins?.passwordTarget();
    }

    function takePassword(ticket) {
        if (!pending?.password || pending.ticket !== ticket) return false;
        const {password} = pending;
        pending = undefined;
        return passwordTarget(password);
    }

    function query(event) {
        if (!event.isTrusted) return;
        const field = event.composedPath()[0];
        const edited = event.type === 'input';
        if (edited) edits.delete(field);
        if (field instanceof HTMLInputElement && field.type === 'password') {
            if (event.type !== 'click' || event.button !== 0 || !passwordTarget(field)) return hide();
            const {left, top, right, bottom} = field.getBoundingClientRect();
            const rect = [left / innerWidth, top / innerHeight, right / innerWidth, bottom / innerHeight];
            const ticket = nonce + '-' + ++serial;
            pending = {ticket, password: field};
            send('form', {action: 'password', ticket, rect: rect.map(n => Math.max(0, Math.min(1, n)))});
            return;
        }
        const focus = classify(field);
        if (!focus || !document.hasFocus() || field.getRootNode().activeElement !== field ||
            credentialForm(field) || !safe(focus.key, field.value, true)) return hide();
        const {key, rect, section} = focus;
        const prefix = field.value;
        if (edited && navigator.userActivation.isActive && prefix.trim() && safe(key, prefix))
            edits.set(field, {...focus, value: prefix});
        const targets = new Map([[key, focus]]);
        if (!key.startsWith('field:')) {
            for (const sibling of controls(field)) {
                if (sibling === field) continue;
                const target = classify(sibling);
                if (target && target.section === section && !target.key.startsWith('field:') &&
                    !targets.has(target.key) && !sibling.value)
                    targets.set(target.key, target);
            }
        }
        const ticket = nonce + '-' + ++serial;
        pending = {ticket, focus, prefix, targets};
        send('form', {action: 'query', ticket, key, prefix, rect: rect.map(n => Math.max(0, Math.min(1, n))),
            parts: key.startsWith('field:') ? [] : [...targets.keys()]});
    }

    function current(target, submitting = false) {
        const now = classify(target.field, submitting);
        return now && now.form === target.form && now.section === target.section && now.type === target.type &&
            now.key === target.key;
    }

    function fill({origin, ticket, values}) {
        if (!pending?.focus || ticket !== pending.ticket || window !== top || !isSecureContext ||
            self.origin !== origin || location.origin !== origin) return;
        const {focus, prefix, targets} = pending;
        pending = undefined;
        if (!values || typeof values !== 'object' || Array.isArray(values) || !Object.hasOwn(values, focus.key) ||
            Object.entries(values).some(([key, value]) => !targets.has(key) || !safe(key, value) || !value.trim()) ||
            !values[focus.key].toLowerCase().startsWith(prefix.trimStart().toLowerCase())) return;
        for (const [key, target] of targets) {
            if (!Object.hasOwn(values, key)) continue;
            if (!document.hasFocus() || focus.field.getRootNode().activeElement !== focus.field ||
                credentialForm(focus.field) || !current(focus) ||
                focus.field.value !== (focus === target ? prefix : values[focus.key])) return;
            if (target !== focus && (!current(target) || target.field.value)) continue;
            const field = target.field;
            edits.delete(field);
            field.value = values[key];
            field.dispatchEvent(new Event('input', {bubbles: true, composed: true}));
            field.dispatchEvent(new Event('change', {bubbles: true}));
        }
    }

    function remember(event) {
        if (!event.isTrusted || !navigator.userActivation.isActive) return;
        hide();
        const form = event.target;
        const entries = new Map();
        for (const field of Array.from(form.elements)) {
            const edit = edits.get(field);
            if (!edit || edit.form !== form) continue;
            edits.delete(field);
            if (!entries.size && credentialForm(field)) return;
            if (current(edit, true) && field.value === edit.value && !entries.has(edit.key))
                entries.set(edit.key, edit.value);
            if (entries.size === 32) break;
        }
        if (entries.size) send('form', {action: 'remember', entries: Array.from(entries, ([key, value]) => ({key, value}))});
    }

    for (const type of ['focusin', 'click', 'input']) window.addEventListener(type, query, true);
    for (const type of ['blur', 'scroll', 'pagehide']) window.addEventListener(type, hide, true);
    window.addEventListener('submit', remember, true);
    globalThis.__canopyForms = {fill, hide, takePassword};
})();
