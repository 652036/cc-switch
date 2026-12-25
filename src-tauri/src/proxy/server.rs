//! HTTP代理服务器
//!
//! 基于Axum的HTTP服务器，处理代理请求
//!
//! Uses a manual hyper HTTP/1.1 accept loop with `preserve_header_case(true)` so
//! that the original header-name casing from the CLI client is captured in a
//! `HeaderCaseMap` extension.  This map is later forwarded to the upstream via
//! the hyper-based HTTP client, producing wire-level header casing identical to
//! a direct (non-proxied) CLI request.

use super::{
    failover_switch::FailoverSwitchManager,
    handlers,
    log_codes::srv as log_srv,
    provider_router::ProviderRouter,
    providers::{codex_chat_history::CodexChatHistoryStore, gemini_shadow::GeminiShadowStore},
    types::*,
    ProxyError,
};
use crate::database::Database;
use axum::{
    extract::{DefaultBodyLimit, State},
    http::{header as http_header, uri::Authority, HeaderMap as HttpHeaderMap, Method},
    middleware::{self, Next},
    response::Response,
    routing::{get, post},
    Router,
};
use hyper_util::rt::TokioIo;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use tokio::sync::{oneshot, RwLock};
use tokio::task::JoinHandle;

const PROXY_ACCESS_TOKEN_HEADER: &str = "x-cc-switch-token";

#[derive(Clone)]
struct ListenerAuth {
    access_token: Arc<str>,
}

#[derive(Clone, Copy, Debug)]
struct ClientConnection {
    peer: SocketAddr,
    local: SocketAddr,
    listener_ip: IpAddr,
}

pub(crate) fn constant_time_eq(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
    let max_len = a.len().max(b.len());
    let mut diff = a.len() ^ b.len();
    for i in 0..max_len {
        let ab = a.get(i).copied().unwrap_or(0);
        let bb = b.get(i).copied().unwrap_or(0);
        diff |= usize::from(ab ^ bb);
    }
    std::hint::black_box(diff) == 0
}

fn bearer_token_from_value(value: &axum::http::HeaderValue) -> Option<&str> {
    let value = value.to_str().ok()?.trim();
    value
        .strip_prefix("Bearer ")
        .or_else(|| value.strip_prefix("bearer "))
        .map(str::trim)
        .filter(|token| !token.is_empty())
}

fn listener_token_matches(headers: &HttpHeaderMap, expected: &str) -> bool {
    let mut matched = false;

    for value in headers.get_all(PROXY_ACCESS_TOKEN_HEADER) {
        if let Some(token) = value.to_str().ok().map(str::trim) {
            matched |= constant_time_eq(token, expected);
        }
    }

    for value in headers.get_all(http_header::AUTHORIZATION) {
        if let Some(token) = bearer_token_from_value(value) {
            matched |= constant_time_eq(token, expected);
        }
    }

    for name in ["x-api-key", "x-goog-api-key"] {
        for value in headers.get_all(name) {
            if let Some(token) = value.to_str().ok().map(str::trim) {
                matched |= constant_time_eq(token, expected);
            }
        }
    }

    matched
}

fn strip_matching_header_values(
    headers: &mut HttpHeaderMap,
    header_name: axum::http::HeaderName,
    is_match: impl Fn(&axum::http::HeaderValue) -> bool,
) {
    let mut kept = Vec::new();
    let mut removed_any = false;

    for value in headers.get_all(&header_name) {
        if is_match(value) {
            removed_any = true;
        } else {
            kept.push(value.clone());
        }
    }

    if removed_any {
        headers.remove(&header_name);
        for value in kept {
            headers.append(header_name.clone(), value);
        }
    }
}

fn remove_listener_credentials(request: &mut axum::extract::Request, expected: &str) {
    request.headers_mut().remove(PROXY_ACCESS_TOKEN_HEADER);

    // Claude Desktop performs its own bearer check with the same token.
    // Preserve that header until its route-specific validator consumes it.
    if !request.uri().path().starts_with("/claude-desktop/") {
        strip_matching_header_values(request.headers_mut(), http_header::AUTHORIZATION, |value| {
            bearer_token_from_value(value).is_some_and(|token| constant_time_eq(token, expected))
        });
    }

    for name in [
        axum::http::HeaderName::from_static("x-api-key"),
        axum::http::HeaderName::from_static("x-goog-api-key"),
    ] {
        strip_matching_header_values(request.headers_mut(), name, |value| {
            value
                .to_str()
                .ok()
                .is_some_and(|token| constant_time_eq(token.trim(), expected))
        });
    }
}

