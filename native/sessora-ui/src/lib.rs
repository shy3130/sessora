use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::task::{Context, Poll};
use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::{Body, Frame, Incoming};
use hyper::header::{HeaderValue, CONTENT_TYPE, COOKIE, HOST, ORIGIN, SET_COOKIE};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch, Mutex as AsyncMutex};

use sessora_core::error::{Result, SessoraError};
use sessora_core::util::{constant_time_eq, hmac_sha256, now_ms, random_bytes_32, redact, sha256_hex};
use sessora_core::VERSION;

pub type RpcHandler = Arc<
    dyn Fn(String, Value) -> Pin<Box<dyn Future<Output = Result<Value>> + Send>> + Send + Sync,
>;

pub struct UiServerHandle {
    pub url: String,
    pub origin: String,
    shutdown: watch::Sender<bool>,
}

impl UiServerHandle {
    pub fn close(&self) {
        let _ = self.shutdown.send(true);
    }
}

fn allowed_methods() -> &'static HashSet<&'static str> {
    static ALLOWED: OnceLock<HashSet<&'static str>> = OnceLock::new();
    ALLOWED.get_or_init(|| {
        [
            "handoff.prepare",
            "info",
            "app.update.check",
            "ui.summary",
            "db.metrics",
            "maintenance.cleanup",
            "project.create",
            "project.resolve",
            "project.context",
            "project.sharing.get",
            "project.sharing.set",
            "sharing.default.get",
            "sharing.default.set",
            "sharing.receipts",
            "activity.list",
            "integration.connect",
            "integration.open",
            "integration.status",
            "integration.overview",
            "integration.project",
            "sessions.get",
            "sessions.groups",
            "sessions.list",
            "sessions.read",
            "sessions.search",
            "sessions.exclude",
            "sync.status",
            "ingest.refresh",
            "sources.discover",
            "sources.add",
            "agents.settings.get",
            "agents.settings.set",
        ]
        .into_iter()
        .collect()
    })
}

struct StaticAsset {
    bytes: &'static [u8],
    content_type: &'static str,
}

fn static_assets() -> &'static HashMap<&'static str, StaticAsset> {
    static ASSETS: OnceLock<HashMap<&'static str, StaticAsset>> = OnceLock::new();
    ASSETS.get_or_init(|| {
        let mut m = HashMap::new();
        m.insert("/", StaticAsset { bytes: include_bytes!("../assets/index.html"), content_type: "text/html; charset=utf-8" });
        m.insert("/app.js", StaticAsset { bytes: include_bytes!("../assets/app.js"), content_type: "text/javascript; charset=utf-8" });
        m.insert("/core.js", StaticAsset { bytes: include_bytes!("../assets/core.js"), content_type: "text/javascript; charset=utf-8" });
        m.insert("/library.js", StaticAsset { bytes: include_bytes!("../assets/library.js"), content_type: "text/javascript; charset=utf-8" });
        m.insert("/markdown.js", StaticAsset { bytes: include_bytes!("../assets/markdown.js"), content_type: "text/javascript; charset=utf-8" });
        m.insert("/style.css", StaticAsset { bytes: include_bytes!("../assets/style.css"), content_type: "text/css; charset=utf-8" });
        m.insert("/sharing.js", StaticAsset { bytes: include_bytes!("../assets/sharing.js"), content_type: "text/javascript; charset=utf-8" });
        m.insert("/sharing.css", StaticAsset { bytes: include_bytes!("../assets/sharing.css"), content_type: "text/css; charset=utf-8" });
        m.insert("/settings.js", StaticAsset { bytes: include_bytes!("../assets/settings.js"), content_type: "text/javascript; charset=utf-8" });
        m.insert("/settings.css", StaticAsset { bytes: include_bytes!("../assets/settings.css"), content_type: "text/css; charset=utf-8" });
        m.insert("/sessora-logo.svg", StaticAsset { bytes: include_bytes!("../assets/sessora-logo.svg"), content_type: "image/svg+xml" });
        m.insert("/sessora-icon.svg", StaticAsset { bytes: include_bytes!("../assets/sessora-icon.svg"), content_type: "image/svg+xml" });
        m.insert("/markdown-parser.js", StaticAsset { bytes: include_bytes!("../assets/vendor/marked.esm.js"), content_type: "text/javascript; charset=utf-8" });
        m
    })
}

