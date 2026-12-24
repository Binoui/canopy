use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::process::Command;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use argon2::{Algorithm, Argon2, Params, Version};
use canopy_sync_server::config::{
    Config, ConfigFile, RateLimitConfig, RateLimitRule, ServerHashParams, SignupMode,
};
use canopy_sync_server::crypto::ServerSecret;
use canopy_sync_server::rate_limit::{LimitBucket, RateLimiter};
use canopy_sync_server::routes::AppState;
use canopy_sync_server::store::{Store, DEVICE_ROW_OVERHEAD_BYTES, ITEM_ROW_OVERHEAD_BYTES};
use canopy_sync_wire::{
    AccountView, BatchPlain, Credentials, DeviceHello, DeviceMetaPut, ErrorBody, HealthView,
    KdfInfo, PasswordChange, Prelogin, Rebind, Rebound, RecoveryBegin, RecoveryBegun,
    RecoveryReset, RecoverySet, Reset, ResetBegin, ResetBegun, ResetRequest, Session, SignIn,
    SignUp, SignedUp, StreamsPage, ERROR_CODE_INVALID_CREDENTIALS, ERROR_CODE_PASSWORD_CHANGED,
    HEADER_COVERS, HEADER_DIGEST, HEADER_EPOCH, KDF_ALG_ARGON2ID, KIND_BATCH, KIND_SNAPSHOT,
};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use data_encoding::BASE64URL_NOPAD;
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use rusqlite::Connection;
use sha2::Sha256;
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use ulid::Ulid;
use url::Url;

type HmacSha256 = Hmac<Sha256>;

const ENVELOPE_VERSION: u8 = 1;

struct TestServer {
    base_url: String,
    dir: TempDir,
    store: Store,
    shutdown: Option<oneshot::Sender<()>>,
    handle: Option<JoinHandle<()>>,
}

impl TestServer {
    fn start(configure: impl FnOnce(&mut Config, &mut usize)) -> Self {
        let dir = TempDir::new().expect("create temp dir");
        let mut config = Config::from_parts(
            dir.path().to_path_buf(),
            ConfigFile {
                listen: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
                public_url: Url::parse("http://127.0.0.1:0").unwrap(),
                signup: SignupMode::Open,
                quota_bytes: 256 * 1024 * 1024,
                max_body_bytes: 4 * 1024 * 1024,
                rate_limit: RateLimitConfig {
                    prelogin_per_ip: RateLimitRule {
                        capacity: 1000,
                        window_secs: 60,
                    },
                    prelogin_per_email: RateLimitRule {
                        capacity: 1000,
                        window_secs: 60,
                    },
                    signup_per_ip: RateLimitRule {
                        capacity: 1000,
                        window_secs: 60,
                    },
                    signup_per_email: RateLimitRule {
                        capacity: 1000,
                        window_secs: 60,
                    },
                    signin_per_ip: RateLimitRule {
                        capacity: 1000,
                        window_secs: 60,
                    },
                    signin_per_email: RateLimitRule {
                        capacity: 1000,
                        window_secs: 60,
                    },
                    reset_per_ip: RateLimitRule {
                        capacity: 1000,
                        window_secs: 60,
                    },
                    reset_per_email: RateLimitRule {
                        capacity: 1000,
                        window_secs: 60,
                    },
                },
                limits: Default::default(),
                trusted_proxies: Vec::new(),
            },
        );
        config.server_hash = ServerHashParams {
            m_kib: 256,
            t: 1,
            p: 1,
        };

        let mut page_budget = canopy_sync_server::store::STREAMS_PAGE_BUDGET_BYTES;
        configure(&mut config, &mut page_budget);

        let store = Store::open(&config.db_path()).expect("open test store");
        let secret = ServerSecret::load_or_create(&config.secret_path()).expect("create secret");
        let mut state = AppState::new(config, store.clone(), secret).expect("build app state");
        state.streams_page_budget_bytes = page_budget;

        let (addr_tx, addr_rx) = oneshot::channel::<SocketAddr>();
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

        let handle = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("build tokio runtime");
            rt.block_on(async move {
                let listener = TcpListener::bind("127.0.0.1:0")
                    .await
                    .expect("bind ephemeral port");
                let bound = listener.local_addr().expect("local addr");
                let _ = addr_tx.send(bound);
                canopy_sync_server::serve(listener, state, async {
                    let _ = shutdown_rx.await;
                })
                .await
                .expect("serve exited cleanly");
            });
        });

        let bound = addr_rx.blocking_recv().expect("receive bound address");
        Self {
            base_url: format!("http://{bound}"),
            dir,
            store,
            shutdown: Some(shutdown_tx),
            handle: Some(handle),
        }
    }

    fn start_open() -> Self {
        Self::start(|_, _| {})
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    fn db_path(&self) -> std::path::PathBuf {
        self.dir.path().join("sync.sqlite3")
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn http_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .into()
}

fn rand_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).expect("getrandom");
    out
}

fn new_ulid() -> String {
    Ulid::new().to_string()
}

fn hkdf_32(ikm: &[u8], info: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    Hkdf::<Sha256>::new(None, ikm)
        .expand(info, &mut out)
        .expect("hkdf expand");
    out
}

fn stretch(password: &str, kdf: &KdfInfo) -> [u8; 32] {
    let salt = BASE64URL_NOPAD.decode(kdf.salt.as_bytes()).unwrap();
    let params = Params::new(256, 1, 1, Some(32)).unwrap();
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = [0u8; 32];
    argon
        .hash_password_into(password.as_bytes(), &salt, &mut out)
        .unwrap();
    out
}

fn split_stretched(stretched: &[u8; 32]) -> ([u8; 32], [u8; 32]) {
    (
        hkdf_32(stretched, b"canopy-sync/v1/auth"),
        hkdf_32(stretched, b"canopy-sync/v1/wrap"),
    )
}

fn split_recovery(secret: &[u8; 20]) -> ([u8; 32], [u8; 32]) {
    (
        hkdf_32(secret, b"canopy-sync/v1/recovery-auth"),
        hkdf_32(secret, b"canopy-sync/v1/recovery-wrap"),
    )
}

fn push_field(aad: &mut Vec<u8>, bytes: &[u8]) {
    aad.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    aad.extend_from_slice(bytes);
}

fn key_wrap_aad(domain: &[u8], account_id: &[u8; 16], epoch: u32) -> Vec<u8> {
    let mut aad = Vec::new();
    push_field(&mut aad, domain);
    aad.push(ENVELOPE_VERSION);
    push_field(&mut aad, account_id);
    aad.extend_from_slice(&epoch.to_be_bytes());
    aad
}

fn stream_aad(account_id: &[u8; 16], epoch: u32, device_id: &str, kind: &str, seq: u64) -> Vec<u8> {
    let dev_bytes = device_id.parse::<Ulid>().unwrap().to_bytes();
    let mut aad = Vec::new();
    push_field(&mut aad, b"canopy-sync/v1/stream");
    aad.push(ENVELOPE_VERSION);
    push_field(&mut aad, account_id);
    aad.extend_from_slice(&epoch.to_be_bytes());
    push_field(&mut aad, &dev_bytes);
    push_field(&mut aad, kind.as_bytes());
    aad.extend_from_slice(&seq.to_be_bytes());
    aad
}

fn device_meta_aad(account_id: &[u8; 16], device_id: &str) -> Vec<u8> {
    let dev_bytes = device_id.parse::<Ulid>().unwrap().to_bytes();
    let mut aad = Vec::new();
    push_field(&mut aad, b"canopy-sync/v1/device-meta");
    aad.push(ENVELOPE_VERSION);
    push_field(&mut aad, account_id);
    push_field(&mut aad, &dev_bytes);
    aad
}

fn aead_seal(key: &[u8; 32], aad: &[u8], plaintext: &[u8]) -> Vec<u8> {
    let nonce = rand_bytes::<24>();
    let cipher = XChaCha20Poly1305::new(key.into());
    let ct = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .unwrap();
    let mut out = Vec::with_capacity(1 + 24 + ct.len());
    out.push(ENVELOPE_VERSION);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    out
}

fn aead_open(key: &[u8; 32], aad: &[u8], envelope: &[u8]) -> Vec<u8> {
    assert_eq!(envelope[0], ENVELOPE_VERSION);
    let cipher = XChaCha20Poly1305::new(key.into());
    cipher
        .decrypt(
            XNonce::from_slice(&envelope[1..25]),
            Payload {
                msg: &envelope[25..],
                aad,
            },
        )
        .expect("AEAD open must succeed")
}

fn hmac_digest(digest_key: &[u8; 32], plaintext: &[u8]) -> String {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(digest_key).unwrap();
    mac.update(plaintext);
    BASE64URL_NOPAD.encode(&mac.finalize().into_bytes())
}

fn seal_batch(
    account_key: &[u8; 32],
    account_id: &[u8; 16],
    epoch: u32,
    device_id: &str,
    kind: &str,
    seq: u64,
    plaintext: &[u8],
) -> (Vec<u8>, String) {
    let stream_key = hkdf_32(account_key, b"canopy-sync/v1/streams");
    let digest_key = hkdf_32(account_key, b"canopy-sync/v1/digest");
    let compressed = miniz_oxide::deflate::compress_to_vec(plaintext, 6);
    let aad = stream_aad(account_id, epoch, device_id, kind, seq);
    let env = aead_seal(&stream_key, &aad, &compressed);
    let digest = hmac_digest(&digest_key, plaintext);
    (env, digest)
}

fn open_batch(
    account_key: &[u8; 32],
    account_id: &[u8; 16],
    epoch: u32,
    device_id: &str,
    kind: &str,
    seq: u64,
    envelope: &[u8],
) -> Vec<u8> {
    let stream_key = hkdf_32(account_key, b"canopy-sync/v1/streams");
    let aad = stream_aad(account_id, epoch, device_id, kind, seq);
    let compressed = aead_open(&stream_key, &aad, envelope);
    miniz_oxide::inflate::decompress_to_vec(&compressed).unwrap()
}

fn fast_kdf() -> KdfInfo {
    KdfInfo {
        alg: KDF_ALG_ARGON2ID.to_owned(),
        m_kib: canopy_sync_wire::DEFAULT_KDF_M_KIB,
        t: canopy_sync_wire::DEFAULT_KDF_T,
        p: canopy_sync_wire::DEFAULT_KDF_P,
        salt: BASE64URL_NOPAD.encode(&rand_bytes::<16>()),
    }
}

struct SignedUpAccount {
    account_id_bytes: [u8; 16],
    account_id: String,
    account_key: [u8; 32],
    auth_key_b64: String,
    device_id: String,
    token: String,
}

fn sign_up_user(
    server: &TestServer,
    agent: &ureq::Agent,
    email: &str,
    password: &str,
    invite: Option<String>,
) -> SignedUpAccount {
    let kdf = fast_kdf();
    let stretched = stretch(password, &kdf);
    let (auth_key, wrap_key) = split_stretched(&stretched);
    let account_id_bytes = rand_bytes::<16>();
    let account_id = BASE64URL_NOPAD.encode(&account_id_bytes);
    let account_key = rand_bytes::<32>();
    let wrapped = aead_seal(
        &wrap_key,
        &key_wrap_aad(b"canopy-sync/v1/key", &account_id_bytes, 1),
        &account_key,
    );
    let device_id = new_ulid();
    let auth_key_b64 = BASE64URL_NOPAD.encode(&auth_key);

    let req = SignUp {
        email: email.to_owned(),
        kdf,
        auth_key: auth_key_b64.clone(),
        wrapped_key: BASE64URL_NOPAD.encode(&wrapped),
        account_id: account_id.clone(),
        device_id: device_id.clone(),
        invite,
    };
    let mut resp = agent
        .post(&server.url("/v1/accounts"))
        .send_json(&req)
        .unwrap();
    assert_eq!(resp.status().as_u16(), 201, "sign-up must return 201");
    let body: SignedUp = resp.body_mut().read_json().unwrap();
    assert_eq!(body.key_epoch, 1);

    SignedUpAccount {
        account_id_bytes,
        account_id,
        account_key,
        auth_key_b64,
        device_id,
        token: body.token,
    }
}

fn sign_in_device(
    server: &TestServer,
    agent: &ureq::Agent,
    email: &str,
    auth_key_b64: &str,
    device_id: &str,
) -> Session {
    let mut resp = agent
        .post(&server.url("/v1/sessions"))
        .send_json(&SignIn {
            email: email.to_owned(),
            auth_key: auth_key_b64.to_owned(),
            device_id: device_id.to_owned(),
        })
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200, "sign-in must return 200");
    resp.body_mut().read_json().unwrap()
}

fn put_item(
    server: &TestServer,
    agent: &ureq::Agent,
    creds: (&str, &str),
    slot: (&str, u64, u32),
    digest: &str,
    body: &[u8],
) -> u16 {
    let (token, device_id) = creds;
    let (kind, seq, epoch) = slot;
    let path = match kind {
        KIND_SNAPSHOT => format!("/v1/streams/{device_id}/snapshot/{seq}"),
        _ => format!("/v1/streams/{device_id}/batches/{seq}"),
    };
    agent
        .put(&server.url(&path))
        .header("authorization", &format!("Bearer {token}"))
        .header(HEADER_EPOCH, &epoch.to_string())
        .header(HEADER_DIGEST, digest)
        .send(body)
        .unwrap()
        .status()
        .as_u16()
}

fn get_streams(server: &TestServer, agent: &ureq::Agent, token: &str, query: &str) -> StreamsPage {
    let mut resp = agent
        .get(&server.url(&format!("/v1/streams{query}")))
        .header("authorization", &format!("Bearer {token}"))
        .call()
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    resp.body_mut().read_json().unwrap()
}

#[test]
fn health_and_prelogin_fake_salt_are_stable() {
    let server = TestServer::start_open();
    let agent = http_agent();

    let mut health = agent.get(&server.url("/v1/health")).call().unwrap();
    assert_eq!(health.status().as_u16(), 200);
    let view: HealthView = health.body_mut().read_json().unwrap();
    assert!(view.ok);

    let mut r1 = agent
        .post(&server.url("/v1/prelogin"))
        .send_json(&Prelogin {
            email: "nobody@example.com".to_owned(),
        })
        .unwrap();
    assert_eq!(r1.status().as_u16(), 200);
    let k1: KdfInfo = r1.body_mut().read_json().unwrap();

    let mut r2 = agent
        .post(&server.url("/v1/prelogin"))
        .send_json(&Prelogin {
            email: "NOBODY@example.com".to_owned(),
        })
        .unwrap();
    let k2: KdfInfo = r2.body_mut().read_json().unwrap();
    assert_eq!(k1, k2, "fake salt must be deterministic for unknown emails");
    assert_eq!(k1.alg, KDF_ALG_ARGON2ID);
    assert_eq!(
        BASE64URL_NOPAD.decode(k1.salt.as_bytes()).unwrap().len(),
        16
    );

    let mut r3 = agent
        .post(&server.url("/v1/prelogin"))
        .send_json(&Prelogin {
            email: "other@example.com".to_owned(),
        })
        .unwrap();
    let k3: KdfInfo = r3.body_mut().read_json().unwrap();
    assert_ne!(
        k1.salt, k3.salt,
        "different unknown emails get different salts"
    );

    let real_kdf = fast_kdf();
    let stretched = stretch("pw", &real_kdf);
    let (auth_key, wrap_key) = split_stretched(&stretched);
    let acct_bytes = rand_bytes::<16>();
    let wrapped = aead_seal(
        &wrap_key,
        &key_wrap_aad(b"canopy-sync/v1/key", &acct_bytes, 1),
        &rand_bytes::<32>(),
    );
    let resp = agent
        .post(&server.url("/v1/accounts"))
        .send_json(&SignUp {
            email: "alice@example.com".to_owned(),
            kdf: real_kdf.clone(),
            auth_key: BASE64URL_NOPAD.encode(&auth_key),
            wrapped_key: BASE64URL_NOPAD.encode(&wrapped),
            account_id: BASE64URL_NOPAD.encode(&acct_bytes),
            device_id: new_ulid(),
            invite: None,
        })
        .unwrap();
    assert_eq!(resp.status().as_u16(), 201);

    let mut real_pre = agent
        .post(&server.url("/v1/prelogin"))
        .send_json(&Prelogin {
            email: "ALICE@EXAMPLE.COM".to_owned(),
        })
        .unwrap();
    let returned: KdfInfo = real_pre.body_mut().read_json().unwrap();
    assert_eq!(returned, real_kdf);
}

#[test]
fn signup_modes_and_collisions_enforced() {
    let agent = http_agent();

    let invite_server = TestServer::start(|cfg, _| {
        cfg.signup = SignupMode::Invite;
    });
    let codes = invite_server.store.create_invites(1).unwrap();
    let code = codes[0].clone();

    let make_signup =
        |email: &str, account_id: String, device_id: String, invite: Option<String>| {
            let kdf = fast_kdf();
            let (auth_key, wrap_key) = split_stretched(&stretch("pw", &kdf));
            let acct_bytes: [u8; 16] = BASE64URL_NOPAD
                .decode(account_id.as_bytes())
                .unwrap()
                .try_into()
                .unwrap();
            let wrapped = aead_seal(
                &wrap_key,
                &key_wrap_aad(b"canopy-sync/v1/key", &acct_bytes, 1),
                &rand_bytes::<32>(),
            );
            SignUp {
                email: email.to_owned(),
                kdf,
                auth_key: BASE64URL_NOPAD.encode(&auth_key),
                wrapped_key: BASE64URL_NOPAD.encode(&wrapped),
                account_id,
                device_id,
                invite,
            }
        };

    let acct_id = BASE64URL_NOPAD.encode(&rand_bytes::<16>());
    let dev1 = new_ulid();
    let no_invite = agent
        .post(&invite_server.url("/v1/accounts"))
        .send_json(make_signup(
            "alice@example.com",
            acct_id.clone(),
            dev1.clone(),
            None,
        ))
        .unwrap();
    assert_eq!(no_invite.status().as_u16(), 403);

    let bad_invite = agent
        .post(&invite_server.url("/v1/accounts"))
        .send_json(make_signup(
            "alice@example.com",
            acct_id.clone(),
            dev1.clone(),
            Some("wrong-code".to_owned()),
        ))
        .unwrap();
    assert_eq!(bad_invite.status().as_u16(), 403);

    let signup_req = make_signup(
        "alice@example.com",
        acct_id.clone(),
        dev1.clone(),
        Some(code.clone()),
    );
    let alice_auth = signup_req.auth_key.clone();
    let ok = agent
        .post(&invite_server.url("/v1/accounts"))
        .send_json(&signup_req)
        .unwrap();
    assert_eq!(ok.status().as_u16(), 201);

    let reused_invite = agent
        .post(&invite_server.url("/v1/accounts"))
        .send_json(make_signup(
            "bob@example.com",
            BASE64URL_NOPAD.encode(&rand_bytes::<16>()),
            new_ulid(),
            Some(code),
        ))
        .unwrap();
    assert_eq!(reused_invite.status().as_u16(), 403);

    let extra_codes = invite_server.store.create_invites(2).unwrap();
    let acct_clash = agent
        .post(&invite_server.url("/v1/accounts"))
        .send_json(make_signup(
            "bob@example.com",
            acct_id,
            new_ulid(),
            Some(extra_codes[0].clone()),
        ))
        .unwrap();
    assert_eq!(acct_clash.status().as_u16(), 409);

    let email_clash = agent
        .post(&invite_server.url("/v1/accounts"))
        .send_json(make_signup(
            "ALICE@example.com",
            BASE64URL_NOPAD.encode(&rand_bytes::<16>()),
            new_ulid(),
            Some(extra_codes[1].clone()),
        ))
        .unwrap();
    assert_eq!(email_clash.status().as_u16(), 409);

    let reused_dev = agent
        .post(&invite_server.url("/v1/sessions"))
        .send_json(&SignIn {
            email: "alice@example.com".to_owned(),
            auth_key: alice_auth,
            device_id: dev1,
        })
        .unwrap();
    assert_eq!(
        reused_dev.status().as_u16(),
        200,
        "the account's own active device signs in again as itself"
    );

    let closed_server = TestServer::start(|cfg, _| {
        cfg.signup = SignupMode::Closed;
    });
    let closed_code = closed_server
        .store
        .create_invites(1)
        .unwrap()
        .pop()
        .unwrap();
    let closed_resp = agent
        .post(&closed_server.url("/v1/accounts"))
        .send_json(make_signup(
            "charlie@example.com",
            BASE64URL_NOPAD.encode(&rand_bytes::<16>()),
            new_ulid(),
            Some(closed_code),
        ))
        .unwrap();
    assert_eq!(closed_resp.status().as_u16(), 403);
}

fn asset_url(server: &TestServer, digit: &str) -> String {
    server.url(&format!("/v1/assets/{}", digit.repeat(64)))
}

fn asset(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    token: &str,
    epoch: &str,
    body: &[u8],
) -> ureq::http::Response<ureq::Body> {
    let mut request = ureq::http::Request::builder().method(method).uri(url);
    if !token.is_empty() {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    if !epoch.is_empty() {
        request = request.header(HEADER_EPOCH, epoch);
    }
    if method == "PUT" {
        agent.run(request.body(body).unwrap()).unwrap()
    } else {
        agent.run(request.body(()).unwrap()).unwrap()
    }
}

#[test]
fn assets_keep_first_ciphertext_across_devices_and_isolate_accounts() {
    let server = TestServer::start_open();
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "alice@example.com", "pw", None);
    let peer = sign_in_device(
        &server,
        &agent,
        "alice@example.com",
        &alice.auth_key_b64,
        &new_ulid(),
    );
    let bob = sign_up_user(&server, &agent, "bob@example.com", "pw", None);
    let url = asset_url(&server, "a");
    let put = |token: &str, body: &[u8]| asset(&agent, "PUT", &url, token, "1", body).status();
    let get = |token: &str| asset(&agent, "GET", &url, token, "1", &[]);
    let first = b"\xff\0sealed";
    assert_eq!(put(&alice.token, first), 201);
    assert_eq!(put(&peer.token, b"fresh nonce"), 200);
    assert_eq!(get(&bob.token).status(), 404);
    assert_eq!(put(&bob.token, b"bob"), 201);
    let mut response = get(&peer.token);
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.headers()["content-type"],
        "application/octet-stream"
    );
    assert_eq!(response.body_mut().read_to_vec().unwrap(), first);
    let page = get_streams(&server, &agent, &peer.token, "?wait=0");
    assert!(page.items.is_empty());
    assert_eq!(page.own.head, 0);

    for _ in 0..2 {
        assert_eq!(
            asset(&agent, "DELETE", &url, &peer.token, "1", &[]).status(),
            204
        );
    }
    assert_eq!(get(&alice.token).status(), 404);
    assert_eq!(get(&bob.token).body_mut().read_to_vec().unwrap(), b"bob");
    server.store.delete_account("bob@example.com").unwrap();
    let conn = Connection::open(server.db_path()).unwrap();
    let remaining: i64 = conn
        .query_row("SELECT COUNT(*) FROM assets", [], |row| row.get(0))
        .unwrap();
    assert_eq!(remaining, 0);
}

