use regex::{Captures, Regex};
use rquickjs::object::Accessor;
use rquickjs::{Context, Function, Runtime};
use serde_json::Value;
use std::cell::Cell;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::rc::Rc;
use std::sync::{Arc, LazyLock};
use url::{Host, Url};

use crate::error::AppError;

/// 执行用量查询脚本（默认禁止访问本机与私网端点）
#[allow(dead_code)]
pub async fn execute_usage_script(
    script_code: &str,
    api_key: &str,
    base_url: &str,
    timeout_secs: u64,
    access_token: Option<&str>,
    user_id: Option<&str>,
    template_type: Option<&str>,
) -> Result<Value, AppError> {
    execute_usage_script_with_options(
        script_code,
        api_key,
        base_url,
        timeout_secs,
        access_token,
        user_id,
        template_type,
        false,
    )
    .await
}

/// 执行用量查询脚本（支持显式本地局域网 opt-in）
#[allow(clippy::too_many_arguments)]
pub async fn execute_usage_script_with_options(
    script_code: &str,
    api_key: &str,
    base_url: &str,
    timeout_secs: u64,
    access_token: Option<&str>,
    user_id: Option<&str>,
    template_type: Option<&str>,
    allow_local_network: bool,
) -> Result<Value, AppError> {
    // 检测是否为自定义模板模式
    // 优先使用前端传递的 template_type
    let is_custom_template = template_type.map(|t| t == "custom").unwrap_or(false);

    let variables = UsageVariables {
        api_key,
        base_url,
        access_token,
        user_id,
    };

    // 2. 验证 base_url 的安全性
    // 非自定义模板模式下 base_url 不能为空；自定义模板模式下允许在脚本中直接写完整 URL
    if should_validate_base_url(base_url, is_custom_template) {
        validate_base_url(base_url, allow_local_network)?;
    }

    // 3. 在独立作用域中提取 request 配置（确保 Runtime/Context 在 await 前释放）
    // 用量脚本允许的最长执行时间（秒）。脚本来自不可信来源（deeplink、同步导入），
    // 必须限制其 CPU / 内存 / 栈占用，防止一个恶意/ buggy 脚本挂死整个后端。
    const USAGE_SCRIPT_TIMEOUT_SECS: u64 = 5;
    // 16 MiB 对仅构造 request 配置 / extractor 的脚本已经足够。
    const USAGE_SCRIPT_MEMORY_LIMIT_BYTES: usize = 16 * 1024 * 1024;

    /// 创建一个受控的 QuickJS Runtime：限制内存与栈，并安装执行时间中断器。
    fn create_script_runtime() -> Result<Runtime, AppError> {
        let runtime = Runtime::new().map_err(|e| {
            AppError::localized(
                "usage_script.runtime_create_failed",
                format!("创建 JS 运行时失败: {e}"),
                format!("Failed to create JS runtime: {e}"),
            )
        })?;

        // 内存和栈限制必须在 eval 前设置。
        runtime.set_memory_limit(USAGE_SCRIPT_MEMORY_LIMIT_BYTES);
        // set_max_stack_size 默认 256 KiB 够用，这里显式重申请求它保持一致。
        runtime.set_max_stack_size(256 * 1024);

        // 时间片中断器：每轮解释器循环检查是否超时，超时则抛出不可捕获的异常。
        let deadline = std::time::Instant::now()
            .checked_add(std::time::Duration::from_secs(USAGE_SCRIPT_TIMEOUT_SECS))
            .ok_or_else(|| {
                AppError::localized(
                    "usage_script.invalid_timeout",
                    "无法计算脚本执行截止时间",
                    "Unable to compute script execution deadline",
                )
            })?;
        runtime.set_interrupt_handler(Some(Box::new(move || std::time::Instant::now() > deadline)));

        Ok(runtime)
    }

    let (request_config, used_bindings) = {
        let runtime = create_script_runtime()?;
        let context = Context::full(&runtime).map_err(|e| {
            AppError::localized(
                "usage_script.context_create_failed",
                format!("创建 JS 上下文失败: {e}"),
                format!("Failed to create JS context: {e}"),
            )
        })?;

        context.with(|ctx| {
            let used_bindings = variables.bind(&ctx)?;
            // 执行用户代码，获取配置对象
            let config: rquickjs::Object = ctx.eval(script_code).map_err(|e| {
                AppError::localized(
                    "usage_script.config_parse_failed",
                    format!("解析配置失败: {e}"),
                    format!("Failed to parse config: {e}"),
                )
            })?;

            // 提取 request 配置
            let request: rquickjs::Object = config.get("request").map_err(|e| {
                AppError::localized(
                    "usage_script.request_missing",
                    format!("缺少 request 配置: {e}"),
                    format!("Missing request config: {e}"),
                )
            })?;

            // 将 request 转换为 JSON 字符串
            let request_json: String = ctx
                .json_stringify(request)
                .map_err(|e| {
                    AppError::localized(
                        "usage_script.request_serialize_failed",
                        format!("序列化 request 失败: {e}"),
                        format!("Failed to serialize request: {e}"),
                    )
                })?
                .ok_or_else(|| {
                    AppError::localized(
                        "usage_script.serialize_none",
                        "序列化返回 None",
                        "Serialization returned None",
                    )
                })?
                .get()
                .map_err(|e| {
                    AppError::localized(
                        "usage_script.get_string_failed",
                        format!("获取字符串失败: {e}"),
                        format!("Failed to get string: {e}"),
                    )
                })?;

            Ok::<_, AppError>((request_json, used_bindings.get()))
        })?
    }; // Runtime 和 Context 在这里被 drop

    // 4. 解析 request 配置
    let mut request: RequestConfig = serde_json::from_str(&request_config).map_err(|e| {
        AppError::localized(
            "usage_script.request_format_invalid",
            format!("request 配置格式错误: {e}"),
            format!("Invalid request config format: {e}"),
        )
    })?;
    if !used_bindings {
        variables.expand_request(&mut request);
    }

    // 5. 验证请求 URL（HTTPS 强制 + 同源检查 + 私网/元数据 IP 检查）
    validate_request_url(
        &request.url,
        base_url,
        is_custom_template,
        allow_local_network,
    )?;

    // 6. 发送 HTTP 请求（重定向目标与解析后的 IP 同样受策略约束）
    let response_data = send_http_request(
        &request,
        timeout_secs,
        base_url,
        is_custom_template,
        allow_local_network,
    )
    .await?;

    // 7. 在独立作用域中执行 extractor（确保 Runtime/Context 在函数结束前释放）
    let result: Value = {
        let runtime = create_script_runtime()?;
        let context = Context::full(&runtime).map_err(|e| {
            AppError::localized(
                "usage_script.context_create_failed",
                format!("创建 JS 上下文失败: {e}"),
                format!("Failed to create JS context: {e}"),
            )
        })?;

        context.with(|ctx| {
            // 重新 eval 获取配置对象
            variables.bind(&ctx)?;
            let config: rquickjs::Object = ctx.eval(script_code).map_err(|e| {
                AppError::localized(
                    "usage_script.config_reparse_failed",
                    format!("重新解析配置失败: {e}"),
                    format!("Failed to re-parse config: {e}"),
                )
            })?;

            // 提取 extractor 函数
            let extractor: Function = config.get("extractor").map_err(|e| {
                AppError::localized(
                    "usage_script.extractor_missing",
                    format!("缺少 extractor 函数: {e}"),
                    format!("Missing extractor function: {e}"),
                )
            })?;

            // 将响应数据转换为 JS 值
            let response_js: rquickjs::Value =
                ctx.json_parse(response_data.as_str()).map_err(|e| {
                    AppError::localized(
                        "usage_script.response_parse_failed",
                        format!("解析响应 JSON 失败: {e}"),
                        format!("Failed to parse response JSON: {e}"),
                    )
                })?;

            // 调用 extractor(response)
            let result_js: rquickjs::Value = extractor.call((response_js,)).map_err(|e| {
                AppError::localized(
                    "usage_script.extractor_exec_failed",
                    format!("执行 extractor 失败: {e}"),
                    format!("Failed to execute extractor: {e}"),
                )
            })?;

            // 转换为 JSON 字符串
            let result_json: String = ctx
                .json_stringify(result_js)
                .map_err(|e| {
                    AppError::localized(
                        "usage_script.result_serialize_failed",
                        format!("序列化结果失败: {e}"),
                        format!("Failed to serialize result: {e}"),
                    )
                })?
                .ok_or_else(|| {
                    AppError::localized(
                        "usage_script.serialize_none",
                        "序列化返回 None",
                        "Serialization returned None",
                    )
                })?
                .get()
                .map_err(|e| {
                    AppError::localized(
                        "usage_script.get_string_failed",
                        format!("获取字符串失败: {e}"),
                        format!("Failed to get string: {e}"),
                    )
                })?;

            // 解析为 serde_json::Value
            serde_json::from_str(&result_json).map_err(|e| {
                AppError::localized(
                    "usage_script.json_parse_failed",
                    format!("JSON 解析失败: {e}"),
                    format!("JSON parse failed: {e}"),
                )
            })
        })?
    }; // Runtime 和 Context 在这里被 drop

    // 8. 验证返回值格式
    validate_result(&result)?;

    Ok(result)
}

