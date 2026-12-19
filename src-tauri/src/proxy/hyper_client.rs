//! Hyper-based HTTP client for proxy forwarding
//!
//! Uses raw TCP/TLS writes to preserve exact original header name casing.
//! Supports HTTP CONNECT tunneling through upstream proxies.
//! Falls back to hyper-util Client (title-case headers) when raw write is not feasible.

use super::ProxyError;
use bytes::Bytes;
use futures::{stream::Stream, StreamExt};
use http_body_util::BodyExt;
use hyper_rustls::HttpsConnectorBuilder;
use hyper_util::{client::legacy::Client, rt::TokioExecutor};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Our own header case map: maps lowercase header name → original wire-casing bytes.
///
/// This is a backup mechanism independent of hyper's internal `HeaderCaseMap` (which is
/// `pub(crate)` and cannot be directly inspected or constructed from outside hyper).
///
/// Populated in `server.rs` by peeking at raw TCP bytes before hyper parses them.
/// Used in `send_request` to manually write headers with original casing when hyper's
/// own mechanism fails.
#[derive(Clone, Debug, Default)]
pub(crate) struct OriginalHeaderCases {
    /// Ordered list of (lowercase_name, original_wire_bytes) pairs.
    /// Multiple entries with the same name are allowed (for repeated headers).
    pub cases: Vec<(String, Vec<u8>)>,
}

impl OriginalHeaderCases {
    /// Parse raw HTTP request bytes (from TcpStream::peek) to extract original header casings.
    pub fn from_raw_bytes(buf: &[u8]) -> Self {
        let mut headers_buf = [httparse::EMPTY_HEADER; 128];
        let mut req = httparse::Request::new(&mut headers_buf);
        // We don't care if parsing is partial — we just want the header names we can get
        let _ = req.parse(buf);

        let mut cases = Vec::new();
        for header in req.headers.iter() {
            if header.name.is_empty() {
                break;
            }
            cases.push((
                header.name.to_ascii_lowercase(),
                header.name.as_bytes().to_vec(),
            ));
        }

        Self { cases }
    }
}

type HyperClient = Client<
    hyper_rustls::HttpsConnector<hyper_util::client::legacy::connect::HttpConnector>,
    http_body_util::Full<Bytes>,
>;

/// Lazily-initialized hyper client with header-case preservation enabled.
fn global_hyper_client() -> &'static HyperClient {
    static CLIENT: OnceLock<HyperClient> = OnceLock::new();
    CLIENT.get_or_init(|| {
        let connector = HttpsConnectorBuilder::new()
            .with_webpki_roots()
            .https_or_http()
            .enable_http1()
            .build();

        Client::builder(TokioExecutor::new())
            .http1_preserve_header_case(true)
            .http1_title_case_headers(true)
            .build(connector)
    })
}

/// 响应体读取上限（128 MiB）。正常非流式补全响应只有几十到几百 KiB；超过则视为
/// 上游异常或恶意 payload，直接拒绝，避免代理进程被超大响应体/压缩炸弹耗尽内存。
pub(crate) const MAX_RESPONSE_BODY_BYTES: usize = 128 * 1024 * 1024;

const MAX_IDLE_PER_HOST: usize = 10;
const IDLE_TTL: Duration = Duration::from_secs(60);

static POOL_GENERATION: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PoolKey {
    scheme: String,
    host: String,
    port: u16,
    proxy_url: Option<String>,
}

struct QueuedRawWrite {
    headers: Bytes,
    headers_pos: usize,
    body: Bytes,
    body_pos: usize,
}

type WriteSlot = Arc<Mutex<Option<QueuedRawWrite>>>;

struct PooledRawConn {
    sender: hyper::client::conn::http1::SendRequest<http_body_util::Full<Bytes>>,
    write_slot: WriteSlot,
    bytes_written: Arc<AtomicU64>,
    closed: Arc<AtomicBool>,
    idle_since: Instant,
    generation: u64,
}

#[derive(Default)]
struct RawConnPool {
    idle: HashMap<PoolKey, VecDeque<PooledRawConn>>,
}

impl RawConnPool {
    fn checkout(&mut self, key: &PoolKey, current_gen: u64) -> Option<PooledRawConn> {
        let now = Instant::now();
        let queue = self.idle.get_mut(key)?;
        while let Some(conn) = queue.pop_back() {
            if conn.generation != current_gen {
                continue;
            }
            if now.duration_since(conn.idle_since) >= IDLE_TTL {
                continue;
            }
            if conn.closed.load(Ordering::Acquire) || conn.sender.is_closed() {
                continue;
            }
            return Some(conn);
        }
        None
    }

    fn checkin(&mut self, key: PoolKey, mut conn: PooledRawConn) {
        let current_gen = POOL_GENERATION.load(Ordering::Acquire);
        if conn.generation != current_gen
            || conn.closed.load(Ordering::Acquire)
            || conn.sender.is_closed()
        {
            return;
        }
        conn.idle_since = Instant::now();
        let now = conn.idle_since;
        let queue = self.idle.entry(key).or_default();
        // Prune expired or closed entries before inserting
        queue.retain(|c| {
            c.generation == current_gen
                && now.duration_since(c.idle_since) < IDLE_TTL
                && !c.closed.load(Ordering::Acquire)
                && !c.sender.is_closed()
        });
        while queue.len() >= MAX_IDLE_PER_HOST {
            queue.pop_front();
        }
        queue.push_back(conn);
    }

    fn clear(&mut self) {
        self.idle.clear();
    }
}

fn global_raw_pool() -> &'static Mutex<RawConnPool> {
    static POOL: OnceLock<Mutex<RawConnPool>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(RawConnPool::default()))
}

/// Clear all idle raw connections and bump pool generation so in-flight
/// connections from the previous proxy configuration are never re-pooled.
pub(crate) fn clear_raw_connection_pool() {
    POOL_GENERATION.fetch_add(1, Ordering::AcqRel);
    if let Ok(mut pool) = global_raw_pool().lock() {
        pool.clear();
    }
}

fn normalize_proxy_url(proxy_url: Option<&str>) -> Option<String> {
    proxy_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn has_connection_close(headers: &http::HeaderMap) -> bool {
    headers.get_all(http::header::CONNECTION).iter().any(|val| {
        val.to_str().ok().is_some_and(|s| {
            s.split(',')
                .any(|token| token.trim().eq_ignore_ascii_case("close"))
        })
    })
}

fn configure_tcp_keepalive(stream: &tokio::net::TcpStream) {
    let _ = stream.set_nodelay(true);
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let fd = stream.as_raw_fd();
        let enable: libc::c_int = 1;
        unsafe {
            let _ = libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_KEEPALIVE,
                (&enable as *const libc::c_int).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            );
            #[cfg(target_os = "linux")]
            {
                let idle_secs: libc::c_int = 60;
                let _ = libc::setsockopt(
                    fd,
                    libc::IPPROTO_TCP,
                    libc::TCP_KEEPIDLE,
                    (&idle_secs as *const libc::c_int).cast(),
                    std::mem::size_of::<libc::c_int>() as libc::socklen_t,
                );
            }
            #[cfg(target_os = "macos")]
            {
                let idle_secs: libc::c_int = 60;
                let _ = libc::setsockopt(
                    fd,
                    libc::IPPROTO_TCP,
                    libc::TCP_KEEPALIVE,
                    (&idle_secs as *const libc::c_int).cast(),
                    std::mem::size_of::<libc::c_int>() as libc::socklen_t,
                );
            }
        }
    }
}

pub struct PoolReturnGuard {
    key: PoolKey,
    conn: Option<PooledRawConn>,
}

impl PoolReturnGuard {
    fn return_to_pool(mut self) {
        if let Some(conn) = self.conn.take() {
            if let Ok(mut pool) = global_raw_pool().lock() {
                pool.checkin(self.key, conn);
            }
        }
    }
}