#[test]
fn assets_require_valid_id_active_session_and_current_epoch() {
    let server = TestServer::start_open();
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "alice@example.com", "pw", None);
    let url = asset_url(&server, "0");
    for method in ["PUT", "GET", "DELETE"] {
        let status = |url: &str, token: &str, epoch: &str| {
            asset(&agent, method, url, token, epoch, b"x").status()
        };
        assert_eq!(status(&url, "", "1"), 401);
        assert_eq!(status(&url, &alice.token, ""), 400);
        assert_eq!(status(&url, &alice.token, "invalid"), 400);
        assert_eq!(status(&url, &alice.token, "2"), 410);
        for id in [
            "a".repeat(63),
            "a".repeat(65),
            "A".repeat(64),
            "g".repeat(64),
        ] {
            let bad_url = server.url(&format!("/v1/assets/{id}"));
            assert_eq!(status(&bad_url, &alice.token, "1"), 400);
        }
    }
    let signed_out = agent
        .delete(&server.url("/v1/sessions/current"))
        .header("authorization", format!("Bearer {}", alice.token))
        .call()
        .unwrap();
    assert_eq!(signed_out.status(), 204);
    for method in ["PUT", "GET", "DELETE"] {
        assert_eq!(
            asset(&agent, method, &url, &alice.token, "1", b"x").status(),
            401
        );
    }
}

#[test]
fn asset_quota_is_independent_of_streams_and_refunded_once() {
    let server = TestServer::start(|cfg, _| cfg.quota_bytes = 1024);
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "alice@example.com", "pw", None);
    let a = asset_url(&server, "a");
    let b = asset_url(&server, "b");
    let put =
        |url: &str, size| asset(&agent, "PUT", url, &alice.token, "1", &vec![7; size]).status();
    assert_eq!(put(&a, 1024), 201);
    assert_eq!(put(&a, 100), 200);
    assert_eq!(put(&b, 1), 507);

    let stream = |seq| {
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, seq, 1),
            &BASE64URL_NOPAD.encode(&[1; 32]),
            &[9; 600],
        )
    };
    assert_eq!(stream(1), 201);
    assert_eq!(stream(2), 507);
    for _ in 0..2 {
        assert_eq!(
            asset(&agent, "DELETE", &a, &alice.token, "1", &[]).status(),
            204
        );
    }
    assert_eq!(put(&b, 1025), 507);
    assert_eq!(put(&b, 1024), 201);
    server.store.set_quota("alice@example.com", 512).unwrap();
    assert_eq!(put(&b, 512), 200);
    assert_eq!(put(&a, 1), 507);
}

#[test]
fn asset_body_limit_is_independent_of_stream_upload_limit() {
    let server = TestServer::start(|cfg, _| cfg.max_body_bytes = 1024);
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "alice@example.com", "pw", None);
    let url = asset_url(&server, "f");
    let put = |body: &[u8]| asset(&agent, "PUT", &url, &alice.token, "1", body).status();
    let max = 32 * 1024 * 1024 + 256;
    let bytes = vec![0x42; max + 1];
    assert_eq!(put(&[]), 400);
    assert_eq!(put(&bytes), 413);
    assert_eq!(put(&bytes[..max]), 201);
    let mut response = asset(&agent, "GET", &url, &alice.token, "1", &[]);
    assert_eq!(response.status(), 200);
    let downloaded = response
        .body_mut()
        .with_config()
        .limit(max as u64)
        .read_to_vec()
        .unwrap();
    assert!(downloaded == bytes[..max]);
}

#[test]
fn upload_idempotence_conflict_gap_epoch_and_body_limit() {
    let server = TestServer::start(|cfg, _| {
        cfg.max_body_bytes = 1024;
    });
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "alice@example.com", "pw", None);

    let plaintext = br#"{"format":1,"rows":[]}"#;
    let (env1, digest1) = seal_batch(
        &alice.account_key,
        &alice.account_id_bytes,
        1,
        &alice.device_id,
        KIND_BATCH,
        1,
        plaintext,
    );
    let (env1_resend, digest1_resend) = seal_batch(
        &alice.account_key,
        &alice.account_id_bytes,
        1,
        &alice.device_id,
        KIND_BATCH,
        1,
        plaintext,
    );
    assert_ne!(
        env1, env1_resend,
        "fresh random nonce produces different ciphertext bytes"
    );
    assert_eq!(
        digest1, digest1_resend,
        "same plaintext produces equal keyed digest"
    );

    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 1, 1),
            &digest1,
            &env1
        ),
        201
    );
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 1, 1),
            &digest1_resend,
            &env1_resend
        ),
        200
    );

    let (env1_diff, digest1_diff) = seal_batch(
        &alice.account_key,
        &alice.account_id_bytes,
        1,
        &alice.device_id,
        KIND_BATCH,
        1,
        br#"{"format":1,"rows":[["p:1","title",[1,0],"other"]]}"#,
    );
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 1, 1),
            &digest1_diff,
            &env1_diff
        ),
        409
    );

    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 3, 1),
            &digest1,
            &env1
        ),
        412
    );
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 2, 2),
            &digest1,
            &env1
        ),
        410
    );
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &new_ulid()),
            (KIND_BATCH, 1, 1),
            &digest1,
            &env1
        ),
        403
    );

    let oversized = vec![0xAB; 1025];
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 2, 1),
            &digest1,
            &oversized
        ),
        413
    );

    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 0, 1),
            &digest1,
            &env1
        ),
        400,
        "seq 0 must be rejected"
    );
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 2, 1),
            &digest1,
            b""
        ),
        400,
        "empty upload body must be rejected"
    );
    assert_eq!(
        agent
            .put(&server.url(&format!("/v1/streams/{}/batches/2", alice.device_id)))
            .header("authorization", &format!("Bearer {}", alice.token))
            .header(HEADER_DIGEST, &digest1)
            .send(&env1)
            .unwrap()
            .status()
            .as_u16(),
        400,
        "missing X-Canopy-Epoch header must be rejected"
    );
    assert_eq!(
        agent
            .put(&server.url(&format!("/v1/streams/{}/batches/2", alice.device_id)))
            .header("authorization", &format!("Bearer {}", alice.token))
            .header(HEADER_EPOCH, "1")
            .send(&env1)
            .unwrap()
            .status()
            .as_u16(),
        400,
        "missing X-Canopy-Digest header must be rejected"
    );

    let own_page = get_streams(&server, &agent, &alice.token, "?wait=0");
    assert_eq!(own_page.own.head, 1);
    assert_eq!(own_page.own.digests, vec![(1, digest1.clone())]);

    let own_after = get_streams(
        &server,
        &agent,
        &alice.token,
        &format!("?since={}:1&wait=0", alice.device_id),
    );
    assert_eq!(own_after.own.head, 1);
    assert!(own_after.own.digests.is_empty());
}

#[test]
fn snapshot_replaces_prior_items_and_paginates() {
    let server = TestServer::start(|_, page_budget| {
        *page_budget = 120;
    });
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "alice@example.com", "pw", None);

    for seq in 1..=3 {
        let body = vec![seq as u8; 80];
        let digest = BASE64URL_NOPAD.encode(&[seq as u8; 32]);
        assert_eq!(
            put_item(
                &server,
                &agent,
                (&alice.token, &alice.device_id),
                (KIND_BATCH, seq, 1),
                &digest,
                &body
            ),
            201
        );
    }

    let snap_body = vec![0x44; 90];
    let snap_digest = BASE64URL_NOPAD.encode(&[0x44; 32]);
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_SNAPSHOT, 4, 1),
            &snap_digest,
            &snap_body
        ),
        201
    );

    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_SNAPSHOT, 4, 1),
            &snap_digest,
            &[0x45; 95]
        ),
        200
    );
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 2, 1),
            &BASE64URL_NOPAD.encode(&[2u8; 32]),
            &[2u8; 80]
        ),
        409
    );

    let batch5_body = vec![0x55; 90];
    let batch5_digest = BASE64URL_NOPAD.encode(&[0x55; 32]);
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 5, 1),
            &batch5_digest,
            &batch5_body
        ),
        201
    );

    let dev_b = new_ulid();
    let sess_b = sign_in_device(
        &server,
        &agent,
        "alice@example.com",
        &alice.auth_key_b64,
        &dev_b,
    );

    let page1 = get_streams(&server, &agent, &sess_b.token, "?wait=0");
    assert_eq!(page1.items.len(), 1);
    assert_eq!(page1.items[0].seq, 4);
    assert_eq!(page1.items[0].kind, KIND_SNAPSHOT);
    assert!(page1.more);

    let page2 = get_streams(
        &server,
        &agent,
        &sess_b.token,
        &format!("?since={}:4&wait=0", alice.device_id),
    );
    assert_eq!(page2.items.len(), 1);
    assert_eq!(page2.items[0].seq, 5);
    assert_eq!(page2.items[0].kind, KIND_BATCH);
    assert!(!page2.more);

    let acct: AccountView = agent
        .get(&server.url("/v1/account"))
        .header("authorization", &format!("Bearer {}", sess_b.token))
        .call()
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    assert_eq!(
        acct.used_bytes,
        2 * DEVICE_ROW_OVERHEAD_BYTES + 2 * ITEM_ROW_OVERHEAD_BYTES + 180,
        "superseded batches 1..3 must not count toward used_bytes"
    );
}

#[test]
fn long_poll_wakes_within_100ms_of_upload() {
    let server = TestServer::start_open();
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "alice@example.com", "pw", None);

    let dev_b = new_ulid();
    let sess_b = sign_in_device(
        &server,
        &agent,
        "alice@example.com",
        &alice.auth_key_b64,
        &dev_b,
    );

    let poll_url = server.url("/v1/streams?wait=10");
    let token_b = sess_b.token.clone();
    let started = Arc::new(std::sync::Barrier::new(2));
    let started_bg = started.clone();

    let poller = std::thread::spawn(move || {
        let bg_agent = http_agent();
        started_bg.wait();
        let mut resp = bg_agent
            .get(&poll_url)
            .header("authorization", &format!("Bearer {token_b}"))
            .call()
            .unwrap();
        let finished_at = Instant::now();
        assert_eq!(resp.status().as_u16(), 200);
        let page: StreamsPage = resp.body_mut().read_json().unwrap();
        (page, finished_at)
    });

    started.wait();
    std::thread::sleep(Duration::from_millis(80));

    let upload_started = Instant::now();
    let digest = BASE64URL_NOPAD.encode(&[0x77; 32]);
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 1, 1),
            &digest,
            b"wake-payload"
        ),
        201
    );

    let (page, woke_at) = poller.join().unwrap();
    let wake_latency = woke_at.saturating_duration_since(upload_started);
    assert!(
        wake_latency < Duration::from_millis(100),
        "long poll took {:?}, expected < 100ms",
        wake_latency
    );
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].seq, 1);
    assert_eq!(page.items[0].digest, digest);

    let poll_url_revoke = server.url(&format!("/v1/streams?since={}:1&wait=10", alice.device_id));
    let token_b_revoke = sess_b.token.clone();
    let started2 = Arc::new(std::sync::Barrier::new(2));
    let started2_bg = started2.clone();
    let poller2 = std::thread::spawn(move || {
        let bg_agent = http_agent();
        started2_bg.wait();
        let resp = bg_agent
            .get(&poll_url_revoke)
            .header("authorization", &format!("Bearer {token_b_revoke}"))
            .call()
            .unwrap();
        (resp.status().as_u16(), Instant::now())
    });

    started2.wait();
    std::thread::sleep(Duration::from_millis(80));
    let revoke_started = Instant::now();
    let del_status = agent
        .delete(&server.url(&format!("/v1/devices/{dev_b}")))
        .header("authorization", &format!("Bearer {}", alice.token))
        .call()
        .unwrap()
        .status()
        .as_u16();
    assert_eq!(del_status, 204);

    let (revoke_code, revoke_woke) = poller2.join().unwrap();
    assert_eq!(
        revoke_code, 401,
        "long poll must wake with 401 when its device is removed"
    );
    assert!(
        revoke_woke.saturating_duration_since(revoke_started) < Duration::from_millis(100),
        "long poll revocation wake took {:?}",
        revoke_woke.saturating_duration_since(revoke_started)
    );
}

#[test]
fn quota_enforced_with_compaction_allowed() {
    let batch_cost = ITEM_ROW_OVERHEAD_BYTES + 200;
    let server = TestServer::start(move |cfg, _| {
        cfg.quota_bytes = DEVICE_ROW_OVERHEAD_BYTES + 2 * batch_cost + 100;
    });
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "alice@example.com", "pw", None);

    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 1, 1),
            &BASE64URL_NOPAD.encode(&[1u8; 32]),
            &[1u8; 200]
        ),
        201
    );
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 2, 1),
            &BASE64URL_NOPAD.encode(&[2u8; 32]),
            &[2u8; 200]
        ),
        201
    );
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 3, 1),
            &BASE64URL_NOPAD.encode(&[3u8; 32]),
            &[3u8; 200]
        ),
        507
    );

    server
        .store
        .set_quota(
            "alice@example.com",
            DEVICE_ROW_OVERHEAD_BYTES + ITEM_ROW_OVERHEAD_BYTES + 300,
        )
        .unwrap();

    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_SNAPSHOT, 3, 1),
            &BASE64URL_NOPAD.encode(&[3u8; 32]),
            &[3u8; 350]
        ),
        201,
        "a snapshot that shrinks used_bytes must succeed even when still above quota"
    );

    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_SNAPSHOT, 4, 1),
            &BASE64URL_NOPAD.encode(&[4u8; 32]),
            &[4u8; 400]
        ),
        507,
        "a snapshot that grows over quota must be rejected"
    );

    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_SNAPSHOT, 4, 1),
            &BASE64URL_NOPAD.encode(&[5u8; 32]),
            &[5u8; 250]
        ),
        201
    );
}

#[test]
fn reset_wipes_items_and_assets_and_bumps_epoch() {
    let server = TestServer::start_open();
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "alice@example.com", "pw1", None);

    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 1, 1),
            &BASE64URL_NOPAD.encode(&[1u8; 32]),
            b"old-epoch-item"
        ),
        201
    );

    let url = asset_url(&server, "b");
    assert_eq!(
        asset(&agent, "PUT", &url, &alice.token, "1", b"old image").status(),
        201
    );

    let code = server.store.create_reset_code("alice@example.com").unwrap();
    let req_status = agent
        .post(&server.url("/v1/reset/request"))
        .send_json(&ResetRequest {
            email: "alice@example.com".to_owned(),
        })
        .unwrap()
        .status()
        .as_u16();
    assert_eq!(req_status, 202);

    let mut begin_resp = agent
        .post(&server.url("/v1/reset/begin"))
        .send_json(&ResetBegin {
            email: "alice@example.com".to_owned(),
            code: code.clone(),
        })
        .unwrap();
    assert_eq!(begin_resp.status().as_u16(), 200);
    let begun: ResetBegun = begin_resp.body_mut().read_json().unwrap();
    assert_eq!(begun.account_id, alice.account_id);
    assert_eq!(begun.key_epoch, 2);

    let reuse_code = agent
        .post(&server.url("/v1/reset/begin"))
        .send_json(&ResetBegin {
            email: "alice@example.com".to_owned(),
            code,
        })
        .unwrap();
    assert_eq!(reuse_code.status().as_u16(), 401);

    let new_kdf = fast_kdf();
    let (new_auth, new_wrap) = split_stretched(&stretch("pw2", &new_kdf));
    let new_account_key = rand_bytes::<32>();
    let new_wrapped = aead_seal(
        &new_wrap,
        &key_wrap_aad(
            b"canopy-sync/v1/key",
            &alice.account_id_bytes,
            begun.key_epoch,
        ),
        &new_account_key,
    );
    let dev_b = new_ulid();
    let reset_req = Reset {
        reset_token: begun.reset_token,
        new: Credentials {
            kdf: new_kdf,
            auth_key: BASE64URL_NOPAD.encode(&new_auth),
            wrapped_key: BASE64URL_NOPAD.encode(&new_wrapped),
        },
        device_id: dev_b.clone(),
    };
    let mut finish_resp = agent
        .post(&server.url("/v1/reset"))
        .send_json(&reset_req)
        .unwrap();
    assert_eq!(finish_resp.status().as_u16(), 200);
    let sess_b: Session = finish_resp.body_mut().read_json().unwrap();
    assert_eq!(sess_b.key_epoch, 2);
    assert!(!sess_b.has_recovery);

    assert_eq!(
        asset(&agent, "GET", &url, &alice.token, "1", &[]).status(),
        410
    );
    assert_eq!(
        asset(&agent, "GET", &url, &sess_b.token, "1", &[]).status(),
        410
    );
    assert_eq!(
        asset(&agent, "GET", &url, &sess_b.token, "2", &[]).status(),
        404
    );
    server.store.set_quota("alice@example.com", 1024).unwrap();
    assert_eq!(
        asset(&agent, "PUT", &url, &sess_b.token, "2", &[8; 1024]).status(),
        201
    );

    let reuse_token = agent
        .post(&server.url("/v1/reset"))
        .send_json(&reset_req)
        .unwrap();
    assert_eq!(reuse_token.status().as_u16(), 401);

    let old_token_account = agent
        .get(&server.url("/v1/account"))
        .header("authorization", &format!("Bearer {}", alice.token))
        .call()
        .unwrap();
    assert_eq!(
        old_token_account.status().as_u16(),
        410,
        "old installation bearer after wipe must receive 410"
    );
    let old_token_streams = agent
        .get(&server.url("/v1/streams?wait=0"))
        .header("authorization", &format!("Bearer {}", alice.token))
        .call()
        .unwrap();
    assert_eq!(old_token_streams.status().as_u16(), 410);

    let acct: AccountView = agent
        .get(&server.url("/v1/account"))
        .header("authorization", &format!("Bearer {}", sess_b.token))
        .call()
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    assert_eq!(acct.key_epoch, 2);
    assert_eq!(acct.used_bytes, 2 * DEVICE_ROW_OVERHEAD_BYTES);
    let active_devices: Vec<&str> = acct
        .devices
        .iter()
        .filter(|d| !d.retired)
        .map(|d| d.id.as_str())
        .collect();
    assert_eq!(
        active_devices,
        vec![dev_b.as_str()],
        "pre-wipe devices must be retired after wipe"
    );
    for dev in acct.devices.iter().filter(|d| d.id != dev_b) {
        assert!(dev.retired);
        assert!(
            dev.meta.is_empty(),
            "metadata sealed under discarded key must be cleared on wipe"
        );
    }

    let dev_c = new_ulid();
    let sess_c = sign_in_device(
        &server,
        &agent,
        "alice@example.com",
        &BASE64URL_NOPAD.encode(&new_auth),
        &dev_c,
    );
    assert_eq!(
        agent
            .delete(&server.url(&format!("/v1/devices/{dev_c}")))
            .header("authorization", &format!("Bearer {}", sess_b.token))
            .call()
            .unwrap()
            .status()
            .as_u16(),
        204
    );
    let removed_token_check = agent
        .get(&server.url("/v1/account"))
        .header("authorization", &format!("Bearer {}", sess_c.token))
        .call()
        .unwrap();
    assert_eq!(
        removed_token_check.status().as_u16(),
        401,
        "removed device bearer must still receive 401"
    );

    let streams = get_streams(&server, &agent, &sess_b.token, "?wait=0");
    assert_eq!(streams.key_epoch, 2);
    assert!(streams.items.is_empty());

    let digest = BASE64URL_NOPAD.encode(&[9u8; 32]);
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&sess_b.token, &dev_b),
            (KIND_BATCH, 1, 1),
            &digest,
            b"stale"
        ),
        410
    );
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&sess_b.token, &dev_b),
            (KIND_BATCH, 1, 2),
            &digest,
            b"fresh"
        ),
        201
    );
}

#[test]
fn rebind_retires_old_device_and_returns_working_token() {
    let server = TestServer::start_open();
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "alice@example.com", "pw", None);

    let digest1 = BASE64URL_NOPAD.encode(&[1u8; 32]);
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 1, 1),
            &digest1,
            b"from-old"
        ),
        201
    );

    let dev_a2 = new_ulid();
    let meta_a2 = BASE64URL_NOPAD.encode(b"sealed-a2");
    let mut rebind_resp = agent
        .post(&server.url("/v1/sessions/rebind"))
        .header("authorization", &format!("Bearer {}", alice.token))
        .send_json(&Rebind {
            device: DeviceHello {
                id: dev_a2.clone(),
                meta: meta_a2.clone(),
            },
            retire_old: true,
        })
        .unwrap();
    assert_eq!(rebind_resp.status().as_u16(), 200);
    let rebound: Rebound = rebind_resp.body_mut().read_json().unwrap();
    assert!(rebound.old_retired);

    let old_token_status = agent
        .get(&server.url("/v1/account"))
        .header("authorization", &format!("Bearer {}", alice.token))
        .call()
        .unwrap()
        .status()
        .as_u16();
    assert_eq!(old_token_status, 401);

    let acct: AccountView = agent
        .get(&server.url("/v1/account"))
        .header("authorization", &format!("Bearer {}", rebound.token))
        .call()
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    assert_eq!(acct.devices.len(), 2);
    let old_view = acct
        .devices
        .iter()
        .find(|d| d.id == alice.device_id)
        .unwrap();
    let new_view = acct.devices.iter().find(|d| d.id == dev_a2).unwrap();
    assert!(old_view.retired);
    assert!(!new_view.retired);
    assert_eq!(new_view.meta, meta_a2);

    let streams = get_streams(&server, &agent, &rebound.token, "?wait=0");
    assert_eq!(streams.items.len(), 1);
    assert_eq!(streams.items[0].device, alice.device_id);
    assert_eq!(streams.items[0].seq, 1);

    assert_eq!(
        put_item(
            &server,
            &agent,
            (&rebound.token, &dev_a2),
            (KIND_BATCH, 1, 1),
            &BASE64URL_NOPAD.encode(&[2u8; 32]),
            b"from-a2"
        ),
        201
    );

    let dev_a3 = new_ulid();
    let mut keep_resp = agent
        .post(&server.url("/v1/sessions/rebind"))
        .header("authorization", &format!("Bearer {}", rebound.token))
        .send_json(&Rebind {
            device: DeviceHello {
                id: dev_a3.clone(),
                meta: BASE64URL_NOPAD.encode(b"sealed-a3"),
            },
            retire_old: false,
        })
        .unwrap();
    assert_eq!(keep_resp.status().as_u16(), 200);
    let rebound2: Rebound = keep_resp.body_mut().read_json().unwrap();
    assert!(!rebound2.old_retired);

    let acct2: AccountView = agent
        .get(&server.url("/v1/account"))
        .header("authorization", &format!("Bearer {}", rebound2.token))
        .call()
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    let a2_view = acct2.devices.iter().find(|d| d.id == dev_a2).unwrap();
    assert!(!a2_view.retired);
}

