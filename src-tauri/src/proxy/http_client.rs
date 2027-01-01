//! 全局 HTTP 客户端模块
//!
//! 提供支持全局代理配置的 HTTP 客户端。
//! 所有需要发送 HTTP 请求的模块都应使用此模块提供的客户端。

use once_cell::sync::OnceCell;
use reqwest::Client;
use std::collections::HashMap;
use std::env;
use std::net::IpAddr;
use std::sync::RwLock;
use std::time::Duration;

/// 全局 HTTP 客户端实例
static GLOBAL_CLIENT: OnceCell<RwLock<Client>> = OnceCell::new();

/// 按 HTTPS 主机白名单缓存的 HTTP 客户端实例（代理配置变更时清空）
static ALLOWLIST_CLIENTS: OnceCell<RwLock<HashMap<&'static [&'static str], Client>>> =
    OnceCell::new();

fn allowlist_clients_cache() -> &'static RwLock<HashMap<&'static [&'static str], Client>> {
    ALLOWLIST_CLIENTS.get_or_init(|| RwLock::new(HashMap::new()))
}

fn clear_allowlist_client_cache() {
    if let Some(lock) = ALLOWLIST_CLIENTS.get() {
        if let Ok(mut cache) = lock.write() {
            cache.clear();
        }
    }
}

/// 当前代理 URL（用于日志和状态查询）
static CURRENT_PROXY_URL: OnceCell<RwLock<Option<String>>> = OnceCell::new();

/// CC Switch 代理服务器当前监听的端口
static CC_SWITCH_PROXY_PORT: OnceCell<RwLock<u16>> = OnceCell::new();

/// 设置 CC Switch 代理服务器的监听端口
///
/// 应在代理服务器启动时调用，以便系统代理检测能正确识别自己的端口
pub fn set_proxy_port(port: u16) {
    if let Some(lock) = CC_SWITCH_PROXY_PORT.get() {
        if let Ok(mut current_port) = lock.write() {
            *current_port = port;
            log::debug!("[GlobalProxy] Updated CC Switch proxy port to {port}");
        }
    } else {
        let _ = CC_SWITCH_PROXY_PORT.set(RwLock::new(port));
        log::debug!("[GlobalProxy] Initialized CC Switch proxy port to {port}");
    }
}

/// 获取 CC Switch 代理服务器的监听端口
fn get_proxy_port() -> u16 {
    CC_SWITCH_PROXY_PORT
        .get()
        .and_then(|lock| lock.read().ok())
        .map(|port| *port)
        .unwrap_or(15721) // 默认端口作为回退
}

/// 初始化全局 HTTP 客户端
///
/// 应在应用启动时调用一次。
///
/// # Arguments
/// * `proxy_url` - 代理 URL，如 `http://127.0.0.1:7890` 或 `socks5://127.0.0.1:1080`
///   传入 None 或空字符串表示直连
pub fn init(proxy_url: Option<&str>) -> Result<(), String> {
    let effective_url = proxy_url.filter(|s| !s.trim().is_empty());
    let client = build_client(effective_url)?;

    // 尝试初始化全局客户端，如果已存在则记录警告并使用 apply_proxy 更新
    if GLOBAL_CLIENT.set(RwLock::new(client.clone())).is_err() {
        log::warn!(
            "[GlobalProxy] [GP-003] Already initialized, updating instead: {}",
            effective_url
                .map(mask_url)
                .unwrap_or_else(|| "direct connection".to_string())
        );
        // 已初始化，改用 apply_proxy 更新
        return apply_proxy(proxy_url);
    }

    // 初始化代理 URL 记录
    let _ = CURRENT_PROXY_URL.set(RwLock::new(effective_url.map(|s| s.to_string())));
    clear_allowlist_client_cache();

    log::info!(
        "[GlobalProxy] Initialized: {}",
        effective_url
            .map(mask_url)
            .unwrap_or_else(|| "direct connection".to_string())
    );

    Ok(())
}

