//! 供应商连通性检查命令
//!
//! 注意：本检查只探测 base_url 是否可达，不发真实大模型请求，也不触碰故障转移
//! 熔断器（熔断器由真实转发流量驱动）。详见 `services::stream_check`。

use crate::app_config::AppType;
use crate::commands::copilot::CopilotAuthState;
use crate::error::AppError;
use crate::provider::Provider;
use crate::services::stream_check::{
    HealthStatus, StreamCheckConfig, StreamCheckResult, StreamCheckService,
};
use crate::store::AppState;
use futures::future::join_all;
use indexmap::IndexMap;
use std::collections::HashSet;
use std::sync::Arc;
use tauri::State;
use tokio::sync::Semaphore;

const MAX_CONCURRENT_STREAM_CHECKS: usize = 8;

/// 连通性检查（单个供应商）
#[tauri::command]
pub async fn stream_check_provider(
    state: State<'_, AppState>,
    copilot_state: State<'_, CopilotAuthState>,
    app_type: AppType,
    provider_id: String,
) -> Result<StreamCheckResult, AppError> {
    let config = state.db.get_stream_check_config()?;

    let providers = state.db.get_all_providers(app_type.as_str())?;
    let provider = providers
        .get(&provider_id)
        .ok_or_else(|| AppError::Message(format!("供应商 {provider_id} 不存在")))?;

    // Copilot 端点是动态的（随 OAuth token 解析），需预先取出 host 再探测；
    // 其余供应商传 None，由服务层从 settings_config 提取 base_url。无需鉴权。
    let base_url_override = resolve_copilot_base_url_override(provider, &copilot_state).await?;
    let result =
        StreamCheckService::check_with_retry(&app_type, provider, &config, base_url_override)
            .await?;

    // 记录日志
    let _ =
        state
            .db
            .save_stream_check_log(&provider_id, &provider.name, app_type.as_str(), &result);

    Ok(result)
}

/// 批量连通性检查
#[tauri::command]
pub async fn stream_check_all_providers(
    state: State<'_, AppState>,
    copilot_state: State<'_, CopilotAuthState>,
    app_type: AppType,
    proxy_targets_only: bool,
) -> Result<Vec<(String, StreamCheckResult)>, AppError> {
    let config = state.db.get_stream_check_config()?;
    let providers = state.db.get_all_providers(app_type.as_str())?;

    let allowed_ids: Option<HashSet<String>> = if proxy_targets_only {
        let mut ids = HashSet::new();
        if let Ok(Some(current_id)) = state.db.get_current_provider(app_type.as_str()) {
            ids.insert(current_id);
        }
        if let Ok(queue) = state.db.get_failover_queue(app_type.as_str()) {
            for item in queue {
                ids.insert(item.provider_id);
            }
        }
        Some(ids)
    } else {
        None
    };

    let checked = check_providers_concurrently(
        providers,
        allowed_ids.as_ref(),
        &app_type,
        &config,
        &copilot_state,
    )
    .await?;

    if !checked.is_empty() {
        let log_entries: Vec<(&str, &str, &str, &StreamCheckResult)> = checked
            .iter()
            .map(|(id, name, result)| (id.as_str(), name.as_str(), app_type.as_str(), result))
            .collect();
        let _ = state.db.save_stream_check_logs(&log_entries);
    }

    Ok(checked
        .into_iter()
        .map(|(id, _name, result)| (id, result))
        .collect())
}

async fn check_providers_concurrently(
    providers: IndexMap<String, Provider>,
    allowed_ids: Option<&HashSet<String>>,
    app_type: &AppType,
    config: &StreamCheckConfig,
    copilot_state: &CopilotAuthState,
) -> Result<Vec<(String, String, StreamCheckResult)>, AppError> {
    let eligible: Vec<(String, Provider)> = providers
        .into_iter()
        .filter(|(id, provider)| {
            // Official OAuth providers intentionally have no user-configured probe
            // target. Never turn their runtime adapter defaults into unauthenticated
            // network probes against first-party endpoints.
            if provider.category.as_deref() == Some("official") {
                return false;
            }
            if let Some(ids) = allowed_ids {
                if !ids.contains(id) {
                    return false;
                }
            }
            true
        })
        .collect();

    if eligible.is_empty() {
        return Ok(Vec::new());
    }

    let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_STREAM_CHECKS));
    let futures = eligible.into_iter().map(|(id, provider)| {
        let semaphore = Arc::clone(&semaphore);
        async move {
            let _permit = semaphore
                .acquire_owned()
                .await
                .map_err(|e| AppError::Message(format!("stream check semaphore closed: {e}")))?;

            let base_url_override =
                resolve_copilot_base_url_override(&provider, copilot_state).await?;
            let result = StreamCheckService::check_with_retry(
                app_type,
                &provider,
                config,
                base_url_override,
            )
            .await
            .unwrap_or_else(|e| StreamCheckResult {
                status: HealthStatus::Failed,
                success: false,
                message: e.to_string(),
                response_time_ms: None,
                http_status: None,
                model_used: String::new(),
                tested_at: chrono::Utc::now().timestamp(),
                retry_count: 0,
                error_category: None,
            });

            Ok::<(String, String, StreamCheckResult), AppError>((id, provider.name, result))
        }
    });

    let settled = join_all(futures).await;
    let mut results = Vec::with_capacity(settled.len());
    for item in settled {
        results.push(item?);
    }
    Ok(results)
}

