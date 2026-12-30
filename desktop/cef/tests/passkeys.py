"""A localhost relying party and a CTAP2 test device. Never enumerate host devices."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from fido2 import cbor
from fido2.cose import ES256
from fido2.ctap import CtapDevice, CtapError
from fido2.ctap2 import Ctap2
from fido2.hid import CAPABILITY, CTAPHID, CtapHidDevice
from fido2.server import Fido2Server, reject_cross_origin
from fido2.utils import sha256, websafe_decode, websafe_encode
from fido2.webauthn import (
    AttestedCredentialData, AuthenticatorData, RegistrationResponse, UserVerificationRequirement,
)


class RelyingParty:
    def __init__(self, origin):
        self.origin = origin
        self.server = Fido2Server(
            {"id": "localhost", "name": "Canopy test"},
            verify_origin=lambda value: value == origin,
            verify_top_origin=reject_cross_origin,
            allowed_algorithms=[-7],
        )
        self.handle = os.urandom(24)
        self.credential = None
        self.pending = None

    def begin(self, operation):
        uv = UserVerificationRequirement.REQUIRED
        if operation == "create":
            options, state = self.server.register_begin(
                {"id": self.handle, "name": "tester", "displayName": "Test account"},
                resident_key_requirement="required", user_verification=uv, extensions={"credProps": True},
            )
        else:
            options, state = self.server.authenticate_begin(
                [self.credential] if self.credential and operation != "discover" else [],
                user_verification=uv,
            )
        self.pending = operation, state
        return dict(options)["publicKey"]

    def page(self, case):
        operation = case if case in ("create", "discover") else "get"
        data = self.begin(operation)
        if case == "invalid":
            data["rpId"] = "other.invalid"
        return "const options = " + json.dumps(data) + ";\n" + """
const form = document.forms[0];
const create = location.pathname === '/passkey/create';
const publicKey = create ? PublicKeyCredential.parseCreationOptionsFromJSON(options)
                         : PublicKeyCredential.parseRequestOptionsFromJSON(options);