/// 请求配置结构
#[derive(Debug, serde::Deserialize)]
struct RequestConfig {
    url: String,
    method: String,
    #[serde(default)]
    headers: HashMap<String, String>,
    #[serde(default)]
    body: Option<String>,
}

/// 发送 HTTP 请求
async fn send_http_request(
    config: &RequestConfig,
    timeout_secs: u64,
    base_url: &str,
    is_custom_template: bool,
    allow_local_network: bool,
) -> Result<String, AppError> {
    // 再次验证初始请求 URL，防止内部调用绕过策略
    validate_request_url(
        &config.url,
        base_url,
        is_custom_template,
        allow_local_network,
    )?;

    // 每次重定向都必须重新通过请求目标策略校验，防止 3xx 绕过 HTTPS / 同源 / IP 限制
    let redirect_base_url = base_url.to_string();
    let redirect_policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 10 {
            return attempt.error(std::io::Error::other("Too many redirects"));
        }
        if let Err(err) = validate_request_url(
            attempt.url().as_str(),
            &redirect_base_url,
            is_custom_template,
            allow_local_network,
        ) {
            return attempt.error(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                err.to_string(),
            ));
        }
        // Custom templates can pick the initial destination. Redirects retain the origin
        // because credentials may travel in any header, the query string, or the body.
        if !is_same_redirect_origin(attempt.previous().first(), attempt.url()) {
            return attempt.error(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "Usage requests cannot redirect to a different origin",
            ));
        }
        attempt.follow()
    });
    let dns_resolver: Arc<dyn reqwest::dns::Resolve> = Arc::new(ValidatedDnsResolver {
        allow_local_network,
    });
    // Always bypass global/system proxies for usage scripts so HTTP/SOCKS5h
    // proxies cannot resolve DNS remotely and bypass `ValidatedDnsResolver`
    // (cloud metadata endpoints must remain blocked even when
    // `allow_local_network = true`).
    let client = crate::proxy::http_client::build_client_with_redirect_and_dns_resolver(
        redirect_policy,
        dns_resolver,
        false,
    )
    .map_err(|e| {
        AppError::localized(
            "usage_script.http_client_failed",
            format!("创建 HTTP 客户端失败: {e}"),
            format!("Failed to build HTTP client: {e}"),
        )
    })?;
    // 约束超时范围，防止异常配置导致长时间阻塞（最小 2 秒，最大 30 秒）
    let request_timeout = std::time::Duration::from_secs(timeout_secs.clamp(2, 30));

    // 严格校验 HTTP 方法，非法值不回退为 GET
    let method: reqwest::Method = config.method.parse().map_err(|_| {
        AppError::localized(
            "usage_script.invalid_http_method",
            format!("不支持的 HTTP 方法: {}", config.method),
            format!("Unsupported HTTP method: {}", config.method),
        )
    })?;

    let mut req = client
        .request(method.clone(), &config.url)
        .timeout(request_timeout);

    // 添加请求头
    for (k, v) in &config.headers {
        req = req.header(k, v);
    }

    // 添加请求体
    if let Some(body) = &config.body {
        req = req.body(body.clone());
    }

    // 发送请求
    let resp = req.send().await.map_err(|e| {
        let detail = if e.is_redirect() {
            use std::error::Error as _;
            match e.source() {
                Some(source) => format!("{e}: {source}"),
                None => e.to_string(),
            }
        } else {
            e.to_string()
        };
        AppError::localized(
            "usage_script.request_failed",
            format!("请求失败: {detail}"),
            format!("Request failed: {detail}"),
        )
    })?;

    let status = resp.status();
    let text = read_response_text_with_limit(resp, MAX_USAGE_RESPONSE_BYTES).await?;

    if !status.is_success() {
        let preview = if text.len() > 200 {
            let mut safe_cut = 200usize;
            while !text.is_char_boundary(safe_cut) {
                safe_cut = safe_cut.saturating_sub(1);
            }
            format!("{}...", &text[..safe_cut])
        } else {
            text.clone()
        };
        return Err(AppError::localized(
            "usage_script.http_error",
            format!("HTTP {status} : {preview}"),
            format!("HTTP {status} : {preview}"),
        ));
    }

    Ok(text)
}

const MAX_USAGE_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

fn response_too_large_error(max_bytes: usize) -> AppError {
    AppError::localized(
        "usage_script.response_too_large",
        format!("响应体超过大小限制（最大 {max_bytes} 字节）"),
        format!("Response body exceeds size limit (max {max_bytes} bytes)"),
    )
}

async fn read_response_text_with_limit(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<String, AppError> {
    if let Some(content_length) = resp.content_length() {
        if content_length > max_bytes as u64 {
            return Err(response_too_large_error(max_bytes));
        }
    }

    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| {
        AppError::localized(
            "usage_script.read_response_failed",
            format!("读取响应失败: {e}"),
            format!("Failed to read response: {e}"),
        )
    })? {
        if body.len().saturating_add(chunk.len()) > max_bytes {
            return Err(response_too_large_error(max_bytes));
        }
        body.extend_from_slice(&chunk);
    }

    Ok(String::from_utf8_lossy(&body).into_owned())
}

fn is_same_redirect_origin(initial: Option<&Url>, destination: &Url) -> bool {
    initial.is_some_and(|initial| initial.origin() == destination.origin())
}