#[test]
fn retired_device_stream_remains_served_and_accounts_stay_isolated() {
    let server = TestServer::start_open();
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "alice@example.com", "alice-pw", None);
    let bob = sign_up_user(&server, &agent, "bob@example.com", "bob-pw", None);

    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_SNAPSHOT, 1, 1),
            &BASE64URL_NOPAD.encode(&[0x11; 32]),
            b"alice-snap-1"
        ),
        201
    );
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 2, 1),
            &BASE64URL_NOPAD.encode(&[0x12; 32]),
            b"alice-batch-2"
        ),
        201
    );
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&bob.token, &bob.device_id),
            (KIND_BATCH, 1, 1),
            &BASE64URL_NOPAD.encode(&[0x21; 32]),
            b"bob-batch-1"
        ),
        201
    );

    let signout_status = agent
        .delete(&server.url("/v1/sessions/current"))
        .header("authorization", &format!("Bearer {}", alice.token))
        .call()
        .unwrap()
        .status()
        .as_u16();
    assert_eq!(signout_status, 204);

    assert_eq!(
        agent
            .get(&server.url("/v1/account"))
            .header("authorization", &format!("Bearer {}", alice.token))
            .call()
            .unwrap()
            .status()
            .as_u16(),
        401
    );

    let alice_dev_b = new_ulid();
    let sess_b = sign_in_device(
        &server,
        &agent,
        "alice@example.com",
        &alice.auth_key_b64,
        &alice_dev_b,
    );
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&sess_b.token, &alice_dev_b),
            (KIND_BATCH, 1, 1),
            &BASE64URL_NOPAD.encode(&[0x13; 32]),
            b"alice-b-batch-1"
        ),
        201
    );

    let alice_dev_c = new_ulid();
    let sess_c = sign_in_device(
        &server,
        &agent,
        "alice@example.com",
        &alice.auth_key_b64,
        &alice_dev_c,
    );
    let del_b = agent
        .delete(&server.url(&format!("/v1/devices/{alice_dev_b}")))
        .header("authorization", &format!("Bearer {}", sess_c.token))
        .call()
        .unwrap()
        .status()
        .as_u16();
    assert_eq!(del_b, 204);
    assert_eq!(
        agent
            .get(&server.url("/v1/account"))
            .header("authorization", &format!("Bearer {}", sess_b.token))
            .call()
            .unwrap()
            .status()
            .as_u16(),
        401
    );

    let alice_dev_d = new_ulid();
    let sess_d = sign_in_device(
        &server,
        &agent,
        "alice@example.com",
        &alice.auth_key_b64,
        &alice_dev_d,
    );
    let d_streams = get_streams(&server, &agent, &sess_d.token, "?wait=0");
    assert_eq!(
        d_streams.items.len(),
        3,
        "retired streams A and B stay served"
    );
    assert!(d_streams.items.iter().all(|it| it.device != bob.device_id));
    assert!(
        d_streams
            .devices
            .iter()
            .find(|d| d.id == alice.device_id)
            .unwrap()
            .retired
    );
    assert!(
        d_streams
            .devices
            .iter()
            .find(|d| d.id == alice_dev_b)
            .unwrap()
            .retired
    );
    assert!(!d_streams.devices.iter().any(|d| d.id == bob.device_id));

    let bob_streams = get_streams(&server, &agent, &bob.token, "?wait=0");
    assert!(bob_streams.items.is_empty());
    assert_eq!(bob_streams.devices.len(), 1);
    assert_eq!(bob_streams.devices[0].id, bob.device_id);

    assert_eq!(
        agent
            .delete(&server.url(&format!("/v1/devices/{}", bob.device_id)))
            .header("authorization", &format!("Bearer {}", sess_d.token))
            .call()
            .unwrap()
            .status()
            .as_u16(),
        404
    );
    assert_eq!(
        agent
            .put(&server.url(&format!("/v1/devices/{}/meta", bob.device_id)))
            .header("authorization", &format!("Bearer {}", sess_d.token))
            .send_json(&DeviceMetaPut {
                meta: BASE64URL_NOPAD.encode(b"hijack"),
            })
            .unwrap()
            .status()
            .as_u16(),
        403
    );
}

#[test]
fn rate_limits_enforced_per_ip_and_per_email() {
    let server = TestServer::start(|cfg, _| {
        let tight = RateLimitRule {
            capacity: 2,
            window_secs: 60,
        };
        cfg.rate_limit = RateLimitConfig {
            prelogin_per_ip: tight,
            prelogin_per_email: tight,
            signup_per_ip: tight,
            signup_per_email: tight,
            signin_per_ip: tight,
            signin_per_email: tight,
            reset_per_ip: tight,
            reset_per_email: tight,
        };
    });
    let agent = http_agent();

    for i in 0..2 {
        let resp = agent
            .post(&server.url("/v1/sessions"))
            .send_json(&SignIn {
                email: "alice@example.com".to_owned(),
                auth_key: BASE64URL_NOPAD.encode(&[i; 32]),
                device_id: new_ulid(),
            })
            .unwrap();
        assert_eq!(resp.status().as_u16(), 401);
    }
    let blocked = agent
        .post(&server.url("/v1/sessions"))
        .send_json(&SignIn {
            email: "alice@example.com".to_owned(),
            auth_key: BASE64URL_NOPAD.encode(&[9; 32]),
            device_id: new_ulid(),
        })
        .unwrap();
    assert_eq!(blocked.status().as_u16(), 429);
    assert!(blocked.headers().get("retry-after").is_some());

    for i in 0..2 {
        let resp = agent
            .post(&server.url("/v1/accounts"))
            .send_json(&SignUp {
                email: format!("u{i}@example.com"),
                kdf: fast_kdf(),
                auth_key: BASE64URL_NOPAD.encode(&[i; 32]),
                wrapped_key: BASE64URL_NOPAD.encode(&[i; 73]),
                account_id: BASE64URL_NOPAD.encode(&rand_bytes::<16>()),
                device_id: new_ulid(),
                invite: None,
            })
            .unwrap();
        assert_eq!(resp.status().as_u16(), 201);
    }
    let signup_blocked = agent
        .post(&server.url("/v1/accounts"))
        .send_json(&SignUp {
            email: "u3@example.com".to_owned(),
            kdf: fast_kdf(),
            auth_key: BASE64URL_NOPAD.encode(&[3; 32]),
            wrapped_key: BASE64URL_NOPAD.encode(&[3; 73]),
            account_id: BASE64URL_NOPAD.encode(&rand_bytes::<16>()),
            device_id: new_ulid(),
            invite: None,
        })
        .unwrap();
    assert_eq!(signup_blocked.status().as_u16(), 429);

    let limiter = RateLimiter::new(RateLimitConfig {
        signin_per_ip: RateLimitRule {
            capacity: 10,
            window_secs: 60,
        },
        signin_per_email: RateLimitRule {
            capacity: 2,
            window_secs: 60,
        },
        ..RateLimitConfig::default()
    });
    let ip1 = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1));
    let ip2 = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2));
    let ip3 = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 3));
    assert!(limiter
        .check(LimitBucket::SignIn, ip1, Some("target@example.com"))
        .is_ok());
    assert!(limiter
        .check(LimitBucket::SignIn, ip2, Some("target@example.com"))
        .is_ok());
    assert!(
        limiter
            .check(LimitBucket::SignIn, ip3, Some("target@example.com"))
            .is_err(),
        "per-email limit must block even across distinct client IPs"
    );
    assert!(
        limiter
            .check(LimitBucket::SignIn, ip3, Some("other@example.com"))
            .is_ok(),
        "other emails must stay unaffected"
    );
}

#[test]
fn gemini_8_protocol() {
    let server = TestServer::start_open();
    let agent = http_agent();
    let email = "protocol@example.com";

    let pw1 = "initial-password-1";
    let kdf1 = fast_kdf();
    let (auth1, wrap1) = split_stretched(&stretch(pw1, &kdf1));
    let account_id_bytes = rand_bytes::<16>();
    let account_id = BASE64URL_NOPAD.encode(&account_id_bytes);
    let account_key1 = rand_bytes::<32>();
    let wrapped1 = aead_seal(
        &wrap1,
        &key_wrap_aad(b"canopy-sync/v1/key", &account_id_bytes, 1),
        &account_key1,
    );
    let dev1 = new_ulid();
    let mut su_resp = agent
        .post(&server.url("/v1/accounts"))
        .send_json(&SignUp {
            email: email.to_owned(),
            kdf: kdf1,
            auth_key: BASE64URL_NOPAD.encode(&auth1),
            wrapped_key: BASE64URL_NOPAD.encode(&wrapped1),
            account_id: account_id.clone(),
            device_id: dev1.clone(),
            invite: None,
        })
        .unwrap();
    assert_eq!(su_resp.status().as_u16(), 201);
    let su: SignedUp = su_resp.body_mut().read_json().unwrap();
    assert_eq!(su.key_epoch, 1);

    let dev_key1 = hkdf_32(&account_key1, b"canopy-sync/v1/devices");
    let meta1 = aead_seal(
        &dev_key1,
        &device_meta_aad(&account_id_bytes, &dev1),
        b"Desktop 1",
    );
    assert_eq!(
        agent
            .put(&server.url(&format!("/v1/devices/{dev1}/meta")))
            .header("authorization", &format!("Bearer {}", su.token))
            .send_json(&DeviceMetaPut {
                meta: BASE64URL_NOPAD.encode(&meta1),
            })
            .unwrap()
            .status()
            .as_u16(),
        204
    );

    let dev2 = new_ulid();
    let pre2: KdfInfo = agent
        .post(&server.url("/v1/prelogin"))
        .send_json(&Prelogin {
            email: email.to_owned(),
        })
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    let (auth2, wrap2) = split_stretched(&stretch(pw1, &pre2));
    let sess2 = sign_in_device(
        &server,
        &agent,
        email,
        &BASE64URL_NOPAD.encode(&auth2),
        &dev2,
    );
    assert_eq!(sess2.account_id, account_id);
    assert_eq!(sess2.key_epoch, 1);
    let unwrapped_key = aead_open(
        &wrap2,
        &key_wrap_aad(b"canopy-sync/v1/key", &account_id_bytes, sess2.key_epoch),
        &BASE64URL_NOPAD
            .decode(sess2.wrapped_key.as_bytes())
            .unwrap(),
    );
    assert_eq!(unwrapped_key.as_slice(), &account_key1);
    let dev2_key = hkdf_32(&account_key1, b"canopy-sync/v1/devices");
    let meta2 = aead_seal(
        &dev2_key,
        &device_meta_aad(&account_id_bytes, &dev2),
        b"Phone 2",
    );
    assert_eq!(
        agent
            .put(&server.url(&format!("/v1/devices/{dev2}/meta")))
            .header("authorization", &format!("Bearer {}", sess2.token))
            .send_json(&DeviceMetaPut {
                meta: BASE64URL_NOPAD.encode(&meta2),
            })
            .unwrap()
            .status()
            .as_u16(),
        204
    );

    let pw2 = "rotated-password-2";
    let kdf2 = fast_kdf();
    let (new_auth2, new_wrap2) = split_stretched(&stretch(pw2, &kdf2));
    let rewrapped2 = aead_seal(
        &new_wrap2,
        &key_wrap_aad(b"canopy-sync/v1/key", &account_id_bytes, 1),
        &account_key1,
    );
    let pw_change_status = agent
        .post(&server.url("/v1/password"))
        .header("authorization", &format!("Bearer {}", su.token))
        .send_json(&PasswordChange {
            auth_key: BASE64URL_NOPAD.encode(&auth1),
            new: Credentials {
                kdf: kdf2,
                auth_key: BASE64URL_NOPAD.encode(&new_auth2),
                wrapped_key: BASE64URL_NOPAD.encode(&rewrapped2),
            },
        })
        .unwrap()
        .status()
        .as_u16();
    assert_eq!(pw_change_status, 204);
    let mut sess2_after_pw = agent
        .get(&server.url("/v1/account"))
        .header("authorization", &format!("Bearer {}", sess2.token))
        .call()
        .unwrap();
    assert_eq!(
        sess2_after_pw.status().as_u16(),
        401,
        "password change must revoke other sessions"
    );
    let pw_err: ErrorBody = sess2_after_pw.body_mut().read_json().unwrap();
    assert_eq!(
        pw_err.code.as_deref(),
        Some(ERROR_CODE_PASSWORD_CHANGED),
        "revoked sibling session must report password_changed"
    );
    let sess2 = sign_in_device(
        &server,
        &agent,
        email,
        &BASE64URL_NOPAD.encode(&new_auth2),
        &dev2,
    );

    let recovery_secret = rand_bytes::<20>();
    let (rec_auth, rec_wrap) = split_recovery(&recovery_secret);
    let rec_wrapped_key = aead_seal(
        &rec_wrap,
        &key_wrap_aad(b"canopy-sync/v1/recovery-key", &account_id_bytes, 1),
        &account_key1,
    );
    assert_eq!(
        agent
            .put(&server.url("/v1/recovery"))
            .header("authorization", &format!("Bearer {}", su.token))
            .send_json(&RecoverySet {
                auth_key: BASE64URL_NOPAD.encode(&new_auth2),
                recovery_auth: BASE64URL_NOPAD.encode(&rec_auth),
                recovery_wrapped_key: BASE64URL_NOPAD.encode(&rec_wrapped_key),
            })
            .unwrap()
            .status()
            .as_u16(),
        204
    );

    let (env_before_rec, dig_before_rec) = seal_batch(
        &account_key1,
        &account_id_bytes,
        1,
        &dev1,
        KIND_BATCH,
        1,
        b"survives-recovery-reset",
    );
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&su.token, &dev1),
            (KIND_BATCH, 1, 1),
            &dig_before_rec,
            &env_before_rec
        ),
        201
    );

    let pw3 = "recovered-password-3";
    let dev3 = new_ulid();
    let pre3: KdfInfo = agent
        .post(&server.url("/v1/prelogin"))
        .send_json(&Prelogin {
            email: email.to_owned(),
        })
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    let rec_begun: RecoveryBegun = agent
        .post(&server.url("/v1/recovery/begin"))
        .send_json(&RecoveryBegin {
            email: email.to_owned(),
            recovery_auth: BASE64URL_NOPAD.encode(&rec_auth),
        })
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    let rec_acct_bytes: [u8; 16] = BASE64URL_NOPAD
        .decode(rec_begun.account_id.as_bytes())
        .unwrap()
        .try_into()
        .unwrap();
    let recovered_key = aead_open(
        &rec_wrap,
        &key_wrap_aad(
            b"canopy-sync/v1/recovery-key",
            &rec_acct_bytes,
            rec_begun.key_epoch,
        ),
        &BASE64URL_NOPAD
            .decode(rec_begun.recovery_wrapped_key.as_bytes())
            .unwrap(),
    );
    assert_eq!(recovered_key.as_slice(), &account_key1);

    let kdf3 = KdfInfo {
        salt: BASE64URL_NOPAD.encode(&rand_bytes::<16>()),
        ..pre3
    };
    let (auth3, wrap3) = split_stretched(&stretch(pw3, &kdf3));
    let wrapped3 = aead_seal(
        &wrap3,
        &key_wrap_aad(b"canopy-sync/v1/key", &rec_acct_bytes, rec_begun.key_epoch),
        &recovered_key,
    );

    assert_eq!(
        agent
            .post(&server.url("/v1/reset"))
            .send_json(&Reset {
                reset_token: rec_begun.reset_token.clone(),
                new: Credentials {
                    kdf: kdf3.clone(),
                    auth_key: BASE64URL_NOPAD.encode(&auth3),
                    wrapped_key: BASE64URL_NOPAD.encode(&wrapped3),
                },
                device_id: dev3.clone(),
            })
            .unwrap()
            .status()
            .as_u16(),
        401,
        "recovery reset token must be rejected by POST /v1/reset"
    );

    let mut rec_reset_resp = agent
        .post(&server.url("/v1/recovery/reset"))
        .send_json(&RecoveryReset {
            reset_token: rec_begun.reset_token,
            new: Credentials {
                kdf: kdf3,
                auth_key: BASE64URL_NOPAD.encode(&auth3),
                wrapped_key: BASE64URL_NOPAD.encode(&wrapped3),
            },
            device_id: dev3.clone(),
        })
        .unwrap();
    assert_eq!(rec_reset_resp.status().as_u16(), 200);
    let sess3: Session = rec_reset_resp.body_mut().read_json().unwrap();
    assert_eq!(sess3.key_epoch, 1);
    assert!(!sess3.has_recovery);

    let meta3 = aead_seal(
        &dev_key1,
        &device_meta_aad(&rec_acct_bytes, &dev3),
        b"Recovered Laptop",
    );
    assert_eq!(
        agent
            .put(&server.url(&format!("/v1/devices/{dev3}/meta")))
            .header("authorization", &format!("Bearer {}", sess3.token))
            .send_json(&DeviceMetaPut {
                meta: BASE64URL_NOPAD.encode(&meta3),
            })
            .unwrap()
            .status()
            .as_u16(),
        204
    );

    assert_eq!(
        agent
            .get(&server.url("/v1/account"))
            .header("authorization", &format!("Bearer {}", sess2.token))
            .call()
            .unwrap()
            .status()
            .as_u16(),
        401,
        "recovery reset must revoke earlier sessions"
    );
    let streams_after_rec = get_streams(&server, &agent, &sess3.token, "?wait=0");
    assert_eq!(streams_after_rec.items.len(), 1);
    let decrypted = open_batch(
        &account_key1,
        &rec_acct_bytes,
        1,
        &dev1,
        KIND_BATCH,
        1,
        &BASE64URL_NOPAD
            .decode(streams_after_rec.items[0].body.as_bytes())
            .unwrap(),
    );
    assert_eq!(decrypted, b"survives-recovery-reset");

    let pw4 = "wipe-reset-password-4";
    let dev4 = new_ulid();
    let pre4: KdfInfo = agent
        .post(&server.url("/v1/prelogin"))
        .send_json(&Prelogin {
            email: email.to_owned(),
        })
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    assert_eq!(
        agent
            .post(&server.url("/v1/reset/request"))
            .send_json(&ResetRequest {
                email: email.to_owned(),
            })
            .unwrap()
            .status()
            .as_u16(),
        202
    );
    let reset_code = server.store.create_reset_code(email).unwrap();
    let reset_begun: ResetBegun = agent
        .post(&server.url("/v1/reset/begin"))
        .send_json(&ResetBegin {
            email: email.to_owned(),
            code: reset_code,
        })
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    assert_eq!(reset_begun.key_epoch, 2);

    let reset_acct_bytes: [u8; 16] = BASE64URL_NOPAD
        .decode(reset_begun.account_id.as_bytes())
        .unwrap()
        .try_into()
        .unwrap();
    let account_key2 = rand_bytes::<32>();
    let kdf4 = KdfInfo {
        salt: BASE64URL_NOPAD.encode(&rand_bytes::<16>()),
        ..pre4
    };
    let (auth4, wrap4) = split_stretched(&stretch(pw4, &kdf4));
    let wrapped4 = aead_seal(
        &wrap4,
        &key_wrap_aad(
            b"canopy-sync/v1/key",
            &reset_acct_bytes,
            reset_begun.key_epoch,
        ),
        &account_key2,
    );

    assert_eq!(
        agent
            .post(&server.url("/v1/recovery/reset"))
            .send_json(&RecoveryReset {
                reset_token: reset_begun.reset_token.clone(),
                new: Credentials {
                    kdf: kdf4.clone(),
                    auth_key: BASE64URL_NOPAD.encode(&auth4),
                    wrapped_key: BASE64URL_NOPAD.encode(&wrapped4),
                },
                device_id: dev4.clone(),
            })
            .unwrap()
            .status()
            .as_u16(),
        401,
        "wipe reset token must be rejected by POST /v1/recovery/reset"
    );

    let sess4: Session = agent
        .post(&server.url("/v1/reset"))
        .send_json(&Reset {
            reset_token: reset_begun.reset_token,
            new: Credentials {
                kdf: kdf4,
                auth_key: BASE64URL_NOPAD.encode(&auth4),
                wrapped_key: BASE64URL_NOPAD.encode(&wrapped4),
            },
            device_id: dev4.clone(),
        })
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    assert_eq!(sess4.key_epoch, 2);

    let dev_key2 = hkdf_32(&account_key2, b"canopy-sync/v1/devices");
    let meta4 = aead_seal(
        &dev_key2,
        &device_meta_aad(&reset_acct_bytes, &dev4),
        b"Fresh Device 4",
    );
    assert_eq!(
        agent
            .put(&server.url(&format!("/v1/devices/{dev4}/meta")))
            .header("authorization", &format!("Bearer {}", sess4.token))
            .send_json(&DeviceMetaPut {
                meta: BASE64URL_NOPAD.encode(&meta4),
            })
            .unwrap()
            .status()
            .as_u16(),
        204
    );
    let streams_after_wipe = get_streams(&server, &agent, &sess4.token, "?wait=0");
    assert!(streams_after_wipe.items.is_empty());
    assert_eq!(streams_after_wipe.key_epoch, 2);
}

