# Canopy sync server

`canopy-sync-server` is a multi-user, self-hostable sync server for Canopy. It stores one append-only stream of opaque encrypted envelopes per device and separate encrypted images per account in a single SQLite database. The server never receives passwords, wrapping keys, or account keys, and it cannot read anyone's browsing.

## Provide a default server

One server can serve many people. Run the server on a host with persistent storage, terminate HTTPS at a reverse proxy and use the final URL. Clients do not follow HTTP redirects. Keep backups of the data directory, including `server.secret`, and test restoring them before inviting users.

Set `CANOPY_SYNC_SERVER` to your public HTTPS base URL **when building the clients**. For example, run `CANOPY_SYNC_SERVER=https://sync.example.org cargo build --locked --bin canopy`. Set the same variable for the Android build. The address appears on new profiles and people can replace it. A missing or invalid preset leaves the address blank. No server is contacted until setup. Keep the public address stable. A sync code checks the original address, including any port and base path.

Code-based setup uses the existing v1 protocol. Administrators see a random login such as `cs1-<32 hex digits>@sync.invalid` in the email column. Use this identifier for quota and account administration. It cannot receive email. The server never receives the reusable sync code. An administrator reset cannot recover the code or its encrypted data. The same invite, signup and storage policies apply to both kinds of login.

QR pairing for sync code groups uses ordinary v1 sign-in. To enable **Replace sync code**, update the server binary and allow `POST /v1/sync-code` through your reverse proxy. No database migration is needed. Older servers support QR pairing only for sync code groups.

For email accounts, update the server and allow `POST /v1/pairings` and `POST /v1/pairings/redeem`. The signed-in client encrypts its account key with a fresh wrapping key that travels only in the QR. The server issues a random ticket and temporarily stores its hash and the encrypted key. Keep request and response bodies out of logs. Both calls must reach the same server process. Restarting it discards outstanding tickets.

A ticket expires after 60 seconds. A new ticket from the same session supersedes it. Redemption checks the email, issuing session, credential version and device limit before consuming the ticket and registering a new device in one transaction. Password sign-in, recovery keys and existing devices stay unchanged.

Rotation changes the sign-in secret, rewraps the same account key and revokes other sessions. In the same transaction it removes any recovery key and outstanding recovery tokens for that account. The email password route preserves recovery keys. Clients never fall back to that route for rotation. Rotation does not re-encrypt old items or erase downloaded copies.

## Encrypted image storage

The server upgrades existing databases to schema v3 on startup. Allow `PUT`, `GET`, and `DELETE` on `/v1/assets/{id}` through the reverse proxy. Set its upload limit for this route to at least 33,554,688 bytes (32 MiB plus 256 bytes). The stream setting `max_body_bytes` applies only to stream uploads.

Each request requires a bearer token and the current `X-Canopy-Epoch`. Asset IDs consist of 64 lowercase hexadecimal characters. Different accounts can use the same ID for different images. Invalid IDs and missing or malformed epochs return `400`. A stale epoch returns `410`.

| Method | Result |
| --- | --- |
| `PUT` | Accepts a nonempty raw ciphertext body. Returns `201` on creation or `200` for an existing ID. Retries keep the first ciphertext even if the client used a new nonce. Oversized bodies return `413`. |
| `GET` | Returns `200` with the ciphertext as `application/octet-stream` or `404` if absent. |
| `DELETE` | Frees the stored bytes and returns `204`, including when the ID is already absent. |

Each account gets a separate `quota_bytes` allowance for image ciphertext. Streams and devices keep their existing allowance. With the default quota, each account can use 256 MiB in each category, plus SQLite overhead. The `set-quota` command changes both limits. A new image that exceeds its limit returns `507`. Stream pages and the account's `used_bytes` exclude images.

A wipe reset or account deletion removes the account's images. Recovery with the same account key preserves them.

## Operator visibility and threat model

An operator who reads the database or watches traffic can see:

- Email addresses or random login identifiers and account creation times.
- Device counts, device ULIDs (which encode creation time), and retirement times.
- Encrypted item sizes, upload times, and whether two uploads to the same sequence number had equal plaintext digests.
- Opaque asset IDs, ciphertext sizes, and requests for the same asset.
- Per-account KDF parameters, salts, Argon2id hashes of `auth_key`, wrapped account keys, and client IP addresses.

An operator cannot see:

- URLs, page titles, tree structure, read marks, or Later marks.
- Device names (sealed with a key derived from the account key).
- Page counts or which pages changed in a batch.

Clients verify sequence numbers through AEAD associated data, so clients detect sequence gaps. Clients cannot detect a malicious server that withholds new items or replays an older snapshot. That trust model matches Firefox Sync.

## Run a local server

Build the binary from the repository root:

```sh
cargo build -p canopy-sync-server
```

Initialize a data directory and start the server on loopback:

```sh
DATA_DIR=$(mktemp -d)
BIN=target/debug/canopy-sync-server

$BIN init --data-dir "$DATA_DIR" --listen 127.0.0.1:8787 --public-url http://127.0.0.1:8787
$BIN serve --data-dir "$DATA_DIR"
```

The default registration mode is `invite`. Pass `--signup open` to `init` or set `signup = "open"` in `config.toml` for open registration, or `signup = "closed"` to block new accounts. In `open` mode, `POST /v1/accounts` returns `409 Conflict` when an email is already registered (matching Firefox Accounts and most services); both `prelogin` and sign-up are rate-limited per IP and per email, and email-confirmed enrollment is deferred to a later PR.

Place a reverse proxy such as `tailscale serve` or Caddy in front of `127.0.0.1:8787` to terminate TLS in production. When running behind a reverse proxy, list the proxy's peer address in `trusted_proxies` in `config.toml` (for example `trusted_proxies = ["127.0.0.1", "::1"]`) so per-IP rate limits use the client address from `X-Forwarded-For` instead of grouping every user under the proxy's address. Requests from peers not in `trusted_proxies` ignore `X-Forwarded-For`.