/// 验证脚本返回值（支持单对象或数组）
fn validate_result(result: &Value) -> Result<(), AppError> {
    // 如果是数组，验证每个元素
    if let Some(arr) = result.as_array() {
        if arr.is_empty() {
            return Err(AppError::localized(
                "usage_script.empty_array",
                "脚本返回的数组不能为空",
                "Script returned empty array",
            ));
        }
        for (idx, item) in arr.iter().enumerate() {
            validate_single_usage(item).map_err(|e| {
                AppError::localized(
                    "usage_script.array_validation_failed",
                    format!("数组索引[{idx}]验证失败: {e}"),
                    format!("Validation failed at index [{idx}]: {e}"),
                )
            })?;
        }
        return Ok(());
    }

    // 如果是单对象，直接验证（向后兼容）
    validate_single_usage(result)
}

/// 验证单个用量数据对象
fn validate_single_usage(result: &Value) -> Result<(), AppError> {
    let obj = result.as_object().ok_or_else(|| {
        AppError::localized(
            "usage_script.must_return_object",
            "脚本必须返回对象或对象数组",
            "Script must return object or array of objects",
        )
    })?;

    // 所有字段均为可选，只进行类型检查
    if obj.contains_key("isValid")
        && !result["isValid"].is_null()
        && !result["isValid"].is_boolean()
    {
        return Err(AppError::localized(
            "usage_script.isvalid_type_error",
            "isValid 必须是布尔值或 null",
            "isValid must be boolean or null",
        ));
    }
    if obj.contains_key("invalidMessage")
        && !result["invalidMessage"].is_null()
        && !result["invalidMessage"].is_string()
    {
        return Err(AppError::localized(
            "usage_script.invalidmessage_type_error",
            "invalidMessage 必须是字符串或 null",
            "invalidMessage must be string or null",
        ));
    }
    if obj.contains_key("remaining")
        && !result["remaining"].is_null()
        && !result["remaining"].is_number()
    {
        return Err(AppError::localized(
            "usage_script.remaining_type_error",
            "remaining 必须是数字或 null",
            "remaining must be number or null",
        ));
    }
    if obj.contains_key("unit") && !result["unit"].is_null() && !result["unit"].is_string() {
        return Err(AppError::localized(
            "usage_script.unit_type_error",
            "unit 必须是字符串或 null",
            "unit must be string or null",
        ));
    }
    if obj.contains_key("total") && !result["total"].is_null() && !result["total"].is_number() {
        return Err(AppError::localized(
            "usage_script.total_type_error",
            "total 必须是数字或 null",
            "total must be number or null",
        ));
    }
    if obj.contains_key("used") && !result["used"].is_null() && !result["used"].is_number() {
        return Err(AppError::localized(
            "usage_script.used_type_error",
            "used 必须是数字或 null",
            "used must be number or null",
        ));
    }
    if obj.contains_key("planName")
        && !result["planName"].is_null()
        && !result["planName"].is_string()
    {
        return Err(AppError::localized(
            "usage_script.planname_type_error",
            "planName 必须是字符串或 null",
            "planName must be string or null",
        ));
    }
    if obj.contains_key("extra") && !result["extra"].is_null() && !result["extra"].is_string() {
        return Err(AppError::localized(
            "usage_script.extra_type_error",
            "extra 必须是字符串或 null",
            "extra must be string or null",
        ));
    }

    Ok(())
}

struct UsageVariables<'a> {
    api_key: &'a str,
    base_url: &'a str,
    access_token: Option<&'a str>,
    user_id: Option<&'a str>,
}

static USAGE_PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\{\{(apiKey|baseUrl|accessToken|userId)\}\}").expect("valid usage placeholder")
});

impl UsageVariables<'_> {
    fn bind<'js>(&self, ctx: &rquickjs::Ctx<'js>) -> Result<Rc<Cell<bool>>, AppError> {
        let accessed = Rc::new(Cell::new(false));
        let bind = || {
            let values = rquickjs::Object::new(ctx.clone())?;
            for (name, value) in [
                ("apiKey", self.api_key),
                ("baseUrl", self.base_url),
                ("accessToken", self.access_token.unwrap_or_default()),
                ("userId", self.user_id.unwrap_or_default()),
            ] {
                let accessed = accessed.clone();
                let value = value.to_owned();
                values.prop(
                    name,
                    Accessor::from(move || {
                        accessed.set(true);
                        value.clone()
                    })
                    .enumerable(),
                )?;
            }
            ctx.globals().set("usage", values)
        };
        bind().map_err(|e| {
            AppError::localized(
                "usage_script.variables_failed",
                format!("无法配置用量脚本变量: {e}"),
                format!("Unable to set usage script variables: {e}"),
            )
        })?;
        // Values read from usage remain unchanged, even if they contain literal template markers.
        Ok(accessed)
    }

    fn expand(&self, value: &str) -> String {
        USAGE_PLACEHOLDER
            .replace_all(value, |parts: &Captures<'_>| {
                let replacement = match &parts[1] {
                    "apiKey" => Some(self.api_key),
                    "baseUrl" => Some(self.base_url),
                    "accessToken" => self.access_token,
                    "userId" => self.user_id,
                    _ => None,
                };
                replacement.unwrap_or(&parts[0]).to_owned()
            })
            .into_owned()
    }

    fn expand_request(&self, request: &mut RequestConfig) {
        // Legacy placeholders are expanded only in data emitted by the request template.
        request.url = self.expand(&request.url);
        request.method = self.expand(&request.method);
        for value in request.headers.values_mut() {
            *value = self.expand(value);
        }
        if let Some(body) = request
            .body
            .as_mut()
            .filter(|body| USAGE_PLACEHOLDER.is_match(body))
        {
            *body = match serde_json::from_str::<Value>(body) {
                Ok(mut json) => {
                    self.expand_json_strings(&mut json);
                    json.to_string()
                }
                Err(_) => self.expand(body),
            };
        }
    }

    fn expand_json_strings(&self, value: &mut Value) {
        match value {
            Value::String(value) => *value = self.expand(value),
            Value::Array(values) => values
                .iter_mut()
                .for_each(|value| self.expand_json_strings(value)),
            Value::Object(values) => values
                .values_mut()
                .for_each(|value| self.expand_json_strings(value)),
            _ => {}
        }
    }
}

/// Custom DNS resolver that validates every resolved IP against the SSRF IP
/// policy and pins only approved addresses, preventing DNS rebinding.
struct ValidatedDnsResolver {
    allow_local_network: bool,
}

impl reqwest::dns::Resolve for ValidatedDnsResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let allow_local_network = self.allow_local_network;
        let host = name.as_str().to_string();
        Box::pin(async move {
            validate_hostname_policy(&host, allow_local_network).map_err(|e| {
                Box::new(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    e.to_string(),
                )) as Box<dyn std::error::Error + Send + Sync>
            })?;

            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send + Sync>)?
                .collect();

            let approved =
                filter_resolved_socket_addrs(addrs, allow_local_network).map_err(|e| {
                    Box::new(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        e.to_string(),
                    )) as Box<dyn std::error::Error + Send + Sync>
                })?;

            let addrs_iter: reqwest::dns::Addrs = Box::new(approved.into_iter());
            Ok(addrs_iter)
        })
    }
}

fn filter_resolved_socket_addrs(
    addrs: Vec<SocketAddr>,
    allow_local_network: bool,
) -> Result<Vec<SocketAddr>, AppError> {
    if addrs.is_empty() {
        return Err(AppError::localized(
            "usage_script.dns_no_addresses",
            "域名未解析出任何 IP 地址",
            "Hostname did not resolve to any IP addresses",
        ));
    }

    for addr in &addrs {
        validate_ip_addr(addr.ip(), allow_local_network)?;
    }

    Ok(addrs)
}