#[test]
fn operator_visibility_db_dump_has_no_plaintext() {
    let server = TestServer::start_open();
    let agent = http_agent();

    let fixture_password = "correct-horse-battery-staple-99";
    let fixture_url = "https://secret-canopy-tree.example/private-research";
    let fixture_title = "Confidential Canopy Forest Title";
    let fixture_device_a = "Robofix Workstation";
    let fixture_device_b = "Nothing Phone 2";

    let alice = sign_up_user(&server, &agent, "alice@example.com", fixture_password, None);
    let dev_key = hkdf_32(&alice.account_key, b"canopy-sync/v1/devices");
    let meta_a = aead_seal(
        &dev_key,
        &device_meta_aad(&alice.account_id_bytes, &alice.device_id),
        fixture_device_a.as_bytes(),
    );
    assert_eq!(
        agent
            .put(&server.url(&format!("/v1/devices/{}/meta", alice.device_id)))
            .header("authorization", &format!("Bearer {}", alice.token))
            .send_json(&DeviceMetaPut {
                meta: BASE64URL_NOPAD.encode(&meta_a),
            })
            .unwrap()
            .status()
            .as_u16(),
        204
    );

    let batch = BatchPlain {
        format: 1,
        min_reader: 1,
        device: alice.device_id.clone(),
        seq: 1,
        kind: KIND_BATCH.to_owned(),
        rows: vec![
            serde_json::json!([
                "p:01J0000000000000000000000A",
                "url",
                [1_700_000_000, 0],
                fixture_url
            ]),
            serde_json::json!([
                "p:01J0000000000000000000000A",
                "title",
                [1_700_000_000, 1],
                fixture_title
            ]),
        ],
    };
    let batch_json = serde_json::to_vec(&batch).unwrap();
    let (envelope, digest) = seal_batch(
        &alice.account_key,
        &alice.account_id_bytes,
        1,
        &alice.device_id,
        KIND_BATCH,
        1,
        &batch_json,
    );
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 1, 1),
            &digest,
            &envelope
        ),
        201
    );

    let dev_b = new_ulid();
    let sess_b = sign_in_device(
        &server,
        &agent,
        "alice@example.com",
        &alice.auth_key_b64,
        &dev_b,
    );
    let meta_b = aead_seal(
        &dev_key,
        &device_meta_aad(&alice.account_id_bytes, &dev_b),
        fixture_device_b.as_bytes(),
    );
    assert_eq!(
        agent
            .put(&server.url(&format!("/v1/devices/{dev_b}/meta")))
            .header("authorization", &format!("Bearer {}", sess_b.token))
            .send_json(&DeviceMetaPut {
                meta: BASE64URL_NOPAD.encode(&meta_b),
            })
            .unwrap()
            .status()
            .as_u16(),
        204
    );

    let page = get_streams(&server, &agent, &sess_b.token, "?wait=0");
    assert_eq!(page.items.len(), 1);
    let opened_json = open_batch(
        &alice.account_key,
        &alice.account_id_bytes,
        1,
        &alice.device_id,
        KIND_BATCH,
        1,
        &BASE64URL_NOPAD
            .decode(page.items[0].body.as_bytes())
            .unwrap(),
    );
    let roundtripped: BatchPlain = serde_json::from_slice(&opened_json).unwrap();
    assert_eq!(roundtripped, batch);

    server.store.checkpoint_wal().unwrap();
    let raw_db = std::fs::read(server.db_path()).unwrap();

    let account_key_b64 = BASE64URL_NOPAD.encode(&alice.account_key);
    let forbidden_needles: Vec<(&str, &[u8])> = vec![
        ("fixture URL", fixture_url.as_bytes()),
        ("fixture host", b"secret-canopy-tree"),
        ("fixture title", fixture_title.as_bytes()),
        ("device A name", fixture_device_a.as_bytes()),
        ("device B name", fixture_device_b.as_bytes()),
        ("password", fixture_password.as_bytes()),
        ("raw account_key", &alice.account_key),
        ("base64 account_key", account_key_b64.as_bytes()),
        ("auth_key", alice.auth_key_b64.as_bytes()),
        ("bearer token A", alice.token.as_bytes()),
        ("bearer token B", sess_b.token.as_bytes()),
    ];

    for (label, needle) in forbidden_needles {
        assert!(
            !raw_db.windows(needle.len()).any(|w| w == needle),
            "server database must not contain {label}"
        );
    }

    let conn = Connection::open(server.db_path()).unwrap();
    let item_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM items", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        item_count, 1,
        "operator DB dump must verify non-empty stored ciphertext"
    );
    let device_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM devices", [], |r| r.get(0))
        .unwrap();
    assert_eq!(device_count, 2);
}

#[test]
fn production_argon2id_hash_params_stored() {
    let server = TestServer::start(|cfg, _| {
        cfg.server_hash = ServerHashParams::default();
    });
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "prodhash@example.com", "pw", None);

    let sess = sign_in_device(
        &server,
        &agent,
        "prodhash@example.com",
        &alice.auth_key_b64,
        &new_ulid(),
    );
    assert_eq!(sess.account_id, alice.account_id);

    let conn = Connection::open(server.db_path()).unwrap();
    let hash: String = conn
        .query_row(
            "SELECT auth_hash FROM accounts WHERE email = 'prodhash@example.com'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        hash.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"),
        "unexpected PHC hash format: {hash}"
    );
}

#[test]
fn admin_cli_commands_work_end_to_end() {
    let bin = env!("CARGO_BIN_EXE_canopy-sync-server");
    let dir = TempDir::new().unwrap();
    let data_dir = dir.path().to_str().unwrap();

    let init = Command::new(bin)
        .args([
            "init",
            "--data-dir",
            data_dir,
            "--listen",
            "127.0.0.1:0",
            "--public-url",
            "https://sync.example.com",
        ])
        .output()
        .unwrap();
    assert!(init.status.success(), "init failed: {:?}", init);
    assert!(dir.path().join("config.toml").exists());
    assert!(dir.path().join("server.secret").exists());
    assert!(dir.path().join("sync.sqlite3").exists());

    let invite = Command::new(bin)
        .args(["invite", "--data-dir", data_dir, "--count", "2"])
        .output()
        .unwrap();
    assert!(invite.status.success(), "invite failed: {:?}", invite);
    let invite_stdout = String::from_utf8(invite.stdout).unwrap();
    let invite_codes: Vec<&str> = invite_stdout.lines().collect();
    assert_eq!(invite_codes.len(), 2);

    let store = Store::open(&dir.path().join("sync.sqlite3")).unwrap();
    let cfg = Config::from_data_dir(dir.path().to_path_buf()).unwrap();
    assert_eq!(cfg.signup, SignupMode::Invite);

    let kdf = fast_kdf();
    let (auth_key, wrap_key) = split_stretched(&stretch("cli-pw", &kdf));
    let acct_bytes = rand_bytes::<16>();
    let wrapped = aead_seal(
        &wrap_key,
        &key_wrap_aad(b"canopy-sync/v1/key", &acct_bytes, 1),
        &rand_bytes::<32>(),
    );
    store
        .create_account(canopy_sync_server::store::CreateAccountInput {
            account_id: canopy_sync_server::domain::AccountId::parse(
                &BASE64URL_NOPAD.encode(&acct_bytes),
            )
            .unwrap(),
            email: canopy_sync_server::domain::Email::parse("cli@example.com").unwrap(),
            kdf: canopy_sync_server::domain::ValidatedKdf::parse(kdf).unwrap(),
            auth_hash: canopy_sync_server::crypto::hash_auth_secret(
                &auth_key,
                ServerHashParams {
                    m_kib: 256,
                    t: 1,
                    p: 1,
                },
            )
            .unwrap(),
            wrapped_key: canopy_sync_server::domain::WrappedKeyBytes::parse(
                &BASE64URL_NOPAD.encode(&wrapped),
                "wrapped_key",
            )
            .unwrap(),
            device_id: canopy_sync_server::domain::DeviceId::parse(&new_ulid()).unwrap(),
            invite_hash: Some(canopy_sync_server::crypto::sha256(
                invite_codes[0].as_bytes(),
            )),
            signup_mode: SignupMode::Invite,
            quota_bytes: cfg.quota_bytes,
        })
        .unwrap();

    let set_quota = Command::new(bin)
        .args([
            "set-quota",
            "--data-dir",
            data_dir,
            "cli@example.com",
            "64M",
        ])
        .output()
        .unwrap();
    assert!(
        set_quota.status.success(),
        "set-quota failed: {:?}",
        set_quota
    );

    let list = Command::new(bin)
        .args(["list-accounts", "--data-dir", data_dir])
        .output()
        .unwrap();
    assert!(list.status.success());
    let list_out = String::from_utf8(list.stdout).unwrap();
    assert!(list_out.contains("cli@example.com"));
    assert!(list_out.contains(&(64 * 1024 * 1024).to_string()));

    let reset_code = Command::new(bin)
        .args(["reset-code", "--data-dir", data_dir, "cli@example.com"])
        .output()
        .unwrap();
    assert!(reset_code.status.success());
    let code_str = String::from_utf8(reset_code.stdout).unwrap();
    assert!(!code_str.trim().is_empty());

    let delete = Command::new(bin)
        .args(["delete-account", "--data-dir", data_dir, "cli@example.com"])
        .output()
        .unwrap();
    assert!(delete.status.success());

    let list_after = Command::new(bin)
        .args(["list-accounts", "--data-dir", data_dir])
        .output()
        .unwrap();
    assert!(list_after.status.success());
    let after_out = String::from_utf8(list_after.stdout).unwrap();
    assert!(after_out.contains("No accounts."));
}

#[test]
fn sync_code_rotation_revokes_recovery_secrets_and_issued_grants_only_for_that_group() {
    let server = TestServer::start_open();
    let agent = http_agent();
    for (email, route, expected) in [
        (
            "cs1-0123456789abcdef0123456789abcdef@sync.invalid",
            "/v1/sync-code",
            401,
        ),
        ("legacy@example.test", "/v1/password", 200),
    ] {
        let user = sign_up_user(&server, &agent, email, "current", None);
        let auth = format!("Bearer {}", user.token);
        let begin = RecoveryBegin {
            email: email.to_owned(),
            recovery_auth: BASE64URL_NOPAD.encode(&rand_bytes::<32>()),
        };
        let response = agent
            .put(&server.url("/v1/recovery"))
            .header("authorization", &auth)
            .send_json(&RecoverySet {
                auth_key: user.auth_key_b64.clone(),
                recovery_auth: begin.recovery_auth.clone(),
                recovery_wrapped_key: BASE64URL_NOPAD.encode(&rand_bytes::<72>()),
            })
            .unwrap();
        assert_eq!(response.status().as_u16(), 204);
        let grant: RecoveryBegun = agent
            .post(&server.url("/v1/recovery/begin"))
            .send_json(&begin)
            .unwrap()
            .body_mut()
            .read_json()
            .unwrap();
        let new = Credentials {
            kdf: fast_kdf(),
            auth_key: BASE64URL_NOPAD.encode(&rand_bytes::<32>()),
            wrapped_key: BASE64URL_NOPAD.encode(&rand_bytes::<72>()),
        };
        let response = agent
            .post(&server.url(route))
            .header("authorization", &auth)
            .send_json(&PasswordChange {
                auth_key: user.auth_key_b64,
                new: new.clone(),
            })
            .unwrap();
        assert_eq!(response.status().as_u16(), 204);
        let response = agent
            .post(&server.url("/v1/recovery/begin"))
            .send_json(&begin)
            .unwrap();
        assert_eq!(response.status().as_u16(), expected);
        let response = agent
            .post(&server.url("/v1/recovery/reset"))
            .send_json(&RecoveryReset {
                reset_token: grant.reset_token,
                new,
                device_id: new_ulid(),
            })
            .unwrap();
        assert_eq!(response.status().as_u16(), expected);
    }
}

#[test]
fn recovery_wrapping_consume_and_replace_invalidates_all_grants() {
    let server = TestServer::start_open();
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "recover-grants@example.com", "pw1", None);

    let set_rec = |token: &str, auth_key_b64: &str, secret: &[u8; 20]| -> String {
        let (rec_auth, rec_wrap) = split_recovery(secret);
        let rec_wrapped = aead_seal(
            &rec_wrap,
            &key_wrap_aad(b"canopy-sync/v1/recovery-key", &alice.account_id_bytes, 1),
            &alice.account_key,
        );
        let rec_auth_b64 = BASE64URL_NOPAD.encode(&rec_auth);
        let status = agent
            .put(&server.url("/v1/recovery"))
            .header("authorization", &format!("Bearer {token}"))
            .send_json(&RecoverySet {
                auth_key: auth_key_b64.to_owned(),
                recovery_auth: rec_auth_b64.clone(),
                recovery_wrapped_key: BASE64URL_NOPAD.encode(&rec_wrapped),
            })
            .unwrap()
            .status()
            .as_u16();
        assert_eq!(status, 204);
        rec_auth_b64
    };

    let begin_rec = |rec_auth_b64: &str| -> RecoveryBegun {
        let mut resp = agent
            .post(&server.url("/v1/recovery/begin"))
            .send_json(&RecoveryBegin {
                email: "recover-grants@example.com".to_owned(),
                recovery_auth: rec_auth_b64.to_owned(),
            })
            .unwrap();
        assert_eq!(resp.status().as_u16(), 200);
        resp.body_mut().read_json().unwrap()
    };

    let rec_secret_1 = rand_bytes::<20>();
    let rec_auth_1 = set_rec(&alice.token, &alice.auth_key_b64, &rec_secret_1);
    let grant_before_replace = begin_rec(&rec_auth_1);

    let rec_secret_2 = rand_bytes::<20>();
    let rec_auth_2 = set_rec(&alice.token, &alice.auth_key_b64, &rec_secret_2);

    let conn = Connection::open(server.db_path()).unwrap();
    let pending_after_replace: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM reset_tokens WHERE account_id = ?1 AND purpose = 'recovery'",
            [&alice.account_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        pending_after_replace, 0,
        "replacing recovery wrapping must delete prior recovery grants"
    );

    let new_kdf = fast_kdf();
    let (new_auth, new_wrap) = split_stretched(&stretch("pw2", &new_kdf));
    let new_wrapped = aead_seal(
        &new_wrap,
        &key_wrap_aad(b"canopy-sync/v1/key", &alice.account_id_bytes, 1),
        &alice.account_key,
    );
    let stale_replace_status = agent
        .post(&server.url("/v1/recovery/reset"))
        .send_json(&RecoveryReset {
            reset_token: grant_before_replace.reset_token,
            new: Credentials {
                kdf: new_kdf.clone(),
                auth_key: BASE64URL_NOPAD.encode(&new_auth),
                wrapped_key: BASE64URL_NOPAD.encode(&new_wrapped),
            },
            device_id: new_ulid(),
        })
        .unwrap()
        .status()
        .as_u16();
    assert_eq!(stale_replace_status, 401);

    let grant_a = begin_rec(&rec_auth_2);
    let grant_b = begin_rec(&rec_auth_2);

    let consume_status = agent
        .post(&server.url("/v1/recovery/reset"))
        .send_json(&RecoveryReset {
            reset_token: grant_a.reset_token,
            new: Credentials {
                kdf: new_kdf.clone(),
                auth_key: BASE64URL_NOPAD.encode(&new_auth),
                wrapped_key: BASE64URL_NOPAD.encode(&new_wrapped),
            },
            device_id: new_ulid(),
        })
        .unwrap()
        .status()
        .as_u16();
    assert_eq!(consume_status, 200);

    let pending_after_consume: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM reset_tokens WHERE account_id = ?1 AND purpose = 'recovery'",
            [&alice.account_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        pending_after_consume, 0,
        "consuming recovery wrapping must delete all sibling recovery grants"
    );

    let sibling_status = agent
        .post(&server.url("/v1/recovery/reset"))
        .send_json(&RecoveryReset {
            reset_token: grant_b.reset_token,
            new: Credentials {
                kdf: new_kdf,
                auth_key: BASE64URL_NOPAD.encode(&new_auth),
                wrapped_key: BASE64URL_NOPAD.encode(&new_wrapped),
            },
            device_id: new_ulid(),
        })
        .unwrap()
        .status()
        .as_u16();
    assert_eq!(sibling_status, 401);
}

#[test]
fn stale_credential_version_rejected_after_concurrent_rotation() {
    let server = TestServer::start_open();
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "race@example.com", "pw1", None);
    let email = canopy_sync_server::domain::Email::parse("race@example.com").unwrap();
    let auth = canopy_sync_server::domain::AuthContext {
        account_id: alice.account_id.clone(),
        device_id: alice.device_id.clone(),
        token_hash: canopy_sync_server::crypto::sha256(alice.token.as_bytes()),
    };

    let rec_secret = rand_bytes::<20>();
    let (rec_auth, rec_wrap) = split_recovery(&rec_secret);
    let rec_wrapped = aead_seal(
        &rec_wrap,
        &key_wrap_aad(b"canopy-sync/v1/recovery-key", &alice.account_id_bytes, 1),
        &alice.account_key,
    );
    let rec_set_status = agent
        .put(&server.url("/v1/recovery"))
        .header("authorization", &format!("Bearer {}", alice.token))
        .send_json(&RecoverySet {
            auth_key: alice.auth_key_b64.clone(),
            recovery_auth: BASE64URL_NOPAD.encode(&rec_auth),
            recovery_wrapped_key: BASE64URL_NOPAD.encode(&rec_wrapped),
        })
        .unwrap()
        .status()
        .as_u16();
    assert_eq!(rec_set_status, 204);

    let signin_lookup = server.store.lookup_signin(&email).unwrap().unwrap();
    let auth_lookup = server
        .store
        .lookup_account_auth_hash(&alice.account_id)
        .unwrap();
    let rec_lookup = server.store.lookup_recovery(&email).unwrap().unwrap();
    assert_eq!(signin_lookup.cred_version, auth_lookup.cred_version);
    assert_eq!(rec_lookup.cred_version, auth_lookup.cred_version);

    let new_kdf = fast_kdf();
    let (new_auth, new_wrap) = split_stretched(&stretch("pw2", &new_kdf));
    let new_wrapped = aead_seal(
        &new_wrap,
        &key_wrap_aad(b"canopy-sync/v1/key", &alice.account_id_bytes, 1),
        &alice.account_key,
    );
    let pw_change_status = agent
        .post(&server.url("/v1/password"))
        .header("authorization", &format!("Bearer {}", alice.token))
        .send_json(&PasswordChange {
            auth_key: alice.auth_key_b64.clone(),
            new: Credentials {
                kdf: new_kdf.clone(),
                auth_key: BASE64URL_NOPAD.encode(&new_auth),
                wrapped_key: BASE64URL_NOPAD.encode(&new_wrapped),
            },
        })
        .unwrap()
        .status()
        .as_u16();
    assert_eq!(pw_change_status, 204);

    let stale_dev = canopy_sync_server::domain::DeviceId::parse(&new_ulid()).unwrap();
    let signin_err = server
        .store
        .finish_signin(
            &signin_lookup.account_id,
            &stale_dev,
            signin_lookup.cred_version,
            64,
        )
        .unwrap_err();
    assert_eq!(signin_err.status.as_u16(), 401);

    let rec_begin_err = server
        .store
        .begin_recovery(&rec_lookup.account_id, rec_lookup.cred_version)
        .unwrap_err();
    assert_eq!(rec_begin_err.status.as_u16(), 401);

    let validated_kdf = canopy_sync_server::domain::ValidatedKdf::parse(new_kdf).unwrap();
    let wrapped_bytes = canopy_sync_server::domain::WrappedKeyBytes::parse(
        &BASE64URL_NOPAD.encode(&new_wrapped),
        "wrapped_key",
    )
    .unwrap();
    let pw_err = server
        .store
        .change_password(
            canopy_sync_wire::CredentialChange::Password,
            &auth,
            auth_lookup.cred_version,
            &validated_kdf,
            "stale-hash",
            &wrapped_bytes,
        )
        .unwrap_err();
    assert_eq!(pw_err.status.as_u16(), 401);

    let rec_set_err = server
        .store
        .set_recovery(
            &auth,
            auth_lookup.cred_version,
            "stale-rec-hash",
            &wrapped_bytes,
        )
        .unwrap_err();
    assert_eq!(rec_set_err.status.as_u16(), 401);

    let conn = Connection::open(server.db_path()).unwrap();
    let stale_device_exists: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM devices WHERE account_id = ?1 AND id = ?2",
            rusqlite::params![alice.account_id, stale_dev.as_str()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stale_device_exists, 0);
    let token_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM reset_tokens WHERE account_id = ?1",
            [&alice.account_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(token_count, 0);
}