/// 获取连通性检查配置
#[tauri::command]
pub fn get_stream_check_config(state: State<'_, AppState>) -> Result<StreamCheckConfig, AppError> {
    state.db.get_stream_check_config()
}

/// 保存连通性检查配置
#[tauri::command]
pub fn save_stream_check_config(
    state: State<'_, AppState>,
    config: StreamCheckConfig,
) -> Result<(), AppError> {
    state.db.save_stream_check_config(&config)
}

/// Copilot 供应商的 base_url 需要从 OAuth 管理器动态解析（按账号或默认端点）。
/// `is_full_url` 的供应商已是完整地址，无需解析。
async fn resolve_copilot_base_url_override(
    provider: &crate::provider::Provider,
    copilot_state: &CopilotAuthState,
) -> Result<Option<String>, AppError> {
    let is_copilot = is_copilot_provider(provider);
    let is_full_url = provider
        .meta
        .as_ref()
        .and_then(|meta| meta.is_full_url)
        .unwrap_or(false);

    if !is_copilot || is_full_url {
        return Ok(None);
    }

    let auth_manager = &copilot_state.0;
    let account_id = provider
        .meta
        .as_ref()
        .and_then(|meta| meta.managed_account_id_for("github_copilot"));

    let endpoint = match account_id.as_deref() {
        Some(id) => auth_manager.get_api_endpoint(id).await,
        None => auth_manager.get_default_api_endpoint().await,
    };

    Ok(Some(endpoint))
}