/// 验证代理配置（不应用）
///
/// 只验证代理 URL 是否有效，不实际更新全局客户端。
/// 用于在持久化之前验证配置的有效性。
///
/// # Arguments
/// * `proxy_url` - 代理 URL，None 或空字符串表示直连
///
/// # Returns
/// 验证成功返回 Ok(())，失败返回错误信息
pub fn validate_proxy(proxy_url: Option<&str>) -> Result<(), String> {
    let effective_url = proxy_url.filter(|s| !s.trim().is_empty());
    // 只调用 build_client 来验证，但不应用
    build_client(effective_url)?;
    Ok(())
}

/// 应用代理配置（假设已验证）
///
/// 直接应用代理配置到全局客户端，不做额外验证。
/// 应在 validate_proxy 成功后调用。
///
/// # Arguments
/// * `proxy_url` - 代理 URL，None 或空字符串表示直连
pub fn apply_proxy(proxy_url: Option<&str>) -> Result<(), String> {
    let effective_url = proxy_url.filter(|s| !s.trim().is_empty());
    let new_client = build_client(effective_url)?;

    // 更新客户端
    if let Some(lock) = GLOBAL_CLIENT.get() {
        let mut client = lock.write().map_err(|e| {
            log::error!("[GlobalProxy] [GP-001] Failed to acquire write lock: {e}");
            "Failed to update proxy: lock poisoned".to_string()
        })?;
        *client = new_client;
    } else {
        // 如果还没初始化，则初始化
        return init(proxy_url);
    }

    // 更新代理 URL 记录
    if let Some(lock) = CURRENT_PROXY_URL.get() {
        let mut url = lock.write().map_err(|e| {
            log::error!("[GlobalProxy] [GP-002] Failed to acquire URL write lock: {e}");
            "Failed to update proxy URL record: lock poisoned".to_string()
        })?;
        *url = effective_url.map(|s| s.to_string());
    }

    super::hyper_client::clear_raw_connection_pool();
    clear_allowlist_client_cache();

    log::info!(
        "[GlobalProxy] Applied: {}",
        effective_url
            .map(mask_url)
            .unwrap_or_else(|| "direct connection".to_string())
    );

    Ok(())
}

/// 更新代理配置（热更新）
///
/// 可在运行时调用以更改代理设置，无需重启应用。
/// 注意：此函数同时验证和应用，如果需要先验证后持久化再应用，
/// 请使用 validate_proxy + apply_proxy 组合。
///
/// # Arguments
/// * `proxy_url` - 新的代理 URL，None 或空字符串表示直连
#[allow(dead_code)]
pub fn update_proxy(proxy_url: Option<&str>) -> Result<(), String> {
    let effective_url = proxy_url.filter(|s| !s.trim().is_empty());
    let new_client = build_client(effective_url)?;

    // 更新客户端
    if let Some(lock) = GLOBAL_CLIENT.get() {
        let mut client = lock.write().map_err(|e| {
            log::error!("[GlobalProxy] [GP-001] Failed to acquire write lock: {e}");
            "Failed to update proxy: lock poisoned".to_string()
        })?;
        *client = new_client;
    } else {
        // 如果还没初始化，则初始化
        return init(proxy_url);
    }

    // 更新代理 URL 记录
    if let Some(lock) = CURRENT_PROXY_URL.get() {
        let mut url = lock.write().map_err(|e| {
            log::error!("[GlobalProxy] [GP-002] Failed to acquire URL write lock: {e}");
            "Failed to update proxy URL record: lock poisoned".to_string()
        })?;
        *url = effective_url.map(|s| s.to_string());
    }

    super::hyper_client::clear_raw_connection_pool();
    clear_allowlist_client_cache();

    log::info!(
        "[GlobalProxy] Updated: {}",
        effective_url
            .map(mask_url)
            .unwrap_or_else(|| "direct connection".to_string())
    );

    Ok(())
}

/// 获取全局 HTTP 客户端
///
/// 返回配置了代理的客户端（如果已配置代理），否则返回跟随系统代理的客户端。
pub fn get() -> Client {
    GLOBAL_CLIENT
        .get()
        .and_then(|lock| lock.read().ok())
        .map(|c| c.clone())
        .unwrap_or_else(|| {
            log::warn!("[GlobalProxy] [GP-004] Client not initialized, using fallback");
            build_client(None).unwrap_or_default()
        })
}