struct SseStreamBody {
    rx: mpsc::Receiver<Bytes>,
    listener_id: usize,
    listeners: Arc<Mutex<HashMap<usize, mpsc::Sender<Bytes>>>>,
}

impl Drop for SseStreamBody {
    fn drop(&mut self) {
        if let Ok(mut map) = self.listeners.lock() {
            map.remove(&self.listener_id);
        }
    }
}

impl Body for SseStreamBody {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<std::result::Result<Frame<Bytes>, Infallible>>> {
        match self.rx.poll_recv(cx) {
            Poll::Ready(Some(chunk)) => Poll::Ready(Some(Ok(Frame::data(chunk)))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

type BoxBody = http_body_util::combinators::BoxBody<Bytes, Infallible>;

struct UiState {
    origin: String,
    host_header: String,
    cookie_name: String,
    access: String,
    session_secret: String,
    dispatch: RpcHandler,
    inflight: AtomicUsize,
    listeners: Arc<Mutex<HashMap<usize, mpsc::Sender<Bytes>>>>,
    next_listener_id: AtomicUsize,
    last_digest: AsyncMutex<String>,
}

const SESSION_MS: i64 = 30 * 24 * 60 * 60 * 1000;

impl UiState {
    fn sign_cookie(&self, expires: &str) -> String {
        let msg = format!("sessora-ui-session-v1\0{}\0{expires}", self.origin);
        hex::encode(hmac_sha256(self.session_secret.as_bytes(), msg.as_bytes()))
    }

    fn bearer_ok(&self, auth_header: Option<&str>) -> bool {
        let Some(supplied) = auth_header else {
            return false;
        };
        let expected = format!("Bearer {}", self.access);
        constant_time_eq(supplied.as_bytes(), expected.as_bytes())
    }

    fn cookie_ok(&self, cookie_header: Option<&str>) -> bool {
        let Some(raw) = cookie_header else {
            return false;
        };
        let prefix = format!("{}=", self.cookie_name);
        let Some(val) = raw
            .split(';')
            .map(str::trim)
            .find_map(|p| p.strip_prefix(&prefix))
        else {
            return false;
        };
        let Some((expires, mac_hex)) = val.split_once('.') else {
            return false;
        };
        if expires.len() != 13 || !expires.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        if mac_hex.len() != 64 || !mac_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return false;
        }
        let Ok(exp_ms) = expires.parse::<i64>() else {
            return false;
        };
        let remaining = exp_ms - now_ms();
        if remaining <= 0 || remaining > SESSION_MS + 60_000 {
            return false;
        }
        let Ok(actual) = hex::decode(mac_hex) else {
            return false;
        };
        let Ok(expected) = hex::decode(self.sign_cookie(expires)) else {
            return false;
        };
        constant_time_eq(&actual, &expected)
    }
}

fn with_security_headers(mut resp: Response<BoxBody>) -> Response<BoxBody> {
    let h = resp.headers_mut();
    h.insert("cache-control", HeaderValue::from_static("no-store"));
    h.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    h.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    h.insert("cross-origin-resource-policy", HeaderValue::from_static("same-origin"));
    h.insert(
        "content-security-policy",
        HeaderValue::from_static(
            "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self' data:; base-uri 'none'; frame-ancestors 'none'; form-action 'self'",
        ),
    );
    resp
}

fn json_resp(status: StatusCode, val: Value) -> Response<BoxBody> {
    let body = Full::new(Bytes::from(serde_json::to_vec(&val).unwrap_or_else(|_| b"{}".to_vec()))).boxed();
    let mut resp = Response::new(body);
    *resp.status_mut() = status;
    resp.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("application/json; charset=utf-8"));
    with_security_headers(resp)
}

fn err_resp(err: SessoraError) -> Response<BoxBody> {
    let status = match err.code.as_str() {
        "UNAUTHORIZED" => StatusCode::UNAUTHORIZED,
        "FORBIDDEN" => StatusCode::FORBIDDEN,
        "NOT_FOUND" => StatusCode::NOT_FOUND,
        _ => StatusCode::BAD_REQUEST,
    };
    json_resp(status, json!({ "error": err.code, "message": err.message }))
}

async fn read_bounded_body(mut body: Incoming, max_bytes: usize) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    while let Some(frame_res) = body.frame().await {
        let frame = frame_res.map_err(|_| SessoraError::new("INVALID_PARAMS", "Invalid request body"))?;
        if let Some(chunk) = frame.data_ref() {
            if buf.len() + chunk.len() > max_bytes {
                return Err(SessoraError::new(
                    "TOO_LARGE",
                    format!("Request exceeds {max_bytes} bytes"),
                ));
            }
            buf.extend_from_slice(chunk);
        }
    }
    Ok(buf)
}

fn check_json_ct(req: &Request<Incoming>) -> Result<()> {
    let ct = req
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(';').next())
        .map(str::trim)
        .unwrap_or("");
    if ct != "application/json" {
        return Err(SessoraError::new("INVALID_PARAMS", "Expected application/json"));
    }
    Ok(())
}