fn is_local_authority(authority: &Authority, local: SocketAddr) -> bool {
    if authority.as_str().contains('@') || authority.port_u16().unwrap_or(80) != local.port() {
        return false;
    }
    let host = authority.host();
    (local.ip().to_canonical().is_loopback() && host.eq_ignore_ascii_case("localhost"))
        || host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.to_canonical() == local.ip().to_canonical())
}

fn is_trusted_native_request(request: &axum::extract::Request) -> bool {
    let Some(connection) = request.extensions().get::<ClientConnection>() else {
        return false;
    };
    let peer_ip = connection.peer.ip().to_canonical();
    let local_ip = connection.local.ip().to_canonical();
    let listener_ip = connection.listener_ip.to_canonical();
    let on_loopback = peer_ip.is_loopback() && local_ip.is_loopback();
    // Native takeovers use the configured address, including concrete non-loopback binds.
    let on_explicit_interface =
        !listener_ip.is_unspecified() && listener_ip == local_ip && peer_ip == local_ip;
    if !on_loopback && !on_explicit_interface {
        return false;
    }
    let headers = request.headers();
    // Node/Undici sends a lone cors mode on native fetch requests.
    const FETCH_MODE: &str = "sec-fetch-mode";
    let fetch_modes = headers.get_all(FETCH_MODE);
    let mut fetch_modes = fetch_modes.iter();
    if [
        http_header::ORIGIN,
        http_header::REFERER,
        http_header::ACCESS_CONTROL_REQUEST_METHOD,
    ]
    .iter()
    .any(|name| headers.contains_key(name))
        || headers
            .keys()
            .any(|name| name.as_str().starts_with("sec-fetch-") && name.as_str() != FETCH_MODE)
        || fetch_modes
            .next()
            .is_some_and(|mode| mode.as_bytes() != b"cors")
        || fetch_modes.next().is_some()
    {
        return false;
    }
    let hosts = headers.get_all(http_header::HOST);
    let mut hosts = hosts.iter();
    let Some(host) = hosts
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<Authority>().ok())
    else {
        return false;
    };
    if hosts.next().is_some()
        || !is_local_authority(&host, connection.local)
        || request
            .uri()
            .authority()
            .is_some_and(|authority| !is_local_authority(authority, connection.local))
    {
        return false;
    }

    // Browsers can send a simple form request without fetch metadata or a preflight.
    match *request.method() {
        Method::GET | Method::HEAD => true,
        Method::POST => {
            let content_types = headers.get_all(http_header::CONTENT_TYPE);
            let mut content_types = content_types.iter();
            let media_type = content_types
                .next()
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.split(';').next())
                .map(str::trim);
            content_types.next().is_none()
                && media_type.is_some_and(|value| value.eq_ignore_ascii_case("application/json"))
        }
        _ => false,
    }
}

async fn require_listener_access_token(
    State(auth): State<ListenerAuth>,
    mut request: axum::extract::Request,
    next: Next,
) -> Result<Response, ProxyError> {
    if !is_trusted_native_request(&request)
        && !listener_token_matches(request.headers(), auth.access_token.as_ref())
    {
        return Err(ProxyError::AuthError(
            "请提供有效的代理访问令牌".to_string(),
        ));
    }

    // Listener credentials are consumed here so provider-specific forwarding
    // cannot accidentally copy them to an upstream service.
    remove_listener_credentials(&mut request, auth.access_token.as_ref());
    Ok(next.run(request).await)
}

/// 代理服务器状态（共享）
#[derive(Clone)]
pub struct ProxyState {
    pub db: Arc<Database>,
    pub config: Arc<RwLock<ProxyConfig>>,
    pub status: Arc<RwLock<ProxyStatus>>,
    pub start_time: Arc<RwLock<Option<std::time::Instant>>>,
    /// 每个应用类型当前使用的 provider (app_type -> (provider_id, provider_name))
    pub current_providers: Arc<RwLock<std::collections::HashMap<String, (String, String)>>>,
    /// 共享的 ProviderRouter（持有熔断器状态，跨请求保持）
    pub provider_router: Arc<ProviderRouter>,
    /// Gemini Native shadow state，用于 thoughtSignature / tool call 回放
    pub gemini_shadow: Arc<GeminiShadowStore>,
    /// Codex Chat bridge history，用于恢复 previous_response_id 指向的 tool call
    pub codex_chat_history: Arc<CodexChatHistoryStore>,
    /// AppHandle，用于发射事件和更新托盘菜单
    pub app_handle: Option<tauri::AppHandle>,
    /// 故障转移切换管理器
    pub failover_manager: Arc<FailoverSwitchManager>,
}

/// 代理HTTP服务器
pub struct ProxyServer {
    config: ProxyConfig,
    state: ProxyState,
    shutdown_tx: Arc<RwLock<Option<oneshot::Sender<()>>>>,
    /// 服务器任务句柄，用于等待服务器实际关闭
    server_handle: Arc<RwLock<Option<JoinHandle<()>>>>,
}