/// 获取当前代理 URL
///
/// 返回当前配置的代理 URL，None 表示直连。
pub fn get_current_proxy_url() -> Option<String> {
    CURRENT_PROXY_URL
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|url| url.clone())
}

/// 检查是否正在使用代理
#[allow(dead_code)]
pub fn is_proxy_enabled() -> bool {
    get_current_proxy_url().is_some()
}

/// 默认最大重定向跳数
const DEFAULT_MAX_REDIRECT_HOPS: usize = 5;

/// 构建默认的同源、非降级安全重定向策略
///
/// - 最多跟随 5 次重定向
/// - 禁止重定向到非 HTTP(S) 协议
/// - 禁止从 HTTPS 降级到 HTTP
/// - 禁止跨源重定向（防止非 Authorization 凭据或 PUT 请求体泄露到第三方/内网主机）
pub(crate) fn default_redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if let Err(msg) = validate_default_redirect(attempt.previous(), attempt.url()) {
            return attempt.error(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                msg,
            ));
        }
        attempt.follow()
    })
}

fn validate_default_redirect(
    previous: &[url::Url],
    destination: &url::Url,
) -> Result<(), &'static str> {
    if previous.len() >= DEFAULT_MAX_REDIRECT_HOPS {
        return Err("Too many redirects");
    }

    let dest_scheme = destination.scheme();
    if dest_scheme != "http" && dest_scheme != "https" {
        return Err("Redirect blocked: only http and https schemes are allowed");
    }

    if previous.iter().any(|prev| prev.scheme() == "https") && dest_scheme != "https" {
        return Err("Redirect blocked: HTTPS to HTTP downgrade is not allowed");
    }

    let same_origin = previous
        .first()
        .is_some_and(|initial| initial.origin() == destination.origin());
    if !same_origin {
        return Err("Redirect blocked: cross-origin redirects are not allowed");
    }

    Ok(())
}

/// 校验 URL 是否满足 HTTPS + 默认 443 端口 + 显式主机白名单约束（用于初始 URL 与重定向目标）
pub(crate) fn validate_https_allowlist_url(
    url: &url::Url,
    allowed_hosts: &[&str],
) -> Result<(), &'static str> {
    if url.scheme() != "https" {
        return Err("Allowlisted downloads require HTTPS");
    }

    if url.port_or_known_default() != Some(443) {
        return Err("Allowlisted downloads require standard HTTPS port 443");
    }

    let Some(host) = url.host_str() else {
        return Err("Allowlisted download host is missing");
    };

    if !allowed_hosts
        .iter()
        .any(|allowed| host.eq_ignore_ascii_case(allowed))
    {
        return Err("Allowlisted download host is not in the allowlist");
    }

    Ok(())
}

fn validate_https_allowlist_redirect(
    previous: &[url::Url],
    destination: &url::Url,
    allowed_hosts: &[&str],
    max_hops: usize,
) -> Result<(), &'static str> {
    if previous.len() >= max_hops {
        return Err("Too many redirects");
    }

    validate_https_allowlist_url(destination, allowed_hosts)
}

/// 构建允许显式 HTTPS 主机白名单的重定向策略（用于 GitHub 归档下载等合法跨主机场景）
pub(crate) fn build_https_allowlist_redirect_policy(
    allowed_hosts: &'static [&'static str],
    max_hops: usize,
) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        if let Err(msg) = validate_https_allowlist_redirect(
            attempt.previous(),
            attempt.url(),
            allowed_hosts,
            max_hops,
        ) {
            return attempt.error(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                msg,
            ));
        }
        attempt.follow()
    })
}

