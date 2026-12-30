import json
import os
import signal
import sys
import threading

from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat
from fido2.client import DefaultClientDataCollector, Fido2Client
from fido2.cose import ES256
from fido2.hid import CtapHidDevice
from fido2.utils import sha256, websafe_encode
from fido2.webauthn import (
    AttestationObject, AttestedCredentialData, AuthenticatorData,
    PublicKeyCredentialCreationOptions, PublicKeyCredentialRequestOptions,
)


def require(condition):
    if not condition:
        raise ValueError()


def options_for(operation, data, rp_id):
    extensions = data.pop("extensions", {})
    require(isinstance(extensions, dict) and not set(extensions) - {"credProps"})
    require(isinstance(data["challenge"], str))
    data.pop("timeout", None)
    if operation == "create":
        require(data["rp"].get("id", rp_id) == rp_id)
        require(isinstance(data["rp"]["name"], str))
        user = data["user"]
        require(all(isinstance(user[key], str) for key in ("id", "name", "displayName")))
        data["rp"] = {"name": rp_id, "id": rp_id}
        selection = data.setdefault("authenticatorSelection", {})
        require(selection.get("authenticatorAttachment", "cross-platform") == "cross-platform")
        selection.update(residentKey="required", requireResidentKey=True, userVerification="required")
        require(data.get("attestation", "none") in ("none", "direct", "indirect"))
        data["attestation"] = "none"
        params = data["pubKeyCredParams"]
        require(isinstance(params, list) and (not params or {"type": "public-key", "alg": -7} in params))
        data["pubKeyCredParams"] = [{"type": "public-key", "alg": -7}]
        options = PublicKeyCredentialCreationOptions.from_dict(data)
        require(0 < len(options.user.id) <= 64)
        descriptors = options.exclude_credentials
    else:
        require(operation == "get" and data.get("rpId", rp_id) == rp_id)
        data.update(rpId=rp_id, userVerification="required")
        options = PublicKeyCredentialRequestOptions.from_dict(data)
        descriptors = options.allow_credentials
    require(0 < len(options.challenge) <= 1024)
    require(len(descriptors or []) <= 64)
    for item in descriptors or []:
        require(item.type == "public-key" and 0 < len(item.id) <= 1023)
    return options


def registration(credential, properties):
    auth = credential.response.attestation_object.auth_data
    key = auth.credential_data.public_key
    require(isinstance(key, ES256) and key[1] == 2 and key[-1] == 1)
    public = ec.EllipticCurvePublicKey.from_encoded_point(ec.SECP256R1(), b"\x04" + key[-2] + key[-3])
    data = AttestedCredentialData.create(bytes(16), credential.raw_id, ES256.from_cryptography_key(public))
    clean = AuthenticatorData.create(auth.rp_id_hash, auth.flags, auth.counter, data)
    result = dict(credential)
    result["response"].update(
        attestationObject=websafe_encode(AttestationObject.create("none", clean, {})),
        authenticatorData=websafe_encode(clean),
        publicKey=websafe_encode(public.public_bytes(Encoding.DER, PublicFormat.SubjectPublicKeyInfo)),
        publicKeyAlgorithm=-7, transports=["usb"],
    )
    if properties:
        result["clientExtensionResults"] = {"credProps": {"rk": True}}
    return result


def perform(client, options, rp_id, properties, cancelled):
    create = isinstance(options, PublicKeyCredentialCreationOptions)
    if create:
        credential = client.make_credential(options, cancelled)
        auth = credential.response.attestation_object.auth_data
        require(auth.is_attested() and auth.credential_data.credential_id == credential.raw_id)
        require(all(item.id != credential.raw_id for item in options.exclude_credentials or []))
    else:
        selection = client.get_assertion(options, cancelled)
        require(len(selection.get_assertions()) == 1)
        credential = selection.get_response(0)
        auth = credential.response.authenticator_data
        require(not auth.is_attested() and credential.response.signature)
        if options.allow_credentials:
            require(any(item.id == credential.raw_id for item in options.allow_credentials))
        else:
            require(credential.response.user_handle)
    require(not cancelled.is_set() and 0 < len(credential.raw_id) <= 1023)
    require(auth.is_user_present() and auth.is_user_verified() and not auth.has_extension_data())
    require(auth.rp_id_hash == sha256(rp_id.encode()))
    return registration(credential, properties) if create else dict(credential)


def main():
    try:
        request = json.loads(sys.stdin.buffer.readline(131073))
        origin, rp_id = request["origin"], request["rp"]
        collector = DefaultClientDataCollector(origin)
        collector.verify_rp_id(rp_id, origin)
        data = request["options"]
        properties = data.get("extensions", {}).get("credProps") is True
        options = options_for(request["operation"], data, rp_id)
    except Exception:
        sys.exit(2)

    print("ready", flush=True)
    if sys.stdin.buffer.readline(4) != b"ok\n":
        return
    cancelled = threading.Event()

    def watch_pipe():
        os.read(0, 1)
        cancelled.set()
        signal.alarm(2)

    threading.Thread(target=watch_pipe, daemon=True).start()
    devices = CtapHidDevice.list_devices()
    device = next(devices, None)
    if device is None:
        sys.exit(3)
    with device:
        other = next(devices, None)
        if other is not None:
            other.close()
            sys.exit(3)
        client = Fido2Client(device, collector, extensions=[])
        if not (client.info.options.get("uv") and client.info.options.get("rk")):
            sys.exit(4)
        require(not cancelled.is_set())
        print("touch", flush=True)
        result = perform(client, options, rp_id, properties, cancelled)
        print(json.dumps(result, separators=(",", ":")), flush=True)


if __name__ == "__main__":
    try:
        main()
    except Exception:
        sys.exit(5)
