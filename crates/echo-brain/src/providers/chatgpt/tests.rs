use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

use echo_core::update::sha256::hash_bytes as sha256;
use echo_platform::signature::test_signer::{EcSigner, RsaSigner};

use super::idtoken::{verify_id_token, Expected, JwksCache};
use super::oauth::{parse_query, query_get, DEFAULT_ISSUER, DEFAULT_RESOURCE, DEFAULT_SCOPES, DYNAMIC_CLIENT_ID};
use super::pkce::{base64url_encode, pkce_challenge};
use super::*;
use crate::http::{HttpClient, HttpConfig};
use crate::providers::types::Provider;

fn sign_test_jwt(alg: &str, kid: &str, claims: &Value, signer: impl FnOnce(&[u8; 32]) -> Vec<u8>) -> String {
    let hdr = base64url_encode(json!({ "alg": alg, "kid": kid, "typ": "JWT" }).to_string().as_bytes());
    let body = base64url_encode(claims.to_string().as_bytes());
    let signing_input = format!("{hdr}.{body}");
    let digest = sha256(signing_input.as_bytes());
    let sig = signer(&digest);
    format!("{signing_input}.{}", base64url_encode(&sig))
}

fn jwks_json(rsa: Option<(&RsaSigner, &str)>, ec: Option<(&EcSigner, &str)>) -> Value {
    let mut keys = Vec::new();
    if let Some((k, kid)) = rsa {
        keys.push(json!({
            "kty": "RSA",
            "kid": kid,
            "use": "sig",
            "alg": "RS256",
            "n": base64url_encode(&k.n),
            "e": base64url_encode(&k.e),
        }));
    }
    if let Some((k, kid)) = ec {
        keys.push(json!({
            "kty": "EC",
            "kid": kid,
            "use": "sig",
            "alg": "ES256",
            "crv": "P-256",
            "x": base64url_encode(&k.x),
            "y": base64url_encode(&k.y),
        }));
    }
    json!({ "keys": keys })
}