/// Decode an embedded IPv4 address from IPv6 transition encodings:
/// - IPv4-mapped (`::ffff:0:0/96`)
/// - IPv4-compatible (`::/96`, excluding `::` and `::1`)
/// - IPv4-translated (`::ffff:0:0:0/96`)
/// - NAT64 well-known prefix (`64:ff9b::/96`, RFC 6052)
/// - NAT64 local-use prefix (`64:ff9b:1::/48`, RFC 8215 — trailing 32 bits)
/// - 6to4 (`2002::/16`, RFC 3056)
/// - Teredo (`2001:0000::/32`, RFC 4380 — client IPv4 is bitwise-inverted in last 32 bits)
fn extract_embedded_ipv4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return Some(v4);
    }

    let s = ip.segments();

    // IPv4-compatible IPv6 (`::a.b.c.d`), excluding `::` and `::1`
    if s[0..6] == [0, 0, 0, 0, 0, 0] && !ip.is_unspecified() && !ip.is_loopback() {
        return Some(Ipv4Addr::from(((s[6] as u32) << 16) | (s[7] as u32)));
    }

    // IPv4-translated (`::ffff:0:a.b.c.d`, RFC 2765)
    if s[0..4] == [0, 0, 0, 0] && s[4] == 0xffff && s[5] == 0 {
        return Some(Ipv4Addr::from(((s[6] as u32) << 16) | (s[7] as u32)));
    }

    // NAT64 well-known prefix (`64:ff9b::/96`, RFC 6052)
    if s[0] == 0x0064 && s[1] == 0xff9b && s[2..6] == [0, 0, 0, 0] {
        return Some(Ipv4Addr::from(((s[6] as u32) << 16) | (s[7] as u32)));
    }

    // NAT64 local-use prefix (`64:ff9b:1::/48`, RFC 8215)
    if s[0] == 0x0064 && s[1] == 0xff9b && s[2] == 0x0001 {
        return Some(Ipv4Addr::from(((s[6] as u32) << 16) | (s[7] as u32)));
    }

    // 6to4 (`2002::/16`, RFC 3056): embedded IPv4 in segments[1..3]
    if s[0] == 0x2002 {
        return Some(Ipv4Addr::from(((s[1] as u32) << 16) | (s[2] as u32)));
    }

    // Teredo (`2001:0000::/32`, RFC 4380): client IPv4 is bitwise NOT of segments[6..8]
    if s[0] == 0x2001 && s[1] == 0x0000 {
        return Some(Ipv4Addr::from(!(((s[6] as u32) << 16) | (s[7] as u32))));
    }

    None
}

fn is_ipv6_tunnel_or_local_nat64(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    // NAT64 local-use (`64:ff9b:1::/48`), Teredo (`2001::/32`), 6to4 (`2002::/16`)
    (s[0] == 0x0064 && s[1] == 0xff9b && s[2] == 0x0001)
        || (s[0] == 0x2001 && s[1] == 0x0000)
        || s[0] == 0x2002
}

fn canonicalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => match extract_embedded_ipv4(v6) {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(v6),
        },
        IpAddr::V4(v4) => IpAddr::V4(v4),
    }
}

fn is_link_local_or_metadata_v4(ip: Ipv4Addr) -> bool {
    // 169.254.0.0/16 (AWS/GCP/Azure/DigitalOcean/Oracle IMDS 169.254.169.254)
    // 100.100.100.200 (Alibaba Cloud IMDS)
    ip.is_link_local() || ip == Ipv4Addr::new(100, 100, 100, 200)
}

fn is_link_local_or_metadata_v6(ip: Ipv6Addr) -> bool {
    // fe80::/10 (link-local)
    // fd00:ec2::254 (AWS IPv6 IMDS)
    (ip.segments()[0] & 0xffc0) == 0xfe80
        || ip == Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254)
}

fn is_link_local_or_metadata_ip(ip: IpAddr) -> bool {
    if let IpAddr::V6(v6) = ip {
        if is_link_local_or_metadata_v6(v6) {
            return true;
        }
        // Teredo also embeds the Teredo server IPv4 in segments[2..4]; block if
        // either the client or server embedded IPv4 is link-local/metadata.
        let s = v6.segments();
        if s[0] == 0x2001 && s[1] == 0x0000 {
            let server_v4 = Ipv4Addr::from(((s[2] as u32) << 16) | (s[3] as u32));
            if is_link_local_or_metadata_v4(server_v4) {
                return true;
            }
        }
    }
    match canonicalize_ip(ip) {
        IpAddr::V4(v4) => is_link_local_or_metadata_v4(v4),
        IpAddr::V6(v6) => is_link_local_or_metadata_v6(v6),
    }
}

fn is_non_public_v4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    let is_cgnat = octets[0] == 100 && (octets[1] & 0b1100_0000) == 64; // 100.64.0.0/10
    let is_this_network = octets[0] == 0; // 0.0.0.0/8
    let is_benchmark = octets[0] == 198 && (octets[1] == 18 || octets[1] == 19); // 198.18.0.0/15
    let is_reserved = octets[0] >= 240; // 240.0.0.0/4 + broadcast

    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || is_cgnat
        || is_this_network
        || is_benchmark
        || is_reserved
}

fn is_non_public_v6(ip: Ipv6Addr) -> bool {
    let seg0 = ip.segments()[0];
    let is_ula = (seg0 & 0xfe00) == 0xfc00; // fc00::/7
    let is_link_local = is_link_local_or_metadata_v6(ip);
    let is_documentation = seg0 == 0x2001 && ip.segments()[1] == 0x0db8; // 2001:db8::/32
    let is_transition_tunnel = is_ipv6_tunnel_or_local_nat64(ip);

    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || is_ula
        || is_link_local
        || is_documentation
        || is_transition_tunnel
}

fn is_internal_or_non_public_ip(ip: IpAddr) -> bool {
    if let IpAddr::V6(v6) = ip {
        if is_ipv6_tunnel_or_local_nat64(v6) {
            return true;
        }
    }
    match canonicalize_ip(ip) {
        IpAddr::V4(v4) => is_non_public_v4(v4),
        IpAddr::V6(v6) => is_non_public_v6(v6),
    }
}

fn validate_ip_addr(ip: IpAddr, allow_local_network: bool) -> Result<(), AppError> {
    if is_link_local_or_metadata_ip(ip) {
        return Err(AppError::localized(
            "usage_script.ip_link_local_blocked",
            format!("禁止访问链路本地或云元数据地址: {ip}"),
            format!("Access to link-local or cloud metadata address is forbidden: {ip}"),
        ));
    }

    let canonical = canonicalize_ip(ip);
    let is_always_invalid = match canonical {
        IpAddr::V4(v4) => v4.is_unspecified() || v4.is_multicast() || v4.is_broadcast(),
        IpAddr::V6(v6) => v6.is_unspecified() || v6.is_multicast(),
    };
    if is_always_invalid {
        return Err(AppError::localized(
            "usage_script.ip_invalid",
            format!("禁止访问无效或广播/多播地址: {ip}"),
            format!("Access to unspecified, multicast, or broadcast address is forbidden: {ip}"),
        ));
    }

    if !allow_local_network && is_internal_or_non_public_ip(ip) {
        return Err(AppError::localized(
            "usage_script.ip_private_blocked",
            format!("禁止访问本机或私网地址 {ip}（如需访问局域网服务，请显式启用本地网络访问）"),
            format!("Access to loopback or private IP {ip} is blocked unless local network access is explicitly enabled"),
        ));
    }

    Ok(())
}