/// 构建带显式 HTTPS 主机白名单重定向策略的 HTTP 客户端，复用当前全局代理配置
pub(crate) fn build_client_with_https_allowlist(
    allowed_hosts: &'static [&'static str],
) -> Result<Client, String> {
    let cache = allowlist_clients_cache();
    if let Ok(guard) = cache.read() {
        if let Some(client) = guard.get(allowed_hosts) {
            return Ok(client.clone());
        }
    }

    let client = build_client_with_redirect_policy(build_https_allowlist_redirect_policy(
        allowed_hosts,
        DEFAULT_MAX_REDIRECT_HOPS,
    ))?;

    if let Ok(mut guard) = cache.write() {
        guard.insert(allowed_hosts, client.clone());
    }

    Ok(client)
}

/// 构建带自定义重定向策略的 HTTP 客户端，复用当前全局代理配置
pub(crate) fn build_client_with_redirect_policy(
    policy: reqwest::redirect::Policy,
) -> Result<Client, String> {
    let proxy_url = get_current_proxy_url();
    build_client_with_options(proxy_url.as_deref(), Some(policy), None, true)
}

struct DynDnsResolver(std::sync::Arc<dyn reqwest::dns::Resolve>);

impl reqwest::dns::Resolve for DynDnsResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        self.0.resolve(name)
    }
}

/// 构建带自定义重定向策略与 DNS 解析器的 HTTP 客户端。
///
/// 当 `allow_proxy` 为 `false` 时显式禁用全局与系统代理（`no_proxy()`），
/// 防止 HTTP/SOCKS5h 代理代为解析 DNS 从而绕过自定义 `dns_resolver` 的 SSRF 校验。
pub(crate) fn build_client_with_redirect_and_dns_resolver(
    policy: reqwest::redirect::Policy,
    dns_resolver: std::sync::Arc<dyn reqwest::dns::Resolve>,
    allow_proxy: bool,
) -> Result<Client, String> {
    if allow_proxy {
        let proxy_url = get_current_proxy_url();
        build_client_with_options(proxy_url.as_deref(), Some(policy), Some(dns_resolver), true)
    } else {
        build_client_with_options(None, Some(policy), Some(dns_resolver), false)
    }
}

/// 构建 HTTP 客户端（默认启用同源、非降级重定向策略）
fn build_client(proxy_url: Option<&str>) -> Result<Client, String> {
    build_client_with_options(proxy_url, Some(default_redirect_policy()), None, true)
}

fn build_client_with_options(
    proxy_url: Option<&str>,
    redirect_policy: Option<reqwest::redirect::Policy>,
    dns_resolver: Option<std::sync::Arc<dyn reqwest::dns::Resolve>>,
    allow_proxy: bool,
) -> Result<Client, String> {
    let mut builder = Client::builder()
        .timeout(Duration::from_secs(600))
        .connect_timeout(Duration::from_secs(30))
        .pool_max_idle_per_host(10)
        .tcp_keepalive(Duration::from_secs(60))
        // 禁用 reqwest 自动解压：防止 reqwest 覆盖客户端原始 accept-encoding header。
        // 响应解压由 response_processor 根据 content-encoding 手动处理。
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd();

    if let Some(policy) = redirect_policy {
        builder = builder.redirect(policy);
    }

    if let Some(resolver) = dns_resolver {
        builder = builder.dns_resolver(std::sync::Arc::new(DynDnsResolver(resolver)));
    }

    // 当调用方要求直连（如用量脚本）时，显式禁用全局与系统代理，
    // 确保自定义 DNS 解析器不会被代理端远程解析绕过。
    if !allow_proxy {
        builder = builder.no_proxy();
        log::debug!("[GlobalProxy] Proxy bypassed for direct DNS-validated client");
    } else if let Some(url) = proxy_url {
        // 先验证 URL 格式和 scheme
        let parsed = url::Url::parse(url)
            .map_err(|e| format!("Invalid proxy URL '{}': {}", mask_url(url), e))?;

        let scheme = parsed.scheme();
        if !["http", "https", "socks5", "socks5h"].contains(&scheme) {
            return Err(format!(
                "Invalid proxy scheme '{}' in URL '{}'. Supported: http, https, socks5, socks5h",
                scheme,
                mask_url(url)
            ));
        }

        let proxy = reqwest::Proxy::all(url)
            .map_err(|e| format!("Invalid proxy URL '{}': {}", mask_url(url), e))?;
        builder = builder.proxy(proxy);
        log::debug!("[GlobalProxy] Proxy configured: {}", mask_url(url));
    } else {
        // 未设置全局代理时，让 reqwest 自动检测系统代理（环境变量）
        // 若系统代理指向本机，禁用系统代理避免自环
        if system_proxy_points_to_loopback() {
            builder = builder.no_proxy();
            log::warn!(
                "[GlobalProxy] System proxy points to localhost, bypassing to avoid recursion"
            );
        } else {
            log::debug!("[GlobalProxy] Following system proxy (no explicit proxy configured)");
        }
    }

    builder
        .build()
        .map_err(|e| format!("Failed to build HTTP client: {e}"))
}