struct MockServer {
    base_url: String,
    stop: Arc<std::sync::atomic::AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockServer {
    fn start<F>(handler: F) -> Self
    where
        F: Fn(&str, &str, &str, &str) -> (u16, String, String) + Send + Sync + 'static,
    {
        let ln = TcpListener::bind("127.0.0.1:0").unwrap();
        ln.set_nonblocking(true).unwrap();
        let addr = ln.local_addr().unwrap();
        let base_url = format!("http://{addr}");
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_flag = stop.clone();
        let handler = Arc::new(handler);
        let handle = thread::spawn(move || {
            while !stop_flag.load(Ordering::SeqCst) {
                match ln.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                        let (method, target, body) = read_http_req(&mut stream);
                        let path = target.split('?').next().unwrap_or(&target);
                        let (status, ctype, resp_body) = handler(&method, path, &target, &body);
                        let reason = match status {
                            200 => "OK",
                            400 => "Bad Request",
                            401 => "Unauthorized",
                            _ => "Not Found",
                        };
                        let raw = format!(
                            "HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                            resp_body.len()
                        );
                        let _ = stream.write_all(raw.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });
        Self { base_url, stop, handle: Some(handle) }
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn read_http_req(stream: &mut std::net::TcpStream) -> (String, String, String) {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 2048];
    let header_end = loop {
        match stream.read(&mut tmp) {
            Ok(0) => break buf.len(),
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
            }
            Err(_) => break buf.len(),
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut content_len = 0usize;
    for line in head.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_len = v.trim().parse().unwrap_or(0);
            }
        }
    }
    while buf.len() < header_end + content_len {
        match stream.read(&mut tmp) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
        }
    }
    let body = String::from_utf8_lossy(&buf[header_end..(header_end + content_len).min(buf.len())]).into_owned();
    let first = head.lines().next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_string();
    let target = parts.next().unwrap_or("/").to_string();
    (method, target, body)
}

fn http_get_callback(url: &str) {
    let rest = url.strip_prefix("http://").unwrap();
    let (addr, path) = rest.split_once('/').unwrap();
    if let Ok(mut s) = std::net::TcpStream::connect(addr) {
        let req = format!("GET /{path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
        let _ = s.write_all(req.as_bytes());
        let mut sink = Vec::new();
        let _ = s.read_to_end(&mut sink);
    }
}

#[test]
fn verify_id_token_rsa_ec_and_rejections() {
    let rsa = RsaSigner::new();
    let ec = EcSigner::new();
    let doc = jwks_json(Some((&rsa, "rsa-1")), Some((&ec, "ec-1")));
    let srv = MockServer::start(move |_, _, _, _| (200, "application/json".into(), doc.to_string()));
    let client = HttpClient::new(&HttpConfig::default());
    let cache = JwksCache::default();
    let now = 1_700_000_000i64;
    let expect = |nonce: &'static str| Expected { issuer: DEFAULT_ISSUER, client_id: "oaiapp_123", nonce, now };
    let base_claims = json!({
        "iss": DEFAULT_ISSUER,
        "sub": "user-sub-1",
        "aud": "oaiapp_123",
        "exp": now + 600,
        "nonce": "nonce-ok",
        "email": "u@example.com",
    });

    let rsa_jwt = sign_test_jwt("RS256", "rsa-1", &base_claims, |d| rsa.sign(d));
    let got = verify_id_token(&client, &cache, &srv.base_url, &rsa_jwt, &expect("nonce-ok")).unwrap();
    assert_eq!(got.sub, "user-sub-1");
    assert_eq!(got.email, "u@example.com");

    let ec_claims = json!({
        "iss": DEFAULT_ISSUER,
        "sub": "user-sub-2",
        "aud": ["other", "oaiapp_123"],
        "exp": now + 600,
        "nonce": "nonce-ok",
    });
    let ec_jwt = sign_test_jwt("ES256", "ec-1", &ec_claims, |d| ec.sign(d));
    let got_ec = verify_id_token(&client, &cache, &srv.base_url, &ec_jwt, &expect("nonce-ok")).unwrap();
    assert_eq!(got_ec.sub, "user-sub-2");

    let bad_iss = sign_test_jwt(
        "RS256",
        "rsa-1",
        &json!({"iss": "https://evil.example", "sub": "s", "aud": "oaiapp_123", "exp": now + 60, "nonce": "nonce-ok"}),
        |d| rsa.sign(d),
    );
    assert!(verify_id_token(&client, &cache, &srv.base_url, &bad_iss, &expect("nonce-ok")).is_err());

    let bad_aud = sign_test_jwt(
        "RS256",
        "rsa-1",
        &json!({"iss": DEFAULT_ISSUER, "sub": "s", "aud": "wrong-client", "exp": now + 60, "nonce": "nonce-ok"}),
        |d| rsa.sign(d),
    );
    assert!(verify_id_token(&client, &cache, &srv.base_url, &bad_aud, &expect("nonce-ok")).is_err());

    let expired = sign_test_jwt(
        "RS256",
        "rsa-1",
        &json!({"iss": DEFAULT_ISSUER, "sub": "s", "aud": "oaiapp_123", "exp": now - 120, "nonce": "nonce-ok"}),
        |d| rsa.sign(d),
    );
    assert!(verify_id_token(&client, &cache, &srv.base_url, &expired, &expect("nonce-ok")).is_err());

    assert!(verify_id_token(&client, &cache, &srv.base_url, &rsa_jwt, &expect("wrong-nonce")).is_err());

    let unknown_kid = sign_test_jwt("RS256", "missing-kid", &base_claims, |d| rsa.sign(d));
    assert!(verify_id_token(&client, &cache, &srv.base_url, &unknown_kid, &expect("nonce-ok")).is_err());

    let alg_none = sign_test_jwt("none", "rsa-1", &base_claims, |_| b"sig".to_vec());
    assert!(verify_id_token(&client, &cache, &srv.base_url, &alg_none, &expect("nonce-ok")).is_err());
}

#[test]
fn host_record_strips_dynamic_client_id() {
    let store = MemoryHostStore::default();
    store
        .save_host(&HostRecord { ext_agent_host_id: "urn:uuid:1".into(), client_id: DYNAMIC_CLIENT_ID.into() })
        .unwrap();
    assert_eq!(store.load_host().unwrap().unwrap().client_id, "");
}

#[derive(Clone)]
struct ServerCfg {
    nonce: String,
    sub: String,
    scope: String,
    refresh_err: String,
    last_exchange: HashMap<String, String>,
}

#[test]
fn service_sign_in_exchange_scopes_concurrent_refresh_cancel_and_sign_out() {
    let rsa = Arc::new(RsaSigner::new());
    let jwks = jwks_json(Some((&rsa, "rsa-1")), None).to_string();
    let clock = Arc::new(AtomicI64::new(1_700_000_000));
    let token_calls = Arc::new(AtomicU32::new(0));
    let refresh_calls = Arc::new(AtomicU32::new(0));
    let revoke_calls = Arc::new(AtomicU32::new(0));
    let cfg = Arc::new(Mutex::new(ServerCfg {
        nonce: String::new(),
        sub: "sub-primary".into(),
        scope: DEFAULT_SCOPES.into(),
        refresh_err: String::new(),
        last_exchange: HashMap::new(),
    }));

    let self_url: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let srv = MockServer::start({
        let rsa = rsa.clone();
        let clock = clock.clone();
        let token_calls = token_calls.clone();
        let refresh_calls = refresh_calls.clone();
        let revoke_calls = revoke_calls.clone();
        let cfg = cfg.clone();
        let self_url = self_url.clone();
        move |_, path, _, body| match path {
            "/.well-known/jwks.json" => (200, "application/json".into(), jwks.clone()),
            "/.well-known/openid-configuration" => {
                let u = self_url.lock().unwrap().clone();
                (
                    200,
                    "application/json".into(),
                    json!({ "revocation_endpoint": format!("{u}/oauth/revoke") }).to_string(),
                )
            }
            "/oauth/revoke" => {
                revoke_calls.fetch_add(1, Ordering::SeqCst);
                (200, "text/plain".into(), String::new())
            }
            "/api/accounts/oauth/token" => {
                let form: HashMap<String, String> = parse_query(body).into_iter().collect();
                match form.get("grant_type").map(String::as_str) {
                    Some("authorization_code") => {
                        token_calls.fetch_add(1, Ordering::SeqCst);
                        let mut g = cfg.lock().unwrap();
                        g.last_exchange = form.clone();
                        let n = g.nonce.clone();
                        let sub = g.sub.clone();
                        let sc = g.scope.clone();
                        let cid = form.get("client_id").cloned().unwrap_or_default();
                        let id_tok = sign_test_jwt(
                            "RS256",
                            "rsa-1",
                            &json!({
                                "iss": DEFAULT_ISSUER,
                                "sub": sub,
                                "aud": cid,
                                "exp": clock.load(Ordering::SeqCst) + 3600,
                                "nonce": n,
                                "email": "user@example.com",
                            }),
                            |d| rsa.sign(d),
                        );
                        (
                            200,
                            "application/json".into(),
                            json!({
                                "access_token": "access-1",
                                "refresh_token": "refresh-secret-1",
                                "id_token": id_tok,
                                "token_type": "Bearer",
                                "expires_in": 3600,
                                "scope": sc,
                            })
                            .to_string(),
                        )
                    }
                    Some("refresh_token") => {
                        let call_n = refresh_calls.fetch_add(1, Ordering::SeqCst) + 1;
                        thread::sleep(Duration::from_millis(15));
                        let err_code = cfg.lock().unwrap().refresh_err.clone();
                        if !err_code.is_empty() {
                            return (400, "application/json".into(), json!({ "error": err_code }).to_string());
                        }
                        (
                            200,
                            "application/json".into(),
                            json!({
                                "access_token": format!("access-refreshed-{call_n}"),
                                "refresh_token": format!("refresh-rotated-{call_n}"),
                                "token_type": "Bearer",
                                "expires_in": 3600,
                            })
                            .to_string(),
                        )
                    }
                    _ => (400, "text/plain".into(), "bad grant".into()),
                }
            }
            "/v1/models" => (
                200,
                "application/json".into(),
                json!({
                    "models": [
                        { "slug": "hidden-m", "display_name": "Hidden", "visibility": "hidden" },
                        { "slug": "gpt-5-mini", "display_name": "GPT-5 Mini", "visibility": "list" },
                    ]
                })
                .to_string(),
            ),
            _ => (404, "text/plain".into(), "not found".into()),
        }
    });
    *self_url.lock().unwrap() = srv.base_url.clone();

    let token_store = Arc::new(MemoryTokenStore::default());
    let host_store = Arc::new(MemoryHostStore::default());
    let mut auth = ChatGptAuth::new(token_store.clone()).with_host_store(host_store.clone()).with_endpoints(
        DEFAULT_ISSUER,
        &format!("{}/api/accounts/authorize", srv.base_url),
        &format!("{}/api/accounts/oauth/token", srv.base_url),
        &format!("{}/.well-known/jwks.json", srv.base_url),
        &format!("{}/.well-known/openid-configuration", srv.base_url),
        &format!("{}/v1", srv.base_url),
    );
    let clock_fn = clock.clone();
    auth.set_clock(Arc::new(move || clock_fn.load(Ordering::SeqCst)));

    // 1. Busy primary port returns 1455 error on first registration.
    let busy_ln = TcpListener::bind("127.0.0.1:0").unwrap();
    let busy_port = busy_ln.local_addr().unwrap().port();
    let busy_auth = ChatGptAuth::new(Arc::new(MemoryTokenStore::default())).with_primary_listen_port(busy_port);
    let err = busy_auth.sign_in_with(|_| Ok(())).unwrap_err();
    drop(busy_ln);
    assert!(err.to_string().contains("1455"), "{err}");

    let auth = Arc::new(auth.with_primary_listen_port(0));

    // 2. Cancelled sign-in closes listener cleanly.
    let auth_c = auth.clone();
    let cancel_err = auth
        .sign_in_with(move |_| {
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(20));
                auth_c.cancel_sign_in();
            });
            Ok(())
        })
        .unwrap_err();
    assert!(matches!(cancel_err, ProviderError::Cancelled), "{cancel_err}");

    // 3. Invalid state aborts before token endpoint call.
    let wrong_state_err = auth
        .sign_in_with(|raw_url| {
            let q = parse_query(raw_url.split_once('?').unwrap().1);
            let cb = format!("{}?state=tampered&code=bad&client_id=oai_1", query_get(&q, "redirect_uri").unwrap());
            thread::spawn(move || http_get_callback(&cb));
            Ok(())
        })
        .unwrap_err();
    assert!(matches!(wrong_state_err, ProviderError::Auth(_)));
    assert_eq!(token_calls.load(Ordering::SeqCst), 0);

    // 4. Sign in without required chatgpt.tokens.use.direct scope.
    cfg.lock().unwrap().scope = "openid profile email offline_access".into();
    let challenge: Arc<Mutex<String>> = Arc::default();
    let open_ok = {
        let cfg = cfg.clone();
        let challenge = challenge.clone();
        move |raw_url: &str| {
            let q = parse_query(raw_url.split_once('?').unwrap().1);
            cfg.lock().unwrap().nonce = query_get(&q, "nonce").unwrap().to_string();
            assert_eq!(query_get(&q, "code_challenge_method"), Some("S256"));
            *challenge.lock().unwrap() = query_get(&q, "code_challenge").unwrap().to_string();
            let cb = format!(
                "{}?state={}&code=auth-code-1&client_id=oaiapp_real",
                query_get(&q, "redirect_uri").unwrap(),
                query_get(&q, "state").unwrap()
            );
            thread::spawn(move || http_get_callback(&cb));
            Ok(())
        }
    };
    let st = auth.sign_in_with(&open_ok).unwrap();
    assert!(st.signed_in && !st.plan_enabled);
    assert!(matches!(auth.access_token(&CancelToken::new()), Err(ProviderError::Auth(_))));
    {
        let form = &cfg.lock().unwrap().last_exchange;
        assert_eq!(form.get("grant_type").map(String::as_str), Some("authorization_code"));
        assert!(form.get("code_verifier").is_some_and(|v| !v.is_empty()));
        assert_eq!(
            form.get("code_verifier").map(|v| pkce_challenge(v)).as_deref(),
            Some(challenge.lock().unwrap().as_str())
        );
        assert_eq!(form.get("client_id").map(String::as_str), Some("oaiapp_real"));
        assert_eq!(form.get("resource").map(String::as_str), Some(DEFAULT_RESOURCE));
    }

    // 5. Re-auth with a different account subject fails cleanly.
    {
        let mut g = cfg.lock().unwrap();
        g.sub = "sub-different".into();
        g.scope = DEFAULT_SCOPES.into();
    }
    assert!(auth.sign_in_with(&open_ok).is_err());

    // 6. Sign out revokes token, clears TokenStore, preserves HostStore.
    auth.sign_out().unwrap();
    assert_eq!(revoke_calls.load(Ordering::SeqCst), 1);
    assert!(token_store.load().unwrap().is_none());
    assert!(host_store.load_host().unwrap().is_some_and(|h| h.client_id == "oaiapp_real"));

    // 7. Full sign in with plan enabled, list_models, concurrent refresh, transient error vs terminal error.
    {
        let mut g = cfg.lock().unwrap();
        g.sub = "sub-primary".into();
        g.scope = DEFAULT_SCOPES.into();
    }
    let st = auth.sign_in_with(&open_ok).unwrap();
    assert!(st.signed_in && st.plan_enabled && st.email == "user@example.com");

    let provider = ChatGptProvider::new(auth.clone());
    let models = provider.list_models().unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].id, "gpt-5-mini");

    clock.fetch_add(59 * 60, Ordering::SeqCst);
    let mut handles = Vec::new();
    for _ in 0..2 {
        let a = auth.clone();
        handles.push(thread::spawn(move || a.access_token(&CancelToken::new())));
    }
    for h in handles {
        let tok = h.join().unwrap().unwrap();
        assert!(tok.starts_with("access-refreshed-"), "{tok}");
    }
    assert_eq!(refresh_calls.load(Ordering::SeqCst), 1);
    assert_eq!(token_store.load().unwrap().unwrap().refresh_token.expose(), "refresh-rotated-1");

    // Transient network error preserves stored tokens.
    let net_auth = ChatGptAuth::new(token_store.clone())
        .with_token_endpoint("http://127.0.0.1:1/unreachable")
        .with_clock(|| 1_800_000_000);
    assert!(net_auth.access_token(&CancelToken::new()).is_err());
    assert!(token_store.load().unwrap().is_some());

    // Terminal refresh error clears tokens and sets needs_reauth.
    clock.fetch_add(59 * 60, Ordering::SeqCst);
    cfg.lock().unwrap().refresh_err = "refresh_token_reused".into();
    assert!(matches!(auth.access_token(&CancelToken::new()), Err(ProviderError::Auth(_))));
    let after = auth.status();
    assert!(after.needs_reauth && !after.signed_in);
    assert!(token_store.load().unwrap().is_none());
}