#[test]
fn admission_controls_hash_semaphore_prehash_validation_polls_and_connections() {
    let dir = TempDir::new().unwrap();
    let mut cfg = Config::from_parts(dir.path().to_path_buf(), ConfigFile::default());
    cfg.signup = SignupMode::Open;
    cfg.server_hash = ServerHashParams {
        m_kib: 256,
        t: 1,
        p: 1,
    };
    cfg.limits.max_concurrent_hashes = 1;
    cfg.limits.max_waiting_polls = 2;
    cfg.limits.max_waiting_polls_per_account = 1;
    cfg.limits.max_connections = 8;

    let store = Store::open(&cfg.db_path()).unwrap();
    let secret = ServerSecret::load_or_create(&cfg.secret_path()).unwrap();
    let state = AppState::new(cfg, store, secret).unwrap();
    let hash_sem = state.hash_semaphore.clone();
    let watchers = state.watchers.clone();

    let (addr_tx, addr_rx) = oneshot::channel::<SocketAddr>();
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let handle = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let _ = addr_tx.send(listener.local_addr().unwrap());
            canopy_sync_server::serve(listener, state, async {
                let _ = shutdown_rx.await;
            })
            .await
            .unwrap();
        });
    });
    let bound = addr_rx.blocking_recv().unwrap();
    let base_url = format!("http://{bound}");
    let agent = http_agent();

    let kdf = fast_kdf();
    let (auth_key, wrap_key) = split_stretched(&stretch("pw", &kdf));
    let acct1_bytes = rand_bytes::<16>();
    let wrapped1 = aead_seal(
        &wrap_key,
        &key_wrap_aad(b"canopy-sync/v1/key", &acct1_bytes, 1),
        &rand_bytes::<32>(),
    );
    let mut s1 = agent
        .post(&format!("{base_url}/v1/accounts"))
        .send_json(&SignUp {
            email: "a1@example.com".to_owned(),
            kdf: kdf.clone(),
            auth_key: BASE64URL_NOPAD.encode(&auth_key),
            wrapped_key: BASE64URL_NOPAD.encode(&wrapped1),
            account_id: BASE64URL_NOPAD.encode(&acct1_bytes),
            device_id: new_ulid(),
            invite: None,
        })
        .unwrap();
    assert_eq!(s1.status().as_u16(), 201);
    let tok1: SignedUp = s1.body_mut().read_json().unwrap();

    let acct2_bytes = rand_bytes::<16>();
    let wrapped2 = aead_seal(
        &wrap_key,
        &key_wrap_aad(b"canopy-sync/v1/key", &acct2_bytes, 1),
        &rand_bytes::<32>(),
    );
    let mut s2 = agent
        .post(&format!("{base_url}/v1/accounts"))
        .send_json(&SignUp {
            email: "a2@example.com".to_owned(),
            kdf: kdf.clone(),
            auth_key: BASE64URL_NOPAD.encode(&auth_key),
            wrapped_key: BASE64URL_NOPAD.encode(&wrapped2),
            account_id: BASE64URL_NOPAD.encode(&acct2_bytes),
            device_id: new_ulid(),
            invite: None,
        })
        .unwrap();
    assert_eq!(s2.status().as_u16(), 201);
    let tok2: SignedUp = s2.body_mut().read_json().unwrap();

    let acct3_bytes = rand_bytes::<16>();
    let wrapped3 = aead_seal(
        &wrap_key,
        &key_wrap_aad(b"canopy-sync/v1/key", &acct3_bytes, 1),
        &rand_bytes::<32>(),
    );
    let mut s3 = agent
        .post(&format!("{base_url}/v1/accounts"))
        .send_json(&SignUp {
            email: "a3@example.com".to_owned(),
            kdf: kdf.clone(),
            auth_key: BASE64URL_NOPAD.encode(&auth_key),
            wrapped_key: BASE64URL_NOPAD.encode(&wrapped3),
            account_id: BASE64URL_NOPAD.encode(&acct3_bytes),
            device_id: new_ulid(),
            invite: None,
        })
        .unwrap();
    assert_eq!(s3.status().as_u16(), 201);
    let tok3: SignedUp = s3.body_mut().read_json().unwrap();

    let _held_permit = hash_sem.try_acquire().unwrap();
    let busy_resp = agent
        .post(&format!("{base_url}/v1/sessions"))
        .send_json(&SignIn {
            email: "a1@example.com".to_owned(),
            auth_key: BASE64URL_NOPAD.encode(&auth_key),
            device_id: new_ulid(),
        })
        .unwrap();
    assert_eq!(busy_resp.status().as_u16(), 503);
    assert!(busy_resp.headers().get("retry-after").is_some());

    let bad_recovery_reset = agent
        .post(&format!("{base_url}/v1/recovery/reset"))
        .send_json(&RecoveryReset {
            reset_token: "bogus-token".to_owned(),
            new: Credentials {
                kdf: kdf.clone(),
                auth_key: BASE64URL_NOPAD.encode(&auth_key),
                wrapped_key: BASE64URL_NOPAD.encode(&wrapped1),
            },
            device_id: new_ulid(),
        })
        .unwrap();
    assert_eq!(
        bad_recovery_reset.status().as_u16(),
        401,
        "invalid recovery reset token must be rejected before acquiring hash semaphore"
    );

    let bad_wipe_reset = agent
        .post(&format!("{base_url}/v1/reset"))
        .send_json(&Reset {
            reset_token: "bogus-token".to_owned(),
            new: Credentials {
                kdf,
                auth_key: BASE64URL_NOPAD.encode(&auth_key),
                wrapped_key: BASE64URL_NOPAD.encode(&wrapped1),
            },
            device_id: new_ulid(),
        })
        .unwrap();
    assert_eq!(
        bad_wipe_reset.status().as_u16(),
        401,
        "invalid wipe reset token must be rejected before acquiring hash semaphore"
    );
    drop(_held_permit);

    let url_poll = format!("{base_url}/v1/streams?wait=2");
    let t1_tok = tok1.token.clone();
    let url1 = url_poll.clone();
    let poll1 = std::thread::spawn(move || {
        http_agent()
            .get(&url1)
            .header("authorization", &format!("Bearer {t1_tok}"))
            .call()
            .unwrap()
            .status()
            .as_u16()
    });
    let t2_tok = tok2.token.clone();
    let url2 = url_poll.clone();
    let poll2 = std::thread::spawn(move || {
        http_agent()
            .get(&url2)
            .header("authorization", &format!("Bearer {t2_tok}"))
            .call()
            .unwrap()
            .status()
            .as_u16()
    });

    std::thread::sleep(Duration::from_millis(150));

    let acct_cap_resp = agent
        .get(&url_poll)
        .header("authorization", &format!("Bearer {}", tok1.token))
        .call()
        .unwrap();
    assert!(
        matches!(acct_cap_resp.status().as_u16(), 429 | 503),
        "per-account waiting poll cap must reject excess poll, got {}",
        acct_cap_resp.status().as_u16()
    );

    let global_cap_resp = agent
        .get(&url_poll)
        .header("authorization", &format!("Bearer {}", tok3.token))
        .call()
        .unwrap();
    assert_eq!(
        global_cap_resp.status().as_u16(),
        503,
        "global waiting poll cap must reject excess poll"
    );
    assert!(global_cap_resp.headers().get("retry-after").is_some());

    assert_eq!(poll1.join().unwrap(), 200);
    assert_eq!(poll2.join().unwrap(), 200);
    assert_eq!(
        watchers.active_accounts(),
        0,
        "watch entries must be removed when the last subscriber leaves"
    );

    let _ = shutdown_tx.send(());
    handle.join().unwrap();

    let conn_server = TestServer::start(|cfg, _| {
        cfg.limits.max_connections = 1;
    });
    let addr = conn_server.base_url.strip_prefix("http://").unwrap();
    let held_stream = std::net::TcpStream::connect(addr).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let mut excess_stream = std::net::TcpStream::connect(addr).unwrap();
    excess_stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    use std::io::{Read, Write};
    let _ = excess_stream.write_all(b"GET /v1/health HTTP/1.1\r\nHost: localhost\r\n\r\n");
    let mut buf = [0u8; 64];
    let n = excess_stream.read(&mut buf).unwrap_or(0);
    assert_eq!(
        n, 0,
        "excess connection beyond max_connections must be closed"
    );
    drop(held_stream);
}

#[test]
fn device_cap_prunes_empty_retired_and_counts_metadata_in_quota() {
    let quota = 5 * DEVICE_ROW_OVERHEAD_BYTES + ITEM_ROW_OVERHEAD_BYTES + 250;
    let server = TestServer::start(move |cfg, _| {
        cfg.limits.max_devices_per_account = 3;
        cfg.quota_bytes = quota;
    });
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "bounded@example.com", "pw", None);

    let meta_100 = BASE64URL_NOPAD.encode(&[0x11u8; 100]);
    assert_eq!(
        agent
            .put(&server.url(&format!("/v1/devices/{}/meta", alice.device_id)))
            .header("authorization", &format!("Bearer {}", alice.token))
            .send_json(&DeviceMetaPut {
                meta: meta_100.clone(),
            })
            .unwrap()
            .status()
            .as_u16(),
        204
    );

    let acct: AccountView = agent
        .get(&server.url("/v1/account"))
        .header("authorization", &format!("Bearer {}", alice.token))
        .call()
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    assert_eq!(
        acct.used_bytes,
        DEVICE_ROW_OVERHEAD_BYTES + 100,
        "device row overhead and metadata must count toward quota"
    );

    let meta_over = BASE64URL_NOPAD.encode(&vec![0x22u8; (quota as usize) + 1]);
    assert_eq!(
        agent
            .put(&server.url(&format!("/v1/devices/{}/meta", alice.device_id)))
            .header("authorization", &format!("Bearer {}", alice.token))
            .send_json(&DeviceMetaPut {
                meta: meta_over.clone(),
            })
            .unwrap()
            .status()
            .as_u16(),
        507,
        "oversized device metadata must be rejected with 507"
    );

    let rebind_over = agent
        .post(&server.url("/v1/sessions/rebind"))
        .header("authorization", &format!("Bearer {}", alice.token))
        .send_json(&Rebind {
            device: DeviceHello {
                id: new_ulid(),
                meta: meta_over,
            },
            retire_old: false,
        })
        .unwrap();
    assert_eq!(
        rebind_over.status().as_u16(),
        507,
        "rebind metadata exceeding quota must be rejected with 507"
    );

    let meta_20 = BASE64URL_NOPAD.encode(&[0x33u8; 20]);
    assert_eq!(
        agent
            .put(&server.url(&format!("/v1/devices/{}/meta", alice.device_id)))
            .header("authorization", &format!("Bearer {}", alice.token))
            .send_json(&DeviceMetaPut { meta: meta_20 })
            .unwrap()
            .status()
            .as_u16(),
        204
    );

    let dev2 = new_ulid();
    let sess2 = sign_in_device(
        &server,
        &agent,
        "bounded@example.com",
        &alice.auth_key_b64,
        &dev2,
    );
    let digest = BASE64URL_NOPAD.encode(&[7u8; 32]);
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&sess2.token, &dev2),
            (KIND_BATCH, 1, 1),
            &digest,
            b"keep-me"
        ),
        201
    );
    assert_eq!(
        agent
            .delete(&server.url("/v1/sessions/current"))
            .header("authorization", &format!("Bearer {}", sess2.token))
            .call()
            .unwrap()
            .status()
            .as_u16(),
        204
    );

    let dev3 = new_ulid();
    let sess3 = sign_in_device(
        &server,
        &agent,
        "bounded@example.com",
        &alice.auth_key_b64,
        &dev3,
    );
    assert_eq!(
        agent
            .delete(&server.url("/v1/sessions/current"))
            .header("authorization", &format!("Bearer {}", sess3.token))
            .call()
            .unwrap()
            .status()
            .as_u16(),
        204
    );

    let dev4 = new_ulid();
    let _sess4 = sign_in_device(
        &server,
        &agent,
        "bounded@example.com",
        &alice.auth_key_b64,
        &dev4,
    );

    let acct_after: AccountView = agent
        .get(&server.url("/v1/account"))
        .header("authorization", &format!("Bearer {}", alice.token))
        .call()
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    let ids: Vec<&str> = acct_after.devices.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids.len(), 3);
    assert!(
        !ids.contains(&dev3.as_str()),
        "empty retired device must be pruned"
    );
    assert!(
        ids.contains(&dev2.as_str()),
        "retired device with stream must be kept"
    );

    let dev5 = new_ulid();
    let _sess5 = sign_in_device(
        &server,
        &agent,
        "bounded@example.com",
        &alice.auth_key_b64,
        &dev5,
    );

    let dev6_resp = agent
        .post(&server.url("/v1/sessions"))
        .send_json(&SignIn {
            email: "bounded@example.com".to_owned(),
            auth_key: alice.auth_key_b64.clone(),
            device_id: new_ulid(),
        })
        .unwrap();
    assert_eq!(
        dev6_resp.status().as_u16(),
        507,
        "device enrollment must fail with 507 once active device cap is reached"
    );
}

#[test]
fn streams_poll_pages_devices_digests_and_items_and_returns_immediately_on_own_digests() {
    let dir = TempDir::new().unwrap();
    let mut cfg = Config::from_parts(dir.path().to_path_buf(), ConfigFile::default());
    cfg.signup = SignupMode::Open;
    cfg.server_hash = ServerHashParams {
        m_kib: 256,
        t: 1,
        p: 1,
    };
    let store = Store::open(&cfg.db_path()).unwrap();
    let secret = ServerSecret::load_or_create(&cfg.secret_path()).unwrap();
    let mut state = AppState::new(cfg, store, secret).unwrap();
    state.streams_page_item_limit = 2;
    state.streams_page_digest_limit = 2;
    state.streams_page_device_limit = 2;

    let (addr_tx, addr_rx) = oneshot::channel::<SocketAddr>();
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let handle = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let _ = addr_tx.send(listener.local_addr().unwrap());
            canopy_sync_server::serve(listener, state, async {
                let _ = shutdown_rx.await;
            })
            .await
            .unwrap();
        });
    });
    let bound = addr_rx.blocking_recv().unwrap();
    let base_url = format!("http://{bound}");
    let agent = http_agent();

    let kdf = fast_kdf();
    let (auth_key, wrap_key) = split_stretched(&stretch("pw", &kdf));
    let acct_bytes = rand_bytes::<16>();
    let wrapped = aead_seal(
        &wrap_key,
        &key_wrap_aad(b"canopy-sync/v1/key", &acct_bytes, 1),
        &rand_bytes::<32>(),
    );
    let dev_a = new_ulid();
    let auth_b64 = BASE64URL_NOPAD.encode(&auth_key);
    let mut s = agent
        .post(&format!("{base_url}/v1/accounts"))
        .send_json(&SignUp {
            email: "paged@example.com".to_owned(),
            kdf,
            auth_key: auth_b64.clone(),
            wrapped_key: BASE64URL_NOPAD.encode(&wrapped),
            account_id: BASE64URL_NOPAD.encode(&acct_bytes),
            device_id: dev_a.clone(),
            invite: None,
        })
        .unwrap();
    assert_eq!(s.status().as_u16(), 201);
    let tok_a: SignedUp = s.body_mut().read_json().unwrap();

    let mut peer_devices = Vec::new();
    for _ in 0..3 {
        let dev = new_ulid();
        let mut r = agent
            .post(&format!("{base_url}/v1/sessions"))
            .send_json(&SignIn {
                email: "paged@example.com".to_owned(),
                auth_key: auth_b64.clone(),
                device_id: dev.clone(),
            })
            .unwrap();
        assert_eq!(r.status().as_u16(), 200);
        let sess: Session = r.body_mut().read_json().unwrap();
        peer_devices.push((dev, sess.token));
    }

    for seq in 1..=5u64 {
        let d = BASE64URL_NOPAD.encode(&[seq as u8; 32]);
        assert_eq!(
            agent
                .put(&format!("{base_url}/v1/streams/{dev_a}/batches/{seq}"))
                .header("authorization", &format!("Bearer {}", tok_a.token))
                .header(HEADER_EPOCH, "1")
                .header(HEADER_DIGEST, &d)
                .send(b"own-body")
                .unwrap()
                .status()
                .as_u16(),
            201
        );
        let (peer_dev, peer_tok) = &peer_devices[0];
        assert_eq!(
            agent
                .put(&format!("{base_url}/v1/streams/{peer_dev}/batches/{seq}"))
                .header("authorization", &format!("Bearer {peer_tok}"))
                .header(HEADER_EPOCH, "1")
                .header(HEADER_DIGEST, &d)
                .send(b"peer-body")
                .unwrap()
                .status()
                .as_u16(),
            201
        );
    }

    let mut all_items = Vec::new();
    let mut all_digests = Vec::new();
    let mut all_devices = Vec::new();
    let mut own_cursor = 0u64;
    let mut peer_cursor = 0u64;
    let mut devices_after: Option<String> = None;
    let mut devices_done = false;
    let mut pages = 0usize;

    loop {
        pages += 1;
        let mut q = format!(
            "?wait=0&since={dev_a}:{own_cursor},{}:{peer_cursor}",
            peer_devices[0].0
        );
        if let Some(ref cur) = devices_after {
            q.push_str(&format!("&devices_after={cur}"));
        }
        let mut resp = agent
            .get(&format!("{base_url}/v1/streams{q}"))
            .header("authorization", &format!("Bearer {}", tok_a.token))
            .call()
            .unwrap();
        assert_eq!(resp.status().as_u16(), 200);
        let page: StreamsPage = resp.body_mut().read_json().unwrap();
        assert_eq!(
            page.own.head, 5,
            "own.head must always be reported for installation check"
        );
        assert!(page.items.len() <= 2);
        assert!(page.own.digests.len() <= 2);
        assert!(page.devices.len() <= 2);

        for item in &page.items {
            peer_cursor = peer_cursor.max(item.seq);
            all_items.push(item.seq);
        }
        for (seq, _) in &page.own.digests {
            own_cursor = own_cursor.max(*seq);
            all_digests.push(*seq);
        }
        if !devices_done {
            for dev in &page.devices {
                all_devices.push(dev.id.clone());
            }
            if let Some(cur) = page.devices_cursor {
                devices_after = Some(cur);
            } else {
                devices_done = true;
            }
        }
        if !page.more {
            break;
        }
        assert!(pages < 10, "pagination must terminate");
    }

    assert_eq!(all_items, vec![1, 2, 3, 4, 5]);
    assert_eq!(all_digests, vec![1, 2, 3, 4, 5]);
    assert_eq!(all_devices.len(), 4);

    let start = Instant::now();
    let mut fast_resp = agent
        .get(&format!(
            "{base_url}/v1/streams?wait=2&since={dev_a}:3,{}:5",
            peer_devices[0].0
        ))
        .header("authorization", &format!("Bearer {}", tok_a.token))
        .call()
        .unwrap();
    let elapsed = start.elapsed();
    assert_eq!(fast_resp.status().as_u16(), 200);
    let fast_page: StreamsPage = fast_resp.body_mut().read_json().unwrap();
    assert_eq!(fast_page.own.digests.len(), 2);
    assert!(
        elapsed < Duration::from_secs(1),
        "poll with available own digests must return immediately, took {elapsed:?}"
    );

    let _ = shutdown_tx.send(());
    handle.join().unwrap();
}

#[test]
fn trusted_proxy_xff_handling_and_spoof_rejection() {
    let untrusted = TestServer::start(|cfg, _| {
        cfg.rate_limit.prelogin_per_ip = RateLimitRule {
            capacity: 1,
            window_secs: 60,
        };
    });
    let agent = http_agent();
    let r1 = agent
        .post(&untrusted.url("/v1/prelogin"))
        .header("x-forwarded-for", "203.0.113.1")
        .send_json(&Prelogin {
            email: "u1@example.com".to_owned(),
        })
        .unwrap();
    assert_eq!(r1.status().as_u16(), 200);
    let r2 = agent
        .post(&untrusted.url("/v1/prelogin"))
        .header("x-forwarded-for", "203.0.113.2")
        .send_json(&Prelogin {
            email: "u2@example.com".to_owned(),
        })
        .unwrap();
    assert_eq!(
        r2.status().as_u16(),
        429,
        "untrusted peer must ignore X-Forwarded-For"
    );

    let trusted = TestServer::start(|cfg, _| {
        cfg.trusted_proxies = vec![IpAddr::V4(Ipv4Addr::LOCALHOST)];
        cfg.rate_limit.prelogin_per_ip = RateLimitRule {
            capacity: 1,
            window_secs: 60,
        };
    });
    let t1 = agent
        .post(&trusted.url("/v1/prelogin"))
        .header("x-forwarded-for", "198.51.100.1, 203.0.113.10")
        .send_json(&Prelogin {
            email: "t1@example.com".to_owned(),
        })
        .unwrap();
    assert_eq!(t1.status().as_u16(), 200);
    let t2 = agent
        .post(&trusted.url("/v1/prelogin"))
        .header("x-forwarded-for", "198.51.100.2, 203.0.113.10")
        .send_json(&Prelogin {
            email: "t2@example.com".to_owned(),
        })
        .unwrap();
    assert_eq!(
        t2.status().as_u16(),
        429,
        "rightmost non-trusted XFF IP must be used so client cannot spoof left entries"
    );
    let t3 = agent
        .post(&trusted.url("/v1/prelogin"))
        .header("x-forwarded-for", "203.0.113.11")
        .send_json(&Prelogin {
            email: "t3@example.com".to_owned(),
        })
        .unwrap();
    assert_eq!(
        t3.status().as_u16(),
        200,
        "distinct client IP behind trusted proxy gets its own bucket"
    );
}

#[test]
fn kdf_validation_matches_client_range() {
    use canopy_sync_server::domain::ValidatedKdf;

    let mut accepted = Vec::new();
    for (m_kib, t, p) in [
        (256, 1, 1),
        (524_288, 32, 16),
        (8, 1, 16),
        (65_536, 2, 1),
        (65_536, 11, 1),
        (65_536, 3, 5),
        (65_535, 3, 1),
    ] {
        let kdf = KdfInfo {
            m_kib,
            t,
            p,
            ..fast_kdf()
        };
        if ValidatedKdf::parse(kdf).is_ok() {
            accepted.push((m_kib, t, p));
        }
    }
    assert!(
        accepted.is_empty(),
        "server accepted unsupported client KDFs: {accepted:?}"
    );

    for (m_kib, t, p) in [
        (
            canopy_sync_wire::MIN_KDF_M_KIB,
            canopy_sync_wire::MIN_KDF_T,
            canopy_sync_wire::MIN_KDF_P,
        ),
        (
            canopy_sync_wire::MAX_KDF_M_KIB,
            canopy_sync_wire::MAX_KDF_T,
            canopy_sync_wire::MAX_KDF_P,
        ),
    ] {
        let kdf = KdfInfo {
            m_kib,
            t,
            p,
            ..fast_kdf()
        };
        assert!(
            ValidatedKdf::parse(kdf).is_ok(),
            "server must accept valid client KDF ({m_kib}, {t}, {p})"
        );
    }

    let server = TestServer::start_open();
    let agent = http_agent();
    let cheap_kdf = KdfInfo {
        m_kib: 256,
        t: 1,
        p: 1,
        ..fast_kdf()
    };
    let resp = agent
        .post(&server.url("/v1/accounts"))
        .send_json(&SignUp {
            email: "cheap-kdf@example.com".to_owned(),
            kdf: cheap_kdf,
            auth_key: BASE64URL_NOPAD.encode(&rand_bytes::<32>()),
            wrapped_key: BASE64URL_NOPAD.encode(&rand_bytes::<73>()),
            account_id: BASE64URL_NOPAD.encode(&rand_bytes::<16>()),
            device_id: new_ulid(),
            invite: None,
        })
        .unwrap();
    assert_eq!(
        resp.status().as_u16(),
        400,
        "wire signup with cheap KDF must be rejected with 400"
    );
}

#[cfg(unix)]
#[test]
fn init_sets_private_permissions_under_umask_022() {
    use std::os::unix::fs::PermissionsExt;

    let bin = env!("CARGO_BIN_EXE_canopy-sync-server");
    let parent = TempDir::new().unwrap();
    let data_dir = parent.path().join("private-data");

    let status = Command::new("sh")
        .args([
            "-c",
            r#"umask 022 && "$1" init --data-dir "$2" --listen 127.0.0.1:0 --public-url https://sync.example.com"#,
            "sh",
            bin,
            data_dir.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success(), "init under umask 022 must succeed");

    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&data_dir), 0o700, "data_dir must be 0700");
    assert_eq!(mode(&data_dir.join("config.toml")), 0o600);
    assert_eq!(mode(&data_dir.join("server.secret")), 0o600);
    assert_eq!(mode(&data_dir.join("sync.sqlite3")), 0o600);
    for sidecar in ["sync.sqlite3-wal", "sync.sqlite3-shm"] {
        let path = data_dir.join(sidecar);
        if path.exists() {
            assert_eq!(mode(&path), 0o600, "{sidecar} must be 0600");
        }
    }
}