fn system_proxy_points_to_loopback() -> bool {
    const KEYS: [&str; 6] = [
        "HTTP_PROXY",
        "http_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
    ];

    KEYS.iter()
        .filter_map(|key| env::var(key).ok())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .any(|value| proxy_points_to_loopback(&value))
}

fn proxy_points_to_loopback(value: &str) -> bool {
    fn host_is_loopback(host: &str) -> bool {
        if host.eq_ignore_ascii_case("localhost") {
            return true;
        }
        host.parse::<IpAddr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false)
    }

    // 检查是否指向 CC Switch 自己的代理端口
    // 只有指向自己的代理才需要跳过，避免递归
    fn is_cc_switch_proxy_port(port: Option<u16>) -> bool {
        let cc_switch_port = get_proxy_port();
        port == Some(cc_switch_port)
    }

    if let Ok(parsed) = url::Url::parse(value) {
        if let Some(host) = parsed.host_str() {
            // 只有当主机是 loopback 且端口是 CC Switch 的端口时才返回 true
            return host_is_loopback(host) && is_cc_switch_proxy_port(parsed.port());
        }
        return false;
    }

    let with_scheme = format!("http://{value}");
    if let Ok(parsed) = url::Url::parse(&with_scheme) {
        if let Some(host) = parsed.host_str() {
            return host_is_loopback(host) && is_cc_switch_proxy_port(parsed.port());
        }
    }

    false
}