fn validate_hostname_policy(host: &str, allow_local_network: bool) -> Result<(), AppError> {
    let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if normalized.is_empty() {
        return Err(AppError::localized(
            "usage_script.hostname_empty",
            "主机名不能为空",
            "Hostname cannot be empty",
        ));
    }

    // Cloud metadata hostnames are always forbidden even with local network opt-in.
    if normalized == "metadata.google.internal"
        || normalized == "metadata.goog"
        || normalized.ends_with(".metadata.google.internal")
    {
        return Err(AppError::localized(
            "usage_script.metadata_host_blocked",
            format!("禁止访问云元数据主机: {host}"),
            format!("Access to cloud metadata hostname is forbidden: {host}"),
        ));
    }

    // If host is an IP literal (including bracketed IPv6), enforce IP policy directly.
    let unbracketed = normalized
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(&normalized);
    if let Ok(ip) = unbracketed.parse::<IpAddr>() {
        return validate_ip_addr(ip, allow_local_network);
    }

    if !allow_local_network
        && (normalized == "localhost"
            || normalized.ends_with(".localhost")
            || normalized.ends_with(".local")
            || normalized.ends_with(".internal"))
    {
        return Err(AppError::localized(
            "usage_script.local_host_blocked",
            format!("禁止访问本机或内网域名 {host}（如需访问局域网服务，请显式启用本地网络访问）"),
            format!("Access to local or internal hostname {host} is blocked unless local network access is explicitly enabled"),
        ));
    }

    Ok(())
}

fn validate_url_host_policy(parsed: &Url, allow_local_network: bool) -> Result<(), AppError> {
    match parsed.host() {
        Some(Host::Ipv4(ip)) => validate_ip_addr(IpAddr::V4(ip), allow_local_network),
        Some(Host::Ipv6(ip)) => validate_ip_addr(IpAddr::V6(ip), allow_local_network),
        Some(Host::Domain(domain)) => validate_hostname_policy(domain, allow_local_network),
        None => Err(AppError::localized(
            "usage_script.hostname_missing",
            "URL 必须包含有效的主机名",
            "URL must include a valid hostname",
        )),
    }
}

/// 验证 base_url 的基本安全性
fn validate_base_url(base_url: &str, allow_local_network: bool) -> Result<(), AppError> {
    if base_url.trim().is_empty() {
        return Err(AppError::localized(
            "usage_script.base_url_empty",
            "base_url 不能为空",
            "base_url cannot be empty",
        ));
    }

    // 解析 URL
    let parsed_url = Url::parse(base_url).map_err(|e| {
        AppError::localized(
            "usage_script.base_url_invalid",
            format!("无效的 base_url: {e}"),
            format!("Invalid base_url: {e}"),
        )
    })?;

    if !matches!(parsed_url.scheme(), "http" | "https") {
        return Err(AppError::localized(
            "usage_script.base_url_scheme_invalid",
            format!("不支持的 base_url 协议: {}", parsed_url.scheme()),
            format!("Unsupported base_url scheme: {}", parsed_url.scheme()),
        ));
    }

    // 默认强制 HTTPS（含 localhost）；仅当显式开启本地网络 opt-in 时允许 HTTP
    if parsed_url.scheme() != "https" && !allow_local_network {
        return Err(AppError::localized(
            "usage_script.base_url_https_required",
            "base_url 必须使用 HTTPS 协议",
            "base_url must use HTTPS",
        ));
    }

    validate_url_host_policy(&parsed_url, allow_local_network)?;
    Ok(())
}

fn should_validate_base_url(_base_url: &str, is_custom_template: bool) -> bool {
    !is_custom_template
}