/// A token endpoint that answers every call with `status` and `body` after `delay`.
fn token_server(status: u16, body: String, delay: Duration) -> (MockServer, Arc<AtomicU32>) {
    let calls = Arc::new(AtomicU32::new(0));
    let seen = calls.clone();
    let server = MockServer::start(move |_, path, _, _| {
        if path != "/token" {
            return (404, "text/plain".into(), "not found".into());
        }
        seen.fetch_add(1, Ordering::SeqCst);
        thread::sleep(delay);
        (status, "application/json".into(), body.clone())
    });
    (server, calls)
}

fn expired_record() -> TokenRecord {
    TokenRecord {
        issuer: DEFAULT_ISSUER.into(),
        subject: "sub".into(),
        email: "user@example.com".into(),
        client_id: "oaiapp_1".into(),
        id_token: "id-secret".into(),
        access_token: Secret::new("access-secret"),
        refresh_token: Secret::new("refresh-secret"),
        token_type: "Bearer".into(),
        expires_at: 0,
        scopes: vec![REQUIRED_SCOPE.into()],
    }
}

/// Signs in against nothing: only the loopback listener is exercised.
fn local_auth(token_url: &str) -> ChatGptAuth {
    ChatGptAuth::new(Arc::new(MemoryTokenStore::default())).with_token_endpoint(token_url).with_primary_listen_port(0)
}