/// Unified response wrapper that can hold either a hyper or reqwest response.
///
/// The hyper variant is used for the main (direct) path with header-case preservation.
/// The reqwest variant is the fallback when an upstream HTTP/SOCKS5 proxy is configured.
pub enum ProxyResponse {
    Hyper(hyper::Response<hyper::body::Incoming>),
    HyperPooled {
        response: hyper::Response<hyper::body::Incoming>,
        return_guard: Option<PoolReturnGuard>,
    },
    Reqwest(reqwest::Response),
    Buffered {
        status: http::StatusCode,
        headers: http::HeaderMap,
        body: Bytes,
    },
    Streamed {
        status: http::StatusCode,
        headers: http::HeaderMap,
        stream: std::pin::Pin<Box<dyn Stream<Item = Result<Bytes, std::io::Error>> + Send>>,
    },
}

impl ProxyResponse {
    pub fn buffered(status: http::StatusCode, headers: http::HeaderMap, body: Bytes) -> Self {
        Self::Buffered {
            status,
            headers,
            body,
        }
    }

    pub fn streamed(
        status: http::StatusCode,
        headers: http::HeaderMap,
        stream: impl Stream<Item = Result<Bytes, std::io::Error>> + Send + 'static,
    ) -> Self {
        Self::Streamed {
            status,
            headers,
            stream: Box::pin(stream),
        }
    }

    pub fn status(&self) -> http::StatusCode {
        match self {
            Self::Hyper(r) | Self::HyperPooled { response: r, .. } => r.status(),
            Self::Reqwest(r) => r.status(),
            Self::Buffered { status, .. } | Self::Streamed { status, .. } => *status,
        }
    }

    pub fn headers(&self) -> &http::HeaderMap {
        match self {
            Self::Hyper(r) | Self::HyperPooled { response: r, .. } => r.headers(),
            Self::Reqwest(r) => r.headers(),
            Self::Buffered { headers, .. } | Self::Streamed { headers, .. } => headers,
        }
    }

    /// Shortcut: extract `content-type` header value as `&str`.
    pub fn content_type(&self) -> Option<&str> {
        self.headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
    }

    /// Check if the response is an SSE stream.
    pub fn is_sse(&self) -> bool {
        self.content_type()
            .map(|ct| ct.contains("text/event-stream"))
            .unwrap_or(false)
    }

    /// Check whether the response explicitly declares a JSON media type.
    pub fn is_json(&self) -> bool {
        self.content_type()
            .map(|content_type| {
                let media_type = content_type
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                media_type == "application/json" || media_type.ends_with("+json")
            })
            .unwrap_or(false)
    }

    /// Consume the response and collect the full body into `Bytes`, aborting the
    /// read as soon as the accumulated body exceeds `max_bytes`.
    ///
    /// 所有变体都在累积过程中逐块检查、超限即断开（drop stream 中止上游连接），
    /// 而不是先收满再比较——否则超大明文 body 仍会完整进入内存，限制形同虚设。
    pub async fn bytes_with_limit(self, max_bytes: usize) -> Result<Bytes, ProxyError> {
        match self {
            Self::Buffered { body, .. } => {
                // 调用方已把 body 完整缓冲，无法中途截停，只能事后比较
                if body.len() > max_bytes {
                    return Err(ProxyError::ResponseBodyTooLarge(body.len()));
                }
                Ok(body)
            }
            response => {
                // Hyper / Reqwest / Streamed 统一走逐块流式累积，超预算立即报错
                let mut stream = response.bytes_stream();
                let mut body = bytes::BytesMut::new();
                while let Some(chunk) = stream.next().await {
                    let chunk = chunk.map_err(|e| {
                        ProxyError::ForwardFailed(format!("Failed to read response body: {e}"))
                    })?;
                    if body.len() + chunk.len() > max_bytes {
                        return Err(ProxyError::ResponseBodyTooLarge(body.len() + chunk.len()));
                    }
                    body.extend_from_slice(&chunk);
                }
                Ok(body.freeze())
            }
        }
    }

    /// Consume the response and return a byte-chunk stream (for SSE pass-through).
    pub fn bytes_stream(self) -> impl Stream<Item = Result<Bytes, std::io::Error>> + Send {
        use futures::StreamExt;

        match self {
            Self::Hyper(r) => {
                let body = r.into_body();
                let stream = futures::stream::unfold(body, |mut body| async {
                    match body.frame().await {
                        Some(Ok(frame)) => {
                            if let Ok(data) = frame.into_data() {
                                if data.is_empty() {
                                    Some((Ok(Bytes::new()), body))
                                } else {
                                    Some((Ok(data), body))
                                }
                            } else {
                                Some((Ok(Bytes::new()), body))
                            }
                        }
                        Some(Err(e)) => Some((Err(std::io::Error::other(e.to_string())), body)),
                        None => None,
                    }
                })
                .filter(|result| {
                    futures::future::ready(!matches!(result, Ok(ref b) if b.is_empty()))
                });
                Box::pin(stream)
                    as std::pin::Pin<Box<dyn Stream<Item = Result<Bytes, std::io::Error>> + Send>>
            }
            Self::HyperPooled {
                response,
                return_guard,
            } => {
                let body = response.into_body();
                let stream = futures::stream::unfold(
                    (body, return_guard),
                    |(mut body, mut guard)| async move {
                        match body.frame().await {
                            Some(Ok(frame)) => {
                                if let Ok(data) = frame.into_data() {
                                    if data.is_empty() {
                                        Some((Ok(Bytes::new()), (body, guard)))
                                    } else {
                                        Some((Ok(data), (body, guard)))
                                    }
                                } else {
                                    Some((Ok(Bytes::new()), (body, guard)))
                                }
                            }
                            Some(Err(e)) => {
                                // Drop guard without returning connection to pool on error
                                guard.take();
                                Some((Err(std::io::Error::other(e.to_string())), (body, None)))
                            }
                            None => {
                                // Clean EOF: return keep-alive connection to idle pool
                                if let Some(g) = guard.take() {
                                    g.return_to_pool();
                                }
                                None
                            }
                        }
                    },
                )
                .filter(|result| {
                    futures::future::ready(!matches!(result, Ok(ref b) if b.is_empty()))
                });
                Box::pin(stream)
                    as std::pin::Pin<Box<dyn Stream<Item = Result<Bytes, std::io::Error>> + Send>>
            }
            Self::Reqwest(r) => {
                let stream = r
                    .bytes_stream()
                    .map(|r| r.map_err(|e| std::io::Error::other(e.to_string())));
                Box::pin(stream)
            }
            Self::Buffered { body, .. } => Box::pin(futures::stream::once(async move { Ok(body) }))
                as std::pin::Pin<Box<dyn Stream<Item = Result<Bytes, std::io::Error>> + Send>>,
            Self::Streamed { stream, .. } => stream,
        }
    }
}