#[test]
fn own_digest_history_with_middle_cursor_and_concurrent_resend() {
    let server = TestServer::start_open();
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "own-digests@example.org", "pw", None);

    let mut expected_digests = Vec::new();
    for seq in 1..=4u64 {
        let digest = BASE64URL_NOPAD.encode(&[seq as u8; 32]);
        assert_eq!(
            put_item(
                &server,
                &agent,
                (&alice.token, &alice.device_id),
                (KIND_BATCH, seq, 1),
                &digest,
                b"fixture"
            ),
            201
        );
        expected_digests.push((seq, digest));
    }

    let full = get_streams(&server, &agent, &alice.token, "?wait=0");
    assert_eq!(full.own.head, 4);
    assert_eq!(full.own.digests, expected_digests);

    let middle = get_streams(
        &server,
        &agent,
        &alice.token,
        &format!("?wait=0&since={}:2", alice.device_id),
    );
    assert_eq!(middle.own.head, 4);
    assert_eq!(middle.own.digests, expected_digests[2..]);

    let caught_up = get_streams(
        &server,
        &agent,
        &alice.token,
        &format!("?wait=0&since={}:4", alice.device_id),
    );
    assert_eq!(caught_up.own.head, 4);
    assert!(caught_up.own.digests.is_empty());

    let bob = sign_up_user(&server, &agent, "concurrent-resend@example.org", "pw", None);
    let barrier = std::sync::Barrier::new(2);
    let mut results = std::thread::scope(|s| {
        let submit = || {
            let agent = http_agent();
            let digest = BASE64URL_NOPAD.encode(&[0x55; 32]);
            barrier.wait();
            put_item(
                &server,
                &agent,
                (&bob.token, &bob.device_id),
                (KIND_BATCH, 1, 1),
                &digest,
                b"fixture",
            )
        };
        let other = s.spawn(submit);
        [submit(), other.join().unwrap()]
    });
    results.sort();
    assert_eq!(results, [200, 201]);
    assert_eq!(
        get_streams(&server, &agent, &bob.token, "?wait=0").own.head,
        1
    );
}

#[test]
fn store_open_records_schema_version_and_rejects_mismatched_databases() {
    let dir = TempDir::new().unwrap();

    let fresh_path = dir.path().join("fresh.sqlite3");
    let _store = Store::open(&fresh_path).expect("fresh database must open");
    let conn = Connection::open(&fresh_path).unwrap();
    let version: i32 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, canopy_sync_server::store::SCHEMA_VERSION);
    drop(conn);
    drop(_store);
    let _reopened = Store::open(&fresh_path).expect("reopening matching version must succeed");

    let wrong_version_path = dir.path().join("wrong-version.sqlite3");
    {
        let c = Connection::open(&wrong_version_path).unwrap();
        c.execute_batch("PRAGMA user_version = 99;").unwrap();
    }
    let err = Store::open(&wrong_version_path)
        .err()
        .expect("database with unknown schema version must be refused");
    assert!(
        err.to_string().contains("99"),
        "error should report unexpected version, got: {err}"
    );

    let unversioned_path = dir.path().join("unversioned.sqlite3");
    {
        let c = Connection::open(&unversioned_path).unwrap();
        c.execute_batch("CREATE TABLE accounts (id TEXT PRIMARY KEY);")
            .unwrap();
    }
    let err = Store::open(&unversioned_path)
        .err()
        .expect("unversioned database with existing tables must be refused");
    assert!(
        err.to_string().contains("user_version=0"),
        "error should report unversioned schema, got: {err}"
    );
}

#[test]
fn recovery_and_signin_succeed_at_active_device_cap_with_retained_stream() {
    let server = TestServer::start(|cfg, _| {
        cfg.limits.max_devices_per_account = 1;
    });
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "cap-one@example.com", "pw1", None);

    let digest = BASE64URL_NOPAD.encode(&[9u8; 32]);
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 1, 1),
            &digest,
            b"retained stream item",
        ),
        201
    );

    let blocked_signin = agent
        .post(&server.url("/v1/sessions"))
        .send_json(&SignIn {
            email: "cap-one@example.com".to_owned(),
            auth_key: alice.auth_key_b64.clone(),
            device_id: new_ulid(),
        })
        .unwrap();
    assert_eq!(
        blocked_signin.status().as_u16(),
        507,
        "second active device must be rejected at active cap 1"
    );

    let rec_secret = rand_bytes::<20>();
    let (rec_auth, rec_wrap) = split_recovery(&rec_secret);
    let rec_wrapped = aead_seal(
        &rec_wrap,
        &key_wrap_aad(b"canopy-sync/v1/recovery-key", &alice.account_id_bytes, 1),
        &alice.account_key,
    );
    let rec_auth_b64 = BASE64URL_NOPAD.encode(&rec_auth);
    assert_eq!(
        agent
            .put(&server.url("/v1/recovery"))
            .header("authorization", &format!("Bearer {}", alice.token))
            .send_json(&RecoverySet {
                auth_key: alice.auth_key_b64.clone(),
                recovery_auth: rec_auth_b64.clone(),
                recovery_wrapped_key: BASE64URL_NOPAD.encode(&rec_wrapped),
            })
            .unwrap()
            .status()
            .as_u16(),
        204
    );

    let mut begin_resp = agent
        .post(&server.url("/v1/recovery/begin"))
        .send_json(&RecoveryBegin {
            email: "cap-one@example.com".to_owned(),
            recovery_auth: rec_auth_b64,
        })
        .unwrap();
    assert_eq!(begin_resp.status().as_u16(), 200);
    let grant: RecoveryBegun = begin_resp.body_mut().read_json().unwrap();

    let new_kdf = fast_kdf();
    let (new_auth, new_wrap) = split_stretched(&stretch("pw2", &new_kdf));
    let new_auth_b64 = BASE64URL_NOPAD.encode(&new_auth);
    let new_wrapped = aead_seal(
        &new_wrap,
        &key_wrap_aad(b"canopy-sync/v1/key", &alice.account_id_bytes, 1),
        &alice.account_key,
    );
    let dev_recovered = new_ulid();
    let mut rec_resp = agent
        .post(&server.url("/v1/recovery/reset"))
        .send_json(&RecoveryReset {
            reset_token: grant.reset_token,
            new: Credentials {
                kdf: new_kdf,
                auth_key: new_auth_b64.clone(),
                wrapped_key: BASE64URL_NOPAD.encode(&new_wrapped),
            },
            device_id: dev_recovered.clone(),
        })
        .unwrap();
    assert_eq!(
        rec_resp.status().as_u16(),
        200,
        "recovery must succeed at active device cap 1 even with a retained stream"
    );
    let recovered_session: Session = rec_resp.body_mut().read_json().unwrap();

    let streams = get_streams(&server, &agent, &recovered_session.token, "?wait=0");
    assert_eq!(
        streams.items.len(),
        1,
        "retained stream from retired device must survive recovery"
    );
    assert_eq!(streams.items[0].device, alice.device_id);

    let digest2 = BASE64URL_NOPAD.encode(&[10u8; 32]);
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&recovered_session.token, &dev_recovered),
            (KIND_BATCH, 1, 1),
            &digest2,
            b"second retained item",
        ),
        201
    );

    assert_eq!(
        agent
            .delete(&server.url("/v1/sessions/current"))
            .header(
                "authorization",
                &format!("Bearer {}", recovered_session.token)
            )
            .call()
            .unwrap()
            .status()
            .as_u16(),
        204
    );

    let dev_after_signout = new_ulid();
    let signed_in = sign_in_device(
        &server,
        &agent,
        "cap-one@example.com",
        &new_auth_b64,
        &dev_after_signout,
    );
    let streams2 = get_streams(&server, &agent, &signed_in.token, "?wait=0");
    assert_eq!(
        streams2.items.len(),
        2,
        "both retained streams remain readable after sign-out and replacement sign-in"
    );
}

#[test]
fn durable_row_overhead_bounds_tiny_items_and_retired_devices_and_reclaims() {
    let tiny_item_cost = ITEM_ROW_OVERHEAD_BYTES + 1;
    let initial_quota = DEVICE_ROW_OVERHEAD_BYTES + 2 * tiny_item_cost;
    let server = TestServer::start(move |cfg, _| {
        cfg.limits.max_devices_per_account = 2;
        cfg.quota_bytes = initial_quota;
    });
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "overhead@example.com", "pw", None);

    let read_used = |token: &str| -> u64 {
        let acct: AccountView = agent
            .get(&server.url("/v1/account"))
            .header("authorization", &format!("Bearer {token}"))
            .call()
            .unwrap()
            .body_mut()
            .read_json()
            .unwrap();
        acct.used_bytes
    };

    assert_eq!(read_used(&alice.token), DEVICE_ROW_OVERHEAD_BYTES);

    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 1, 1),
            &BASE64URL_NOPAD.encode(&[1u8; 32]),
            b"a",
        ),
        201
    );
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 2, 1),
            &BASE64URL_NOPAD.encode(&[2u8; 32]),
            b"b",
        ),
        201
    );
    assert_eq!(read_used(&alice.token), initial_quota);

    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 3, 1),
            &BASE64URL_NOPAD.encode(&[3u8; 32]),
            b"c",
        ),
        507,
        "third 1-byte item must hit quota via per-item durable overhead"
    );

    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_SNAPSHOT, 3, 1),
            &BASE64URL_NOPAD.encode(&[4u8; 32]),
            b"s",
        ),
        201,
        "snapshot compaction must reclaim per-row overhead of superseded items"
    );
    assert_eq!(
        read_used(&alice.token),
        DEVICE_ROW_OVERHEAD_BYTES + tiny_item_cost
    );

    assert_eq!(
        agent
            .delete(&server.url("/v1/sessions/current"))
            .header("authorization", &format!("Bearer {}", alice.token))
            .call()
            .unwrap()
            .status()
            .as_u16(),
        204
    );

    let dev2 = new_ulid();
    let sess2 = sign_in_device(
        &server,
        &agent,
        "overhead@example.com",
        &alice.auth_key_b64,
        &dev2,
    );
    assert_eq!(
        read_used(&sess2.token),
        2 * DEVICE_ROW_OVERHEAD_BYTES + tiny_item_cost
    );

    assert_eq!(
        agent
            .delete(&server.url("/v1/sessions/current"))
            .header("authorization", &format!("Bearer {}", sess2.token))
            .call()
            .unwrap()
            .status()
            .as_u16(),
        204
    );

    let dev3 = new_ulid();
    let sess3 = sign_in_device(
        &server,
        &agent,
        "overhead@example.com",
        &alice.auth_key_b64,
        &dev3,
    );
    assert_eq!(
        read_used(&sess3.token),
        2 * DEVICE_ROW_OVERHEAD_BYTES + tiny_item_cost,
        "pruning empty retired dev2 must reclaim its device row overhead"
    );

    assert_eq!(
        put_item(
            &server,
            &agent,
            (&sess3.token, &dev3),
            (KIND_BATCH, 1, 1),
            &BASE64URL_NOPAD.encode(&[5u8; 32]),
            b"x",
        ),
        507,
        "item upload beyond remaining quota (with 2 device rows) must fail with 507"
    );

    let code = server
        .store
        .create_reset_code("overhead@example.com")
        .unwrap();
    let mut begin_resp = agent
        .post(&server.url("/v1/reset/begin"))
        .send_json(&ResetBegin {
            email: "overhead@example.com".to_owned(),
            code,
        })
        .unwrap();
    assert_eq!(begin_resp.status().as_u16(), 200);
    let begun: ResetBegun = begin_resp.body_mut().read_json().unwrap();

    let new_kdf = fast_kdf();
    let (new_auth, new_wrap) = split_stretched(&stretch("pw2", &new_kdf));
    let new_wrapped = aead_seal(
        &new_wrap,
        &key_wrap_aad(b"canopy-sync/v1/key", &alice.account_id_bytes, 2),
        &rand_bytes::<32>(),
    );
    let mut wipe_resp = agent
        .post(&server.url("/v1/reset"))
        .send_json(&Reset {
            reset_token: begun.reset_token,
            new: Credentials {
                kdf: new_kdf,
                auth_key: BASE64URL_NOPAD.encode(&new_auth),
                wrapped_key: BASE64URL_NOPAD.encode(&new_wrapped),
            },
            device_id: new_ulid(),
        })
        .unwrap();
    assert_eq!(wipe_resp.status().as_u16(), 200);
    let wiped_sess: Session = wipe_resp.body_mut().read_json().unwrap();

    let acct_after_wipe: AccountView = agent
        .get(&server.url("/v1/account"))
        .header("authorization", &format!("Bearer {}", wiped_sess.token))
        .call()
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    assert_eq!(
        acct_after_wipe.used_bytes,
        (acct_after_wipe.devices.len() as u64) * DEVICE_ROW_OVERHEAD_BYTES,
        "wipe must reclaim all item overhead and match remaining device row overhead"
    );
}

#[test]
fn last_directory_continuation_page_returns_immediately_with_positive_wait() {
    let dir = TempDir::new().unwrap();
    let mut cfg = Config::from_parts(dir.path().to_path_buf(), ConfigFile::default());
    cfg.signup = SignupMode::Open;
    cfg.server_hash = ServerHashParams {
        m_kib: 256,
        t: 1,
        p: 1,
    };
    let store = Store::open(&cfg.db_path()).unwrap();
    let secret = ServerSecret::load_or_create(&cfg.secret_path()).unwrap();
    let mut state = AppState::new(cfg, store, secret).unwrap();
    state.streams_page_device_limit = 2;

    let (addr_tx, addr_rx) = oneshot::channel::<SocketAddr>();
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let handle = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let _ = addr_tx.send(listener.local_addr().unwrap());
            canopy_sync_server::serve(listener, state, async {
                let _ = shutdown_rx.await;
            })
            .await
            .unwrap();
        });
    });
    let bound = addr_rx.blocking_recv().unwrap();
    let base_url = format!("http://{bound}");
    let agent = http_agent();

    let kdf = fast_kdf();
    let (auth_key, wrap_key) = split_stretched(&stretch("pw", &kdf));
    let acct_bytes = rand_bytes::<16>();
    let wrapped = aead_seal(
        &wrap_key,
        &key_wrap_aad(b"canopy-sync/v1/key", &acct_bytes, 1),
        &rand_bytes::<32>(),
    );
    let dev_a = new_ulid();
    let auth_b64 = BASE64URL_NOPAD.encode(&auth_key);
    let mut s = agent
        .post(&format!("{base_url}/v1/accounts"))
        .send_json(&SignUp {
            email: "dir-wait@example.com".to_owned(),
            kdf,
            auth_key: auth_b64.clone(),
            wrapped_key: BASE64URL_NOPAD.encode(&wrapped),
            account_id: BASE64URL_NOPAD.encode(&acct_bytes),
            device_id: dev_a.clone(),
            invite: None,
        })
        .unwrap();
    assert_eq!(s.status().as_u16(), 201);
    let tok_a: SignedUp = s.body_mut().read_json().unwrap();

    for _ in 0..3 {
        let mut r = agent
            .post(&format!("{base_url}/v1/sessions"))
            .send_json(&SignIn {
                email: "dir-wait@example.com".to_owned(),
                auth_key: auth_b64.clone(),
                device_id: new_ulid(),
            })
            .unwrap();
        assert_eq!(r.status().as_u16(), 200);
        let _: Session = r.body_mut().read_json().unwrap();
    }

    let mut res = agent
        .get(&format!("{base_url}/v1/streams?wait=0"))
        .header("authorization", &format!("Bearer {}", tok_a.token))
        .call()
        .unwrap();
    let first: StreamsPage = res.body_mut().read_json().unwrap();
    assert!(first.more);
    let cursor = first.devices_cursor.expect("first page must have cursor");

    let start = Instant::now();
    let mut res = agent
        .get(&format!(
            "{base_url}/v1/streams?devices_after={cursor}&wait=2"
        ))
        .header("authorization", &format!("Bearer {}", tok_a.token))
        .call()
        .unwrap();
    let last: StreamsPage = res.body_mut().read_json().unwrap();
    let elapsed = start.elapsed();

    let _ = shutdown_tx.send(());
    handle.join().unwrap();

    assert_eq!(last.devices.len(), 2);
    assert!(!last.more);
    assert!(
        elapsed < Duration::from_secs(1),
        "last directory continuation page waited {elapsed:?} instead of returning immediately"
    );
}

#[test]
fn get_account_checks_session_and_wipe_marker_in_same_transaction() {
    let server = TestServer::start_open();
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "tx-account@example.com", "pw", None);

    let alice_hash = canopy_sync_server::crypto::sha256(alice.token.as_bytes());
    let alice_auth = server
        .store
        .authenticate(&alice_hash)
        .expect("initial auth must succeed");

    let dev2 = new_ulid();
    let sess2 = sign_in_device(
        &server,
        &agent,
        "tx-account@example.com",
        &alice.auth_key_b64,
        &dev2,
    );
    let sess2_hash = canopy_sync_server::crypto::sha256(sess2.token.as_bytes());
    let sess2_auth = server
        .store
        .authenticate(&sess2_hash)
        .expect("second device auth must succeed");

    server.store.sign_out(&sess2_auth).unwrap();
    let revoked_err = server
        .store
        .get_account(&sess2_auth)
        .expect_err("signed-out session must not read account after in-flight sign-out");
    assert_eq!(revoked_err.status.as_u16(), 401);

    let code = server
        .store
        .create_reset_code("tx-account@example.com")
        .unwrap();
    let mut begin_resp = agent
        .post(&server.url("/v1/reset/begin"))
        .send_json(&ResetBegin {
            email: "tx-account@example.com".to_owned(),
            code,
        })
        .unwrap();
    assert_eq!(begin_resp.status().as_u16(), 200);
    let begun: ResetBegun = begin_resp.body_mut().read_json().unwrap();

    let new_kdf = fast_kdf();
    let (new_auth, new_wrap) = split_stretched(&stretch("pw2", &new_kdf));
    let new_wrapped = aead_seal(
        &new_wrap,
        &key_wrap_aad(b"canopy-sync/v1/key", &alice.account_id_bytes, 2),
        &rand_bytes::<32>(),
    );
    let wipe_resp = agent
        .post(&server.url("/v1/reset"))
        .send_json(&Reset {
            reset_token: begun.reset_token,
            new: Credentials {
                kdf: new_kdf,
                auth_key: BASE64URL_NOPAD.encode(&new_auth),
                wrapped_key: BASE64URL_NOPAD.encode(&new_wrapped),
            },
            device_id: new_ulid(),
        })
        .unwrap();
    assert_eq!(wipe_resp.status().as_u16(), 200);

    let wiped_err = server
        .store
        .get_account(&alice_auth)
        .expect_err("pre-wipe AuthContext must not observe post-wipe account metadata");
    assert_eq!(
        wiped_err.status.as_u16(),
        410,
        "pre-wipe AuthContext must receive 410 Gone via wipe-marker path"
    );
}

#[test]
fn config_rejects_limits_above_semaphore_max_and_unknown_peer_is_untrusted() {
    let over = tokio::sync::Semaphore::MAX_PERMITS + 1;
    let mut hash_cfg = ConfigFile::default();
    hash_cfg.limits.max_concurrent_hashes = over;
    assert!(
        hash_cfg.validate().is_err(),
        "max_concurrent_hashes above Semaphore::MAX_PERMITS must be rejected"
    );

    let mut conn_cfg = ConfigFile::default();
    conn_cfg.limits.max_connections = over;
    assert!(
        conn_cfg.validate().is_err(),
        "max_connections above Semaphore::MAX_PERMITS must be rejected"
    );

    let dir = TempDir::new().unwrap();
    let mut cfg = Config::from_parts(dir.path().to_path_buf(), ConfigFile::default());
    cfg.trusted_proxies = vec![
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V4(Ipv4Addr::UNSPECIFIED),
    ];
    cfg.rate_limit.prelogin_per_ip = RateLimitRule {
        capacity: 1,
        window_secs: 60,
    };
    cfg.rate_limit.prelogin_per_email = RateLimitRule {
        capacity: 100,
        window_secs: 60,
    };
    cfg.server_hash = ServerHashParams {
        m_kib: 256,
        t: 1,
        p: 1,
    };
    let store = Store::open(&cfg.db_path()).unwrap();
    let secret = ServerSecret::load_or_create(&cfg.secret_path()).unwrap();
    let state = AppState::new(cfg, store, secret).unwrap();

    let (addr_tx, addr_rx) = oneshot::channel::<SocketAddr>();
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let handle = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let _ = addr_tx.send(listener.local_addr().unwrap());
            let app = canopy_sync_server::routes::router(state);
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = shutdown_rx.await;
                })
                .await
                .unwrap();
        });
    });

    let bound = addr_rx.blocking_recv().unwrap();
    let base_url = format!("http://{bound}");
    let agent = http_agent();

    let r1 = agent
        .post(&format!("{base_url}/v1/prelogin"))
        .header("x-forwarded-for", "203.0.113.1")
        .send_json(&Prelogin {
            email: "unknown-peer-1@example.com".to_owned(),
        })
        .unwrap();
    assert_eq!(r1.status().as_u16(), 200);

    let r2 = agent
        .post(&format!("{base_url}/v1/prelogin"))
        .header("x-forwarded-for", "203.0.113.2")
        .send_json(&Prelogin {
            email: "unknown-peer-2@example.com".to_owned(),
        })
        .unwrap();
    let status2 = r2.status().as_u16();

    let _ = shutdown_tx.send(());
    handle.join().unwrap();

    assert_eq!(
        status2, 429,
        "request without ConnectInfo must never synthesize trusted loopback or trust X-Forwarded-For"
    );
}