fn redirect_of(authorize_url: &str) -> (String, String) {
    let q = parse_query(authorize_url.split_once('?').unwrap().1);
    (query_get(&q, "redirect_uri").unwrap().to_string(), query_get(&q, "state").unwrap().to_string())
}

fn port_of(redirect: &str) -> std::net::SocketAddr {
    redirect.strip_prefix("http://").unwrap().split('/').next().unwrap().parse().unwrap()
}

#[test]
fn the_listener_is_loopback_only_and_closed_after_timeout_and_cancel() {
    for cancel in [false, true] {
        let auth = Arc::new(local_auth("http://127.0.0.1:1/token").with_sign_in_timeout(Duration::from_millis(400)));
        let mut redirect = String::new();
        let other = auth.clone();
        let error = auth
            .sign_in_with(|url| {
                redirect = redirect_of(url).0;
                if cancel {
                    other.cancel_sign_in();
                }
                Ok(())
            })
            .unwrap_err();
        assert!(redirect.starts_with("http://127.0.0.1:"), "{redirect}");
        let timeout = std::net::TcpStream::connect_timeout(&port_of(&redirect), Duration::from_millis(500));
        assert!(timeout.is_err(), "listener still open");
        let status = auth.status();
        assert!(!status.signing_in);
        if cancel {
            assert!(matches!(error, ProviderError::Cancelled));
            assert_eq!(status.last_error, "");
        } else {
            assert!(matches!(error, ProviderError::Timeout));
            assert_eq!(status.last_error, "Sign-in timed out");
        }
    }
}

