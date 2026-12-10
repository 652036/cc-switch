use regex::{Captures, Regex};
use rquickjs::object::Accessor;
use rquickjs::{Context, Function, Runtime};
use serde_json::Value;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::LazyLock;
use url::{Host, Url};

use crate::error::AppError;

/// 执行用量查询脚本
pub async fn execute_usage_script(
    script_code: &str,
    api_key: &str,
    base_url: &str,
    timeout_secs: u64,
    access_token: Option<&str>,
    user_id: Option<&str>,
    template_type: Option<&str>,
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

    // 2. 验证 base_url 的安全性（仅当提供了 base_url 时）
    // 自定义模板模式下，用户可能不使用模板变量，而是直接在脚本中写完整 URL
    if should_validate_base_url(base_url, is_custom_template) {
        validate_base_url(base_url)?;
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

    // 5. 验证请求 URL（HTTPS 强制 + 同源检查）
    validate_request_url(&request.url, base_url, is_custom_template)?;

    // 6. 发送 HTTP 请求（重定向目标同样受请求目标策略约束）
    let response_data =
        send_http_request(&request, timeout_secs, base_url, is_custom_template).await?;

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
) -> Result<String, AppError> {
    // 每次重定向都必须重新通过请求目标策略校验，防止 3xx 绕过 HTTPS / 同源限制
    let redirect_base_url = base_url.to_string();
    let redirect_policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 10 {
            return attempt.error(std::io::Error::other("Too many redirects"));
        }
        if let Err(err) = validate_request_url(
            attempt.url().as_str(),
            &redirect_base_url,
            is_custom_template,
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
    let client = crate::proxy::http_client::build_client_with_redirect_policy(redirect_policy)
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
    let text = resp.text().await.map_err(|e| {
        AppError::localized(
            "usage_script.read_response_failed",
            format!("读取响应失败: {e}"),
            format!("Failed to read response: {e}"),
        )
    })?;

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

/// 验证 base_url 的基本安全性
fn validate_base_url(base_url: &str) -> Result<(), AppError> {
    if base_url.is_empty() {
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

    let is_loopback = is_loopback_host(&parsed_url);

    // 必须是 HTTPS（允许 localhost 用于开发）
    if parsed_url.scheme() != "https" && !is_loopback {
        return Err(AppError::localized(
            "usage_script.base_url_https_required",
            "base_url 必须使用 HTTPS 协议（localhost 除外）",
            "base_url must use HTTPS (localhost allowed)",
        ));
    }

    // 检查主机名格式有效性
    let hostname = parsed_url.host_str().ok_or_else(|| {
        AppError::localized(
            "usage_script.base_url_hostname_missing",
            "base_url 必须包含有效的主机名",
            "base_url must include a valid hostname",
        )
    })?;

    // 基本的主机名格式检查
    if hostname.is_empty() {
        return Err(AppError::localized(
            "usage_script.base_url_hostname_empty",
            "base_url 主机名不能为空",
            "base_url hostname cannot be empty",
        ));
    }

    Ok(())
}

fn should_validate_base_url(base_url: &str, is_custom_template: bool) -> bool {
    !base_url.is_empty() && !is_custom_template
}

/// 验证请求 URL 是否安全（HTTPS 强制 + 同源检查）
fn validate_request_url(
    request_url: &str,
    base_url: &str,
    is_custom_template: bool,
) -> Result<(), AppError> {
    // 解析请求 URL
    let parsed_request = Url::parse(request_url).map_err(|e| {
        AppError::localized(
            "usage_script.request_url_invalid",
            format!("无效的请求 URL: {e}"),
            format!("Invalid request URL: {e}"),
        )
    })?;

    let is_request_loopback = is_loopback_host(&parsed_request);

    // 仅允许 HTTP / HTTPS 协议
    if !matches!(parsed_request.scheme(), "http" | "https") {
        return Err(AppError::localized(
            "usage_script.request_scheme_invalid",
            format!("不支持的请求协议: {}", parsed_request.scheme()),
            format!("Unsupported request scheme: {}", parsed_request.scheme()),
        ));
    }

    // 必须使用 HTTPS（允许 localhost 用于开发）
    // 自定义模板模式下，允许用户自行决定是否使用 HTTP（用户需自行承担安全风险）
    if !is_custom_template && parsed_request.scheme() != "https" && !is_request_loopback {
        return Err(AppError::localized(
            "usage_script.request_https_required",
            "请求 URL 必须使用 HTTPS 协议（localhost 除外）",
            "Request URL must use HTTPS (localhost allowed)",
        ));
    }

    // 如果提供了 base_url（非空），则进行同源检查
    // 🔧 自定义模板模式下，用户可以自由访问任意 HTTPS 域名，跳过同源检查
    if !base_url.is_empty() && !is_custom_template {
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

/// 判断 URL 是否指向本机（localhost / loopback）
fn is_loopback_host(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_https_bypass_prevention() {
        // 非本地域名的 HTTP 应该被拒绝
        let result = validate_base_url("http://127.0.0.1.evil.com/api");
        assert!(
            result.is_err(),
            "Should reject HTTP for non-localhost domains"
        );
    }

    #[test]
    fn test_custom_template_allows_http_lan_request_with_different_base_url() {
        assert!(
            !should_validate_base_url("http://10.37.192.156:8090/anthropic", true),
            "Custom scripts should not validate an unused provider base_url fallback"
        );

        let result = validate_request_url(
            "http://10.37.192.156:18344/user/balance",
            "http://10.37.192.156:8090/anthropic",
            true,
        );
        assert!(
            result.is_ok(),
            "Custom usage scripts should be able to call an explicit HTTP quota endpoint"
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
            let result = validate_request_url(request_url, base_url, false);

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

        // Same-origin redirect should succeed.
        let allowed_req = RequestConfig {
            url: format!("{base_url}/same-origin-redirect"),
            method: "GET".to_string(),
            headers: HashMap::new(),
            body: None,
        };
        let ok_body = send_http_request(&allowed_req, 5, &base_url, false)
            .await
            .expect("same-origin redirect should be allowed");
        assert!(ok_body.contains("42"));

        // Redirect to a different origin (different port) must be rejected by the destination policy.
        let blocked_req = RequestConfig {
            url: format!("{base_url}/cross-origin-redirect"),
            method: "GET".to_string(),
            headers: HashMap::new(),
            body: None,
        };
        let err = send_http_request(&blocked_req, 5, &base_url, false)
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
}