/// Send an HTTP request with header-case preservation.
///
/// Uses a two-tier strategy:
/// 1. Primary: raw HTTP/1.1 write via TLS stream with exact original header casing
///    (from `OriginalHeaderCases` captured by peek in server.rs), then hand off to
///    hyper for response parsing.
/// 2. Fallback: hyper-util Client with `title_case_headers(true)` when raw write
///    isn't feasible (e.g., missing original cases).
///
/// The caller is expected to include `Host` in the supplied `headers` at the
/// correct position.
///
/// `proxy_url`: optional upstream HTTP proxy URL (e.g. `http://127.0.0.1:7890`).
/// When set, the raw write path uses HTTP CONNECT tunneling through the proxy,
/// so header-case preservation works even when an upstream proxy is configured.
///
/// `log_display` is a caller-supplied, already-sanitized string used only for
/// logging; this layer never derives a log value from the raw `uri`.
#[allow(clippy::too_many_arguments)]
pub async fn send_request(
    uri: http::Uri,
    log_display: &str,
    method: http::Method,
    headers: http::HeaderMap,
    original_extensions: http::Extensions,
    body: Bytes,
    timeout: std::time::Duration,
    proxy_url: Option<&str>,
) -> Result<ProxyResponse, ProxyError> {
    // Extract our own OriginalHeaderCases if available
    let original_cases = original_extensions.get::<OriginalHeaderCases>().cloned();
    let has_cases = original_cases
        .as_ref()
        .map(|c| !c.cases.is_empty())
        .unwrap_or(false);
    log::debug!(
        "[HyperClient] Sending request: target={}, header_count={}, \
         has_host={}, has_original_cases={has_cases}, proxy={:?}",
        log_display,
        headers.len(),
        headers.contains_key(http::header::HOST),
        proxy_url.map(super::http_client::mask_url),
    );

    if let Some(original_cases) = original_cases
        .as_ref()
        .filter(|cases| !cases.cases.is_empty())
    {
        // Primary path: use raw write + persistent hyper HTTP/1.1 connection pool
        let result = tokio::time::timeout(
            timeout,
            send_raw_request(
                &uri,
                &method,
                &headers,
                original_cases,
                body.clone(),
                proxy_url,
            ),
        )
        .await
        .map_err(|_| ProxyError::Timeout(format!("请求超时: {}s", timeout.as_secs())))?;

        match result {
            Ok(resp) => return Ok(resp),
            Err(e) => {
                if proxy_url.is_some() {
                    // Don't bypass configured proxy with direct connect fallback
                    return Err(e);
                }
                log::warn!("[HyperClient] Raw write failed, falling back to hyper-util: {e}");
                // Fall through to hyper-util Client
            }
        }
    }

    // Fallback: hyper-util Client (title-case headers, no proxy support)
    let mut req = http::Request::builder()
        .method(method)
        .uri(&uri)
        .body(http_body_util::Full::new(body))
        .map_err(|e| ProxyError::ForwardFailed(format!("Failed to build request: {e}")))?;

    *req.headers_mut() = headers;
    *req.extensions_mut() = original_extensions;

    let client = global_hyper_client();
    let resp = tokio::time::timeout(timeout, client.request(req))
        .await
        .map_err(|_| ProxyError::Timeout(format!("请求超时: {}s", timeout.as_secs())))?
        .map_err(|e| ProxyError::ForwardFailed(format!("上游请求失败: {e}")))?;

    Ok(ProxyResponse::Hyper(resp))
}

/// TCP or TLS stream returned by `connect_via_proxy`.
///
/// When the proxy URL uses `https://`, the connection to the proxy itself is
/// TLS-wrapped before sending the CONNECT request.  The enum lets
/// `send_raw_request` work with either variant generically.
enum ProxyStream {
    Tcp(tokio::net::TcpStream),
    Tls(Box<tokio_rustls::client::TlsStream<tokio::net::TcpStream>>),
}