## Admin commands

Run admin commands against the same `--data-dir` (or set `CANOPY_SYNC_DATA_DIR`):

```sh
$BIN invite --data-dir "$DATA_DIR" --count 1
$BIN list-accounts --data-dir "$DATA_DIR"
$BIN reset-code --data-dir "$DATA_DIR" alice@example.com
$BIN set-quota --data-dir "$DATA_DIR" alice@example.com 512M
$BIN delete-account --data-dir "$DATA_DIR" alice@example.com
```

## Curl walkthrough

This walkthrough exercises health, prelogin, invite sign-up, device metadata, stream upload, idempotent resend, stream polling, account listing, and sign-out against a local server.

Start the server in one terminal and keep `DATA_DIR` and `BIN` set in a second terminal:

```sh
BASE=http://127.0.0.1:8787
INVITE=$($BIN invite --data-dir "$DATA_DIR")
```

1. Check health:

```sh
curl -fsS "$BASE/v1/health"
```

Expected output is `{"ok":true}`.

2. Request prelogin parameters for an unregistered email (returns a stable fake salt):

```sh
curl -fsS -X POST "$BASE/v1/prelogin" \
	-H 'content-type: application/json' \
	-d '{"email":"alice@example.com"}'
```

3. Sign up with the invite code (using base64url values for keys, account ID, and salt):

```sh
ACCOUNT_ID=$(head -c 16 /dev/urandom | base64 | tr '+/' '-_' | tr -d '=\n')
SALT=$(head -c 16 /dev/urandom | base64 | tr '+/' '-_' | tr -d '=\n')
AUTH_KEY=$(head -c 32 /dev/urandom | base64 | tr '+/' '-_' | tr -d '=\n')
WRAPPED_KEY=$(head -c 73 /dev/urandom | base64 | tr '+/' '-_' | tr -d '=\n')
DEVICE_A=01J00000000000000000000001

SIGNUP=$(curl -fsS -X POST "$BASE/v1/accounts" \
	-H 'content-type: application/json' \
	-d "{
		\"email\":\"alice@example.com\",
		\"kdf\":{\"alg\":\"argon2id\",\"m_kib\":65536,\"t\":3,\"p\":1,\"salt\":\"$SALT\"},
		\"auth_key\":\"$AUTH_KEY\",
		\"wrapped_key\":\"$WRAPPED_KEY\",
		\"account_id\":\"$ACCOUNT_ID\",
		\"device_id\":\"$DEVICE_A\",
		\"invite\":\"$INVITE\"
	}")
TOKEN_A=$(printf '%s' "$SIGNUP" | python3 -c 'import json,sys; print(json.load(sys.stdin)["token"])')
```

4. Upload sealed device metadata for device A:

```sh
SEALED_META=$(printf 'opaque-sealed-meta' | base64 | tr '+/' '-_' | tr -d '=\n')
curl -fsS -o /dev/null -w '%{http_code}\n' -X PUT "$BASE/v1/devices/$DEVICE_A/meta" \
	-H "authorization: Bearer $TOKEN_A" \
	-H 'content-type: application/json' \
	-d "{\"meta\":\"$SEALED_META\"}"
```

Expected status is `204`.

5. Upload batch 1 and resend it with different envelope bytes and the same digest:

```sh
DIGEST=$(head -c 32 /dev/urandom | base64 | tr '+/' '-_' | tr -d '=\n')
curl -fsS -o /dev/null -w '%{http_code}\n' -X PUT "$BASE/v1/streams/$DEVICE_A/batches/1" \
	-H "authorization: Bearer $TOKEN_A" \
	-H 'X-Canopy-Epoch: 1' \
	-H "X-Canopy-Digest: $DIGEST" \
	--data-binary 'opaque-envelope-attempt-1'

curl -fsS -o /dev/null -w '%{http_code}\n' -X PUT "$BASE/v1/streams/$DEVICE_A/batches/1" \
	-H "authorization: Bearer $TOKEN_A" \
	-H 'X-Canopy-Epoch: 1' \
	-H "X-Canopy-Digest: $DIGEST" \
	--data-binary 'opaque-envelope-attempt-2-new-nonce'
```

Expected statuses are `201` on the first upload and `200` on the resend.

6. Sign in a second device and poll streams to read device A's batch:

```sh
DEVICE_B=01J00000000000000000000002
SIGNIN=$(curl -fsS -X POST "$BASE/v1/sessions" \
	-H 'content-type: application/json' \
	-d "{\"email\":\"alice@example.com\",\"auth_key\":\"$AUTH_KEY\",\"device_id\":\"$DEVICE_B\"}")
TOKEN_B=$(printf '%s' "$SIGNIN" | python3 -c 'import json,sys; print(json.load(sys.stdin)["token"])')

curl -fsS "$BASE/v1/streams?wait=0" -H "authorization: Bearer $TOKEN_B"
```

The response lists `items` containing device A's batch at `seq: 1`, `devices` with both devices, and `own.head: 0`.

7. Inspect account state and sign out device A:

```sh
curl -fsS "$BASE/v1/account" -H "authorization: Bearer $TOKEN_B"
curl -fsS -o /dev/null -w '%{http_code}\n' -X DELETE "$BASE/v1/sessions/current" \
	-H "authorization: Bearer $TOKEN_A"
```

Expected sign-out status is `204`. Device A's token is revoked, its device entry shows `retired: true`, and its stream stays readable for device B.

8. Verify operator account listing:

```sh
$BIN list-accounts --data-dir "$DATA_DIR"
```