impl ProxyServer {
    pub fn new(
        config: ProxyConfig,
        db: Arc<Database>,
        app_handle: Option<tauri::AppHandle>,
    ) -> Self {
        // 创建共享的 ProviderRouter（熔断器状态将跨所有请求保持）
        let provider_router = Arc::new(ProviderRouter::new(db.clone()));
        // 创建故障转移切换管理器
        let failover_manager = Arc::new(FailoverSwitchManager::new(db.clone()));

        let state = ProxyState {
            db,
            config: Arc::new(RwLock::new(config.clone())),
            status: Arc::new(RwLock::new(ProxyStatus::default())),
            start_time: Arc::new(RwLock::new(None)),
            current_providers: Arc::new(RwLock::new(std::collections::HashMap::new())),
            provider_router,
            gemini_shadow: Arc::new(GeminiShadowStore::default()),
            codex_chat_history: Arc::new(CodexChatHistoryStore::default()),
            app_handle,
            failover_manager,
        };

        Self {
            config,
            state,
            shutdown_tx: Arc::new(RwLock::new(None)),
            server_handle: Arc::new(RwLock::new(None)),
        }
    }

    pub async fn start(&self) -> Result<ProxyServerInfo, ProxyError> {
        // 检查是否已在运行
        if self.shutdown_tx.read().await.is_some() {
            return Err(ProxyError::AlreadyRunning);
        }

        let addr: SocketAddr =
            format!("{}:{}", self.config.listen_address, self.config.listen_port)
                .parse()
                .map_err(|e| ProxyError::BindFailed(format!("无效的地址: {e}")))?;

        // 创建关闭通道
        let (shutdown_tx, shutdown_rx) = oneshot::channel();

        // 在绑定可达接口前必须成功准备监听器凭据；失败时不启动服务。
        let access_token = self
            .state
            .db
            .get_or_create_proxy_access_token()
            .map_err(|e| ProxyError::ConfigError(format!("无法准备代理访问令牌: {e}")))?;

        // 构建路由
        let app = self.build_router(access_token);

        // 绑定监听器
        let listener = tokio::net::TcpListener::bind(&addr)
            .await
            .map_err(|e| ProxyError::BindFailed(e.to_string()))?;
        let local_addr = listener
            .local_addr()
            .map_err(|e| ProxyError::BindFailed(e.to_string()))?;
        let actual_port = local_addr.port();

        log::info!("[{}] 代理服务器启动于 {local_addr}", log_srv::STARTED);

        // 更新全局代理端口，用于系统代理检测
        crate::proxy::http_client::set_proxy_port(actual_port);

        // 保存关闭句柄
        *self.shutdown_tx.write().await = Some(shutdown_tx);

        // 更新状态
        let mut status = self.state.status.write().await;
        status.running = true;
        status.address = self.config.listen_address.clone();
        status.port = actual_port;
        drop(status);

        // 记录启动时间
        *self.state.start_time.write().await = Some(std::time::Instant::now());

        // 启动服务器 — 使用手动 hyper HTTP/1.1 accept loop
        // 开启 preserve_header_case 以捕获客户端请求头的原始大小写
        let state = self.state.clone();
        let handle = tokio::spawn(async move {
            let mut shutdown_rx = shutdown_rx;
            loop {
                tokio::select! {
                    result = listener.accept() => {
                        let (stream, remote_addr) = match result {
                            Ok(v) => v,
                            Err(e) => {
                                log::error!("[{SRV}] accept 失败: {e}", SRV = log_srv::ACCEPT_ERR);
                                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                                continue;
                            }
                        };

                        let app = app.clone();
                        let connection = stream.local_addr().ok().map(|local| ClientConnection {
                            peer: remote_addr,
                            local,
                            listener_ip: local_addr.ip(),
                        });
                        tokio::spawn(async move {
                            // Peek raw TCP bytes to capture original header casing
                            // before hyper parses (and lowercases) the header names.
                            let original_cases = {
                                let mut peek_buf = vec![0u8; 8192];
                                match stream.peek(&mut peek_buf).await {
                                    Ok(n) => {
                                        let cases = super::hyper_client::OriginalHeaderCases::from_raw_bytes(&peek_buf[..n]);
                                        log::debug!(
                                            "[ProxyServer] Peeked {} bytes, captured {} header casings",
                                            n, cases.cases.len()
                                        );
                                        cases
                                    }
                                    Err(e) => {
                                        log::debug!("[ProxyServer] peek failed (non-fatal): {e}");
                                        super::hyper_client::OriginalHeaderCases::default()
                                    }
                                }
                            };

                            // service_fn 将 axum Router（tower::Service）桥接到 hyper
                            let service = hyper::service::service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
                                let mut router = app.clone();
                                let cases = original_cases.clone();
                                async move {
                                    // 将 hyper::body::Incoming 转为 axum::body::Body，保留 extensions
                                    let (mut parts, body) = req.into_parts();

                                    // Insert our own header case map alongside hyper's internal one
                                    parts.extensions.insert(cases);
                                    // Authentication uses socket addresses observed by the listener.
                                    if let Some(connection) = connection {
                                        parts.extensions.insert(connection);
                                    }

                                    let body = axum::body::Body::new(body);
                                    let axum_req = http::Request::from_parts(parts, body);
                                    <Router as tower::Service<http::Request<axum::body::Body>>>::call(&mut router, axum_req).await
                                }
                            });

                            if let Err(e) = hyper::server::conn::http1::Builder::new()
                                .preserve_header_case(true)
                                .serve_connection(TokioIo::new(stream), service)
                                .await
                            {
                                // Connection reset / broken pipe 等在代理场景下很常见，debug 级别
                                log::debug!("[{SRV}] connection error: {e}", SRV = log_srv::CONN_ERR);
                            }
                        });
                    }
                    _ = &mut shutdown_rx => {
                        break;
                    }
                }
            }

            // 服务器停止后更新状态
            state.status.write().await.running = false;
            *state.start_time.write().await = None;
        });

        // 保存服务器任务句柄
        *self.server_handle.write().await = Some(handle);

        Ok(ProxyServerInfo {
            address: self.config.listen_address.clone(),
            port: actual_port,
            started_at: chrono::Utc::now().to_rfc3339(),
        })
    }

    pub async fn stop(&self) -> Result<(), ProxyError> {
        // 1. 发送关闭信号
        if let Some(tx) = self.shutdown_tx.write().await.take() {
            let _ = tx.send(());
        } else {
            return Err(ProxyError::NotRunning);
        }

        // 2. 等待服务器任务结束（带 5 秒超时保护）
        if let Some(handle) = self.server_handle.write().await.take() {
            match tokio::time::timeout(std::time::Duration::from_secs(5), handle).await {
                Ok(Ok(())) => {
                    log::info!("[{}] 代理服务器已完全停止", log_srv::STOPPED);
                    Ok(())
                }
                Ok(Err(e)) => {
                    log::warn!("[{}] 代理服务器任务异常终止: {e}", log_srv::TASK_ERROR);
                    Err(ProxyError::StopFailed(e.to_string()))
                }
                Err(_) => {
                    log::warn!(
                        "[{}] 代理服务器停止超时（5秒），强制继续",
                        log_srv::STOP_TIMEOUT
                    );
                    Err(ProxyError::StopTimeout)
                }
            }
        } else {
            Ok(())
        }
    }

    pub async fn get_status(&self) -> ProxyStatus {
        let mut status = self.state.status.read().await.clone();

        // 计算运行时间
        if let Some(start) = *self.state.start_time.read().await {
            status.uptime_seconds = start.elapsed().as_secs();
        }

        // 从 current_providers HashMap 获取每个应用类型当前正在使用的 provider
        let current_providers = self.state.current_providers.read().await;
        status.active_targets = current_providers
            .iter()
            .map(|(app_type, (provider_id, provider_name))| ActiveTarget {
                app_type: app_type.clone(),
                provider_id: provider_id.clone(),
                provider_name: provider_name.clone(),
            })
            .collect();

        status
    }

    /// 更新某个应用类型当前“目标供应商”（用于 UI 展示 active_targets）
    ///
    /// 注意：这不代表该供应商一定已经处理过请求，而是用于“热切换/启用故障转移立即切 P1”
    /// 等场景下，让 UI 能立刻反映最新目标。
    pub async fn set_active_target(&self, app_type: &str, provider_id: &str, provider_name: &str) {
        let mut current_providers = self.state.current_providers.write().await;
        current_providers.insert(
            app_type.to_string(),
            (provider_id.to_string(), provider_name.to_string()),
        );
    }

    fn build_router(&self, access_token: String) -> Router {
        let protected_routes = Router::new()
            .route("/status", get(handlers::get_status))
            // Claude API (支持带前缀和不带前缀两种格式)
            .route("/v1/messages", post(handlers::handle_messages))
            .route("/claude/v1/messages", post(handlers::handle_messages))
            // Claude Desktop 3P 本地 gateway（独立 provider namespace）
            .route(
                "/claude-desktop/v1/models",
                get(handlers::handle_claude_desktop_models),
            )
            .route(
                "/claude-desktop/v1/messages",
                post(handlers::handle_claude_desktop_messages),
            )
            // OpenAI Chat Completions API (Codex CLI，支持带前缀和不带前缀)
            .route("/chat/completions", post(handlers::handle_chat_completions))
            .route(
                "/v1/chat/completions",
                post(handlers::handle_chat_completions),
            )
            .route(
                "/v1/v1/chat/completions",
                post(handlers::handle_chat_completions),
            )
            .route(
                "/codex/v1/chat/completions",
                post(handlers::handle_chat_completions),
            )
            // OpenAI Models API (Codex CLI reachability check)
            .route("/models", get(handlers::handle_models))
            .route("/v1/models", get(handlers::handle_models))
            // OpenAI Responses API (Codex CLI，支持带前缀和不带前缀)
            .route("/responses", post(handlers::handle_responses))
            .route("/v1/responses", post(handlers::handle_responses))
            .route("/v1/v1/responses", post(handlers::handle_responses))
            .route("/codex/v1/responses", post(handlers::handle_responses))
            // Grok Build uses the Responses protocol but has an independent
            // provider namespace and failover queue.
            .route(
                "/grokbuild/v1/responses",
                post(handlers::handle_grokbuild_responses),
            )
            // OpenAI Responses Compact API (Codex CLI 远程压缩，透传)
            .route(
                "/responses/compact",
                post(handlers::handle_responses_compact),
            )
            .route(
                "/v1/responses/compact",
                post(handlers::handle_responses_compact),
            )
            .route(
                "/v1/v1/responses/compact",
                post(handlers::handle_responses_compact),
            )
            .route(
                "/codex/v1/responses/compact",
                post(handlers::handle_responses_compact),
            )
            .route(
                "/grokbuild/v1/responses/compact",
                post(handlers::handle_grokbuild_responses_compact),
            )
            // Codex standalone Alpha Search API. All local aliases normalize to
            // the selected provider's canonical sibling `/alpha/search` route.
            .route("/alpha/search", post(handlers::handle_alpha_search))
            .route("/v1/alpha/search", post(handlers::handle_alpha_search))
            .route("/v1/v1/alpha/search", post(handlers::handle_alpha_search))
            .route(
                "/codex/v1/alpha/search",
                post(handlers::handle_alpha_search),
            )
            // Gemini API (支持带前缀和不带前缀)
            //
            // Gemini SDK / CLI uses POST for model operations and GET for model
            // discovery. Reject every other HTTP method at the routing boundary.
            .route(
                "/v1beta/*path",
                get(handlers::handle_gemini).post(handlers::handle_gemini),
            )
            .route(
                "/gemini/v1beta/*path",
                get(handlers::handle_gemini).post(handlers::handle_gemini),
            )
            // Gemini 的 GA 版本也叫 /v1，给原 SDK 留一条出口
            .route(
                "/gemini/v1/*path",
                get(handlers::handle_gemini).post(handlers::handle_gemini),
            )
            .layer(middleware::from_fn_with_state(
                ListenerAuth {
                    access_token: Arc::from(access_token),
                },
                require_listener_access_token,
            ));

        Router::new()
            // Health reveals no provider state and remains available to probes.
            .route("/health", get(handlers::health_check))
            .merge(protected_routes)
            // 提高默认请求体大小限制（避免 413 Payload Too Large）
            .layer(DefaultBodyLimit::max(
                super::content_encoding::MAX_REQUEST_BODY_BYTES,
            ))
            .with_state(self.state.clone())
    }

    /// 在不重启服务的情况下更新运行时配置
    pub async fn apply_runtime_config(&self, config: &ProxyConfig) {
        *self.state.config.write().await = config.clone();
    }

    /// 热更新熔断器配置
    ///
    /// 将新配置应用到所有已创建的熔断器实例
    pub async fn update_circuit_breaker_configs(
        &self,
        config: super::circuit_breaker::CircuitBreakerConfig,
    ) {
        self.state.provider_router.update_all_configs(config).await;
    }

    pub async fn update_circuit_breaker_config_for_app(
        &self,
        app_type: &str,
        config: super::circuit_breaker::CircuitBreakerConfig,
    ) {
        self.state
            .provider_router
            .update_app_configs(app_type, config)
            .await;
    }

    /// 重置指定 Provider 的熔断器
    pub async fn reset_provider_circuit_breaker(&self, provider_id: &str, app_type: &str) {
        self.state
            .provider_router
            .reset_provider_breaker(provider_id, app_type)
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{Provider, ProviderMeta};
    use axum::http::{header, HeaderMap, StatusCode};
    use serde_json::{json, Value};
    use tokio::sync::Mutex;

    #[derive(Debug)]
    struct CapturedRequest {
        path_and_query: String,
        authorization: Option<String>,
        body: Value,
    }

    #[test]
    fn listener_auth_accepts_supported_client_headers() {
        for (name, value) in [
            (PROXY_ACCESS_TOKEN_HEADER, "ccs-test-token"),
            ("authorization", "Bearer ccs-test-token"),
            ("x-api-key", "ccs-test-token"),
            ("x-goog-api-key", "ccs-test-token"),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(name, value.parse().expect("valid test header"));
            assert!(listener_token_matches(&headers, "ccs-test-token"));
        }

        let mut wrong = HeaderMap::new();
        wrong.insert(
            PROXY_ACCESS_TOKEN_HEADER,
            "ccs-wrong-token".parse().expect("valid test header"),
        );
        assert!(!listener_token_matches(&wrong, "ccs-test-token"));
        assert!(!listener_token_matches(&HeaderMap::new(), "ccs-test-token"));
    }

    #[test]
    fn listener_credentials_are_not_forwarded() {
        for (name, value) in [
            (PROXY_ACCESS_TOKEN_HEADER, "ccs-test-token"),
            ("authorization", "Bearer ccs-test-token"),
            ("x-api-key", "ccs-test-token"),
            ("x-goog-api-key", "ccs-test-token"),
        ] {
            let mut request = axum::extract::Request::builder()
                .uri("/v1/messages")
                .header(name, value)
                .body(axum::body::Body::empty())
                .expect("valid test request");
            remove_listener_credentials(&mut request, "ccs-test-token");
            assert!(request.headers().get(name).is_none());
        }

        let mut claude_desktop = axum::extract::Request::builder()
            .uri("/claude-desktop/v1/messages")
            .header(header::AUTHORIZATION, "Bearer ccs-test-token")
            .body(axum::body::Body::empty())
            .expect("valid Claude Desktop request");
        remove_listener_credentials(&mut claude_desktop, "ccs-test-token");
        assert_eq!(
            claude_desktop
                .headers()
                .get(header::AUTHORIZATION)
                .and_then(|value| value.to_str().ok()),
            Some("Bearer ccs-test-token")
        );
    }

    #[test]
    fn constant_time_eq_checks_exact_equality() {
        assert!(constant_time_eq("ccs-token-123", "ccs-token-123"));
        assert!(constant_time_eq("", ""));
        assert!(!constant_time_eq("ccs-token-123", "ccs-token-124"));
        assert!(!constant_time_eq("ccs-token-123", "ccs-token-1234"));
        assert!(!constant_time_eq("ccs-token-123", ""));
    }

    #[test]
    fn listener_auth_and_stripping_inspect_all_duplicate_header_values() {
        let mut request = axum::extract::Request::builder()
            .uri("/v1/responses")
            .body(axum::body::Body::empty())
            .expect("valid test request");
        request.headers_mut().append(
            header::AUTHORIZATION,
            "Bearer upstream-chatgpt-token"
                .parse()
                .expect("valid upstream auth"),
        );
        request.headers_mut().append(
            header::AUTHORIZATION,
            "Bearer ccs-test-token"
                .parse()
                .expect("valid listener auth"),
        );
        request.headers_mut().append(
            "x-api-key",
            "other-api-key".parse().expect("valid other api key"),
        );
        request.headers_mut().append(
            "x-api-key",
            "ccs-test-token".parse().expect("valid listener api key"),
        );
        request.headers_mut().append(
            "x-goog-api-key",
            "ccs-test-token".parse().expect("valid listener goog key"),
        );

        assert!(listener_token_matches(request.headers(), "ccs-test-token"));

        remove_listener_credentials(&mut request, "ccs-test-token");

        let remaining_auth: Vec<&str> = request
            .headers()
            .get_all(header::AUTHORIZATION)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect();
        assert_eq!(remaining_auth, vec!["Bearer upstream-chatgpt-token"]);

        let remaining_api_keys: Vec<&str> = request
            .headers()
            .get_all("x-api-key")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect();
        assert_eq!(remaining_api_keys, vec!["other-api-key"]);

        assert!(request.headers().get("x-goog-api-key").is_none());
    }

    #[test]
    fn token_free_requests_require_native_sockets_and_local_authority() {
        let make_connection = |peer: &str, local: &str, listener: &str| ClientConnection {
            peer: peer.parse().unwrap(),
            local: local.parse().unwrap(),
            listener_ip: listener.parse().unwrap(),
        };
        let loopback = make_connection("127.0.0.1:42000", "127.0.0.1:15721", "127.0.0.1");
        let local_interface = make_connection("192.0.2.20:42000", "192.0.2.20:15721", "192.0.2.20");
        let remote = make_connection("192.0.2.10:42000", "192.0.2.20:15721", "192.0.2.20");
        let wildcard = make_connection("192.0.2.20:42000", "192.0.2.20:15721", "0.0.0.0");
        let wildcard_loopback = make_connection("127.0.0.1:42000", "127.0.0.1:15721", "0.0.0.0");
        let ipv6_loopback = make_connection("[::1]:42000", "[::1]:15721", "::1");
        let ipv6_interface = make_connection(
            "[2001:db8::42]:42000",
            "[2001:db8::42]:15721",
            "2001:db8::42",
        );

        let make_request = |connection, method, host, media_type| {
            axum::extract::Request::builder()
                .uri("/v1/messages")
                .method(method)
                .header(header::HOST, host)
                .header(header::CONTENT_TYPE, media_type)
                .extension(connection)
                .body(axum::body::Body::empty())
                .expect("valid test request")
        };
        for (connection, host, allowed) in [
            (loopback, "127.0.0.1:15721", true),
            (loopback, "client.example.test:15721", false),
            (loopback, "127.0.0.1:3000", false),
            (local_interface, "192.0.2.20:15721", true),
            (local_interface, "192.0.2.10:15721", false),
            (local_interface, "192.0.2.20:3000", false),
            (local_interface, "localhost:15721", false),
            (wildcard, "192.0.2.20:15721", false),
            (wildcard_loopback, "127.0.0.1:15721", true),
            (remote, "192.0.2.20:15721", false),
            (ipv6_loopback, "[::1]:15721", true),
            (ipv6_interface, "[2001:db8::42]:15721", true),
        ] {
            let request = make_request(
                connection,
                Method::POST,
                host,
                "application/json; charset=utf-8",
            );
            assert_eq!(
                is_trusted_native_request(&request),
                allowed,
                "{connection:?} {host}"
            );
        }
        assert!(is_trusted_native_request(&make_request(
            loopback,
            Method::GET,
            "localhost:15721",
            "text/plain"
        )));
        assert!(!is_trusted_native_request(&make_request(
            local_interface,
            Method::POST,
            "192.0.2.20:15721",
            "text/plain"
        )));

        for (connection, host) in [
            (loopback, "127.0.0.1:15721"),
            (local_interface, "192.0.2.20:15721"),
        ] {
            let mut native_fetch = make_request(connection, Method::POST, host, "application/json");
            native_fetch
                .headers_mut()
                .insert("sec-fetch-mode", "cors".parse().unwrap());
            assert!(is_trusted_native_request(&native_fetch));
            for (name, value) in [
                ("origin", "http://localhost:15721"),
                ("origin", "https://browser.example.test"),
                ("sec-fetch-mode", "navigate"),
                ("sec-fetch-site", "cross-site"),
            ] {
                let mut browser = make_request(connection, Method::POST, host, "application/json");
                browser
                    .headers_mut()
                    .insert("sec-fetch-mode", "cors".parse().unwrap());
                browser.headers_mut().insert(name, value.parse().unwrap());
                assert!(!is_trusted_native_request(&browser), "{name}: {value}");
            }
        }
    }

    #[tokio::test]
    async fn alpha_search_routes_forward_to_canonical_upstream() {
        let captured = Arc::new(Mutex::new(Vec::<CapturedRequest>::new()));
        let mock_app = Router::new().route(
            "/v1/alpha/search",
            post({
                let captured = captured.clone();
                move |request: axum::extract::Request| {
                    let captured = captured.clone();
                    async move {
                        let (parts, body) = request.into_parts();
                        let body = axum::body::to_bytes(body, 1024 * 1024)
                            .await
                            .expect("read mock request body");
                        captured.lock().await.push(CapturedRequest {
                            path_and_query: parts
                                .uri
                                .path_and_query()
                                .map(|value| value.as_str().to_string())
                                .unwrap_or_else(|| parts.uri.path().to_string()),
                            authorization: parts
                                .headers
                                .get(header::AUTHORIZATION)
                                .and_then(|value| value.to_str().ok())
                                .map(ToString::to_string),
                            body: serde_json::from_slice(&body).expect("parse mock request body"),
                        });

                        let mut headers = HeaderMap::new();
                        headers.insert(
                            header::CONTENT_TYPE,
                            "application/json".parse().expect("content type"),
                        );
                        headers.insert(
                            "x-upstream-request-id",
                            "search-1".parse().expect("request id"),
                        );
                        (
                            StatusCode::ACCEPTED,
                            headers,
                            r#"{"encrypted_output":"ciphertext"}"#,
                        )
                    }
                }
            }),
        );
        let mock_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind mock upstream");
        let mock_addr = mock_listener.local_addr().expect("mock upstream address");
        let mock_handle = tokio::spawn(async move {
            axum::serve(mock_listener, mock_app)
                .await
                .expect("serve mock upstream");
        });

        let db = Arc::new(Database::memory().expect("memory database"));
        let provider = Provider::with_id(
            "alpha-search-upstream".to_string(),
            "Alpha Search Upstream".to_string(),
            json!({
                "base_url": format!("http://{mock_addr}/v1"),
                "auth": {"OPENAI_API_KEY": "upstream-secret"}
            }),
            None,
        );
        db.save_provider("codex", &provider)
            .expect("save test provider");
        db.set_current_provider("codex", &provider.id)
            .expect("select test provider");

        let proxy = ProxyServer::new(
            ProxyConfig {
                listen_port: 0,
                enable_logging: false,
                non_streaming_timeout: 10,
                ..ProxyConfig::default()
            },
            db.clone(),
            None,
        );
        let proxy_info = proxy.start().await.expect("start test proxy");
        let client = reqwest::Client::new();
        let aliases = [
            "/alpha/search",
            "/v1/alpha/search",
            "/v1/v1/alpha/search",
            "/codex/v1/alpha/search",
        ];

        for (index, path) in aliases.iter().enumerate() {
            let response = client
                .post(format!(
                    "http://127.0.0.1:{}{}?client_version=0.144.6",
                    proxy_info.port, path
                ))
                .header(header::AUTHORIZATION, "Bearer client-secret")
                .json(&json!({
                    "id": format!("search-{index}"),
                    "model": "gpt-5.6-sol",
                    "commands": {"search_query": [{"q": "test"}]}
                }))
                .send()
                .await
                .expect("send alpha search request");

            assert_eq!(response.status(), StatusCode::ACCEPTED, "alias {path}");
            assert_eq!(
                response
                    .headers()
                    .get("x-upstream-request-id")
                    .and_then(|value| value.to_str().ok()),
                Some("search-1"),
                "alias {path}"
            );
            assert_eq!(
                response.text().await.expect("read proxy response"),
                r#"{"encrypted_output":"ciphertext"}"#,
                "alias {path}"
            );
        }

        // Full-URL providers were the known flaw in the original PR: without a
        // sibling-endpoint rewrite, this request would be posted back to
        // `/v1/responses` instead of `/v1/alpha/search`.
        let mut full_url_provider = Provider::with_id(
            "alpha-search-full-url".to_string(),
            "Alpha Search Full URL".to_string(),
            json!({
                "base_url": format!("http://{mock_addr}/v1/responses?api-version=test"),
                "auth": {"OPENAI_API_KEY": "full-url-secret"}
            }),
            None,
        );
        full_url_provider.meta = Some(ProviderMeta {
            is_full_url: Some(true),
            ..ProviderMeta::default()
        });
        db.save_provider("codex", &full_url_provider)
            .expect("save full URL provider");
        db.set_current_provider("codex", &full_url_provider.id)
            .expect("select full URL provider");

        let response = client
            .post(format!(
                "http://127.0.0.1:{}/v1/alpha/search?client_version=0.144.6",
                proxy_info.port
            ))
            .header(header::AUTHORIZATION, "Bearer client-secret")
            .json(&json!({
                "id": "search-full-url",
                "model": "gpt-5.6-sol",
                "commands": {"search_query": [{"q": "full URL"}]}
            }))
            .send()
            .await
            .expect("send full URL alpha search request");
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        assert_eq!(
            response.text().await.expect("read full URL response"),
            r#"{"encrypted_output":"ciphertext"}"#
        );

        proxy.stop().await.expect("stop test proxy");
        mock_handle.abort();

        let captured = captured.lock().await;
        assert_eq!(captured.len(), aliases.len() + 1);
        for (index, request) in captured.iter().take(aliases.len()).enumerate() {
            assert_eq!(
                request.path_and_query,
                "/v1/alpha/search?client_version=0.144.6"
            );
            assert_eq!(
                request.authorization.as_deref(),
                Some("Bearer upstream-secret")
            );
            assert_eq!(request.body["id"], format!("search-{index}"));
            assert_eq!(request.body["model"], "gpt-5.6-sol");
            assert_eq!(request.body["commands"]["search_query"][0]["q"], "test");
        }

        let full_url_request = captured.last().expect("full URL request captured");
        assert_eq!(
            full_url_request.path_and_query,
            "/v1/alpha/search?api-version=test&client_version=0.144.6"
        );
        assert_eq!(
            full_url_request.authorization.as_deref(),
            Some("Bearer full-url-secret")
        );
        assert_eq!(full_url_request.body["id"], "search-full-url");
        assert_eq!(
            full_url_request.body["commands"]["search_query"][0]["q"],
            "full URL"
        );
    }
}