#[test]
fn a_failed_code_exchange_closes_the_listener_and_shows_no_server_text() {
    let body = json!({ "error": "invalid_grant", "error_description": "echo of code-secret" }).to_string();
    let (server, calls) = token_server(400, body, Duration::ZERO);
    let auth = local_auth(&format!("{}/token", server.base_url));
    let mut redirect = String::new();
    let error = auth
        .sign_in_with(|url| {
            let (to, state) = redirect_of(url);
            redirect = to.clone();
            thread::spawn(move || {
                // Another path first: it must not end the wait.
                http_get_callback(&to.replace("/auth/callback", "/favicon.ico"));
                http_get_callback(&format!("{to}?state={state}&code=code-secret&client_id=oaiapp_1"));
            });
            Ok(())
        })
        .unwrap_err();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let shown = format!("{error} {}", auth.status().last_error);
    assert!(shown.contains("invalid_grant") && !shown.contains("code-secret"), "{shown}");
    assert!(std::net::TcpStream::connect_timeout(&port_of(&redirect), Duration::from_millis(500)).is_err());
}

#[test]
fn errors_and_debug_output_hold_no_tokens() {
    // A wrong type makes serde quote the value it saw.
    let body = json!({ "access_token": "a", "expires_in": "leaked-secret" }).to_string();
    let (server, _) = token_server(200, body, Duration::ZERO);
    let auth = ChatGptAuth::new(Arc::new(MemoryTokenStore::with(expired_record())))
        .with_token_endpoint(&format!("{}/token", server.base_url));
    let error = auth.access_token(&CancelToken::new()).unwrap_err().to_string();
    assert!(!error.contains("secret"), "{error}");
    let debug = format!("{:?} {:?}", expired_record(), auth.status());
    assert!(!debug.contains("secret"), "{debug}");
}