fn parse_query_params(query: Option<&str>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(q) = query else {
        return out;
    };
    for pair in q.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        out.insert(k.to_string(), v.to_string());
    }
    out
}

async fn handle_request(req: Request<Incoming>, state: Arc<UiState>) -> Response<BoxBody> {
    let host = req.headers().get(HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    if host != state.host_header {
        return err_resp(SessoraError::new("FORBIDDEN", "Unexpected local host"));
    }
    if let Some(origin) = req.headers().get(ORIGIN).and_then(|v| v.to_str().ok()) {
        if origin != state.origin {
            return err_resp(SessoraError::new("FORBIDDEN", "Cross-origin request rejected"));
        }
    }

    let method = req.method().clone();
    let uri = req.uri().clone();
    let pathname = uri.path();

    if method == Method::GET {
        if let Some(asset) = static_assets().get(pathname) {
            if pathname == "/" {
                let qp = parse_query_params(uri.query());
                let view = qp.get("view").map(String::as_str).unwrap_or("");
                let page = match view {
                    "integration" => "integration",
                    "settings" | "status" => "settings",
                    _ => "library",
                };
                let mut html = String::from_utf8_lossy(asset.bytes).into_owned();
                html = html.replacen("data-page=\"library\"", &format!("data-page=\"{page}\""), 1);
                let mut resp = Response::new(Full::new(Bytes::from(html)).boxed());
                resp.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static(asset.content_type));
                return with_security_headers(resp);
            }
            let mut resp = Response::new(Full::new(Bytes::from_static(asset.bytes)).boxed());
            resp.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static(asset.content_type));
            return with_security_headers(resp);
        }
        if pathname == "/health" {
            return json_resp(StatusCode::OK, json!({ "name": "sessora", "version": VERSION }));
        }
    }

    let auth_header = req.headers().get("authorization").and_then(|v| v.to_str().ok());
    let cookie_header = req.headers().get(COOKIE).and_then(|v| v.to_str().ok());
    if !state.bearer_ok(auth_header) && !state.cookie_ok(cookie_header) {
        return err_resp(SessoraError::new(
            "UNAUTHORIZED",
            "Open the complete local access link in this browser once, then use the regular home address",
        ));
    }

    if method == Method::POST && pathname == "/api/browser-link" {
        if let Err(e) = check_json_ct(&req) {
            return err_resp(e);
        }
        if let Err(e) = read_bounded_body(req.into_body(), 1024).await {
            return err_resp(e);
        }
        return json_resp(
            StatusCode::OK,
            json!({ "url": format!("{}/#access={}", state.origin, state.access) }),
        );
    }

    if pathname == "/api/session" && (method == Method::GET || method == Method::POST) {
        let mut set_cookie_val: Option<String> = None;
        if method == Method::POST {
            if let Err(e) = check_json_ct(&req) {
                return err_resp(e);
            }
            if let Err(e) = read_bounded_body(req.into_body(), 1024).await {
                return err_resp(e);
            }
            let expires_future = (now_ms() + SESSION_MS).to_string();
            let mac = state.sign_cookie(&expires_future);
            set_cookie_val = Some(format!(
                "{}={expires_future}.{mac}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}",
                state.cookie_name,
                SESSION_MS / 1000
            ));
        }
        let mut resp = json_resp(StatusCode::OK, json!({ "authenticated": true }));
        if let Some(cv) = set_cookie_val {
            if let Ok(hv) = HeaderValue::from_str(&cv) {
                resp.headers_mut().insert(SET_COOKIE, hv);
            }
        }
        return resp;
    }

    if method == Method::POST && pathname == "/api/rpc" {
        if let Err(e) = check_json_ct(&req) {
            return err_resp(e);
        }
        let cur = state.inflight.fetch_add(1, Ordering::SeqCst);
        if cur >= 32 {
            state.inflight.fetch_sub(1, Ordering::SeqCst);
            return err_resp(SessoraError::new("BUSY", "Too many pending UI requests"));
        }
        let res = async {
            let body = read_bounded_body(req.into_body(), 128 * 1024).await?;
            let req_val: Value = serde_json::from_slice(&body)
                .map_err(|_| SessoraError::new("INVALID_PARAMS", "Invalid JSON payload"))?;
            let rpc_method = req_val["method"].as_str().unwrap_or("");
            if !allowed_methods().contains(rpc_method) {
                return Err(SessoraError::new("FORBIDDEN", "Method is not available in the UI"));
            }
            let params = req_val.get("params").cloned().unwrap_or_else(|| json!({}));
            let raw_result = (state.dispatch)(rpc_method.to_string(), params).await?;
            let redacted_str = redact(&serde_json::to_string(&raw_result).unwrap_or_else(|_| "null".into()));
            let safe_val: Value = serde_json::from_str(&redacted_str).unwrap_or(raw_result);
            Ok(json!({ "result": safe_val }))
        }
        .await;
        state.inflight.fetch_sub(1, Ordering::SeqCst);
        return match res {
            Ok(val) => json_resp(StatusCode::OK, val),
            Err(err) => err_resp(err),
        };
    }

    if method == Method::GET && pathname == "/api/events" {
        let listener_count = state.listeners.lock().map(|m| m.len()).unwrap_or(0);
        if listener_count >= 16 {
            return err_resp(SessoraError::new("BUSY", "Too many status subscriptions"));
        }
        let initial = match (state.dispatch)("ui.summary".to_string(), json!({})).await {
            Ok(val) => val,
            Err(err) => return err_resp(err),
        };
        let initial_str = serde_json::to_string(&initial).unwrap_or_else(|_| "{}".into());
        let first_frame = Bytes::from(format!("event: status\ndata: {initial_str}\n\n"));

        let (tx, rx) = mpsc::channel::<Bytes>(16);
        let _ = tx.try_send(first_frame);
        let id = state.next_listener_id.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut map) = state.listeners.lock() {
            map.insert(id, tx);
        }

        let body = SseStreamBody {
            rx,
            listener_id: id,
            listeners: state.listeners.clone(),
        };
        let mut resp = Response::new(body.boxed());
        resp.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
        resp.headers_mut().insert("connection", HeaderValue::from_static("keep-alive"));
        return with_security_headers(resp);
    }

    err_resp(SessoraError::new("NOT_FOUND", "Unknown endpoint"))
}