function action(label, top, click) {
    const button = document.createElement('button');
    button.style.cssText = 'left:425px;width:180px;height:60px;top:' + top + 'px;margin:0';
    button.textContent = label;
    button.onclick = click;
    document.body.append(button);
}
let abort;
action('Start', 110, async () => {
    abort = new AbortController();
    document.title = 'Pending';
    try {
        const credential = await navigator.credentials[create ? 'create' : 'get']({publicKey, signal:abort.signal});
        const data = credential.response;
        if (!(credential instanceof PublicKeyCredential && credential.rawId instanceof ArrayBuffer &&
              data instanceof AuthenticatorResponse && data.clientDataJSON instanceof ArrayBuffer &&
              (create ? data instanceof AuthenticatorAttestationResponse && data.getPublicKeyAlgorithm() === -7 &&
                         data.getPublicKey() instanceof ArrayBuffer && data.getAuthenticatorData() instanceof ArrayBuffer &&
                         data.getTransports().includes('usb') && credential.getClientExtensionResults().credProps.rk
                      : data instanceof AuthenticatorAssertionResponse && data.signature instanceof ArrayBuffer)))
            throw Error('Bad credential');
        const result = await fetch(location.pathname, {method:'POST', body:JSON.stringify(credential)});
        document.title = result.ok ? 'Verified' : 'Invalid signature or challenge';
    } catch (e) { document.title = e.name; }
    form.pass.focus();
});
action('Abort', 190, () => abort.abort());
action('Navigate', 270, () => location.assign('/state'));
form.pass.oninput = () => {
    document.title = form.pass.value === 'sample-test-login' ? 'Filled' : 'Typed';
};
"""

    def complete(self, operation, result):
        pending, self.pending = self.pending, None
        assert pending and pending[0] == operation
        assert result["id"] == result["rawId"] and result["type"] == "public-key"
        if operation == "create":
            data = self.server.register_complete(pending[1], result)
            credential = data.credential_data
            assert credential.credential_id == websafe_decode(result["rawId"])
            assert RegistrationResponse.from_dict(result).response.attestation_object.fmt == "none"
            assert credential.aaguid == bytes(16)
            assert result["clientExtensionResults"]["credProps"]["rk"] is True
            assert websafe_decode(result["response"]["authenticatorData"]) == data
            public = serialization.load_der_public_key(websafe_decode(result["response"]["publicKey"]))
            assert ES256.from_cryptography_key(public) == credential.public_key
            self.credential = credential
        else:
            assert websafe_decode(result["response"]["userHandle"]) == self.handle
            self.server.authenticate_complete(pending[1], [self.credential], result)


class Device(CtapDevice):
    capabilities = CAPABILITY.CBOR

    def __init__(self, folder):
        self.folder = folder
        self.mode = (folder / "mode").read_text().strip()

    @classmethod
    def list_devices(cls):
        device = cls(Path(os.environ["CANOPY_CTAP_FIXTURE"]))
        (device.folder / "opened").touch()
        if device.mode != "missing":
            yield device
        if device.mode == "multiple":
            yield cls(device.folder)

    def call(self, cmd, data=b"", event=None, on_keepalive=None):
        assert cmd == CTAPHID.CBOR
        command = Ctap2.CMD(data[0])
        if command == Ctap2.CMD.GET_INFO:
            (self.folder / "info").touch()
            features = {"uv": self.mode != "pin-only", "rk": self.mode != "no-rk"}
            if self.mode == "pin-only":
                features["clientPin"] = True
            body = {1: ["FIDO_2_0"], 3: b"x" * 16, 4: features, 6: [1]}
        else:
            (self.folder / "requested").touch()
            args = cbor.decode(data[1:])
            if self.mode == "failure":
                raise OSError()
            if self.mode == "wait":
                (self.folder / "waiting").touch()
                print("waiting", file=sys.stderr, flush=True)
                if event.wait(12):
                    (self.folder / "cancelled").touch()
                raise CtapError(CtapError.ERR.KEEPALIVE_CANCEL)
            flags = {"no-uv": 1, "no-up": 4}.get(self.mode, 5)
            rp_hash = sha256(b"wrong" if self.mode == "wrong-rp" else b"localhost")
            state = self.folder / "device"
            if command == Ctap2.CMD.MAKE_CREDENTIAL:
                assert args[2]["id"] == "localhost" and args[7]["rk"] and args[7]["uv"]
                key = ec.generate_private_key(ec.SECP256R1())
                ident = os.urandom(32)
                state.write_bytes(cbor.encode([ident, args[3]["id"], key.private_bytes(
                    serialization.Encoding.DER, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()
                )]))
                cred = AttestedCredentialData.create(b"x" * 16, ident, ES256.from_cryptography_key(key.public_key()))
                auth = AuthenticatorData.create(rp_hash, flags | 64, 0, cred)
                body = {1: "none", 2: bytes(auth), 3: {}}
            else:
                assert command == Ctap2.CMD.GET_ASSERTION and args[1] == "localhost"
                ident, handle, encoded = cbor.decode(state.read_bytes())
                if args.get(3) and ident not in [item["id"] for item in args[3]]:
                    raise CtapError(CtapError.ERR.NO_CREDENTIALS)
                if args.get(5, {}).get("up", True):
                    assert args[5]["uv"]
                auth = AuthenticatorData.create(rp_hash, flags, 1)
                key = serialization.load_der_private_key(encoded, None)
                sig = key.sign(auth + args[2], ec.ECDSA(hashes.SHA256()))
                body = {1: {"id": ident, "type": "public-key"}, 2: bytes(auth), 3: sig, 4: {"id": handle}}
        return b"\0" + cbor.encode(body)


def self_test(folder):
    rp = RelyingParty("http://localhost:3333")
    script = Path(__file__).resolve().parents[2] / "src/platform/linux/passkeys.py"

    def run(operation, mode="normal", approve=True, **changes):
        (folder / "mode").write_text(mode)
        request = dict(operation="get" if operation == "discover" else operation,
                       origin=rp.origin, rp="localhost", options=rp.begin(operation))
        request["options"].update(changes)
        python = [sys.executable, "-I"] if sys.flags.isolated else [sys.executable]
        with subprocess.Popen([*python, __file__, "--device", str(script)],
                              env={**os.environ, "CANOPY_CTAP_FIXTURE": str(folder)},
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
            child.stdin.write(json.dumps(request).encode() + b"\n")
            child.stdin.flush()
            line = child.stdout.readline()
            if not line:
                assert child.wait(timeout=5) != 0
                return None
            assert line == b"ready\n"
            if not approve:
                child.stdin.close()
                assert not child.stdout.read() and child.wait(timeout=5) == 0
                return None
            child.stdin.write(b"ok\n")
            child.stdin.flush()
            if mode == "wait":
                assert child.stderr.readline() == b"waiting\n"
                child.stdin.close()
                assert child.wait(timeout=4) != 0 and (folder / "cancelled").exists()
            result = child.stdout.readline()
            assert (child.wait(timeout=5) == 0) == bool(result)
            return json.loads(result) if result else None

    for operation in ("create", "get", "discover"):
        result = run(operation)
        rp.complete(operation, result)
        print("PASS", operation, "through Yubico Fido2Client with simulated CTAP2")
    for mode in ("missing", "multiple", "pin-only", "no-rk", "failure", "no-up", "no-uv", "wrong-rp"):
        assert run("get", mode) is None
        print("PASS refused", mode)
    assert run("get", "wait") is None
    assert run("get", approve=False) is None
    assert run("get", rpId="invalid.test") is None
    assert run("get", allowCredentials=[{"type": "public-key", "id": websafe_encode(os.urandom(32))}]) is None
    print("PASS cancellation before and after approval, RP mismatch and unknown credential")
    result = run("get")
    rp.complete("get", result)
    for reason in ("replay", "signature"):
        if reason == "replay":
            rp.begin("get")
        else:
            result = run("get")
            result["response"]["signature"] = websafe_encode(b"bad")
        try:
            rp.complete("get", result)
        except ValueError as error:
            assert ("challenge" if reason == "replay" else "signature") in str(error).lower()
        else:
            raise AssertionError(reason)
    print("PASS retry and RP rejection of stale challenge and invalid signature")


if __name__ == "__main__":
    if sys.argv[1:] == ["--self-test"]:
        with tempfile.TemporaryDirectory() as directory:
            self_test(Path(directory))
    elif sys.argv[1] == "--device":
        import runpy
        CtapHidDevice.list_devices = Device.list_devices
        runpy.run_path(sys.argv[2], run_name="__main__")