/// 验证请求 URL 是否安全（HTTPS 强制 + 同源检查 + 私网/元数据 IP 检查）
fn validate_request_url(
    request_url: &str,
    base_url: &str,
    is_custom_template: bool,
    allow_local_network: bool,
) -> Result<(), AppError> {
    // 解析请求 URL
    let parsed_request = Url::parse(request_url).map_err(|e| {
        AppError::localized(
            "usage_script.request_url_invalid",
            format!("无效的请求 URL: {e}"),
            format!("Invalid request URL: {e}"),
        )
    })?;

    // 仅允许 HTTP / HTTPS 协议
    if !matches!(parsed_request.scheme(), "http" | "https") {
        return Err(AppError::localized(
            "usage_script.request_scheme_invalid",
            format!("不支持的请求协议: {}", parsed_request.scheme()),
            format!("Unsupported request scheme: {}", parsed_request.scheme()),
        ));
    }

    // 校验主机名与字面量 IP 策略（含回环/私网/链路本地/云元数据）
    validate_url_host_policy(&parsed_request, allow_local_network)?;

    // 默认强制 HTTPS（包含自定义模板与回环地址）；仅显式开启本地网络 opt-in 时允许 HTTP
    if parsed_request.scheme() != "https" && !allow_local_network {
        return Err(AppError::localized(
            "usage_script.request_https_required",
            "请求 URL 必须使用 HTTPS 协议",
            "Request URL must use HTTPS",
        ));
    }

    // 非自定义模板模式下，base_url 不能为空且请求必须与 base_url 同源
    if !is_custom_template {
        if base_url.trim().is_empty() {
            return Err(AppError::localized(
                "usage_script.base_url_empty",
                "base_url 不能为空",
                "base_url cannot be empty",
            ));
        }

        // 解析 base URL
        let parsed_base = Url::parse(base_url).map_err(|e| {
            AppError::localized(
                "usage_script.base_url_invalid",
                format!("无效的 base_url: {e}"),
                format!("Invalid base_url: {e}"),
            )
        })?;

        // 核心安全检查：必须与 base_url 同源（相同域名和端口）
        if parsed_request.host_str() != parsed_base.host_str() {
            return Err(AppError::localized(
                "usage_script.request_host_mismatch",
                format!(
                    "请求域名 {} 与 base_url 域名 {} 不匹配（必须是同源请求）",
                    parsed_request.host_str().unwrap_or("unknown"),
                    parsed_base.host_str().unwrap_or("unknown")
                ),
                format!(
                    "Request host {} must match base_url host {} (same-origin required)",
                    parsed_request.host_str().unwrap_or("unknown"),
                    parsed_base.host_str().unwrap_or("unknown")
                ),
            ));
        }

        // 检查端口是否匹配（考虑默认端口）
        // 使用 port_or_known_default() 会自动处理默认端口（http->80, https->443）
        match (
            parsed_request.port_or_known_default(),
            parsed_base.port_or_known_default(),
        ) {
            (Some(request_port), Some(base_port)) if request_port == base_port => {
                // 端口匹配，继续执行
            }
            (Some(request_port), Some(base_port)) => {
                return Err(AppError::localized(
                    "usage_script.request_port_mismatch",
                    format!("请求端口 {request_port} 必须与 base_url 端口 {base_port} 匹配"),
                    format!("Request port {request_port} must match base_url port {base_port}"),
                ));
            }
            _ => {
                // 理论上不会发生，因为 port_or_known_default() 应该总是返回 Some
                return Err(AppError::localized(
                    "usage_script.request_port_unknown",
                    "无法确定端口号",
                    "Unable to determine port number",
                ));
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_https_bypass_prevention() {
        // 非本地域名的 HTTP 应该被拒绝
        let result = validate_base_url("http://127.0.0.1.evil.com/api", false);
        assert!(
            result.is_err(),
            "Should reject HTTP for non-localhost domains"
        );
        // 默认情况下本机 HTTP 也应该被拒绝
        assert!(validate_base_url("http://127.0.0.1:8080/api", false).is_err());
        assert!(validate_base_url("http://localhost:8080/api", false).is_err());
    }

    #[test]
    fn test_custom_template_allows_http_lan_request_with_different_base_url() {
        assert!(
            !should_validate_base_url("http://10.37.192.156:8090/anthropic", true),
            "Custom scripts should not validate an unused provider base_url fallback"
        );
        assert!(
            should_validate_base_url("", false),
            "Non-custom scripts must validate (and reject) an empty base_url"
        );

        // Denied by default without explicit local network opt-in
        let denied = validate_request_url(
            "http://10.37.192.156:18344/user/balance",
            "http://10.37.192.156:8090/anthropic",
            true,
            false,
        );
        assert!(
            denied.is_err(),
            "Custom usage scripts must not reach HTTP LAN endpoints by default"
        );

        // Allowed when user explicitly opts into local network access
        let allowed = validate_request_url(
            "http://10.37.192.156:18344/user/balance",
            "http://10.37.192.156:8090/anthropic",
            true,
            true,
        );
        assert!(
            allowed.is_ok(),
            "Custom usage scripts should reach HTTP LAN endpoints when allow_local_network=true"
        );
    }

    #[test]
    fn test_ssrf_blocks_empty_base_url_loopback_private_metadata_and_ipv4_mapped_ipv6() {
        // Empty base_url must fail for non-custom templates
        assert!(validate_request_url("https://api.example.com/v1", "", false, false).is_err());

        // Loopback, RFC1918, ULA, IPv4-mapped/compatible/NAT64/Teredo/6to4, and cloud metadata blocked by default
        let blocked_default = [
            "http://127.0.0.1:15721/v1",
            "https://127.0.0.1:15721/v1",
            "https://localhost/v1",
            "https://[::1]/v1",
            "https://10.0.0.1/v1",
            "https://172.16.0.1/v1",
            "https://192.168.1.1/v1",
            "https://[fc00::1]/v1",
            "https://[::ffff:127.0.0.1]/v1",
            "https://[::ffff:169.254.169.254]/latest/meta-data/",
            "https://[::127.0.0.1]/v1",
            "https://[::169.254.169.254]/latest/meta-data/",
            "https://[64:ff9b::127.0.0.1]/v1",
            "https://[64:ff9b::169.254.169.254]/latest/meta-data/",
            "https://[64:ff9b:1::127.0.0.1]/v1",
            "https://[64:ff9b:1::1]/v1",
            "https://[2001:0000:4136:e378:8000:63bf:5601:5601]/v1",
            "https://[2001:0000:4136:e378:8000:63bf:3fff:fdd2]/v1",
            "https://[2002:7f00:0001::1]/v1",
            "https://[2002:a9fe:a9fe::1]/v1",
            "http://169.254.169.254/latest/meta-data/",
            "https://169.254.169.254/latest/meta-data/",
            "http://100.100.100.200/latest/meta-data/",
            "https://[fd00:ec2::254]/latest/meta-data/",
            "https://[fe80::1]/v1",
            "https://metadata.google.internal/computeMetadata/v1/",
            "https://internal.local/api",
        ];
        for url in blocked_default {
            assert!(
                validate_request_url(url, "", true, false).is_err(),
                "expected URL to be rejected by default: {url}"
            );
        }

        // Link-local and cloud metadata (including IPv6 transition encodings, Alibaba IMDS, and AWS IPv6 IMDS)
        // MUST remain blocked even when allow_local_network=true
        let always_blocked = [
            "http://169.254.169.254/latest/meta-data/",
            "https://169.254.169.254/latest/meta-data/",
            "http://100.100.100.200/latest/meta-data/",
            "https://100.100.100.200/latest/meta-data/",
            "https://[fd00:ec2::254]/latest/meta-data/",
            "http://[fd00:ec2::254]/latest/meta-data/",
            "https://[::ffff:169.254.169.254]/latest/meta-data/",
            "https://[::ffff:100.100.100.200]/latest/meta-data/",
            "https://[::169.254.169.254]/latest/meta-data/",
            "https://[::100.100.100.200]/latest/meta-data/",
            "https://[64:ff9b::169.254.169.254]/latest/meta-data/",
            "https://[64:ff9b::100.100.100.200]/latest/meta-data/",
            "https://[64:ff9b:1::169.254.169.254]/latest/meta-data/",
            "https://[2001:0000:4136:e378:8000:63bf:5601:5601]/latest/meta-data/",
            "https://[2002:a9fe:a9fe::1]/latest/meta-data/",
            "https://[fe80::1]/v1",
            "https://metadata.google.internal/computeMetadata/v1/",
        ];
        for url in always_blocked {
            assert!(
                validate_request_url(url, "", true, true).is_err(),
                "metadata/link-local URL must remain blocked even with allow_local_network=true: {url}"
            );
        }

        // Legitimate NAT64 well-known prefix embedding a public IPv4 remains allowed
        assert!(
            validate_request_url("https://[64:ff9b::93.184.216.34]/v1", "", true, false).is_ok(),
            "NAT64 with public IPv4 should be allowed"
        );

        // DNS rebinding / resolved IP filtering
        let rebind_addrs = vec![
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)), 443),
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 443),
        ];
        assert!(
            filter_resolved_socket_addrs(rebind_addrs, false).is_err(),
            "mixed public + loopback DNS answer must be rejected"
        );

        let metadata_addrs = vec![SocketAddr::new(
            IpAddr::V6("::ffff:169.254.169.254".parse().unwrap()),
            443,
        )];
        assert!(
            filter_resolved_socket_addrs(metadata_addrs, true).is_err(),
            "IPv4-mapped metadata IP must be rejected even with allow_local_network=true"
        );

        let public_addrs = vec![SocketAddr::new(
            IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)),
            443,
        )];
        assert_eq!(
            filter_resolved_socket_addrs(public_addrs.clone(), false).unwrap(),
            public_addrs
        );
    }

    #[test]
    fn test_port_comparison() {
        // 测试端口比较逻辑是否正确处理默认端口和显式端口

        // 测试用例：(base_url, request_url, should_match)
        let test_cases = vec![
            // HTTPS默认端口测试
            (
                "https://api.example.com",
                "https://api.example.com/v1/test",
                true,
            ),
            (
                "https://api.example.com",
                "https://api.example.com:443/v1/test",
                true,
            ),
            (
                "https://api.example.com:443",
                "https://api.example.com/v1/test",
                true,
            ),
            (
                "https://api.example.com:443",
                "https://api.example.com:443/v1/test",
                true,
            ),
            // 端口不匹配测试
            (
                "https://api.example.com",
                "https://api.example.com:8443/v1/test",
                false,
            ),
            (
                "https://api.example.com:443",
                "https://api.example.com:8443/v1/test",
                false,
            ),
        ];

        for (base_url, request_url, should_match) in test_cases {
            let result = validate_request_url(request_url, base_url, false, false);

            if should_match {
                assert!(
                    result.is_ok(),
                    "应该匹配的URL被拒绝: base_url={}, request_url={}, error={}",
                    base_url,
                    request_url,
                    result.unwrap_err()
                );
            } else {
                assert!(
                    result.is_err(),
                    "应该不匹配的URL被允许: base_url={}, request_url={}",
                    base_url,
                    request_url
                );
            }
        }
    }

    #[test]
    fn infinite_loop_usage_script_is_interrupted_before_blocking_the_backend() {
        // 用量脚本来自不可信输入（deeplink / 同步导入的 DB 行），必须限制 CPU 时间，
        // 否则 `while(true)` 会挂死执行线程（DoS）。
        let script = r#"
            (function(){
                while (true) { Math.sqrt(Math.random()); }
            })();
            ({ request: { url: "https://example.com", method: "GET" } })
        "#;

        let start = std::time::Instant::now();
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("tokio runtime for test")
            .block_on(execute_usage_script(
                script,
                "sk-test",
                "https://api.example.com",
                30,
                None,
                None,
                None,
            ));
        let elapsed = start.elapsed();

        assert!(
            result.is_err(),
            "infinite loop script must be rejected, got: {result:?}"
        );
        // 必须明显短于无限等待；留足余量避免 CI 抖动，但应远小于 30 秒网络超时。
        assert!(
            elapsed < std::time::Duration::from_secs(15),
            "interruption took too long: {elapsed:?}"
        );
    }

    #[test]
    fn script_substitutions_are_treated_as_literal_data_in_quickjs() {
        let script = r#"({
            request: {
                url: "{{baseUrl}}/v1/usage",
                method: "GET",
                headers: {
                    "Authorization": "Bearer {{apiKey}}",
                    "X-Single": '{{accessToken}}',
                    "X-Template": `user:{{userId}}`
                },
                body: JSON.stringify({ query: ["{{apiKey}}"] })
            },
            extractor: function(response) { return response; }
        })"#;

        let special_api_key = r#"sk-"quoted"\line1