fn is_copilot_provider(provider: &crate::provider::Provider) -> bool {
    provider
        .meta
        .as_ref()
        .and_then(|meta| meta.provider_type.as_deref())
        == Some("github_copilot")
        || provider
            .settings_config
            .pointer("/env/ANTHROPIC_BASE_URL")
            .and_then(|value| value.as_str())
            .map(|url| url.contains("githubcopilot.com"))
            .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::is_copilot_provider;
    use crate::provider::{Provider, ProviderMeta};
    use serde_json::json;

    #[test]
    fn copilot_provider_detection_accepts_provider_type_or_base_url() {
        let typed_provider = Provider {
            id: "p1".to_string(),
            name: "typed".to_string(),
            settings_config: json!({}),
            website_url: None,
            category: None,
            created_at: None,
            sort_index: None,
            notes: None,
            meta: Some(ProviderMeta {
                provider_type: Some("github_copilot".to_string()),
                ..Default::default()
            }),
            icon: None,
            icon_color: None,
            in_failover_queue: false,
        };
        assert!(is_copilot_provider(&typed_provider));

        let url_provider = Provider {
            id: "p2".to_string(),
            name: "url".to_string(),
            settings_config: json!({
                "env": {
                    "ANTHROPIC_BASE_URL": "https://api.githubcopilot.com"
                }
            }),
            website_url: None,
            category: None,
            created_at: None,
            sort_index: None,
            notes: None,
            meta: None,
            icon: None,
            icon_color: None,
            in_failover_queue: false,
        };
        assert!(is_copilot_provider(&url_provider));
    }

    #[test]
    fn copilot_full_url_metadata_is_available_for_override_guard() {
        let provider = Provider {
            id: "p3".to_string(),
            name: "relay".to_string(),
            settings_config: json!({}),
            website_url: None,
            category: None,
            created_at: None,
            sort_index: None,
            notes: None,
            meta: Some(ProviderMeta {
                provider_type: Some("github_copilot".to_string()),
                is_full_url: Some(true),
                ..Default::default()
            }),
            icon: None,
            icon_color: None,
            in_failover_queue: false,
        };

        assert!(is_copilot_provider(&provider));
        assert_eq!(
            provider.meta.as_ref().and_then(|meta| meta.is_full_url),
            Some(true)
        );
    }

    #[tokio::test]
    async fn check_providers_concurrently_preserves_order_filters_and_runs_in_parallel() {
        use super::check_providers_concurrently;
        use crate::app_config::AppType;
        use crate::commands::copilot::CopilotAuthState;
        use crate::proxy::providers::copilot_auth::CopilotAuthManager;
        use crate::services::stream_check::StreamCheckConfig;
        use indexmap::IndexMap;
        use std::collections::HashSet;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use std::time::{Duration, Instant};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;
        use tokio::sync::Barrier;

        const PROBE_COUNT: usize = 5;
        let barrier = Arc::new(Barrier::new(PROBE_COUNT));
        let in_flight = Arc::new(AtomicUsize::new(0));
        let max_in_flight = Arc::new(AtomicUsize::new(0));
        let barrier_reached = Arc::new(AtomicUsize::new(0));

        let mut servers = Vec::new();
        for _ in 0..PROBE_COUNT {
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let addr = listener.local_addr().expect("addr");
            let barrier = Arc::clone(&barrier);
            let in_flight = Arc::clone(&in_flight);
            let max_in_flight = Arc::clone(&max_in_flight);
            let barrier_reached = Arc::clone(&barrier_reached);
            let handle = tokio::spawn(async move {
                if let Ok((mut socket, _)) = listener.accept().await {
                    let mut buf = [0u8; 512];
                    let _ = socket.read(&mut buf).await;
                    let active = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                    max_in_flight.fetch_max(active, Ordering::SeqCst);
                    // All 5 probes must enter concurrently to pass the barrier; sequential
                    // execution will time out here rather than silently succeeding.
                    if tokio::time::timeout(Duration::from_secs(5), barrier.wait())
                        .await
                        .is_ok()
                    {
                        barrier_reached.fetch_add(1, Ordering::SeqCst);
                    }
                    in_flight.fetch_sub(1, Ordering::SeqCst);
                    let _ = socket
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK",
                        )
                        .await;
                }
            });
            servers.push((format!("http://{addr}"), handle));
        }

        let mut providers = IndexMap::new();
        // Official provider should be filtered out
        let mut official = Provider::with_id(
            "official-1".to_string(),
            "Official".to_string(),
            json!({}),
            None,
        );
        official.category = Some("official".to_string());
        providers.insert("official-1".to_string(), official);

        for (idx, (base_url, _)) in servers.iter().enumerate() {
            let id = format!("p{idx}");
            let p = Provider::with_id(
                id.clone(),
                format!("Provider {idx}"),
                json!({
                    "env": {
                        "ANTHROPIC_BASE_URL": base_url,
                        "ANTHROPIC_AUTH_TOKEN": "sk-test"
                    }
                }),
                None,
            );
            providers.insert(id, p);
        }

        // Extra provider excluded by allowed_ids
        let excluded = Provider::with_id(
            "excluded".to_string(),
            "Excluded".to_string(),
            json!({
                "env": {
                    "ANTHROPIC_BASE_URL": "http://127.0.0.1:1",
                    "ANTHROPIC_AUTH_TOKEN": "sk-test"
                }
            }),
            None,
        );
        providers.insert("excluded".to_string(), excluded);

        let allowed: HashSet<String> = (0..PROBE_COUNT).map(|i| format!("p{i}")).collect();
        let temp_dir = tempfile::tempdir().expect("tempdir");
        let copilot_state = CopilotAuthState(Arc::new(CopilotAuthManager::new(
            temp_dir.path().to_path_buf(),
        )));
        let config = StreamCheckConfig {
            timeout_secs: 10,
            max_retries: 0,
            ..StreamCheckConfig::default()
        };

        let start = Instant::now();
        let results = check_providers_concurrently(
            providers,
            Some(&allowed),
            &AppType::Claude,
            &config,
            &copilot_state,
        )
        .await
        .expect("check_providers_concurrently");
        let elapsed = start.elapsed();

        for (_, handle) in servers {
            let _ = handle.await;
        }

        let ids: Vec<&str> = results.iter().map(|(id, _, _)| id.as_str()).collect();
        assert_eq!(ids, vec!["p0", "p1", "p2", "p3", "p4"]);
        assert_eq!(
            barrier_reached.load(Ordering::SeqCst),
            PROBE_COUNT,
            "all {PROBE_COUNT} probes should meet concurrently at the barrier"
        );
        assert_eq!(
            max_in_flight.load(Ordering::SeqCst),
            PROBE_COUNT,
            "expected all {PROBE_COUNT} probes to be in flight concurrently"
        );
        eprintln!(
            "[bench] check_providers_concurrently (5 concurrent mock providers): {elapsed:?}"
        );
    }
}