pub async fn start_ui(
    dispatch: RpcHandler,
    port: Option<u16>,
    session_secret: Option<String>,
) -> Result<UiServerHandle> {
    let listener = if let Some(p) = port {
        TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], p)))
            .await
            .map_err(|e| SessoraError::new("UNAVAILABLE", format!("Failed binding UI port {p}: {e}")))?
    } else {
        match TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 7346))).await {
            Ok(l) => l,
            Err(_) => TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
                .await
                .map_err(|e| SessoraError::new("UNAVAILABLE", format!("Local UI did not bind: {e}")))?,
        }
    };

    let bound_port = listener
        .local_addr()
        .map_err(|e| SessoraError::new("UNAVAILABLE", e.to_string()))?
        .port();
    let origin = format!("http://127.0.0.1:{bound_port}");
    let access = URL_SAFE_NO_PAD.encode(random_bytes_32()?);
    let secret = session_secret.unwrap_or_else(|| hex::encode(random_bytes_32().unwrap_or([0u8; 32])));

    let state = Arc::new(UiState {
        origin: origin.clone(),
        host_header: format!("127.0.0.1:{bound_port}"),
        cookie_name: format!("sessora_ui_{bound_port}"),
        access: access.clone(),
        session_secret: secret,
        dispatch,
        inflight: AtomicUsize::new(0),
        listeners: Arc::new(Mutex::new(HashMap::new())),
        next_listener_id: AtomicUsize::new(1),
        last_digest: AsyncMutex::new(String::new()),
    });

    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

    // SSE heartbeat / change push loop (2000ms)
    let sse_state = state.clone();
    let mut sse_shutdown = shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(2000));
        loop {
            tokio::select! {
                _ = sse_shutdown.changed() => {
                    if *sse_shutdown.borrow() { break; }
                }
                _ = interval.tick() => {
                    let count = sse_state.listeners.lock().map(|m| m.len()).unwrap_or(0);
                    if count == 0 {
                        continue;
                    }
                    let frame = match (sse_state.dispatch)("ui.summary".to_string(), json!({})).await {
                        Ok(status) => {
                            let status_json = serde_json::to_string(&status).unwrap_or_else(|_| "{}".into());
                            let digest = sha256_hex(status_json.as_bytes());
                            let mut prev = sse_state.last_digest.lock().await;
                            if *prev == digest {
                                Bytes::from_static(b": heartbeat\n\n")
                            } else {
                                *prev = digest;
                                Bytes::from(format!("event: status\ndata: {status_json}\n\n"))
                            }
                        }
                        Err(_) => Bytes::from_static(b"event: unavailable\ndata: {}\n\n"),
                    };
                    let targets: Vec<(usize, mpsc::Sender<Bytes>)> = {
                        sse_state.listeners.lock().map(|m| m.iter().map(|(&k, v)| (k, v.clone())).collect()).unwrap_or_default()
                    };
                    let mut dead = Vec::new();
                    for (id, tx) in targets {
                        if tx.try_send(frame.clone()).is_err() {
                            dead.push(id);
                        }
                    }
                    if !dead.is_empty() {
                        if let Ok(mut m) = sse_state.listeners.lock() {
                            for id in dead { m.remove(&id); }
                        }
                    }
                }
            }
        }
    });

    // Accept loop
    let accept_state = state.clone();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() { break; }
                }
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else { continue; };
                    let io = TokioIo::new(stream);
                    let st = accept_state.clone();
                    tokio::spawn(async move {
                        let service = service_fn(move |req| {
                            let st2 = st.clone();
                            async move { Ok::<_, Infallible>(handle_request(req, st2).await) }
                        });
                        let _ = http1::Builder::new()
                            .timer(TokioTimer::new())
                            .header_read_timeout(Duration::from_secs(10))
                            .serve_connection(io, service)
                            .await;
                    });
                }
            }
        }
    });

    Ok(UiServerHandle {
        url: format!("{origin}/#access={access}"),
        origin,
        shutdown: shutdown_tx,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    use crate::{start_ui, RpcHandler};

    async fn raw_http(host_port: &str, req: &str) -> String {
        let mut stream = TcpStream::connect(host_port).await.unwrap();
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut buf = Vec::new();
        let _ = tokio::time::timeout(
            std::time::Duration::from_millis(800),
            stream.read_to_end(&mut buf),
        )
        .await;
        String::from_utf8_lossy(&buf).into_owned()
    }

    #[tokio::test]
    async fn ui_security_auth_cookie_rpc_and_sse() {
        let dispatch: RpcHandler = Arc::new(|method, _params| {
            Box::pin(async move {
                if method == "ui.summary" {
                    Ok(json!({ "ok": true, "sources": [] }))
                } else {
                    Ok(json!({ "method": method }))
                }
            })
        });
        let handle = start_ui(dispatch, Some(0), None).await.unwrap();
        let hp = handle.origin.strip_prefix("http://").unwrap().to_string();
        let access = handle.url.split("#access=").nth(1).unwrap().to_string();

        // 1) HTML root carries view page & strict CSP
        let html = raw_http(
            &hp,
            &format!("GET /?view=library HTTP/1.1\r\nHost: {hp}\r\nConnection: close\r\n\r\n"),
        )
        .await;
        assert!(html.starts_with("HTTP/1.1 200 OK"));
        assert!(html.contains("data-page=\"library\""));
        assert!(html.contains("content-security-policy:"));

        // 2) Bad Host rejected
        let bad_host = raw_http(
            &hp,
            "GET / HTTP/1.1\r\nHost: evil.example:7346\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(bad_host.starts_with("HTTP/1.1 403"));

        // 3) Unauthenticated RPC rejected
        let rpc_body_unauth = r#"{"method":"ui.summary"}"#;
        let unauth = raw_http(
            &hp,
            &format!(
                "POST /api/rpc HTTP/1.1\r\nHost: {hp}\r\nOrigin: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{rpc_body_unauth}",
                handle.origin,
                rpc_body_unauth.len()
            ),
        )
        .await;
        assert!(unauth.starts_with("HTTP/1.1 401"));

        // 4) Exchange Bearer for HttpOnly cookie then call /api/rpc
        let sess = raw_http(
            &hp,
            &format!(
                "POST /api/session HTTP/1.1\r\nHost: {hp}\r\nOrigin: {}\r\nAuthorization: Bearer {access}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}",
                handle.origin
            ),
        )
        .await;
        assert!(sess.starts_with("HTTP/1.1 200 OK"));
        assert!(sess.contains("HttpOnly; SameSite=Strict"));
        let cookie_pair = sess
            .lines()
            .find(|l| l.to_ascii_lowercase().starts_with("set-cookie:"))
            .unwrap()
            .split(':')
            .nth(1)
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .trim()
            .to_string();

        let rpc_body = r#"{"method":"info"}"#;
        let rpc = raw_http(
            &hp,
            &format!(
                "POST /api/rpc HTTP/1.1\r\nHost: {hp}\r\nOrigin: {}\r\nCookie: {cookie_pair}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{rpc_body}",
                handle.origin,
                rpc_body.len()
            ),
        )
        .await;
        assert!(rpc.starts_with("HTTP/1.1 200 OK"), "unexpected rpc resp: {rpc}");
        assert!(rpc.contains("\"result\""), "unexpected rpc body: {rpc}");

        // 5) SSE stream emits initial status event
        let mut sse_stream = TcpStream::connect(&hp).await.unwrap();
        let req = format!(
            "GET /api/events HTTP/1.1\r\nHost: {hp}\r\nCookie: {cookie_pair}\r\n\r\n"
        );
        sse_stream.write_all(req.as_bytes()).await.unwrap();
        let mut collected = String::new();
        let mut buf = [0u8; 1024];
        for _ in 0..8 {
            if collected.contains("event: status") {
                break;
            }
            let Ok(Ok(n)) = tokio::time::timeout(
                std::time::Duration::from_millis(300),
                sse_stream.read(&mut buf),
            )
            .await
            else {
                break;
            };
            if n == 0 {
                break;
            }
            collected.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
        assert!(collected.contains("text/event-stream"), "sse headers missing: {collected}");
        assert!(collected.contains("event: status"), "sse frame missing: {collected}");

        handle.close();
    }
}