impl tokio::io::AsyncRead for ProxyStream {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        match self.get_mut() {
            ProxyStream::Tcp(s) => std::pin::Pin::new(s).poll_read(cx, buf),
            ProxyStream::Tls(s) => std::pin::Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl tokio::io::AsyncWrite for ProxyStream {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        match self.get_mut() {
            ProxyStream::Tcp(s) => std::pin::Pin::new(s).poll_write(cx, buf),
            ProxyStream::Tls(s) => std::pin::Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        match self.get_mut() {
            ProxyStream::Tcp(s) => std::pin::Pin::new(s).poll_flush(cx),
            ProxyStream::Tls(s) => std::pin::Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        match self.get_mut() {
            ProxyStream::Tcp(s) => std::pin::Pin::new(s).poll_shutdown(cx),
            ProxyStream::Tls(s) => std::pin::Pin::new(s).poll_shutdown(cx),
        }
    }
}

/// Dial a fresh pooled HTTP/1.1 connection (direct or via HTTP CONNECT proxy, with optional TLS).
async fn dial_raw_conn(
    scheme: &str,
    host: &str,
    port: u16,
    proxy_url: Option<&str>,
    generation: u64,
) -> Result<PooledRawConn, ProxyError> {
    let stream = if let Some(proxy) = proxy_url {
        connect_via_proxy(proxy, host, port).await?
    } else {
        let tcp = tokio::net::TcpStream::connect((host, port))
            .await
            .map_err(|e| ProxyError::ForwardFailed(format!("TCP connect failed: {e}")))?;
        configure_tcp_keepalive(&tcp);
        ProxyStream::Tcp(tcp)
    };

    if scheme == "https" {
        let tls_connector = global_tls_connector();
        let server_name = rustls::pki_types::ServerName::try_from(host.to_string())
            .map_err(|e| ProxyError::ForwardFailed(format!("Invalid server name: {e}")))?;
        let tls_stream = tls_connector
            .connect(server_name, stream)
            .await
            .map_err(|e| ProxyError::ForwardFailed(format!("TLS handshake failed: {e}")))?;
        handshake_pooled_conn(tls_stream, generation).await
    } else {
        handshake_pooled_conn(stream, generation).await
    }
}

async fn handshake_pooled_conn<S>(stream: S, generation: u64) -> Result<PooledRawConn, ProxyError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let write_slot: WriteSlot = Arc::new(Mutex::new(None));
    let bytes_written = Arc::new(AtomicU64::new(0));
    let filtered =
        ReusableWriteFilter::new(stream, Arc::clone(&write_slot), Arc::clone(&bytes_written));
    let io = hyper_util::rt::TokioIo::new(filtered);

    let (sender, conn) = hyper::client::conn::http1::Builder::new()
        .preserve_header_case(true)
        .handshake::<_, http_body_util::Full<Bytes>>(io)
        .await
        .map_err(|e| ProxyError::ForwardFailed(format!("Handshake failed: {e}")))?;

    let closed = Arc::new(AtomicBool::new(false));
    let closed_driver = Arc::clone(&closed);
    tokio::spawn(async move {
        if let Err(e) = conn.await {
            log::debug!("[HyperClient] raw conn driver error: {e}");
        }
        closed_driver.store(true, Ordering::Release);
    });

    Ok(PooledRawConn {
        sender,
        write_slot,
        bytes_written,
        closed,
        idle_since: Instant::now(),
        generation,
    })
}

async fn execute_on_pooled_conn(
    conn: &mut PooledRawConn,
    method: &http::Method,
    raw_headers: Bytes,
    body: Bytes,
) -> Result<hyper::Response<hyper::body::Incoming>, ProxyError> {
    conn.bytes_written.store(0, Ordering::Release);

    conn.sender
        .ready()
        .await
        .map_err(|e| ProxyError::ForwardFailed(format!("Connection not ready: {e}")))?;

    {
        let mut slot = conn
            .write_slot
            .lock()
            .map_err(|_| ProxyError::ForwardFailed("Write slot lock poisoned".into()))?;
        *slot = Some(QueuedRawWrite {
            headers: raw_headers,
            headers_pos: 0,
            body,
            body_pos: 0,
        });
    }

    let dummy_req = http::Request::builder()
        .method(method.clone())
        .uri("/")
        .body(http_body_util::Full::new(Bytes::new()))
        .map_err(|e| ProxyError::ForwardFailed(format!("Build dummy request: {e}")))?;

    conn.sender
        .send_request(dummy_req)
        .await
        .map_err(|e| ProxyError::ForwardFailed(format!("Response parse failed: {e}")))
}

fn finalize_pooled_response(
    pool_key: PoolKey,
    conn: PooledRawConn,
    response: hyper::Response<hyper::body::Incoming>,
    req_wants_close: bool,
) -> ProxyResponse {
    // Check whether the queued request was completely drained before clearing.
    // If the upstream replied early (e.g. 401/413/429) while request bytes were
    // still queued, the HTTP/1.1 connection framing may be desynchronized and
    // must not be returned to the idle pool.
    let request_fully_drained = conn
        .write_slot
        .lock()
        .map(|mut slot| {
            let drained = slot.is_none();
            *slot = None;
            drained
        })
        .unwrap_or(false);

    let can_pool = request_fully_drained
        && !req_wants_close
        && !has_connection_close(response.headers())
        && !conn.closed.load(Ordering::Acquire)
        && !conn.sender.is_closed();

    let return_guard = if can_pool {
        Some(PoolReturnGuard {
            key: pool_key,
            conn: Some(conn),
        })
    } else {
        None
    };

    ProxyResponse::HyperPooled {
        response,
        return_guard,
    }
}

/// Send request via pooled raw TCP/TLS with exact original header casing.
///
/// When `proxy_url` is provided, establishes an HTTP CONNECT tunnel through
/// the proxy first, then performs TLS + raw write through the tunnel and reuses
/// the tunneled connection across turns.
async fn send_raw_request(
    uri: &http::Uri,
    method: &http::Method,
    headers: &http::HeaderMap,
    original_cases: &OriginalHeaderCases,
    body: Bytes,
    proxy_url: Option<&str>,
) -> Result<ProxyResponse, ProxyError> {
    let scheme = uri.scheme_str().unwrap_or("https");
    let host = uri
        .host()
        .ok_or_else(|| ProxyError::ForwardFailed("URI has no host".into()))?;
    let port = uri
        .port_u16()
        .unwrap_or(if scheme == "https" { 443 } else { 80 });
    let path_and_query = uri.path_and_query().map(|pq| pq.as_str()).unwrap_or("/");

    // Build header block only (zero body copy)
    let raw_headers =
        build_raw_headers(method, path_and_query, headers, original_cases, body.len());

    let normalized_proxy = normalize_proxy_url(proxy_url);
    let pool_key = PoolKey {
        scheme: scheme.to_string(),
        host: host.to_string(),
        port,
        proxy_url: normalized_proxy.clone(),
    };
    let current_gen = POOL_GENERATION.load(Ordering::Acquire);
    let req_wants_close = has_connection_close(headers);

    // 1. Try reusing an idle pooled connection first; retry once on a fresh connection if stale.
    let maybe_pooled = global_raw_pool()
        .lock()
        .ok()
        .and_then(|mut pool| pool.checkout(&pool_key, current_gen));

    let (conn, response) = if let Some(mut pooled) = maybe_pooled {
        match execute_on_pooled_conn(&mut pooled, method, raw_headers.clone(), body.clone()).await {
            Ok(resp) => (pooled, resp),
            Err(e) if pooled.bytes_written.load(Ordering::Acquire) == 0 => {
                log::debug!(
                    "[HyperClient] Pooled connection stale before write ({e}); retrying once on fresh socket"
                );
                drop(pooled);
                let mut fresh =
                    dial_raw_conn(scheme, host, port, normalized_proxy.as_deref(), current_gen)
                        .await?;
                let resp = execute_on_pooled_conn(&mut fresh, method, raw_headers, body).await?;
                (fresh, resp)
            }
            Err(e) => {
                drop(pooled);
                return Err(e);
            }
        }
    } else {
        let mut fresh =
            dial_raw_conn(scheme, host, port, normalized_proxy.as_deref(), current_gen).await?;
        let resp = execute_on_pooled_conn(&mut fresh, method, raw_headers, body).await?;
        (fresh, resp)
    };

    Ok(finalize_pooled_response(
        pool_key,
        conn,
        response,
        req_wants_close,
    ))
}

/// Establish a connection through an HTTP CONNECT proxy tunnel.
///
/// 1. Connect TCP to the proxy server (TLS-wrapped when `https://` proxy)
/// 2. Send `CONNECT host:port HTTP/1.1` with optional `Proxy-Authorization`
/// 3. Read the proxy's 200 response (407 → `AuthError`)
/// 4. Return the tunneled stream (ready for target TLS handshake + raw write)
async fn connect_via_proxy(
    proxy_url: &str,
    target_host: &str,
    target_port: u16,
) -> Result<ProxyStream, ProxyError> {
    use base64::Engine;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let parsed = url::Url::parse(proxy_url)
        .map_err(|e| ProxyError::ForwardFailed(format!("Invalid proxy URL: {e}")))?;

    let proxy_host = parsed
        .host_str()
        .ok_or_else(|| ProxyError::ForwardFailed("Proxy URL has no host".into()))?;
    let proxy_port = parsed
        .port()
        .unwrap_or(if parsed.scheme() == "https" { 443 } else { 80 });

    // Build Proxy-Authorization header if credentials are present
    let proxy_auth = if !parsed.username().is_empty() {
        let password = parsed.password().unwrap_or("");
        let credentials = format!("{}:{}", parsed.username(), password);
        let encoded = base64::engine::general_purpose::STANDARD.encode(credentials);
        Some(format!("Proxy-Authorization: Basic {encoded}\r\n"))
    } else {
        None
    };

    // Connect to the proxy
    let tcp = tokio::net::TcpStream::connect((proxy_host, proxy_port))
        .await
        .map_err(|e| ProxyError::ForwardFailed(format!("Proxy TCP connect failed: {e}")))?;
    configure_tcp_keepalive(&tcp);

    // Wrap with TLS if the proxy URL uses https://
    let mut stream: ProxyStream = if parsed.scheme() == "https" {
        let tls_connector = global_tls_connector();
        let server_name = rustls::pki_types::ServerName::try_from(proxy_host.to_string())
            .map_err(|e| ProxyError::ForwardFailed(format!("Invalid proxy server name: {e}")))?;
        let tls_stream = tls_connector
            .connect(server_name, tcp)
            .await
            .map_err(|e| ProxyError::ForwardFailed(format!("Proxy TLS handshake failed: {e}")))?;
        ProxyStream::Tls(Box::new(tls_stream))
    } else {
        ProxyStream::Tcp(tcp)
    };

    // Send CONNECT request
    let mut connect_req = format!(
        "CONNECT {target_host}:{target_port} HTTP/1.1\r\n\
         Host: {target_host}:{target_port}\r\n"
    );
    if let Some(auth) = &proxy_auth {
        connect_req.push_str(auth);
    }
    connect_req.push_str("\r\n");

    stream
        .write_all(connect_req.as_bytes())
        .await
        .map_err(|e| ProxyError::ForwardFailed(format!("CONNECT write failed: {e}")))?;
    stream
        .flush()
        .await
        .map_err(|e| ProxyError::ForwardFailed(format!("CONNECT flush failed: {e}")))?;

    // Read the proxy's response status line
    let mut reader = BufReader::new(&mut stream);
    let mut status_line = String::new();
    reader
        .read_line(&mut status_line)
        .await
        .map_err(|e| ProxyError::ForwardFailed(format!("CONNECT read failed: {e}")))?;

    // Expect "HTTP/1.1 200 ..." or "HTTP/1.0 200 ..."
    if !status_line.contains(" 200 ") {
        if status_line.contains(" 407 ") {
            return Err(ProxyError::AuthError(format!(
                "Proxy authentication required (407): {}",
                status_line.trim()
            )));
        }
        return Err(ProxyError::ForwardFailed(format!(
            "Proxy CONNECT rejected: {}",
            status_line.trim()
        )));
    }

    // Drain remaining response headers (until empty line)
    loop {
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .await
            .map_err(|e| ProxyError::ForwardFailed(format!("CONNECT header read: {e}")))?;
        if line.trim().is_empty() {
            break;
        }
    }
    // BufReader might have buffered data; drop it to get raw stream back.
    // Since CONNECT response is headers-only (no body), and we read until \r\n\r\n,
    // the BufReader buffer should be empty at this point.
    drop(reader);

    log::debug!(
        "[HyperClient] CONNECT tunnel established via {proxy_host}:{proxy_port} -> {target_host}:{target_port}"
    );

    Ok(stream)
}

/// Lazily-initialized TLS connector for raw connections.
///
/// Loads both webpki roots AND native system certificates so that
/// proxy MITM CAs (e.g. Clash, mitmproxy) installed in the system
/// keychain are trusted through the CONNECT tunnel.
fn global_tls_connector() -> &'static tokio_rustls::TlsConnector {
    static CONNECTOR: OnceLock<tokio_rustls::TlsConnector> = OnceLock::new();
    CONNECTOR.get_or_init(|| {
        let mut root_store = rustls::RootCertStore::empty();
        // Baseline: Mozilla/webpki roots
        root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        // Native system certs (includes user-installed proxy CAs)
        let native = rustls_native_certs::load_native_certs();
        let (added, _errors) = root_store.add_parsable_certificates(native.certs);
        log::debug!("[HyperClient] TLS root store: webpki + {added} native certs");
        let config = rustls::ClientConfig::builder()
            .with_root_certificates(root_store)
            .with_no_client_auth();
        tokio_rustls::TlsConnector::from(std::sync::Arc::new(config))
    })
}

/// Build raw HTTP/1.1 request headers with original header casing and wire order
/// without allocating space for or copying the request body.
fn build_raw_headers(
    method: &http::Method,
    path_and_query: &str,
    headers: &http::HeaderMap,
    original_cases: &OriginalHeaderCases,
    body_len: usize,
) -> Bytes {
    let mut raw = Vec::with_capacity(2048);

    // Request line
    raw.extend_from_slice(method.as_str().as_bytes());
    raw.extend_from_slice(b" ");
    raw.extend_from_slice(path_and_query.as_bytes());
    raw.extend_from_slice(b" HTTP/1.1\r\n");

    let mut emitted: std::collections::HashSet<String> =
        std::collections::HashSet::with_capacity(original_cases.cases.len());
    let mut value_cursor: std::collections::HashMap<String, usize> =
        std::collections::HashMap::with_capacity(original_cases.cases.len());

    for (lower_name, orig_name_bytes) in &original_cases.cases {
        if let Ok(header_name) = http::header::HeaderName::from_bytes(lower_name.as_bytes()) {
            let all_values: Vec<_> = headers.get_all(&header_name).iter().collect();
            let cursor = value_cursor.entry(lower_name.clone()).or_insert(0);
            if let Some(value) = all_values.get(*cursor) {
                raw.extend_from_slice(orig_name_bytes);
                raw.extend_from_slice(b": ");
                raw.extend_from_slice(value.as_bytes());
                raw.extend_from_slice(b"\r\n");
                *cursor += 1;
                emitted.insert(lower_name.clone());
            }
        }
    }

    // Append proxy-added headers (not present in the original request).
    for name in headers.keys() {
        let lower = name.as_str().to_ascii_lowercase();
        if !emitted.contains(&lower) {
            for value in headers.get_all(name) {
                raw.extend_from_slice(name.as_str().as_bytes());
                raw.extend_from_slice(b": ");
                raw.extend_from_slice(value.as_bytes());
                raw.extend_from_slice(b"\r\n");
            }
            emitted.insert(lower);
        }
    }

    // Add Content-Length if not already present
    if !headers.contains_key(http::header::CONTENT_LENGTH) {
        raw.extend_from_slice(b"Content-Length: ");
        raw.extend_from_slice(body_len.to_string().as_bytes());
        raw.extend_from_slice(b"\r\n");
    }

    // End of headers
    raw.extend_from_slice(b"\r\n");

    Bytes::from(raw)
}

/// A reusable stream wrapper attached to a persistent HTTP/1.1 `SendRequest`.
///
/// Before each request, callers place `(raw_headers, body)` into `slot`. When
/// hyper writes its dummy request, `ReusableWriteFilter` drains the queued raw
/// headers and zero-copy `Bytes` body directly to the underlying stream while
/// discarding hyper's dummy bytes. Reads pass through transparently.
struct ReusableWriteFilter<S> {
    inner: S,
    slot: WriteSlot,
    bytes_written: Arc<AtomicU64>,
}

impl<S> ReusableWriteFilter<S> {
    fn new(inner: S, slot: WriteSlot, bytes_written: Arc<AtomicU64>) -> Self {
        Self {
            inner,
            slot,
            bytes_written,
        }
    }