#[test]
fn reset_commit_rechecks_token_and_epoch_after_prevalidation() {
    use canopy_sync_server::crypto::{hash_auth_secret, sha256};
    use canopy_sync_server::domain::{DeviceId, ResetTokenPurpose, ValidatedKdf, WrappedKeyBytes};

    let server = TestServer::start_open();
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "commit-recheck@example.com", "pw1", None);

    let rec_secret = rand_bytes::<20>();
    let (rec_auth, rec_wrap) = split_recovery(&rec_secret);
    let rec_wrapped = aead_seal(
        &rec_wrap,
        &key_wrap_aad(b"canopy-sync/v1/recovery-key", &alice.account_id_bytes, 1),
        &alice.account_key,
    );
    let rec_auth_b64 = BASE64URL_NOPAD.encode(&rec_auth);
    assert_eq!(
        agent
            .put(&server.url("/v1/recovery"))
            .header("authorization", &format!("Bearer {}", alice.token))
            .send_json(&RecoverySet {
                auth_key: alice.auth_key_b64.clone(),
                recovery_auth: rec_auth_b64.clone(),
                recovery_wrapped_key: BASE64URL_NOPAD.encode(&rec_wrapped),
            })
            .unwrap()
            .status()
            .as_u16(),
        204
    );

    let new_kdf = ValidatedKdf::parse(fast_kdf()).unwrap();
    let new_hash = hash_auth_secret(
        &rand_bytes::<32>(),
        ServerHashParams {
            m_kib: 256,
            t: 1,
            p: 1,
        },
    )
    .unwrap();
    let new_wrapped = WrappedKeyBytes::parse(
        &BASE64URL_NOPAD.encode(&aead_seal(
            &rand_bytes::<32>(),
            &key_wrap_aad(b"canopy-sync/v1/key", &alice.account_id_bytes, 1),
            &alice.account_key,
        )),
        "wrapped_key",
    )
    .unwrap();

    let rec_grant_1 = server.store.begin_recovery(&alice.account_id, 2).unwrap();
    let rec_hash_1 = sha256(rec_grant_1.reset_token.as_bytes());
    server
        .store
        .validate_reset_token(&rec_hash_1, ResetTokenPurpose::Recovery)
        .expect("prevalidation must pass while recovery grant is live");
    let conn = Connection::open(server.db_path()).unwrap();
    conn.execute(
        "DELETE FROM reset_tokens WHERE token_hash = ?1",
        [rec_hash_1.as_slice()],
    )
    .unwrap();
    let err = server
        .store
        .finish_recovery_reset(
            &rec_hash_1,
            &new_kdf,
            &new_hash,
            &new_wrapped,
            &DeviceId::parse(&new_ulid()).unwrap(),
            64,
        )
        .expect_err("commit must reject recovery token invalidated after prevalidation");
    assert_eq!(err.status.as_u16(), 401);

    let rec_grant_2 = server.store.begin_recovery(&alice.account_id, 2).unwrap();
    let rec_hash_2 = sha256(rec_grant_2.reset_token.as_bytes());
    server
        .store
        .validate_reset_token(&rec_hash_2, ResetTokenPurpose::Recovery)
        .expect("prevalidation must pass before epoch change");
    conn.execute(
        "UPDATE accounts SET key_epoch = key_epoch + 1 WHERE id = ?1",
        [&alice.account_id],
    )
    .unwrap();
    let err = server
        .store
        .finish_recovery_reset(
            &rec_hash_2,
            &new_kdf,
            &new_hash,
            &new_wrapped,
            &DeviceId::parse(&new_ulid()).unwrap(),
            64,
        )
        .expect_err("commit must reject recovery when epoch changed after prevalidation");
    assert_eq!(err.status.as_u16(), 409);

    let code_1 = server
        .store
        .create_reset_code("commit-recheck@example.com")
        .unwrap();
    let wipe_grant_1 = server
        .store
        .begin_wipe_reset(
            &canopy_sync_server::domain::Email::parse("commit-recheck@example.com").unwrap(),
            &sha256(code_1.as_bytes()),
        )
        .unwrap();
    let wipe_hash_1 = sha256(wipe_grant_1.reset_token.as_bytes());
    server
        .store
        .validate_reset_token(&wipe_hash_1, ResetTokenPurpose::WipeReset)
        .expect("prevalidation must pass while wipe grant is live");
    conn.execute(
        "DELETE FROM reset_tokens WHERE token_hash = ?1",
        [wipe_hash_1.as_slice()],
    )
    .unwrap();
    let err = server
        .store
        .finish_wipe_reset(
            &wipe_hash_1,
            &new_kdf,
            &new_hash,
            &new_wrapped,
            &DeviceId::parse(&new_ulid()).unwrap(),
            64,
        )
        .expect_err("commit must reject wipe token invalidated after prevalidation");
    assert_eq!(err.status.as_u16(), 401);

    let code_2 = server
        .store
        .create_reset_code("commit-recheck@example.com")
        .unwrap();
    let wipe_grant_2 = server
        .store
        .begin_wipe_reset(
            &canopy_sync_server::domain::Email::parse("commit-recheck@example.com").unwrap(),
            &sha256(code_2.as_bytes()),
        )
        .unwrap();
    let wipe_hash_2 = sha256(wipe_grant_2.reset_token.as_bytes());
    server
        .store
        .validate_reset_token(&wipe_hash_2, ResetTokenPurpose::WipeReset)
        .expect("prevalidation must pass before wipe epoch change");
    conn.execute(
        "UPDATE accounts SET key_epoch = key_epoch + 1 WHERE id = ?1",
        [&alice.account_id],
    )
    .unwrap();
    let err = server
        .store
        .finish_wipe_reset(
            &wipe_hash_2,
            &new_kdf,
            &new_hash,
            &new_wrapped,
            &DeviceId::parse(&new_ulid()).unwrap(),
            64,
        )
        .expect_err("commit must reject wipe when epoch changed after prevalidation");
    assert_eq!(err.status.as_u16(), 409);
}

#[test]
fn per_account_poll_limit_returns_429_with_global_headroom() {
    let limiter = std::sync::Arc::new(canopy_sync_server::routes::PollLimiter::new(2, 1));
    let a = limiter.try_acquire("A").unwrap();
    assert_eq!(limiter.try_acquire("A").err().unwrap().status.as_u16(), 429);
    let b = limiter.try_acquire("B").unwrap();
    assert_eq!(limiter.try_acquire("C").err().unwrap().status.as_u16(), 503);
    drop(a);
    drop(b);
    let _a2 = limiter.try_acquire("A").unwrap();
    let _b2 = limiter.try_acquire("B").unwrap();

    let server = TestServer::start(|cfg, _| {
        cfg.limits.max_waiting_polls = 4;
        cfg.limits.max_waiting_polls_per_account = 1;
    });
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "per-acct-poll@example.com", "pw", None);

    let url = server.url("/v1/streams?wait=3");
    let token = alice.token.clone();
    let waiter = std::thread::spawn(move || {
        http_agent()
            .get(&url)
            .header("authorization", &format!("Bearer {token}"))
            .call()
            .unwrap()
            .status()
            .as_u16()
    });
    std::thread::sleep(Duration::from_millis(120));

    let second = agent
        .get(&server.url("/v1/streams?wait=3"))
        .header("authorization", &format!("Bearer {}", alice.token))
        .call()
        .unwrap()
        .status()
        .as_u16();
    assert_eq!(
        second, 429,
        "second concurrent poll for same account must return 429 while global slots are free"
    );

    let bob = sign_up_user(&server, &agent, "other-acct-poll@example.com", "pw", None);
    let bob_status = agent
        .get(&server.url("/v1/streams?wait=0"))
        .header("authorization", &format!("Bearer {}", bob.token))
        .call()
        .unwrap()
        .status()
        .as_u16();
    assert_eq!(bob_status, 200);
    assert_eq!(waiter.join().unwrap(), 200);
}

#[test]
fn streams_more_flag_tracks_each_section_independently() {
    let start_with_limits = |item_limit: usize, digest_limit: usize, device_limit: usize| {
        let dir = TempDir::new().unwrap();
        let mut cfg = Config::from_parts(dir.path().to_path_buf(), ConfigFile::default());
        cfg.signup = SignupMode::Open;
        cfg.server_hash = ServerHashParams {
            m_kib: 256,
            t: 1,
            p: 1,
        };
        let store = Store::open(&cfg.db_path()).unwrap();
        let secret = ServerSecret::load_or_create(&cfg.secret_path()).unwrap();
        let mut state = AppState::new(cfg, store, secret).unwrap();
        state.streams_page_item_limit = item_limit;
        state.streams_page_digest_limit = digest_limit;
        state.streams_page_device_limit = device_limit;

        let (addr_tx, addr_rx) = oneshot::channel::<SocketAddr>();
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let handle = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async move {
                let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let _ = addr_tx.send(listener.local_addr().unwrap());
                canopy_sync_server::serve(listener, state, async {
                    let _ = shutdown_rx.await;
                })
                .await
                .unwrap();
            });
        });
        let bound = addr_rx.blocking_recv().unwrap();
        (dir, format!("http://{bound}"), shutdown_tx, handle)
    };

    let signup = |agent: &ureq::Agent, base_url: &str, email: &str| {
        let kdf = fast_kdf();
        let (auth_key, wrap_key) = split_stretched(&stretch("pw", &kdf));
        let acct_bytes = rand_bytes::<16>();
        let wrapped = aead_seal(
            &wrap_key,
            &key_wrap_aad(b"canopy-sync/v1/key", &acct_bytes, 1),
            &rand_bytes::<32>(),
        );
        let dev = new_ulid();
        let auth_b64 = BASE64URL_NOPAD.encode(&auth_key);
        let mut resp = agent
            .post(&format!("{base_url}/v1/accounts"))
            .send_json(&SignUp {
                email: email.to_owned(),
                kdf,
                auth_key: auth_b64.clone(),
                wrapped_key: BASE64URL_NOPAD.encode(&wrapped),
                account_id: BASE64URL_NOPAD.encode(&acct_bytes),
                device_id: dev.clone(),
                invite: None,
            })
            .unwrap();
        assert_eq!(resp.status().as_u16(), 201);
        let body: SignedUp = resp.body_mut().read_json().unwrap();
        (dev, auth_b64, body.token)
    };

    let agent = http_agent();

    // 1. Items-only second page (1 directory page, 0 own digests).
    {
        let (_dir, base_url, stop, handle) = start_with_limits(2, 64, 64);
        let (_dev_a, auth_b64, tok_a) = signup(&agent, &base_url, "items-only@example.com");
        let dev_b = new_ulid();
        let mut r = agent
            .post(&format!("{base_url}/v1/sessions"))
            .send_json(&SignIn {
                email: "items-only@example.com".to_owned(),
                auth_key: auth_b64,
                device_id: dev_b.clone(),
            })
            .unwrap();
        assert_eq!(r.status().as_u16(), 200);
        let sess_b: Session = r.body_mut().read_json().unwrap();
        for seq in 1..=3 {
            let digest = BASE64URL_NOPAD.encode(&[seq as u8; 32]);
            let status = agent
                .put(&format!("{base_url}/v1/streams/{dev_b}/batches/{seq}"))
                .header("authorization", &format!("Bearer {}", sess_b.token))
                .header(HEADER_EPOCH, "1")
                .header(HEADER_DIGEST, &digest)
                .send(b"peer-item")
                .unwrap()
                .status()
                .as_u16();
            assert_eq!(status, 201);
        }
        let mut p1_resp = agent
            .get(&format!("{base_url}/v1/streams?wait=0"))
            .header("authorization", &format!("Bearer {tok_a}"))
            .call()
            .unwrap();
        let p1: StreamsPage = p1_resp.body_mut().read_json().unwrap();
        assert!(p1.more, "items-only overflow must set more=true");
        assert!(p1.devices_cursor.is_none());
        let p1_seqs: Vec<u64> = p1.items.iter().map(|i| i.seq).collect();
        assert_eq!(p1_seqs, vec![1, 2]);

        let mut p2_resp = agent
            .get(&format!("{base_url}/v1/streams?since={dev_b}:2&wait=0"))
            .header("authorization", &format!("Bearer {tok_a}"))
            .call()
            .unwrap();
        let p2: StreamsPage = p2_resp.body_mut().read_json().unwrap();
        assert!(!p2.more);
        let p2_seqs: Vec<u64> = p2.items.iter().map(|i| i.seq).collect();
        assert_eq!(p2_seqs, vec![3]);

        let _ = stop.send(());
        handle.join().unwrap();
    }

    // 2. Own-digests-only second page + immediate return on own digest with positive wait.
    {
        let (_dir, base_url, stop, handle) = start_with_limits(64, 2, 64);
        let (dev_a, _auth_b64, tok_a) = signup(&agent, &base_url, "own-only@example.com");
        for seq in 1..=3 {
            let digest = BASE64URL_NOPAD.encode(&[seq as u8; 32]);
            let status = agent
                .put(&format!("{base_url}/v1/streams/{dev_a}/batches/{seq}"))
                .header("authorization", &format!("Bearer {tok_a}"))
                .header(HEADER_EPOCH, "1")
                .header(HEADER_DIGEST, &digest)
                .send(b"own-item")
                .unwrap()
                .status()
                .as_u16();
            assert_eq!(status, 201);
        }
        let start1 = Instant::now();
        let mut p1_resp = agent
            .get(&format!("{base_url}/v1/streams?wait=2"))
            .header("authorization", &format!("Bearer {tok_a}"))
            .call()
            .unwrap();
        let p1: StreamsPage = p1_resp.body_mut().read_json().unwrap();
        assert!(start1.elapsed() < Duration::from_secs(1));
        assert!(p1.more, "own-digests-only overflow must set more=true");
        assert!(p1.devices_cursor.is_none());
        let p1_seqs: Vec<u64> = p1.own.digests.iter().map(|(s, _)| *s).collect();
        assert_eq!(p1_seqs, vec![1, 2]);

        let start2 = Instant::now();
        let mut p2_resp = agent
            .get(&format!("{base_url}/v1/streams?since={dev_a}:2&wait=2"))
            .header("authorization", &format!("Bearer {tok_a}"))
            .call()
            .unwrap();
        let p2: StreamsPage = p2_resp.body_mut().read_json().unwrap();
        assert!(
            start2.elapsed() < Duration::from_secs(1),
            "ready own digest on final page must return immediately without waiting"
        );
        assert!(!p2.more);
        let p2_seqs: Vec<u64> = p2.own.digests.iter().map(|(s, _)| *s).collect();
        assert_eq!(p2_seqs, vec![3]);

        let _ = stop.send(());
        handle.join().unwrap();
    }

    // 3. Directory-only second page checking exact device IDs across pages.
    {
        let (_dir, base_url, stop, handle) = start_with_limits(64, 64, 2);
        let (dev_a, auth_b64, tok_a) = signup(&agent, &base_url, "dir-only@example.com");
        let mut expected_ids = vec![dev_a];
        for _ in 0..3 {
            let dev = new_ulid();
            let mut r = agent
                .post(&format!("{base_url}/v1/sessions"))
                .send_json(&SignIn {
                    email: "dir-only@example.com".to_owned(),
                    auth_key: auth_b64.clone(),
                    device_id: dev.clone(),
                })
                .unwrap();
            assert_eq!(r.status().as_u16(), 200);
            let _: Session = r.body_mut().read_json().unwrap();
            expected_ids.push(dev);
        }
        expected_ids.sort();

        let mut p1_resp = agent
            .get(&format!("{base_url}/v1/streams?wait=0"))
            .header("authorization", &format!("Bearer {tok_a}"))
            .call()
            .unwrap();
        let p1: StreamsPage = p1_resp.body_mut().read_json().unwrap();
        assert!(p1.more, "directory-only overflow must set more=true");
        let p1_ids: Vec<String> = p1.devices.iter().map(|d| d.id.clone()).collect();
        assert_eq!(p1_ids, expected_ids[..2]);
        let cursor = p1.devices_cursor.expect("first page must emit cursor");
        assert_eq!(cursor, expected_ids[1]);

        let mut p2_resp = agent
            .get(&format!(
                "{base_url}/v1/streams?devices_after={cursor}&wait=0"
            ))
            .header("authorization", &format!("Bearer {tok_a}"))
            .call()
            .unwrap();
        let p2: StreamsPage = p2_resp.body_mut().read_json().unwrap();
        assert!(!p2.more);
        assert!(p2.devices_cursor.is_none());
        let p2_ids: Vec<String> = p2.devices.iter().map(|d| d.id.clone()).collect();
        assert_eq!(p2_ids, expected_ids[2..]);

        let _ = stop.send(());
        handle.join().unwrap();
    }
}

#[test]
fn recovery_preserves_retired_device_metadata_and_stream() {
    let server = TestServer::start_open();
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "keep-meta@example.com", "pw1", None);

    let url = asset_url(&server, "c");
    assert_eq!(
        asset(&agent, "PUT", &url, &alice.token, "1", b"image").status(),
        201
    );
    let metadata = BASE64URL_NOPAD.encode(&[42u8; 32]);
    assert_eq!(
        agent
            .put(&server.url(&format!("/v1/devices/{}/meta", alice.device_id)))
            .header("authorization", &format!("Bearer {}", alice.token))
            .send_json(&DeviceMetaPut {
                meta: metadata.clone(),
            })
            .unwrap()
            .status()
            .as_u16(),
        204
    );
    let digest = BASE64URL_NOPAD.encode(&[31u8; 32]);
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 1, 1),
            &digest,
            b"retained body",
        ),
        201
    );

    let rec_secret = rand_bytes::<20>();
    let (rec_auth, rec_wrap) = split_recovery(&rec_secret);
    let rec_wrapped = aead_seal(
        &rec_wrap,
        &key_wrap_aad(b"canopy-sync/v1/recovery-key", &alice.account_id_bytes, 1),
        &alice.account_key,
    );
    let rec_auth_b64 = BASE64URL_NOPAD.encode(&rec_auth);
    assert_eq!(
        agent
            .put(&server.url("/v1/recovery"))
            .header("authorization", &format!("Bearer {}", alice.token))
            .send_json(&RecoverySet {
                auth_key: alice.auth_key_b64.clone(),
                recovery_auth: rec_auth_b64.clone(),
                recovery_wrapped_key: BASE64URL_NOPAD.encode(&rec_wrapped),
            })
            .unwrap()
            .status()
            .as_u16(),
        204
    );

    let mut begin_resp = agent
        .post(&server.url("/v1/recovery/begin"))
        .send_json(&RecoveryBegin {
            email: "keep-meta@example.com".to_owned(),
            recovery_auth: rec_auth_b64,
        })
        .unwrap();
    assert_eq!(begin_resp.status().as_u16(), 200);
    let grant: RecoveryBegun = begin_resp.body_mut().read_json().unwrap();

    let new_kdf = fast_kdf();
    let (new_auth, new_wrap) = split_stretched(&stretch("pw2", &new_kdf));
    let new_wrapped = aead_seal(
        &new_wrap,
        &key_wrap_aad(b"canopy-sync/v1/key", &alice.account_id_bytes, 1),
        &alice.account_key,
    );
    let mut rec_resp = agent
        .post(&server.url("/v1/recovery/reset"))
        .send_json(&RecoveryReset {
            reset_token: grant.reset_token,
            new: Credentials {
                kdf: new_kdf,
                auth_key: BASE64URL_NOPAD.encode(&new_auth),
                wrapped_key: BASE64URL_NOPAD.encode(&new_wrapped),
            },
            device_id: new_ulid(),
        })
        .unwrap();
    assert_eq!(rec_resp.status().as_u16(), 200);
    let recovered: Session = rec_resp.body_mut().read_json().unwrap();

    let acct: AccountView = agent
        .get(&server.url("/v1/account"))
        .header("authorization", &format!("Bearer {}", recovered.token))
        .call()
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    let old_dev = acct
        .devices
        .iter()
        .find(|d| d.id == alice.device_id)
        .expect("old device must remain in directory after recovery");
    assert!(old_dev.retired);
    assert_eq!(
        old_dev.meta, metadata,
        "recovery must retain retired device metadata sealed under the preserved key"
    );

    let mut image = asset(&agent, "GET", &url, &recovered.token, "1", &[]);
    assert_eq!(image.body_mut().read_to_vec().unwrap(), b"image");
    let streams = get_streams(&server, &agent, &recovered.token, "?wait=0");
    assert_eq!(streams.items.len(), 1);
    assert_eq!(
        BASE64URL_NOPAD
            .decode(streams.items[0].body.as_bytes())
            .unwrap(),
        b"retained body"
    );
}

#[test]
fn long_poll_wakes_immediately_on_own_device_upload() {
    // Keep signup, poll start, and upload inside the same unix second so
    // last_seen_at does not mask the own-digest wake condition.
    let subsec = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .subsec_millis();
    if subsec > 650 {
        std::thread::sleep(Duration::from_millis((1050 - subsec) as u64));
    }

    let server = TestServer::start_open();
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "own-wake@example.com", "pw", None);

    let poll_url = server.url(&format!("/v1/streams?since={}:0&wait=3", alice.device_id));
    let poll_token = alice.token.clone();
    let waiter = std::thread::spawn(move || {
        let start = Instant::now();
        let mut resp = http_agent()
            .get(&poll_url)
            .header("authorization", &format!("Bearer {poll_token}"))
            .call()
            .unwrap();
        assert_eq!(resp.status().as_u16(), 200);
        let page: StreamsPage = resp.body_mut().read_json().unwrap();
        (page, start.elapsed())
    });

    std::thread::sleep(Duration::from_millis(80));
    let digest = BASE64URL_NOPAD.encode(&[0x77; 32]);
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&alice.token, &alice.device_id),
            (KIND_BATCH, 1, 1),
            &digest,
            b"own-wake-body",
        ),
        201
    );

    let (page, elapsed) = waiter.join().unwrap();
    assert_eq!(page.own.head, 1);
    assert_eq!(page.own.digests, vec![(1, digest)]);
    assert!(
        elapsed < Duration::from_secs(1),
        "long poll must wake immediately on own-device upload, took {elapsed:?}"
    );
}

#[test]
fn sign_in_resumes_an_active_device_and_refuses_a_retired_one() {
    let server = TestServer::start_open();
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "alice@example.com", "pw", None);
    let dev_b = new_ulid();
    let first = sign_in_device(
        &server,
        &agent,
        "alice@example.com",
        &alice.auth_key_b64,
        &dev_b,
    );
    let again = sign_in_device(
        &server,
        &agent,
        "alice@example.com",
        &alice.auth_key_b64,
        &dev_b,
    );
    let account = |token: &str| {
        agent
            .get(&server.url("/v1/account"))
            .header("authorization", &format!("Bearer {token}"))
            .call()
            .unwrap()
    };
    assert_eq!(account(&again.token).status().as_u16(), 200);
    assert_eq!(
        account(&first.token).status().as_u16(),
        401,
        "resuming a device ends its older sessions"
    );
    let mut view = account(&again.token);
    let listed: AccountView = view.body_mut().read_json().unwrap();
    assert_eq!(listed.devices.len(), 2, "resuming adds no device");

    let removed = agent
        .delete(&server.url(&format!("/v1/devices/{dev_b}")))
        .header("authorization", &format!("Bearer {}", alice.token))
        .call()
        .unwrap();
    assert_eq!(removed.status().as_u16(), 204);
    let retired = agent
        .post(&server.url("/v1/sessions"))
        .send_json(&SignIn {
            email: "alice@example.com".to_owned(),
            auth_key: alice.auth_key_b64.clone(),
            device_id: dev_b.clone(),
        })
        .unwrap();
    assert_eq!(
        retired.status().as_u16(),
        409,
        "a retired device id stays retired"
    );
}

fn put_snapshot_with_covers(
    server: &TestServer,
    agent: &ureq::Agent,
    creds: (&str, &str),
    slot: (u64, u32),
    digest: &str,
    covers: &str,
    body: &[u8],
) -> u16 {
    let (token, device_id) = creds;
    let (seq, epoch) = slot;
    let path = format!("/v1/streams/{device_id}/snapshot/{seq}");
    agent
        .put(&server.url(&path))
        .header("authorization", &format!("Bearer {token}"))
        .header(HEADER_EPOCH, &epoch.to_string())
        .header(HEADER_DIGEST, digest)
        .header(HEADER_COVERS, covers)
        .send(body)
        .unwrap()
        .status()
        .as_u16()
}