#[test]
fn sign_out_during_a_refresh_leaves_nothing_behind() {
    let body = json!({ "access_token": "a2", "refresh_token": "r2", "expires_in": 3600 }).to_string();
    let (server, calls) = token_server(200, body, Duration::from_millis(200));
    let store = Arc::new(MemoryTokenStore::with(expired_record()));
    let auth = Arc::new(ChatGptAuth::new(store.clone()).with_endpoints(
        DEFAULT_ISSUER,
        "http://127.0.0.1:1/authorize",
        &format!("{}/token", server.base_url),
        "http://127.0.0.1:1/jwks",
        "http://127.0.0.1:1/oidc",
        "http://127.0.0.1:1/v1",
    ));
    let other = auth.clone();
    let refresh = thread::spawn(move || other.access_token(&CancelToken::new()));
    while calls.load(Ordering::SeqCst) == 0 {
        thread::sleep(Duration::from_millis(5));
    }
    auth.sign_out().unwrap();
    let _ = refresh.join().unwrap();
    assert!(store.load().unwrap().is_none());
    assert!(!auth.status().signed_in);
}

#[test]
fn nothing_is_read_before_first_use() {
    struct Forbidden;
    impl TokenStore for Forbidden {
        fn load(&self) -> Result<Option<TokenRecord>, String> {
            panic!("read at construction")
        }
        fn save(&self, _: &TokenRecord) -> Result<(), String> {
            Ok(())
        }
        fn clear(&self) -> Result<(), String> {
            Ok(())
        }
    }
    let _ = ChatGptProvider::new(Arc::new(ChatGptAuth::new(Arc::new(Forbidden))));
}