    fn poll_drain_queued(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>>
    where
        S: tokio::io::AsyncWrite + Unpin,
    {
        let this = self.as_mut().get_mut();
        let mut guard = this
            .slot
            .lock()
            .map_err(|_| std::io::Error::other("write slot lock poisoned"))?;
        if let Some(ref mut queued) = *guard {
            while queued.headers_pos < queued.headers.len() {
                match std::pin::Pin::new(&mut this.inner)
                    .poll_write(cx, &queued.headers[queued.headers_pos..])
                {
                    std::task::Poll::Pending => return std::task::Poll::Pending,
                    std::task::Poll::Ready(Ok(0)) => {
                        return std::task::Poll::Ready(Err(std::io::Error::new(
                            std::io::ErrorKind::WriteZero,
                            "failed to write raw headers",
                        )));
                    }
                    std::task::Poll::Ready(Ok(n)) => {
                        queued.headers_pos += n;
                        this.bytes_written.fetch_add(n as u64, Ordering::Release);
                    }
                    std::task::Poll::Ready(Err(e)) => return std::task::Poll::Ready(Err(e)),
                }
            }
            while queued.body_pos < queued.body.len() {
                match std::pin::Pin::new(&mut this.inner)
                    .poll_write(cx, &queued.body[queued.body_pos..])
                {
                    std::task::Poll::Pending => return std::task::Poll::Pending,
                    std::task::Poll::Ready(Ok(0)) => {
                        return std::task::Poll::Ready(Err(std::io::Error::new(
                            std::io::ErrorKind::WriteZero,
                            "failed to write raw body",
                        )));
                    }
                    std::task::Poll::Ready(Ok(n)) => {
                        queued.body_pos += n;
                        this.bytes_written.fetch_add(n as u64, Ordering::Release);
                    }
                    std::task::Poll::Ready(Err(e)) => return std::task::Poll::Ready(Err(e)),
                }
            }
            *guard = None;
        }
        std::task::Poll::Ready(Ok(()))
    }
}

impl<S: tokio::io::AsyncRead + Unpin> tokio::io::AsyncRead for ReusableWriteFilter<S> {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let inner = std::pin::Pin::new(&mut self.get_mut().inner);
        inner.poll_read(cx, buf)
    }
}

impl<S: tokio::io::AsyncWrite + Unpin> tokio::io::AsyncWrite for ReusableWriteFilter<S> {
    fn poll_write(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        match self.as_mut().poll_drain_queued(cx) {
            std::task::Poll::Pending => std::task::Poll::Pending,
            std::task::Poll::Ready(Err(e)) => std::task::Poll::Ready(Err(e)),
            std::task::Poll::Ready(Ok(())) => {
                // Discard hyper's dummy request bytes — pretend they succeeded
                std::task::Poll::Ready(Ok(buf.len()))
            }
        }
    }

    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        match self.as_mut().poll_drain_queued(cx) {
            std::task::Poll::Pending => return std::task::Poll::Pending,
            std::task::Poll::Ready(Err(e)) => return std::task::Poll::Ready(Err(e)),
            std::task::Poll::Ready(Ok(())) => {}
        }
        let inner = std::pin::Pin::new(&mut self.get_mut().inner);
        inner.poll_flush(cx)
    }

    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let inner = std::pin::Pin::new(&mut self.get_mut().inner);
        inner.poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buffered_with_content_type(content_type: Option<&str>) -> ProxyResponse {
        let mut headers = http::HeaderMap::new();
        if let Some(content_type) = content_type {
            headers.insert(
                http::header::CONTENT_TYPE,
                http::HeaderValue::from_str(content_type).unwrap(),
            );
        }
        ProxyResponse::buffered(http::StatusCode::OK, headers, Bytes::new())
    }

    #[test]
    fn json_content_type_detection_accepts_json_suffixes() {
        assert!(buffered_with_content_type(Some("application/json; charset=utf-8")).is_json());
        assert!(buffered_with_content_type(Some("application/problem+json")).is_json());
        assert!(!buffered_with_content_type(Some("text/event-stream")).is_json());
        assert!(!buffered_with_content_type(None).is_json());
    }

    #[tokio::test]
    async fn bytes_with_limit_rejects_oversized_buffered_response() {
        let oversized = Bytes::from(vec![0u8; MAX_RESPONSE_BODY_BYTES + 1]);
        let response =
            ProxyResponse::buffered(http::StatusCode::OK, http::HeaderMap::new(), oversized);

        let result = response.bytes_with_limit(MAX_RESPONSE_BODY_BYTES).await;
        assert!(matches!(result, Err(ProxyError::ResponseBodyTooLarge(_))));
    }

    #[tokio::test]
    async fn bytes_with_limit_rejects_oversized_streamed_response() {
        let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(2);
        let stream = futures::stream::unfold(rx, |mut rx| async move {
            rx.recv().await.map(|item| (item, rx))
        });
        let response =
            ProxyResponse::streamed(http::StatusCode::OK, http::HeaderMap::new(), stream);

        tokio::spawn(async move {
            let _ = tx.send(Ok(Bytes::from(vec![0u8; 64 * 1024]))).await;
            let _ = tx
                .send(Ok(Bytes::from(vec![0u8; MAX_RESPONSE_BODY_BYTES])))
                .await;
        });

        let result = response.bytes_with_limit(MAX_RESPONSE_BODY_BYTES).await;
        assert!(matches!(result, Err(ProxyError::ResponseBodyTooLarge(_))));
    }