#[test]
fn change_password_revokes_other_sessions_and_wakes_long_poll() {
    let server = TestServer::start_open();
    let agent = http_agent();
    let alice = sign_up_user(&server, &agent, "pw-revoke@example.com", "pw1", None);
    let dev2 = new_ulid();
    let sess2 = sign_in_device(
        &server,
        &agent,
        "pw-revoke@example.com",
        &alice.auth_key_b64,
        &dev2,
    );

    let bad_kdf = fast_kdf();
    let (bad_auth, bad_wrap) = split_stretched(&stretch("wrong-current", &bad_kdf));
    let bad_wrapped = aead_seal(
        &bad_wrap,
        &key_wrap_aad(b"canopy-sync/v1/key", &alice.account_id_bytes, 1),
        &alice.account_key,
    );
    let mut wrong_pw = agent
        .post(&server.url("/v1/password"))
        .header("authorization", &format!("Bearer {}", alice.token))
        .send_json(&PasswordChange {
            auth_key: BASE64URL_NOPAD.encode(&bad_auth),
            new: Credentials {
                kdf: bad_kdf,
                auth_key: BASE64URL_NOPAD.encode(&bad_auth),
                wrapped_key: BASE64URL_NOPAD.encode(&bad_wrapped),
            },
        })
        .unwrap();
    assert_eq!(wrong_pw.status().as_u16(), 401);
    let wrong_err: ErrorBody = wrong_pw.body_mut().read_json().unwrap();
    assert_eq!(
        wrong_err.code.as_deref(),
        Some(ERROR_CODE_INVALID_CREDENTIALS)
    );

    let poll_url = server.url("/v1/streams?wait=10");
    let token2 = sess2.token.clone();
    let started = Arc::new(std::sync::Barrier::new(2));
    let started_bg = started.clone();
    let poller = std::thread::spawn(move || {
        let bg_agent = http_agent();
        started_bg.wait();
        let mut resp = bg_agent
            .get(&poll_url)
            .header("authorization", &format!("Bearer {token2}"))
            .call()
            .unwrap();
        let finished_at = Instant::now();
        let status = resp.status().as_u16();
        let body: ErrorBody = resp.body_mut().read_json().unwrap();
        (status, body, finished_at)
    });

    started.wait();
    std::thread::sleep(Duration::from_millis(80));

    let kdf2 = fast_kdf();
    let (auth2, wrap2) = split_stretched(&stretch("pw2", &kdf2));
    let wrapped2 = aead_seal(
        &wrap2,
        &key_wrap_aad(b"canopy-sync/v1/key", &alice.account_id_bytes, 1),
        &alice.account_key,
    );
    let change_started = Instant::now();
    let change_status = agent
        .post(&server.url("/v1/password"))
        .header("authorization", &format!("Bearer {}", alice.token))
        .send_json(&PasswordChange {
            auth_key: alice.auth_key_b64.clone(),
            new: Credentials {
                kdf: kdf2,
                auth_key: BASE64URL_NOPAD.encode(&auth2),
                wrapped_key: BASE64URL_NOPAD.encode(&wrapped2),
            },
        })
        .unwrap()
        .status()
        .as_u16();
    assert_eq!(change_status, 204);

    let (poll_status, poll_err, woke_at) = poller.join().unwrap();
    assert_eq!(poll_status, 401);
    assert_eq!(
        poll_err.code.as_deref(),
        Some(ERROR_CODE_PASSWORD_CHANGED),
        "long poll must wake with password_changed"
    );
    assert!(
        woke_at.saturating_duration_since(change_started) < Duration::from_millis(200),
        "long poll took {:?}",
        woke_at.saturating_duration_since(change_started)
    );

    let mut caller_acct = agent
        .get(&server.url("/v1/account"))
        .header("authorization", &format!("Bearer {}", alice.token))
        .call()
        .unwrap();
    assert_eq!(caller_acct.status().as_u16(), 200);
    let view: AccountView = caller_acct.body_mut().read_json().unwrap();
    let dev2_view = view.devices.iter().find(|d| d.id == dev2).unwrap();
    assert!(
        !dev2_view.retired,
        "password change must leave sibling device unretired"
    );

    let resumed = sign_in_device(
        &server,
        &agent,
        "pw-revoke@example.com",
        &BASE64URL_NOPAD.encode(&auth2),
        &dev2,
    );
    assert_eq!(resumed.account_id, alice.account_id);
}

#[test]
fn recovery_reset_marks_revoked_sessions_and_wipe_upgrades_to_410() {
    let server = TestServer::start_open();
    let agent = http_agent();
    let email = "upgrade@example.com";
    let alice = sign_up_user(&server, &agent, email, "pw1", None);
    let dev2 = new_ulid();
    let sess2 = sign_in_device(&server, &agent, email, &alice.auth_key_b64, &dev2);

    let rec_secret = rand_bytes::<20>();
    let (rec_auth, rec_wrap) = split_recovery(&rec_secret);
    let rec_wrapped = aead_seal(
        &rec_wrap,
        &key_wrap_aad(b"canopy-sync/v1/recovery-key", &alice.account_id_bytes, 1),
        &alice.account_key,
    );
    assert_eq!(
        agent
            .put(&server.url("/v1/recovery"))
            .header("authorization", &format!("Bearer {}", alice.token))
            .send_json(&RecoverySet {
                auth_key: alice.auth_key_b64.clone(),
                recovery_auth: BASE64URL_NOPAD.encode(&rec_auth),
                recovery_wrapped_key: BASE64URL_NOPAD.encode(&rec_wrapped),
            })
            .unwrap()
            .status()
            .as_u16(),
        204
    );

    let begun: RecoveryBegun = agent
        .post(&server.url("/v1/recovery/begin"))
        .send_json(&RecoveryBegin {
            email: email.to_owned(),
            recovery_auth: BASE64URL_NOPAD.encode(&rec_auth),
        })
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    let kdf2 = fast_kdf();
    let (auth2, wrap2) = split_stretched(&stretch("pw2", &kdf2));
    let wrapped2 = aead_seal(
        &wrap2,
        &key_wrap_aad(b"canopy-sync/v1/key", &alice.account_id_bytes, 1),
        &alice.account_key,
    );
    let dev3 = new_ulid();
    let rec_resp = agent
        .post(&server.url("/v1/recovery/reset"))
        .send_json(&RecoveryReset {
            reset_token: begun.reset_token,
            new: Credentials {
                kdf: kdf2,
                auth_key: BASE64URL_NOPAD.encode(&auth2),
                wrapped_key: BASE64URL_NOPAD.encode(&wrapped2),
            },
            device_id: dev3,
        })
        .unwrap();
    assert_eq!(rec_resp.status().as_u16(), 200);

    let mut old_sess = agent
        .get(&server.url("/v1/account"))
        .header("authorization", &format!("Bearer {}", sess2.token))
        .call()
        .unwrap();
    assert_eq!(old_sess.status().as_u16(), 401);
    let err: ErrorBody = old_sess.body_mut().read_json().unwrap();
    assert_eq!(err.code.as_deref(), Some(ERROR_CODE_PASSWORD_CHANGED));

    let code = server.store.create_reset_code(email).unwrap();
    let wipe_begun: ResetBegun = agent
        .post(&server.url("/v1/reset/begin"))
        .send_json(&ResetBegin {
            email: email.to_owned(),
            code,
        })
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    let kdf3 = fast_kdf();
    let (auth3, wrap3) = split_stretched(&stretch("pw3", &kdf3));
    let wrapped3 = aead_seal(
        &wrap3,
        &key_wrap_aad(
            b"canopy-sync/v1/key",
            &alice.account_id_bytes,
            wipe_begun.key_epoch,
        ),
        &rand_bytes::<32>(),
    );
    let wipe_resp = agent
        .post(&server.url("/v1/reset"))
        .send_json(&Reset {
            reset_token: wipe_begun.reset_token,
            new: Credentials {
                kdf: kdf3,
                auth_key: BASE64URL_NOPAD.encode(&auth3),
                wrapped_key: BASE64URL_NOPAD.encode(&wrapped3),
            },
            device_id: new_ulid(),
        })
        .unwrap();
    assert_eq!(wipe_resp.status().as_u16(), 200);

    let after_wipe = agent
        .get(&server.url("/v1/account"))
        .header("authorization", &format!("Bearer {}", sess2.token))
        .call()
        .unwrap();
    assert_eq!(
        after_wipe.status().as_u16(),
        410,
        "wipe reset must upgrade prior password_changed markers to 410"
    );
}

#[test]
fn retired_stream_pruned_only_when_covered_and_all_active_caught_up() {
    let server = TestServer::start_open();
    let agent = http_agent();
    let email = "prune@example.com";
    let retired = sign_up_user(&server, &agent, email, "pw", None);

    assert_eq!(
        put_item(
            &server,
            &agent,
            (&retired.token, &retired.device_id),
            (KIND_BATCH, 1, 1),
            &BASE64URL_NOPAD.encode(&[0x01; 32]),
            b"retired-item-1"
        ),
        201
    );
    assert_eq!(
        put_item(
            &server,
            &agent,
            (&retired.token, &retired.device_id),
            (KIND_BATCH, 2, 1),
            &BASE64URL_NOPAD.encode(&[0x02; 32]),
            b"retired-item-2"
        ),
        201
    );

    let dev_a = new_ulid();
    let sess_a = sign_in_device(&server, &agent, email, &retired.auth_key_b64, &dev_a);
    let dev_b = new_ulid();
    let sess_b = sign_in_device(&server, &agent, email, &retired.auth_key_b64, &dev_b);

    assert_eq!(
        agent
            .delete(&server.url("/v1/sessions/current"))
            .header("authorization", &format!("Bearer {}", retired.token))
            .call()
            .unwrap()
            .status()
            .as_u16(),
        204
    );

    let batch_with_covers = agent
        .put(&server.url(&format!("/v1/streams/{dev_a}/batches/1")))
        .header("authorization", &format!("Bearer {}", sess_a.token))
        .header(HEADER_EPOCH, "1")
        .header(HEADER_DIGEST, &BASE64URL_NOPAD.encode(&[0x10; 32]))
        .header(HEADER_COVERS, &format!("{}:2", retired.device_id))
        .send(b"bad-batch")
        .unwrap()
        .status()
        .as_u16();
    assert_eq!(batch_with_covers, 400);

    assert_eq!(
        put_snapshot_with_covers(
            &server,
            &agent,
            (&sess_a.token, &dev_a),
            (1, 1),
            &BASE64URL_NOPAD.encode(&[0x11; 32]),
            "not-a-ulid:0",
            b"bad-covers"
        ),
        400
    );

    let acct_before: AccountView = agent
        .get(&server.url("/v1/account"))
        .header("authorization", &format!("Bearer {}", sess_a.token))
        .call()
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    let r_view = acct_before
        .devices
        .iter()
        .find(|d| d.id == retired.device_id)
        .unwrap();
    assert!(r_view.retired);
    assert_eq!(r_view.stream_head, 2);
    assert_eq!(
        acct_before
            .devices
            .iter()
            .find(|d| d.id == dev_a)
            .unwrap()
            .stream_head,
        0
    );

    assert_eq!(
        put_snapshot_with_covers(
            &server,
            &agent,
            (&sess_a.token, &dev_a),
            (1, 1),
            &BASE64URL_NOPAD.encode(&[0x12; 32]),
            &format!("{}:2", retired.device_id),
            b"snap-a-covering-retired"
        ),
        201
    );

    let b_check_paused = get_streams(
        &server,
        &agent,
        &sess_b.token,
        &format!("?since={}:{}&wait=0", retired.device_id, u64::MAX),
    );
    assert_eq!(
        b_check_paused
            .devices
            .iter()
            .find(|d| d.id == retired.device_id)
            .unwrap()
            .stream_head,
        2,
        "paused u64::MAX sentinel must never mark peer caught up"
    );

    let b_check_paging = get_streams(
        &server,
        &agent,
        &sess_b.token,
        &format!("?since={}:2&paging=1&wait=0", retired.device_id),
    );
    assert_eq!(
        b_check_paging
            .devices
            .iter()
            .find(|d| d.id == retired.device_id)
            .unwrap()
            .stream_head,
        2,
        "paging=1 continuation pages must not record committed cursors"
    );

    let dev_c = new_ulid();
    let sess_c = sign_in_device(&server, &agent, email, &retired.auth_key_b64, &dev_c);

    let b_committed = get_streams(
        &server,
        &agent,
        &sess_b.token,
        &format!("?since={}:2&wait=0", retired.device_id),
    );
    assert_eq!(
        b_committed
            .devices
            .iter()
            .find(|d| d.id == retired.device_id)
            .unwrap()
            .stream_head,
        2,
        "dev_c is still active and behind, so retired stream must stay"
    );

    assert_eq!(
        agent
            .delete(&server.url(&format!("/v1/devices/{dev_c}")))
            .header("authorization", &format!("Bearer {}", sess_a.token))
            .call()
            .unwrap()
            .status()
            .as_u16(),
        204
    );

    let after_del = get_streams(&server, &agent, &sess_a.token, "?wait=0");
    let r_after = after_del
        .devices
        .iter()
        .find(|d| d.id == retired.device_id)
        .unwrap();
    assert!(r_after.retired, "retired device row stays for UI metadata");
    assert_eq!(
        r_after.stream_head, 0,
        "removing lagging dev_c must unblock pruning of covered retired stream"
    );

    assert_eq!(
        put_item(
            &server,
            &agent,
            (&sess_b.token, &dev_b),
            (KIND_BATCH, 1, 1),
            &BASE64URL_NOPAD.encode(&[0x20; 32]),
            b"dev-b-only"
        ),
        201
    );
    assert_eq!(
        agent
            .delete(&server.url("/v1/sessions/current"))
            .header("authorization", &format!("Bearer {}", sess_a.token))
            .call()
            .unwrap()
            .status()
            .as_u16(),
        204
    );
    assert_eq!(
        agent
            .delete(&server.url("/v1/sessions/current"))
            .header("authorization", &format!("Bearer {}", sess_b.token))
            .call()
            .unwrap()
            .status()
            .as_u16(),
        204
    );
    let conn = Connection::open(server.db_path()).unwrap();
    let remaining_b_items: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM items WHERE device_id = ?1",
            [&dev_b],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        remaining_b_items, 1,
        "retiring the last active device must never prune streams when active_count == 0"
    );
    let _ = sess_c;
}

#[test]
fn absorbing_snapshot_succeeds_at_tight_quota_atomically() {
    let retired_body = vec![0xAA; 600];
    let snap_body = vec![0xBB; 650];
    let server = TestServer::start(move |cfg, _| {
        cfg.quota_bytes = 2 * DEVICE_ROW_OVERHEAD_BYTES + ITEM_ROW_OVERHEAD_BYTES + 700;
    });
    let agent = http_agent();
    let email = "tight-quota@example.com";
    let retired = sign_up_user(&server, &agent, email, "pw", None);

    assert_eq!(
        put_item(
            &server,
            &agent,
            (&retired.token, &retired.device_id),
            (KIND_BATCH, 1, 1),
            &BASE64URL_NOPAD.encode(&[0x31; 32]),
            &retired_body
        ),
        201
    );
    let dev_a = new_ulid();
    let sess_a = sign_in_device(&server, &agent, email, &retired.auth_key_b64, &dev_a);
    assert_eq!(
        agent
            .delete(&server.url("/v1/sessions/current"))
            .header("authorization", &format!("Bearer {}", retired.token))
            .call()
            .unwrap()
            .status()
            .as_u16(),
        204
    );

    let too_big_snap = vec![0xCC; 800];
    assert_eq!(
        put_snapshot_with_covers(
            &server,
            &agent,
            (&sess_a.token, &dev_a),
            (1, 1),
            &BASE64URL_NOPAD.encode(&[0x32; 32]),
            &format!("{}:1", retired.device_id),
            &too_big_snap
        ),
        507,
        "oversized absorbing snapshot must fail with 507"
    );
    let after_507 = get_streams(&server, &agent, &sess_a.token, "?wait=0");
    assert_eq!(
        after_507.items.len(),
        1,
        "507 rollback must leave retired stream intact"
    );
    assert_eq!(
        after_507
            .devices
            .iter()
            .find(|d| d.id == retired.device_id)
            .unwrap()
            .stream_head,
        1
    );

    assert_eq!(
        put_snapshot_with_covers(
            &server,
            &agent,
            (&sess_a.token, &dev_a),
            (1, 1),
            &BASE64URL_NOPAD.encode(&[0x33; 32]),
            &format!("{}:1", retired.device_id),
            &snap_body
        ),
        201,
        "absorbing snapshot that fits once retired stream is reclaimed must succeed atomically"
    );
    let acct: AccountView = agent
        .get(&server.url("/v1/account"))
        .header("authorization", &format!("Bearer {}", sess_a.token))
        .call()
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    assert_eq!(
        acct.used_bytes,
        2 * DEVICE_ROW_OVERHEAD_BYTES + ITEM_ROW_OVERHEAD_BYTES + snap_body.len() as u64
    );
    assert_eq!(
        acct.devices
            .iter()
            .find(|d| d.id == retired.device_id)
            .unwrap()
            .stream_head,
        0
    );
}

#[test]
fn schema_migration_preserves_wiped_sessions_and_initializes_asset_quota() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("v1.sqlite3");
    let token_hash = [0x42u8; 32];
    let expires_at = i64::MAX / 2;
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE accounts (
                 id TEXT PRIMARY KEY,
                 email TEXT NOT NULL UNIQUE COLLATE NOCASE,
                 kdf TEXT NOT NULL,
                 auth_hash TEXT NOT NULL,
                 wrapped_key BLOB NOT NULL,
                 key_epoch INTEGER NOT NULL DEFAULT 1,
                 cred_version INTEGER NOT NULL DEFAULT 1,
                 recovery_auth_hash TEXT,
                 recovery_wrapped_key BLOB,
                 quota_bytes INTEGER NOT NULL,
                 used_bytes INTEGER NOT NULL DEFAULT 0,
                 created_at INTEGER NOT NULL,
                 verified_at INTEGER
             );
             CREATE TABLE sessions (
                 token_hash BLOB PRIMARY KEY,
                 account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                 device_id TEXT NOT NULL,
                 created_at INTEGER NOT NULL,
                 last_used_at INTEGER NOT NULL
             );
             CREATE TABLE wiped_sessions (
                 token_hash BLOB PRIMARY KEY,
                 account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                 expires_at INTEGER NOT NULL
             );
             CREATE INDEX idx_wiped_sessions_expires ON wiped_sessions(expires_at);
             CREATE TABLE devices (
                 account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                 id TEXT NOT NULL,
                 meta BLOB NOT NULL,
                 created_at INTEGER NOT NULL,
                 last_seen_at INTEGER,
                 retired_at INTEGER,
                 PRIMARY KEY (account_id, id)
             );
             CREATE TABLE items (
                 account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                 device_id TEXT NOT NULL,
                 seq INTEGER NOT NULL,
                 kind TEXT NOT NULL CHECK (kind IN ('batch', 'snapshot')),
                 epoch INTEGER NOT NULL,
                 body BLOB NOT NULL,
                 digest BLOB NOT NULL,
                 stored_at INTEGER NOT NULL,
                 PRIMARY KEY (account_id, device_id, seq)
             );
             CREATE TABLE reset_codes (
                 account_id TEXT PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
                 code_hash BLOB NOT NULL,
                 expires_at INTEGER NOT NULL
             );
             CREATE TABLE reset_tokens (
                 token_hash BLOB PRIMARY KEY,
                 account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                 purpose TEXT NOT NULL CHECK (purpose IN ('recovery', 'wipe_reset')),
                 target_epoch INTEGER NOT NULL,
                 expires_at INTEGER NOT NULL
             );
             CREATE TABLE invites (
                 code_hash BLOB PRIMARY KEY,
                 created_at INTEGER NOT NULL,
                 used_by TEXT
             );
             PRAGMA user_version = 1;",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO accounts (id, email, kdf, auth_hash, wrapped_key, quota_bytes, created_at)
             VALUES ('acct1', 'v1@example.com', '{}', 'hash', X'01', 10000, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO wiped_sessions (token_hash, account_id, expires_at)
             VALUES (?1, 'acct1', ?2)",
            rusqlite::params![token_hash.as_slice(), expires_at],
        )
        .unwrap();
    }

    let store = Store::open(&db_path).expect("v1 migration must succeed");
    let err = store.authenticate(&token_hash).unwrap_err();
    assert_eq!(
        err.status.as_u16(),
        410,
        "migrated wiped_sessions entry must still return 410"
    );

    let conn = Connection::open(&db_path).unwrap();
    let version: i32 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, canopy_sync_server::store::SCHEMA_VERSION);
    let old_table: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'wiped_sessions'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(old_table, 0);
    let usage: (i64, i64) = conn.query_row(
        "SELECT asset_used_bytes, (SELECT count(*) FROM assets) FROM accounts WHERE id = 'acct1'",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    ).unwrap();
    assert_eq!(usage, (0, 0));
}

#[test]
fn pairing_is_session_bound_single_use_and_never_takes_over_an_existing_device() {
    use canopy_sync_wire::{PairingTicket, RedeemPairing, StartPairing};
    let server = TestServer::start_open();
    let agent = http_agent();
    let email = "alice@example.com";
    let alice = sign_up_user(&server, &agent, email, "pw", None);
    let wrapped_key = BASE64URL_NOPAD.encode(&rand_bytes::<73>());
    let start = || {
        agent
            .post(&server.url("/v1/pairings"))
            .header("authorization", &format!("Bearer {}", alice.token))
            .send_json(&StartPairing {
                wrapped_key: wrapped_key.clone(),
            })
            .unwrap()
            .body_mut()
            .read_json::<PairingTicket>()
            .unwrap()
            .token
    };
    let redeem_url = server.url("/v1/pairings/redeem");
    let redeem = |token: &str, email: &str, id: &str| {
        agent
            .post(&redeem_url)
            .send_json(&RedeemPairing {
                token: token.to_owned(),
                email: email.to_owned(),
                device_id: id.to_owned(),
            })
            .unwrap()
            .status()
            .as_u16()
    };
    let first = start();
    let second = start();
    assert_eq!(redeem(&first, email, &new_ulid()), 401);
    assert_eq!(redeem(&second, "another@example.com", &new_ulid()), 401);
    assert_eq!(redeem(&second, email, &alice.device_id), 409);
    let mut results = std::thread::scope(|scope| {
        let a = scope.spawn(|| redeem(&second, email, &new_ulid()));
        let b = scope.spawn(|| redeem(&second, email, &new_ulid()));
        [a.join().unwrap(), b.join().unwrap()]
    });
    results.sort();
    assert_eq!(results, [200, 401]);
    let third = start();
    assert_eq!(
        agent
            .delete(&server.url("/v1/sessions/current"))
            .header("authorization", &format!("Bearer {}", alice.token))
            .call()
            .unwrap()
            .status()
            .as_u16(),
        204
    );
    assert_eq!(redeem(&third, email, &new_ulid()), 401);
}