line2-{{baseUrl}}"#;
        let special_access_token = "tok-'single'\\end";
        let special_user_id = "uid-`${1+1}`";
        let base_url = "https://api.example.com";

        let variables = UsageVariables {
            api_key: special_api_key,
            base_url,
            access_token: Some(special_access_token),
            user_id: Some(special_user_id),
        };

        let runtime = Runtime::new().expect("quickjs runtime");
        let context = Context::full(&runtime).expect("quickjs context");
        let request_json: String = context.with(|ctx| {
            let config: rquickjs::Object = ctx.eval(script).expect("valid script");
            let request: rquickjs::Object = config.get("request").expect("request object");
            ctx.json_stringify(request)
                .expect("stringify")
                .expect("non-none json")
                .get()
                .expect("string")
        });

        let mut parsed: RequestConfig =
            serde_json::from_str(&request_json).expect("deserialize request config");
        assert_eq!(parsed.url, "{{baseUrl}}/v1/usage");
        variables.expand_request(&mut parsed);
        assert_eq!(parsed.url, "https://api.example.com/v1/usage");
        assert_eq!(
            parsed.headers.get("Authorization").map(String::as_str),
            Some(format!("Bearer {special_api_key}").as_str())
        );
        assert_eq!(
            parsed.headers.get("X-Single").map(String::as_str),
            Some(special_access_token)
        );
        assert_eq!(
            parsed.headers.get("X-Template").map(String::as_str),
            Some("user:uid-`${1+1}`")
        );
        let body: Value = serde_json::from_str(parsed.body.as_deref().unwrap()).unwrap();
        assert_eq!(body["query"][0], special_api_key);
    }

    #[test]
    fn bound_usage_values_are_available_as_data_and_mark_typed_mode() {
        let runtime = Runtime::new().expect("quickjs runtime");
        let context = Context::full(&runtime).expect("quickjs context");
        let variables = UsageVariables {
            api_key: "example-{{baseUrl}}-key",
            base_url: "https://api.example.test",
            user_id: None,
            access_token: None,
        };
        context.with(|ctx| {
            let accessed = variables.bind(&ctx).expect("bind values");
            assert!(!accessed.get());
            let key: String = ctx.eval("usage.apiKey").expect("read bound string");
            assert_eq!(key, variables.api_key);
            assert!(accessed.get());
        });
    }

    #[test]
    fn redirects_require_the_original_scheme_host_and_effective_port() {
        let initial = Url::parse("https://api.example.test/v1").unwrap();
        for (destination, expected) in [
            ("https://api.example.test:443/final", true),
            ("https://api.example.test:8443/final", false),
            ("http://api.example.test/final", false),
            ("https://quota.example.test/final", false),
        ] {
            assert_eq!(
                is_same_redirect_origin(Some(&initial), &Url::parse(destination).unwrap()),
                expected,
                "{destination}"
            );
        }
    }

    #[tokio::test]
    async fn usage_script_redirects_enforce_requested_destination_policy() {
        use axum::{http::StatusCode, response::Redirect, routing::get, Router};
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };

        let target_hits = Arc::new(AtomicUsize::new(0));
        let target_app = Router::new().route(
            "/secret",
            get({
                let target_hits = target_hits.clone();
                move || {
                    let target_hits = target_hits.clone();
                    async move {
                        target_hits.fetch_add(1, Ordering::SeqCst);
                        r#"{"isValid":true}"#
                    }
                }
            }),
        );
        let target_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind target listener");
        let target_addr = target_listener.local_addr().expect("target addr");
        let target_handle = tokio::spawn(async move {
            axum::serve(target_listener, target_app)
                .await
                .expect("serve target");
        });

        let redirect_target = format!("http://{target_addr}/secret");
        let origin_app = Router::new()
            .route(
                "/same-origin-redirect",
                get(|| async { Redirect::temporary("/final") }),
            )
            .route(
                "/final",
                get(|| async { r#"{"isValid":true,"remaining":42}"# }),
            )
            .route(
                "/cross-origin-redirect",
                get({
                    let redirect_target = redirect_target.clone();
                    move || {
                        let redirect_target = redirect_target.clone();
                        async move {
                            (
                                StatusCode::TEMPORARY_REDIRECT,
                                [(axum::http::header::LOCATION, redirect_target)],
                            )
                        }
                    }
                }),
            );
        let origin_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind origin listener");
        let origin_addr = origin_listener.local_addr().expect("origin addr");
        let origin_handle = tokio::spawn(async move {
            axum::serve(origin_listener, origin_app)
                .await
                .expect("serve origin");
        });

        let base_url = format!("http://{origin_addr}");

        // Loopback HTTP is rejected by default without allow_local_network=true.
        let allowed_req = RequestConfig {
            url: format!("{base_url}/same-origin-redirect"),
            method: "GET".to_string(),
            headers: HashMap::new(),
            body: None,
        };
        assert!(
            send_http_request(&allowed_req, 5, &base_url, false, false)
                .await
                .is_err(),
            "loopback HTTP must be rejected by default"
        );

        // Same-origin redirect should succeed when allow_local_network=true.
        let ok_body = send_http_request(&allowed_req, 5, &base_url, false, true)
            .await
            .expect("same-origin redirect should be allowed with opt-in");
        assert!(ok_body.contains("42"));

        // Redirect to a different origin (different port) must be rejected by the destination policy.
        let blocked_req = RequestConfig {
            url: format!("{base_url}/cross-origin-redirect"),
            method: "GET".to_string(),
            headers: HashMap::new(),
            body: None,
        };
        let err = send_http_request(&blocked_req, 5, &base_url, false, true)
            .await
            .expect_err("cross-origin redirect must be rejected");
        assert!(
            err.to_string().contains("端口") || err.to_string().contains("port"),
            "unexpected error: {err}"
        );
        assert_eq!(
            target_hits.load(Ordering::SeqCst),
            0,
            "disallowed redirect target must never be contacted"
        );

        origin_handle.abort();
        target_handle.abort();
    }

    #[tokio::test]
    async fn allow_local_network_still_bypasses_global_proxy() {
        use axum::{routing::get, Router};
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };

        struct RestoreGlobalProxy(Option<String>);
        impl Drop for RestoreGlobalProxy {
            fn drop(&mut self) {
                let _ = crate::proxy::http_client::apply_proxy(self.0.as_deref());
            }
        }

        let proxy_hits = Arc::new(AtomicUsize::new(0));
        let proxy_app = Router::new().fallback(get({
            let proxy_hits = proxy_hits.clone();
            move || {
                let proxy_hits = proxy_hits.clone();
                async move {
                    proxy_hits.fetch_add(1, Ordering::SeqCst);
                    r#"{"isValid":true}"#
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

        let local_app = Router::new().route("/ok", get(|| async { r#"{"isValid":true}"# }));
        let local_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind local target");
        let local_addr = local_listener.local_addr().expect("local addr");
        let local_handle = tokio::spawn(async move {
            let _ = axum::serve(local_listener, local_app).await;
        });

        let previous_proxy = crate::proxy::http_client::get_current_proxy_url();
        let _restore = RestoreGlobalProxy(previous_proxy);
        let proxy_url = format!("http://{proxy_addr}");
        crate::proxy::http_client::apply_proxy(Some(&proxy_url)).expect("apply mock global proxy");

        // Even with allow_local_network = true, a non-resolving hostname must NOT be
        // delegated to the configured global proxy (which would bypass ValidatedDnsResolver
        // and allow reaching cloud metadata endpoints).
        let remote_req = RequestConfig {
            url: "http://metadata-rebind.invalid/latest/meta-data/".to_string(),
            method: "GET".to_string(),
            headers: HashMap::new(),
            body: None,
        };
        let remote_res = send_http_request(&remote_req, 5, "", true, true).await;
        assert!(
            remote_res.is_err(),
            "request must fail local DNS resolution instead of being routed via global proxy"
        );
        assert_eq!(
            proxy_hits.load(Ordering::SeqCst),
            0,
            "global proxy must never be contacted even when allow_local_network=true"
        );

        // Direct loopback access with allow_local_network = true still works without the proxy.
        let local_base = format!("http://{local_addr}");
        let local_req = RequestConfig {
            url: format!("{local_base}/ok"),
            method: "GET".to_string(),
            headers: HashMap::new(),
            body: None,
        };
        let local_body = send_http_request(&local_req, 5, &local_base, false, true)
            .await
            .expect("direct loopback request should succeed with allow_local_network=true");
        assert!(local_body.contains("isValid"));
        assert_eq!(
            proxy_hits.load(Ordering::SeqCst),
            0,
            "loopback request must connect directly rather than via global proxy"
        );

        proxy_handle.abort();
        local_handle.abort();
    }

    #[tokio::test]
    async fn read_response_text_with_limit_enforces_exact_content_length_chunked_and_non_2xx() {
        use axum::{
            body::Body,
            http::{header, StatusCode},
            response::Response,
            routing::get,
            Router,
        };
        use futures::stream;

        const TEST_LIMIT: usize = 64;

        let app = Router::new()
            .route("/exact", get(|| async { "a".repeat(TEST_LIMIT) }))
            .route(
                "/too-large-cl",
                get(|| async { "b".repeat(TEST_LIMIT + 1) }),
            )
            .route(
                "/too-large-chunked",
                get(|| async {
                    let chunks: Vec<Result<bytes::Bytes, std::io::Error>> = vec![
                        Ok(bytes::Bytes::from(vec![b'c'; 40])),
                        Ok(bytes::Bytes::from(vec![b'c'; 40])),
                    ];
                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from_stream(stream::iter(chunks)))
                        .unwrap()
                }),
            )
            .route(
                "/too-large-500",
                get(|| async {
                    Response::builder()
                        .status(StatusCode::INTERNAL_SERVER_ERROR)
                        .header(header::CONTENT_TYPE, "text/plain")
                        .body(Body::from("e".repeat(TEST_LIMIT + 10)))
                        .unwrap()
                }),
            );

        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind test server");
        let addr = listener.local_addr().expect("local addr");
        let server_handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("client");
        let base = format!("http://{addr}");

        // 1. Exact limit succeeds
        let resp = client.get(format!("{base}/exact")).send().await.unwrap();
        let text = read_response_text_with_limit(resp, TEST_LIMIT)
            .await
            .expect("exact limit should succeed");
        assert_eq!(text.len(), TEST_LIMIT);

        // 2. Rejected up front via Content-Length
        let resp = client
            .get(format!("{base}/too-large-cl"))
            .send()
            .await
            .unwrap();
        let err = read_response_text_with_limit(resp, TEST_LIMIT)
            .await
            .expect_err("Content-Length over limit must fail");
        assert!(
            matches!(
                err,
                AppError::Localized {
                    key: "usage_script.response_too_large",
                    ..
                }
            ),
            "expected usage_script.response_too_large, got {err:?}"
        );

        // 3. Chunked response without Content-Length exceeding limit
        let resp = client
            .get(format!("{base}/too-large-chunked"))
            .send()
            .await
            .unwrap();
        assert!(resp.content_length().is_none());
        let err = read_response_text_with_limit(resp, TEST_LIMIT)
            .await
            .expect_err("chunked overflow must fail");
        assert!(
            matches!(
                err,
                AppError::Localized {
                    key: "usage_script.response_too_large",
                    ..
                }
            ),
            "expected usage_script.response_too_large, got {err:?}"
        );

        // 4. Oversized non-2xx response is also bounded
        let resp = client
            .get(format!("{base}/too-large-500"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let err = read_response_text_with_limit(resp, TEST_LIMIT)
            .await
            .expect_err("oversized non-2xx must fail");
        assert!(
            matches!(
                err,
                AppError::Localized {
                    key: "usage_script.response_too_large",
                    ..
                }
            ),
            "expected usage_script.response_too_large, got {err:?}"
        );

        server_handle.abort();
    }

    #[tokio::test]
    async fn execute_and_format_folds_response_too_large_as_non_retriable() {
        use axum::{routing::get, Router};

        let oversized_body = "x".repeat(MAX_USAGE_RESPONSE_BYTES + 1);
        let app = Router::new().route(
            "/huge",
            get(move || {
                let body = oversized_body.clone();
                async move { body }
            }),
        );
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server_handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let base_url = format!("http://{addr}");
        let script = r#"({
            request: { url: "{{baseUrl}}/huge", method: "GET" },
            extractor: function(response) { return { isValid: true }; }
        })"#;

        let result = crate::services::provider::usage::execute_and_format_usage_result(
            script, "sk-test", &base_url, 5, None, None, None, true,
        )
        .await
        .expect("response_too_large must fold into Ok(UsageResult { success: false })");
        assert!(!result.success);
        assert!(result.error.is_some());

        server_handle.abort();
    }
}