    /// 启动一个最小 HTTP/1.1 服务器：响应 `Content-Length: body_len` 的全零 body，
    /// 分块写出并统计实际写成功的字节数（客户端断开后写入失败即停）。
    async fn spawn_fixed_body_server(
        body_len: usize,
    ) -> (u16, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let written = Arc::new(AtomicUsize::new(0));
        let written_report = written.clone();

        tokio::spawn(async move {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            // 读完请求头（内容不重要）
            let mut buf = [0u8; 4096];
            let mut filled = 0;
            loop {
                if buf[..filled].windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
                let Ok(n) = socket.read(&mut buf[filled..]).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                filled += n;
            }
            let header = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/octet-stream\r\ncontent-length: {body_len}\r\nconnection: close\r\n\r\n"
            );
            if socket.write_all(header.as_bytes()).await.is_err() {
                return;
            }
            let chunk = [0u8; 16 * 1024];
            let mut remaining = body_len;
            while remaining > 0 {
                let n = remaining.min(chunk.len());
                if socket.write_all(&chunk[..n]).await.is_err() {
                    break;
                }
                written.fetch_add(n, Ordering::SeqCst);
                remaining -= n;
            }
        });

        (port, written_report)
    }

    /// 客户端断开到服务器写入失败之间有时延（loopback 缓冲区会再吞一部分），
    /// 稍等再读计数。只要客户端真的中途截停，服务器绝不可能写出大半个 body。
    async fn assert_server_aborted_early(
        written: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        body_len: usize,
    ) {
        use std::sync::atomic::Ordering;
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let written = written.load(Ordering::SeqCst);
        assert!(
            written < body_len / 2,
            "客户端应在预算耗尽后立即断开，服务器不应写出大部分 body（实际已写 {written}/{body_len} 字节）"
        );
    }

    #[tokio::test]
    async fn bytes_with_limit_aborts_hyper_response_before_full_body_arrives() {
        const BODY_LEN: usize = 16 * 1024 * 1024;
        const LIMIT: usize = 64 * 1024;
        let (port, written) = spawn_fixed_body_server(BODY_LEN).await;

        // 构造真实的 hyper::Response<Incoming>：手工建立 http1 客户端连接
        let stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let io = hyper_util::rt::TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io).await.unwrap();
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let request = http::Request::builder()
            .uri(format!("http://127.0.0.1:{port}/"))
            .body(http_body_util::Empty::<Bytes>::new())
            .unwrap();
        let response = sender.send_request(request).await.unwrap();
        assert_eq!(response.status(), http::StatusCode::OK);

        let result = ProxyResponse::Hyper(response).bytes_with_limit(LIMIT).await;
        assert!(matches!(result, Err(ProxyError::ResponseBodyTooLarge(_))));

        // 关键断言：若退回"先 collect 收满再比较"，服务器会把 16 MiB 全部写完
        assert_server_aborted_early(written, BODY_LEN).await;
    }

    #[tokio::test]
    async fn bytes_with_limit_aborts_reqwest_response_before_full_body_arrives() {
        const BODY_LEN: usize = 16 * 1024 * 1024;
        const LIMIT: usize = 64 * 1024;
        let (port, written) = spawn_fixed_body_server(BODY_LEN).await;

        let response = reqwest::Client::new()
            .get(format!("http://127.0.0.1:{port}/"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);

        let result = ProxyResponse::Reqwest(response)
            .bytes_with_limit(LIMIT)
            .await;
        assert!(matches!(result, Err(ProxyError::ResponseBodyTooLarge(_))));

        assert_server_aborted_early(written, BODY_LEN).await;
    }

    #[test]
    fn build_raw_headers_preserves_wire_order_and_casing_without_body_alloc() {
        let mut headers = http::HeaderMap::new();
        headers.insert("host", http::HeaderValue::from_static("api.anthropic.com"));
        headers.insert("x-api-key", http::HeaderValue::from_static("sk-ant-123"));
        headers.insert(
            "anthropic-version",
            http::HeaderValue::from_static("2023-06-01"),
        );
        headers.insert("x-proxy-added", http::HeaderValue::from_static("yes"));

        let cases = OriginalHeaderCases {
            cases: vec![
                ("x-api-key".into(), b"X-Api-Key".to_vec()),
                ("host".into(), b"Host".to_vec()),
                ("anthropic-version".into(), b"Anthropic-Version".to_vec()),
            ],
        };

        let body_len = 256 * 1024;
        let raw_headers = build_raw_headers(
            &http::Method::POST,
            "/v1/messages",
            &headers,
            &cases,
            body_len,
        );
        let text = std::str::from_utf8(&raw_headers).unwrap();
        assert!(text.starts_with("POST /v1/messages HTTP/1.1\r\n"));
        assert!(text.ends_with("\r\n\r\n"));
        // Original wire order preserved
        let idx_key = text.find("X-Api-Key: sk-ant-123\r\n").unwrap();
        let idx_host = text.find("Host: api.anthropic.com\r\n").unwrap();
        let idx_ver = text.find("Anthropic-Version: 2023-06-01\r\n").unwrap();
        let idx_added = text.find("x-proxy-added: yes\r\n").unwrap();
        assert!(idx_key < idx_host && idx_host < idx_ver && idx_ver < idx_added);
        assert!(text.contains(&format!("Content-Length: {body_len}\r\n")));
        // Did not allocate space for the 256 KiB body
        assert!(raw_headers.len() < 1024);
    }

    async fn lock_raw_pool_for_test() -> tokio::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
        tokio::time::timeout(
            Duration::from_secs(30),
            LOCK.get_or_init(|| tokio::sync::Mutex::new(())).lock(),
        )
        .await
        .expect("timed out waiting for raw pool test lock")
    }

    #[tokio::test]
    async fn pooled_raw_client_reuses_single_tcp_connection_and_preserves_headers() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

        let _pool_guard = lock_raw_pool_for_test().await;
        clear_raw_connection_pool();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepts = Arc::new(AtomicUsize::new(0));
        let seen_headers: Arc<Mutex<Vec<Vec<String>>>> = Arc::new(Mutex::new(Vec::new()));
        let accepts_srv = Arc::clone(&accepts);
        let seen_srv = Arc::clone(&seen_headers);

        let srv = tokio::spawn(async move {
            loop {
                let Ok((socket, _)) = listener.accept().await else {
                    break;
                };
                accepts_srv.fetch_add(1, Ordering::SeqCst);
                let seen_srv = Arc::clone(&seen_srv);
                tokio::spawn(async move {
                    let mut reader = BufReader::new(socket);
                    loop {
                        let mut req_line = String::new();
                        match reader.read_line(&mut req_line).await {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {}
                        }
                        let mut hdrs = Vec::new();
                        let mut content_len = 0usize;
                        loop {
                            let mut line = String::new();
                            match reader.read_line(&mut line).await {
                                Ok(0) | Err(_) => return,
                                Ok(_) => {}
                            }
                            let trimmed = line.trim_end_matches(['\r', '\n']);
                            if trimmed.is_empty() {
                                break;
                            }
                            if let Some((k, v)) = trimmed.split_once(':') {
                                if k.eq_ignore_ascii_case("content-length") {
                                    content_len = v.trim().parse().unwrap_or(0);
                                }
                            }
                            hdrs.push(trimmed.to_string());
                        }
                        if content_len > 0 {
                            let mut body = vec![0u8; content_len];
                            if reader.read_exact(&mut body).await.is_err() {
                                break;
                            }
                        }
                        seen_srv.lock().unwrap().push(hdrs);
                        let resp = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\nok";
                        if reader.get_mut().write_all(resp).await.is_err() {
                            break;
                        }
                        let _ = reader.get_mut().flush().await;
                    }
                });
            }
        });

        let uri: http::Uri = format!("http://127.0.0.1:{port}/v1/messages")
            .parse()
            .unwrap();
        let cases = OriginalHeaderCases {
            cases: vec![
                ("x-api-key".into(), b"X-Api-Key".to_vec()),
                ("host".into(), b"Host".to_vec()),
                ("anthropic-beta".into(), b"Anthropic-Beta".to_vec()),
            ],
        };

        for i in 0..5 {
            let mut headers = http::HeaderMap::new();
            headers.insert(
                "host",
                http::HeaderValue::from_str(&format!("127.0.0.1:{port}")).unwrap(),
            );
            headers.insert("x-api-key", http::HeaderValue::from_static("sk-test"));
            headers.insert(
                "anthropic-beta",
                http::HeaderValue::from_static("test-beta"),
            );
            let mut ext = http::Extensions::new();
            ext.insert(cases.clone());

            let resp = tokio::time::timeout(
                Duration::from_secs(10),
                send_request(
                    uri.clone(),
                    "test",
                    http::Method::POST,
                    headers,
                    ext,
                    Bytes::from(format!("{{\"turn\":{i}}}")),
                    Duration::from_secs(5),
                    None,
                ),
            )
            .await
            .unwrap_or_else(|_| panic!("reuse test request {i} timed out"))
            .unwrap();
            assert_eq!(resp.status(), http::StatusCode::OK);
            let body = tokio::time::timeout(Duration::from_secs(10), resp.bytes_with_limit(1024))
                .await
                .unwrap_or_else(|_| panic!("reuse test body {i} timed out"))
                .unwrap();
            assert_eq!(&body[..], b"ok");
        }

        srv.abort();
        assert_eq!(
            accepts.load(Ordering::SeqCst),
            1,
            "expected 1 TCP connection reused across 5 requests"
        );
        let recorded = seen_headers.lock().unwrap();
        assert_eq!(recorded.len(), 5);
        for hdrs in recorded.iter() {
            assert_eq!(hdrs[0], "X-Api-Key: sk-test");
            assert_eq!(hdrs[1], format!("Host: 127.0.0.1:{port}"));
            assert_eq!(hdrs[2], "Anthropic-Beta: test-beta");
        }
    }

    #[tokio::test]
    async fn pooled_raw_client_retries_once_on_stale_connection() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let _pool_guard = lock_raw_pool_for_test().await;
        clear_raw_connection_pool();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepts = Arc::new(AtomicUsize::new(0));
        let accepts_srv = Arc::clone(&accepts);

        let srv = tokio::spawn(async move {
            for conn_idx in 0..2 {
                let Ok((socket, _)) = listener.accept().await else {
                    break;
                };
                accepts_srv.fetch_add(1, Ordering::SeqCst);
                let mut reader = BufReader::new(socket);
                let mut line = String::new();
                while reader.read_line(&mut line).await.unwrap_or(0) > 0 {
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
                    line.clear();
                }
                let body = if conn_idx == 0 { "first" } else { "second" };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = reader.get_mut().write_all(resp.as_bytes()).await;
                let _ = reader.get_mut().flush().await;
                // Deliberately close socket after first response so pooled entry becomes stale
                drop(reader);
            }
        });

        let uri: http::Uri = format!("http://127.0.0.1:{port}/test").parse().unwrap();
        let cases = OriginalHeaderCases {
            cases: vec![("host".into(), b"Host".to_vec())],
        };

        for expected in ["first", "second"] {
            let mut headers = http::HeaderMap::new();
            headers.insert(
                "host",
                http::HeaderValue::from_str(&format!("127.0.0.1:{port}")).unwrap(),
            );
            let mut ext = http::Extensions::new();
            ext.insert(cases.clone());
            let resp = tokio::time::timeout(
                Duration::from_secs(10),
                send_request(
                    uri.clone(),
                    "stale-test",
                    http::Method::GET,
                    headers,
                    ext,
                    Bytes::new(),
                    Duration::from_secs(5),
                    None,
                ),
            )
            .await
            .unwrap_or_else(|_| panic!("stale-retry request ({expected}) timed out"))
            .unwrap();
            let body = tokio::time::timeout(Duration::from_secs(10), resp.bytes_with_limit(1024))
                .await
                .unwrap_or_else(|_| panic!("stale-retry body ({expected}) timed out"))
                .unwrap();
            assert_eq!(&body[..], expected.as_bytes());
            // Give server time to close first socket
            tokio::time::sleep(Duration::from_millis(30)).await;
        }

        srv.abort();
        assert_eq!(accepts.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn pooled_raw_client_reuses_http_connect_tunnel() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let _pool_guard = lock_raw_pool_for_test().await;
        clear_raw_connection_pool();
        // 1. Upstream target HTTP/1.1 keep-alive server
        let target_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_port = target_listener.local_addr().unwrap().port();
        let target_srv = tokio::spawn(async move {
            loop {
                let Ok((socket, _)) = target_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut reader = BufReader::new(socket);
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                            break;
                        }
                        loop {
                            line.clear();
                            if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                                return;
                            }
                            if line == "\r\n" || line == "\n" {
                                break;
                            }
                        }
                        let resp = b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: keep-alive\r\n\r\ntun";
                        if reader.get_mut().write_all(resp).await.is_err() {
                            break;
                        }
                        let _ = reader.get_mut().flush().await;
                    }
                });
            }
        });

        // 2. Local HTTP CONNECT proxy counting tunnel setups
        let proxy_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_port = proxy_listener.local_addr().unwrap().port();
        let connect_count = Arc::new(AtomicUsize::new(0));
        let connect_srv = Arc::clone(&connect_count);
        let proxy_srv = tokio::spawn(async move {
            loop {
                let Ok((mut client_sock, _)) = proxy_listener.accept().await else {
                    break;
                };
                let connect_srv = Arc::clone(&connect_srv);
                tokio::spawn(async move {
                    let mut reader = BufReader::new(&mut client_sock);
                    let mut req_line = String::new();
                    if reader.read_line(&mut req_line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let mut line = String::new();
                    while reader.read_line(&mut line).await.unwrap_or(0) > 0 {
                        if line == "\r\n" || line == "\n" {
                            break;
                        }
                        line.clear();
                    }
                    drop(reader);
                    if !req_line.starts_with("CONNECT ") {
                        return;
                    }
                    connect_srv.fetch_add(1, Ordering::SeqCst);
                    let Ok(mut upstream) =
                        tokio::net::TcpStream::connect(("127.0.0.1", target_port)).await
                    else {
                        return;
                    };
                    if client_sock
                        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                        .await
                        .is_err()
                    {
                        return;
                    }
                    let _ = tokio::io::copy_bidirectional(&mut client_sock, &mut upstream).await;
                });
            }
        });

        let uri: http::Uri = format!("http://127.0.0.1:{target_port}/v1/messages")
            .parse()
            .unwrap();
        let proxy_url = format!("http://127.0.0.1:{proxy_port}");
        let cases = OriginalHeaderCases {
            cases: vec![("host".into(), b"Host".to_vec())],
        };

        for _ in 0..3 {
            let mut headers = http::HeaderMap::new();
            headers.insert(
                "host",
                http::HeaderValue::from_str(&format!("127.0.0.1:{target_port}")).unwrap(),
            );
            let mut ext = http::Extensions::new();
            ext.insert(cases.clone());
            let resp = tokio::time::timeout(
                Duration::from_secs(10),
                send_request(
                    uri.clone(),
                    "connect-test",
                    http::Method::GET,
                    headers,
                    ext,
                    Bytes::new(),
                    Duration::from_secs(5),
                    Some(&proxy_url),
                ),
            )
            .await
            .expect("CONNECT tunnel request timed out")
            .unwrap();
            let body = tokio::time::timeout(Duration::from_secs(10), resp.bytes_with_limit(1024))
                .await
                .expect("CONNECT tunnel body timed out")
                .unwrap();
            assert_eq!(&body[..], b"tun");
        }

        proxy_srv.abort();
        target_srv.abort();
        assert_eq!(
            connect_count.load(Ordering::SeqCst),
            1,
            "expected 1 CONNECT tunnel reused across 3 requests"
        );
    }

    #[tokio::test]
    async fn pooled_raw_client_does_not_retry_post_after_bytes_written() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

        let _pool_guard = lock_raw_pool_for_test().await;
        clear_raw_connection_pool();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let post_count = Arc::new(AtomicUsize::new(0));
        let post_count_srv = Arc::clone(&post_count);

        let srv = tokio::spawn(async move {
            loop {
                let Ok((socket, _)) = listener.accept().await else {
                    break;
                };
                let post_count_srv = Arc::clone(&post_count_srv);
                tokio::spawn(async move {
                    let mut reader = BufReader::new(socket);
                    loop {
                        let mut req_line = String::new();
                        if reader.read_line(&mut req_line).await.unwrap_or(0) == 0 {
                            break;
                        }
                        let mut content_len = 0usize;
                        loop {
                            let mut line = String::new();
                            if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                                return;
                            }
                            let trimmed = line.trim_end_matches(['\r', '\n']);
                            if trimmed.is_empty() {
                                break;
                            }
                            if let Some((k, v)) = trimmed.split_once(':') {
                                if k.eq_ignore_ascii_case("content-length") {
                                    content_len = v.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                        if content_len > 0 {
                            let mut body = vec![0u8; content_len];
                            if reader.read_exact(&mut body).await.is_err() {
                                break;
                            }
                        }

                        if req_line.starts_with("POST ") {
                            post_count_srv.fetch_add(1, Ordering::SeqCst);
                            // Simulate upstream failure after receiving the full POST body
                            let _ = reader
                                .get_mut()
                                .write_all(b"NOT_HTTP_RESPONSE\r\n\r\n")
                                .await;
                            let _ = reader.get_mut().flush().await;
                            break;
                        } else {
                            let resp =
                                b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\nok";
                            if reader.get_mut().write_all(resp).await.is_err() {
                                break;
                            }
                            let _ = reader.get_mut().flush().await;
                        }
                    }
                });
            }
        });

        let uri: http::Uri = format!("http://127.0.0.1:{port}/v1/messages")
            .parse()
            .unwrap();
        let cases = OriginalHeaderCases {
            cases: vec![("host".into(), b"Host".to_vec())],
        };
        let mut headers = http::HeaderMap::new();
        headers.insert(
            "host",
            http::HeaderValue::from_str(&format!("127.0.0.1:{port}")).unwrap(),
        );

        // 1. Seed a live keep-alive connection into the pool.
        let warm = tokio::time::timeout(
            Duration::from_secs(10),
            send_raw_request(
                &uri,
                &http::Method::GET,
                &headers,
                &cases,
                Bytes::new(),
                None,
            ),
        )
        .await
        .expect("warm GET send_raw_request timed out")
        .unwrap();
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(10), warm.bytes_with_limit(1024))
                .await
                .expect("warm GET body timed out")
                .unwrap(),
            Bytes::from_static(b"ok")
        );

        // 2. Send a non-idempotent POST on the pooled connection. Because bytes
        //    were written before the response parse failure, send_raw_request
        //    must NOT retry on a fresh socket.
        let post_result = tokio::time::timeout(
            Duration::from_secs(10),
            send_raw_request(
                &uri,
                &http::Method::POST,
                &headers,
                &cases,
                Bytes::from_static(b"{\"prompt\":\"once\"}"),
                None,
            ),
        )
        .await
        .expect("POST send_raw_request timed out");
        assert!(post_result.is_err());

        srv.abort();
        assert_eq!(
            post_count.load(Ordering::SeqCst),
            1,
            "POST must not be replayed after request bytes were written"
        );
    }

    #[tokio::test]
    async fn pooled_raw_client_drops_connection_when_write_slot_not_drained() {
        use std::pin::Pin;
        use std::task::{Context, Poll, Waker};

        struct EarlyResponsePendingBodyStream {
            expected_headers_len: usize,
            headers_written: usize,
            response: &'static [u8],
            read_pos: usize,
            read_waker: Option<Waker>,
        }

        impl tokio::io::AsyncRead for EarlyResponsePendingBodyStream {
            fn poll_read(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
                buf: &mut tokio::io::ReadBuf<'_>,
            ) -> Poll<std::io::Result<()>> {
                if self.headers_written < self.expected_headers_len {
                    self.read_waker = Some(cx.waker().clone());
                    return Poll::Pending;
                }
                if self.read_pos < self.response.len() {
                    let remaining = &self.response[self.read_pos..];
                    let to_copy = remaining.len().min(buf.remaining());
                    buf.put_slice(&remaining[..to_copy]);
                    self.read_pos += to_copy;
                    return Poll::Ready(Ok(()));
                }
                // Keep the mock connection open after delivering the 413 response so
                // only the undrained write_slot prevents returning it to the pool.
                Poll::Pending
            }
        }

        impl tokio::io::AsyncWrite for EarlyResponsePendingBodyStream {
            fn poll_write(
                mut self: Pin<&mut Self>,
                _cx: &mut Context<'_>,
                buf: &[u8],
            ) -> Poll<std::io::Result<usize>> {
                let remaining_headers = self
                    .expected_headers_len
                    .saturating_sub(self.headers_written);
                if remaining_headers > 0 {
                    let to_accept = buf.len().min(remaining_headers);
                    self.headers_written += to_accept;
                    if self.headers_written == self.expected_headers_len {
                        if let Some(waker) = self.read_waker.take() {
                            waker.wake();
                        }
                    }
                    return Poll::Ready(Ok(to_accept));
                }
                // Stall body writes so ReusableWriteFilter keeps write_slot undrained
                // when the early 413 response arrives.
                Poll::Pending
            }

            fn poll_flush(
                self: Pin<&mut Self>,
                _cx: &mut Context<'_>,
            ) -> Poll<std::io::Result<()>> {
                Poll::Ready(Ok(()))
            }

            fn poll_shutdown(
                self: Pin<&mut Self>,
                _cx: &mut Context<'_>,
            ) -> Poll<std::io::Result<()>> {
                Poll::Ready(Ok(()))
            }
        }

        let _pool_guard = lock_raw_pool_for_test().await;
        clear_raw_connection_pool();
        let current_gen = POOL_GENERATION.load(Ordering::Acquire);
        let pool_key = PoolKey {
            scheme: "http".to_string(),
            host: "mock.undrained.local".to_string(),
            port: 80,
            proxy_url: None,
        };

        let cases = OriginalHeaderCases {
            cases: vec![("host".into(), b"Host".to_vec())],
        };
        let mut headers = http::HeaderMap::new();
        headers.insert(
            "host",
            http::HeaderValue::from_static("mock.undrained.local"),
        );
        let body = Bytes::from_static(b"undrained-request-body");
        let raw_headers = build_raw_headers(
            &http::Method::POST,
            "/v1/messages",
            &headers,
            &cases,
            body.len(),
        );

        let stream = EarlyResponsePendingBodyStream {
            expected_headers_len: raw_headers.len(),
            headers_written: 0,
            response: b"HTTP/1.1 413 Payload Too Large\r\nContent-Length: 9\r\nConnection: keep-alive\r\n\r\ntoo large",
            read_pos: 0,
            read_waker: None,
        };

        let mut conn = tokio::time::timeout(
            Duration::from_secs(10),
            handshake_pooled_conn(stream, current_gen),
        )
        .await
        .expect("handshake_pooled_conn timed out")
        .unwrap();
        let write_slot = Arc::clone(&conn.write_slot);

        let raw_resp = tokio::time::timeout(
            Duration::from_secs(10),
            execute_on_pooled_conn(&mut conn, &http::Method::POST, raw_headers, body),
        )
        .await
        .expect("execute_on_pooled_conn (413 early response) timed out")
        .unwrap();

        assert!(
            write_slot.lock().unwrap().is_some(),
            "expected write_slot to remain undrained when early 413 response arrived"
        );

        let resp1 = finalize_pooled_response(pool_key.clone(), conn, raw_resp, false);
        assert!(
            write_slot.lock().unwrap().is_none(),
            "finalize_pooled_response must clear write_slot"
        );
        assert_eq!(resp1.status(), http::StatusCode::PAYLOAD_TOO_LARGE);

        let body1 = tokio::time::timeout(Duration::from_secs(10), resp1.bytes_with_limit(1024))
            .await
            .expect("resp1 body timed out")
            .unwrap();
        assert_eq!(&body1[..], b"too large");

        assert!(
            global_raw_pool()
                .lock()
                .unwrap()
                .checkout(&pool_key, current_gen)
                .is_none(),
            "connection with undrained request body must not be returned to the idle pool"
        );
    }
}