/// 隐藏 URL 中的敏感信息（用于日志）
pub fn mask_url(url: &str) -> String {
    if let Ok(parsed) = url::Url::parse(url) {
        // 隐藏用户名和密码，保留 scheme、host 和端口
        let host = parsed.host_str().unwrap_or("?");
        match parsed.port() {
            Some(port) => format!("{}://{}:{}", parsed.scheme(), host, port),
            None => format!("{}://{}", parsed.scheme(), host),
        }
    } else {
        // URL 解析失败，返回部分内容
        if url.len() > 20 {
            format!("{}...", &url[..20])
        } else {
            url.to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, OnceLock};

    fn env_lock() -> &'static Mutex<()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
    }

    #[test]
    fn test_mask_url() {
        assert_eq!(mask_url("http://127.0.0.1:7890"), "http://127.0.0.1:7890");
        assert_eq!(
            mask_url("http://user:pass@127.0.0.1:7890"),
            "http://127.0.0.1:7890"
        );
        assert_eq!(
            mask_url("socks5://admin:secret@proxy.example.com:1080"),
            "socks5://proxy.example.com:1080"
        );
        // 无端口的 URL 不应显示 ":?"
        assert_eq!(
            mask_url("http://proxy.example.com"),
            "http://proxy.example.com"
        );
        assert_eq!(
            mask_url("https://user:pass@proxy.example.com"),
            "https://proxy.example.com"
        );
    }

    #[test]
    fn test_build_client_direct() {
        let result = build_client(None);
        assert!(result.is_ok());
    }

    #[test]
    fn test_build_client_with_http_proxy() {
        let result = build_client(Some("http://127.0.0.1:7890"));
        assert!(result.is_ok());
    }

    #[test]
    fn test_build_client_with_socks5_proxy() {
        let result = build_client(Some("socks5://127.0.0.1:1080"));
        assert!(result.is_ok());
    }

    #[test]
    fn test_build_client_invalid_url() {
        // reqwest::Proxy::all 对某些无效 URL 不会立即报错
        // 使用明确无效的 scheme 来触发错误
        let result = build_client(Some("invalid-scheme://127.0.0.1:7890"));
        assert!(result.is_err(), "Should reject invalid proxy scheme");
    }

    #[test]
    fn test_proxy_points_to_loopback() {
        // 设置 CC Switch 代理端口为 15721（默认值）
        set_proxy_port(15721);

        // 只有指向 CC Switch 自己端口的 loopback 地址才返回 true
        assert!(proxy_points_to_loopback("http://127.0.0.1:15721"));
        assert!(proxy_points_to_loopback("socks5://localhost:15721"));
        assert!(proxy_points_to_loopback("127.0.0.1:15721"));

        // 其他 loopback 端口不应该被跳过（允许使用其他本地代理工具）
        assert!(!proxy_points_to_loopback("http://127.0.0.1:7890"));
        assert!(!proxy_points_to_loopback("socks5://localhost:1080"));

        // 非 loopback 地址不应该被跳过
        assert!(!proxy_points_to_loopback("http://192.168.1.10:7890"));
        assert!(!proxy_points_to_loopback("http://192.168.1.10:15721"));
    }

    #[test]
    fn test_system_proxy_points_to_loopback() {
        let _guard = env_lock().lock().unwrap();

        // 设置 CC Switch 代理端口
        set_proxy_port(15721);

        let keys = [
            "HTTP_PROXY",
            "http_proxy",
            "HTTPS_PROXY",
            "https_proxy",
            "ALL_PROXY",
            "all_proxy",
        ];

        for key in &keys {
            std::env::remove_var(key);
        }

        // 指向 CC Switch 端口的代理应该被跳过
        std::env::set_var("HTTP_PROXY", "http://127.0.0.1:15721");
        assert!(system_proxy_points_to_loopback());

        // 指向其他端口的本地代理不应该被跳过
        std::env::set_var("HTTP_PROXY", "http://127.0.0.1:7890");
        assert!(!system_proxy_points_to_loopback());

        // 非 loopback 地址不应该被跳过
        std::env::set_var("HTTP_PROXY", "http://10.0.0.2:7890");
        assert!(!system_proxy_points_to_loopback());

        for key in &keys {
            std::env::remove_var(key);
        }
    }

    #[test]
    fn test_validate_default_redirect_rules() {
        let initial_https = url::Url::parse("https://api.example.com/v1/messages").unwrap();
        let same_origin_path = url::Url::parse("https://api.example.com/v2/messages").unwrap();
        let downgrade_http = url::Url::parse("http://api.example.com/v1/messages").unwrap();
        let cross_origin = url::Url::parse("https://attacker.example.com/steal").unwrap();
        let cross_port = url::Url::parse("https://api.example.com:8443/v1/messages").unwrap();
        let file_scheme = url::Url::parse("file:///etc/passwd").unwrap();

        assert!(validate_default_redirect(&[initial_https.clone()], &same_origin_path).is_ok());
        assert!(validate_default_redirect(&[initial_https.clone()], &downgrade_http).is_err());
        assert!(validate_default_redirect(&[initial_https.clone()], &cross_origin).is_err());
        assert!(validate_default_redirect(&[initial_https.clone()], &cross_port).is_err());
        assert!(validate_default_redirect(&[initial_https.clone()], &file_scheme).is_err());

        // Hop limit: 5 previous URLs means the 6th hop is rejected
        let five_hops = vec![initial_https.clone(); DEFAULT_MAX_REDIRECT_HOPS];
        assert!(validate_default_redirect(&five_hops, &same_origin_path).is_err());
    }

    #[test]
    fn test_validate_https_allowlist_redirect_rules() {
        let allowed = &[
            "github.com",
            "codeload.github.com",
            "objects.githubusercontent.com",
            "release-assets.githubusercontent.com",
        ];
        let initial = url::Url::parse("https://github.com/org/repo/archive/main.zip").unwrap();
        let codeload_https =
            url::Url::parse("https://codeload.github.com/org/repo/zip/refs/heads/main").unwrap();
        let explicit_443 =
            url::Url::parse("https://release-assets.githubusercontent.com:443/asset.zip").unwrap();
        let non_443_port =
            url::Url::parse("https://codeload.github.com:8443/org/repo/zip/refs/heads/main")
                .unwrap();
        let codeload_http =
            url::Url::parse("http://codeload.github.com/org/repo/zip/refs/heads/main").unwrap();
        let evil_host = url::Url::parse("https://evil.example/archive.zip").unwrap();
        let loopback = url::Url::parse("https://127.0.0.1/internal").unwrap();

        assert!(validate_https_allowlist_url(&initial, allowed).is_ok());
        assert!(validate_https_allowlist_url(&explicit_443, allowed).is_ok());
        assert!(validate_https_allowlist_url(&non_443_port, allowed).is_err());
        assert!(validate_https_allowlist_url(&codeload_http, allowed).is_err());
        assert!(validate_https_allowlist_url(&evil_host, allowed).is_err());

        assert!(
            validate_https_allowlist_redirect(&[initial.clone()], &codeload_https, allowed, 5)
                .is_ok()
        );
        assert!(
            validate_https_allowlist_redirect(&[initial.clone()], &explicit_443, allowed, 5)
                .is_ok()
        );
        assert!(
            validate_https_allowlist_redirect(&[initial.clone()], &non_443_port, allowed, 5)
                .is_err()
        );
        assert!(
            validate_https_allowlist_redirect(&[initial.clone()], &codeload_http, allowed, 5)
                .is_err()
        );
        assert!(
            validate_https_allowlist_redirect(&[initial.clone()], &evil_host, allowed, 5).is_err()
        );
        assert!(
            validate_https_allowlist_redirect(&[initial.clone()], &loopback, allowed, 5).is_err()
        );
    }

    #[tokio::test]
    async fn test_default_client_blocks_cross_origin_307_and_allows_same_origin() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let canary_hits = Arc::new(AtomicUsize::new(0));
        let canary_hits_srv = Arc::clone(&canary_hits);

        let canary_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let canary_addr = canary_listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = canary_listener.accept().await else {
                    break;
                };
                canary_hits_srv.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 1024];
                let _ = socket.read(&mut buf).await;
                let _ = socket
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                    .await;
            }
        });

        let origin_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin_addr = origin_listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = origin_listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let response = if first_line.contains(" /cross ") {
                    format!(
                        "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{canary_addr}/steal\r\nContent-Length: 0\r\n\r\n"
                    )
                } else if first_line.contains(" /same ") {
                    "HTTP/1.1 307 Temporary Redirect\r\nLocation: /final\r\nContent-Length: 0\r\n\r\n"
                        .to_string()
                } else if first_line.contains(" /loop ") {
                    "HTTP/1.1 307 Temporary Redirect\r\nLocation: /loop\r\nContent-Length: 0\r\n\r\n"
                        .to_string()
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_string()
                };
                let _ = socket.write_all(response.as_bytes()).await;
            }
        });

        let client = build_client(None).expect("build default client");

        // 1. Cross-origin 307 with x-api-key and x-goog-api-key must fail and never hit canary
        let err = client
            .get(format!("http://{origin_addr}/cross"))
            .header("x-api-key", "sk-secret-anthropic")
            .header("x-goog-api-key", "AIza-secret-google")
            .send()
            .await
            .expect_err("cross-origin GET 307 must be blocked");
        assert!(err.is_redirect(), "expected redirect error, got: {err}");

        // 2. Cross-origin 307 on PUT backup body must fail and never hit canary
        let err = client
            .put(format!("http://{origin_addr}/cross"))
            .body("INSERT INTO providers VALUES ('secret-key');")
            .send()
            .await
            .expect_err("cross-origin PUT 307 must be blocked");
        assert!(err.is_redirect(), "expected redirect error, got: {err}");

        assert_eq!(
            canary_hits.load(Ordering::SeqCst),
            0,
            "canary listener must receive zero requests"
        );

        // 3. Same-origin path redirect within hop limit succeeds
        let resp = client
            .get(format!("http://{origin_addr}/same"))
            .send()
            .await
            .expect("same-origin redirect should succeed");
        assert_eq!(resp.status(), reqwest::StatusCode::OK);
        assert_eq!(resp.text().await.unwrap(), "ok");

        // 4. Redirect loop exceeding 5 hops is rejected
        let err = client
            .get(format!("http://{origin_addr}/loop"))
            .send()
            .await
            .expect_err("redirect loop must be blocked");
        assert!(err.is_redirect(), "expected redirect error, got: {err}");
    }

    #[tokio::test]
    async fn test_direct_dns_validated_client_bypasses_global_and_env_proxy() {
        use axum::{routing::get, Router};
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };

        let proxy_hits = Arc::new(AtomicUsize::new(0));
        let proxy_app = Router::new().fallback(get({
            let proxy_hits = proxy_hits.clone();
            move || {
                let proxy_hits = proxy_hits.clone();
                async move {
                    proxy_hits.fetch_add(1, Ordering::SeqCst);
                    "proxied"
                }
            }
        }));
        let proxy_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind mock proxy");
        let proxy_addr = proxy_listener.local_addr().expect("proxy addr");
        let proxy_handle = tokio::spawn(async move {
            let _ = axum::serve(proxy_listener, proxy_app).await;
        });

        let dns_invoked = Arc::new(AtomicUsize::new(0));
        struct RejectAllResolver(Arc<AtomicUsize>);
        impl reqwest::dns::Resolve for RejectAllResolver {
            fn resolve(&self, _name: reqwest::dns::Name) -> reqwest::dns::Resolving {
                self.0.fetch_add(1, Ordering::SeqCst);
                Box::pin(async move {
                    Err(Box::new(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "blocked by test resolver",
                    ))
                        as Box<dyn std::error::Error + Send + Sync>)
                })
            }
        }

        let proxy_url = format!("http://{proxy_addr}");
        let client = build_client_with_options(
            Some(&proxy_url),
            Some(reqwest::redirect::Policy::none()),
            Some(Arc::new(RejectAllResolver(dns_invoked.clone()))),
            false,
        )
        .expect("build direct client");

        let result = client.get("http://example.invalid/test").send().await;
        assert!(
            result.is_err(),
            "request must be rejected by custom resolver"
        );
        assert_eq!(
            proxy_hits.load(Ordering::SeqCst),
            0,
            "configured proxy must never be contacted when allow_proxy=false"
        );
        assert!(
            dns_invoked.load(Ordering::SeqCst) > 0,
            "custom DNS resolver must be invoked instead of delegating to proxy"
        );

        proxy_handle.abort();
    }

    #[test]
    fn test_allowlist_client_cache_reuses_and_invalidates_on_proxy_update() {
        static TEST_HOSTS: &[&str] = &["github.com", "codeload.github.com"];
        clear_allowlist_client_cache();

        let _c1 = build_client_with_https_allowlist(TEST_HOSTS).expect("first build");
        {
            let guard = allowlist_clients_cache().read().expect("cache read");
            assert!(
                guard.contains_key(TEST_HOSTS),
                "expected allowlist client to be cached"
            );
        }

        let _c2 = build_client_with_https_allowlist(TEST_HOSTS).expect("cached build");
        {
            let guard = allowlist_clients_cache().read().expect("cache read");
            assert_eq!(guard.len(), 1);
        }

        // Updating proxy must invalidate the cached allowlist client.
        apply_proxy(None).expect("apply direct proxy");
        {
            let guard = allowlist_clients_cache().read().expect("cache read");
            assert!(
                guard.is_empty(),
                "expected allowlist cache to clear after apply_proxy"
            );
        }

        let _c3 = build_client_with_https_allowlist(TEST_HOSTS).expect("rebuild after invalidate");
        {
            let guard = allowlist_clients_cache().read().expect("cache read");
            assert_eq!(guard.len(), 1);
        }
    }
}
