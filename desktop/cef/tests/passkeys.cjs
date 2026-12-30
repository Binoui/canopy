const assert = require('node:assert/strict');
const {readFileSync} = require('node:fs');
const {join} = require('node:path');
const vm = require('node:vm');

class Document {
    hasFocus() { return true; }
    get visibilityState() { return this.hidden ? 'hidden' : 'visible'; }
}
const activation = new class {
    get isActive() { return !this.expired; }
};
const credentials = {get() { return 'native get'; }, create() { return 'native create'; }};
const origin = 'http://localhost:3333';
const page = {
    origin, isSecureContext:true, location:{origin, protocol:'http:'},
    navigator:{credentials, userActivation:activation}, Document, document:new Document(),
    DOMException, AbortSignal, EventTarget,
    addEventListener() {},
};
page.self = page.top = page;
const requests = [], cancelled = [];
const source = readFileSync(join(__dirname, '../passkeys.js'), 'utf8');
page.base64 = bytes => Buffer.from(bytes).toString("base64url");
const install = vm.runInNewContext("Uint8Array.prototype.toBase64 ??= function () { return base64(this); };\n" + source, page);
const finish = install((op, raw, timeout) => requests.push({op, key:JSON.parse(raw), timeout}),
                       id => cancelled.push(id));

async function test() {
    const challenge = new Uint8Array([0,2,1,7,9]).subarray(1,4);
    const get = {publicKey:{challenge}};
    const create = {challenge, rp:{name:'Site'}, user:{id:challenge, name:'', displayName:''},
                    pubKeyCredParams:[], attestation:'indirect'};
    const denied = {name:'NotAllowedError'};
    assert.equal(await credentials.get({password:true}), 'native get');
    assert.equal(await credentials.create({password:{}}), 'native create');
    await assert.rejects(credentials.get(get), denied);
    await assert.rejects(credentials.create({publicKey:create}), denied);
    assert.equal(requests.length, 0);
    page.PublicKeyCredential = class {};
    page.AuthenticatorAttestationResponse = class {};
    page.AuthenticatorAssertionResponse = class {};
    for (const extra of [{password:true}, {federated:{}}, {identity:{}}, {digital:{}}, {otp:{}},
                         {mediation:'conditional'}, {mediation:'silent'}, {mediation:'unknown'}]) {
        await assert.rejects(credentials.get({...get, ...extra}), denied);
        await assert.rejects(credentials.create({publicKey:create, ...extra}), denied);
    }
    for (const extensions of [{enforceCredentialProtectionPolicy:true}, {appidExclude:origin},
                              {largeBlob:{support:'required'}}, {payment:{isPayment:true}}]) {
        await assert.rejects(credentials.create({publicKey:{...create, extensions}}), denied);
    }
    for (const extra of [{authenticatorSelection:{authenticatorAttachment:'platform'}},
                         {pubKeyCredParams:[{alg:-257, type:'public-key'}]}, {attestation:'enterprise'}]) {
        await assert.rejects(credentials.create({publicKey:{...create, ...extra}}), denied);
    }
    await assert.rejects(credentials.create({publicKey:{...create, user:{id:challenge}}}), {name:'TypeError'});
    await assert.rejects(credentials.get({publicKey:{challenge, allowCredentials:{}}}), {name:'TypeError'});
    await assert.rejects(credentials.create({publicKey:{...create, pubKeyCredParams:{}}}), {name:'TypeError'});
    const aborted = new AbortController();
    aborted.abort();
    await assert.rejects(credentials.get({...get, signal:aborted.signal}), {name:'AbortError'});
    activation.expired = true;
    await assert.rejects(credentials.get(get), denied);
    activation.expired = false;
    assert.equal(requests.length, 0);

    const extensions = {credProps:true, prf:{eval:{first:challenge}}, toJSON() { throw Error('serialized'); }};
    extensions.cyclic = extensions;
    const controller = new AbortController();
    controller.signal.addEventListener('abort', e => e.stopImmediatePropagation());
    const first = credentials.create({publicKey:{...create, extensions}, signal:controller.signal});
    assert.deepEqual(requests[0].key.extensions, {credProps:true});
    assert.equal(requests[0].key.challenge, 'AgEH');
    await assert.rejects(credentials.get(get), denied);
    controller.abort();
    await assert.rejects(first, {name:'AbortError'});
    assert.deepEqual(cancelled, [1]);

    page.Promise = page.DOMException = page.setTimeout = page.clearTimeout = () => { throw Error('patched'); };
    const retry = credentials.get({publicKey:{challenge, timeout:2500}});
    assert.equal(requests[1].timeout, 2500);
    finish(1, 'security');
    finish(2, '');
    await assert.rejects(retry, denied);
    const invalid = credentials.get(get);
    finish(3, 'security');
    await assert.rejects(invalid, {name:'SecurityError'});
    const hidden = credentials.get(get);
    page.document.hidden = true;
    finish(4, '{}');
    await assert.rejects(hidden, denied);
    await assert.rejects(credentials.get(get), denied);
    assert.equal(requests.length, 4);
    console.log('PASS simulated renderer inputs, extension filtering, abort, retry, stale replies and background refusal');
}

const timeout = setTimeout(() => { throw Error("Renderer did not settle"); }, 3000);
test().finally(() => clearTimeout(timeout)).catch(error => { console.error(error); process.exitCode = 1; });
