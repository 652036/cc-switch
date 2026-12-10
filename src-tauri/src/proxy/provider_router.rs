//! 供应商路由器模块
//!
//! 负责选择和管理代理目标供应商，实现智能故障转移

use crate::app_config::AppType;
use crate::database::Database;
use crate::error::AppError;
use crate::provider::Provider;
use crate::proxy::circuit_breaker::{AllowResult, CircuitBreaker, CircuitBreakerConfig};
use crate::proxy::types::AppProxyConfig;
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::Arc;
use tokio::sync::RwLock;

/// Codex Official requests carry the selected account's native Authorization
/// header. Reusing that request against another account card would cross the
/// account boundary, so these cards must never participate in provider retry.
pub(crate) fn provider_supports_failover(app_type: &str, provider: &Provider) -> bool {
    app_type != AppType::Codex.as_str()
        || !crate::proxy::providers::is_codex_official_provider(provider)
}

/// 供应商路由器
pub struct ProviderRouter {
    /// 数据库连接
    db: Arc<Database>,
    /// 熔断器管理器 - key 格式: "app_type:provider_id"
    circuit_breakers: Arc<RwLock<HashMap<String, Arc<CircuitBreaker>>>>,
}

impl ProviderRouter {
    /// 创建新的供应商路由器
    pub fn new(db: Arc<Database>) -> Self {
        Self {
            db,
            circuit_breakers: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// 选择可用的供应商（支持故障转移）
    ///
    /// 返回按优先级排序的可用供应商列表：
    /// - 故障转移关闭时：仅返回当前供应商
    /// - 故障转移开启时：仅使用故障转移队列，按队列顺序依次尝试（P1 → P2 → ...）
    pub async fn select_providers(&self, app_type: &str) -> Result<Vec<Provider>, AppError> {
        let app_config = match self.db.get_proxy_config_for_app(app_type).await {
            Ok(config) => Some(config),
            Err(e) => {
                log::error!("[{app_type}] 读取 proxy_config 失败: {e}，默认禁用故障转移");
                None
            }
        };
        self.select_providers_with_config(app_type, app_config.as_ref())
            .await
    }

    /// 使用已加载的 `AppProxyConfig` 选择可用的供应商，避免重复查询 `proxy_config`。
    ///
    /// 所有 SQLite 读取在单个 `spawn_blocking` 读单元中通过只读连接池完成，不阻塞 Tokio worker。
    pub async fn select_providers_with_config(
        &self,
        app_type: &str,
        app_config: Option<&AppProxyConfig>,
    ) -> Result<Vec<Provider>, AppError> {
        let auto_failover_enabled = app_config
            .map(|config| config.auto_failover_enabled)
            .unwrap_or(false);
        let app_type_owned = app_type.to_string();

        enum RoutingCandidates {
            Single(Box<Provider>),
            FailoverQueue(Vec<Provider>),
            Empty,
        }

        let candidates = self
            .db
            .run_blocking(move |db| {
                let current_id = AppType::from_str(&app_type_owned)
                    .ok()
                    .and_then(|app_enum| {
                        crate::settings::get_effective_current_provider(db, &app_enum)
                            .ok()
                            .flatten()
                    })
                    .or_else(|| db.get_current_provider(&app_type_owned).ok().flatten());
                let current_provider = current_id
                    .as_deref()
                    .map(|id| db.get_provider_by_id(id, &app_type_owned))
                    .transpose()?
                    .flatten();

                if auto_failover_enabled
                    && current_provider.as_ref().is_some_and(|provider| {
                        !provider_supports_failover(&app_type_owned, provider)
                    })
                {
                    // A selected Codex Official account is an explicit account choice.
                    // Keep it as a single route even if an old failover setting remains
                    // enabled; retrying would reuse its inbound token for another card.
                    Ok(RoutingCandidates::Single(Box::new(
                        current_provider.expect("checked above"),
                    )))
                } else if auto_failover_enabled {
                    // 故障转移开启：仅按队列顺序依次尝试（P1 → P2 → ...）
                    let all_providers = db.get_all_providers(&app_type_owned)?;

                    // 使用 DAO 返回的排序结果，确保和前端展示一致
                    let ordered_ids: Vec<String> = db
                        .get_failover_queue(&app_type_owned)?
                        .into_iter()
                        .map(|item| item.provider_id)
                        .collect();

                    let mut queue = Vec::with_capacity(ordered_ids.len());
                    for provider_id in ordered_ids {
                        let Some(provider) = all_providers.get(&provider_id).cloned() else {
                            continue;
                        };
                        if !provider_supports_failover(&app_type_owned, &provider) {
                            continue;
                        }
                        queue.push(provider);
                    }
                    Ok(RoutingCandidates::FailoverQueue(queue))
                } else {
                    // 故障转移关闭：仅使用当前供应商，跳过熔断器检查
                    match current_provider {
                        Some(current) => Ok(RoutingCandidates::Single(Box::new(current))),
                        None => Ok(RoutingCandidates::Empty),
                    }
                }
            })
            .await?;

        let mut result = Vec::new();
        let mut total_providers = 0usize;
        let mut circuit_open_count = 0usize;

        match candidates {
            RoutingCandidates::Single(provider) => {
                total_providers = 1;
                result.push(*provider);
            }
            RoutingCandidates::FailoverQueue(queue) => {
                for provider in queue {
                    total_providers += 1;
                    let circuit_key = format!("{app_type}:{}", provider.id);
                    let breaker = self
                        .get_or_create_circuit_breaker_with_config(&circuit_key, app_config)
                        .await;

                    if breaker.is_available().await {
                        result.push(provider);
                    } else {
                        circuit_open_count += 1;
                    }
                }
            }
            RoutingCandidates::Empty => {}
        }

        if result.is_empty() {
            if total_providers > 0 && circuit_open_count == total_providers {
                log::warn!("[{app_type}] [FO-004] 所有供应商均已熔断");
                return Err(AppError::AllProvidersCircuitOpen);
            } else {
                log::warn!("[{app_type}] [FO-005] 未配置供应商");
                return Err(AppError::NoProvidersConfigured);
            }
        }

        Ok(result)
    }

    /// 请求执行前获取熔断器“放行许可”
    ///
    /// - Closed：直接放行
    /// - Open：超时到达后切到 HalfOpen 并放行一次探测
    /// - HalfOpen：按限流规则放行探测
    ///
    /// 注意：调用方必须在请求结束后通过 `record_result()` 释放 HalfOpen 名额，
    /// 否则会导致该 Provider 长时间无法进入探测状态。
    pub async fn allow_provider_request(&self, provider_id: &str, app_type: &str) -> AllowResult {
        let circuit_key = format!("{app_type}:{provider_id}");
        let breaker = self.get_or_create_circuit_breaker(&circuit_key).await;
        breaker.allow_request().await
    }

    /// 记录供应商请求结果
    #[allow(dead_code)]
    pub async fn record_result(
        &self,
        provider_id: &str,
        app_type: &str,
        used_half_open_permit: bool,
        success: bool,
        error_msg: Option<String>,
    ) -> Result<(), AppError> {
        self.record_result_with_config(
            provider_id,
            app_type,
            used_half_open_permit,
            success,
            error_msg,
            None,
        )
        .await
    }

    /// 使用已加载的 `AppProxyConfig` 记录供应商请求结果，避免重复查询 `proxy_config`。
    pub async fn record_result_with_config(
        &self,
        provider_id: &str,
        app_type: &str,
        used_half_open_permit: bool,
        success: bool,
        error_msg: Option<String>,
        app_config: Option<&AppProxyConfig>,
    ) -> Result<(), AppError> {
        // 1. 按应用独立获取熔断器配置（优先复用调用方传入的配置）
        let failure_threshold = match app_config {
            Some(config) => config.circuit_failure_threshold,
            None => match self.db.get_proxy_config_for_app(app_type).await {
                Ok(config) => config.circuit_failure_threshold,
                Err(_) => 5, // 默认值
            },
        };

        // 2. 更新熔断器状态
        let circuit_key = format!("{app_type}:{provider_id}");
        let breaker = self
            .get_or_create_circuit_breaker_with_config(&circuit_key, app_config)
            .await;

        if success {
            breaker.record_success(used_half_open_permit).await;
        } else {
            breaker.record_failure(used_half_open_permit).await;
        }

        // 3. 更新数据库健康状态（使用配置的阈值）
        self.db
            .update_provider_health_with_threshold(
                provider_id,
                app_type,
                success,
                error_msg.clone(),
                failure_threshold,
            )
            .await?;

        Ok(())
    }

    /// 重置熔断器（手动恢复）
    pub async fn reset_circuit_breaker(&self, circuit_key: &str) {
        let breakers = self.circuit_breakers.read().await;
        if let Some(breaker) = breakers.get(circuit_key) {
            breaker.reset().await;
        }
    }

    /// 重置指定供应商的熔断器
    pub async fn reset_provider_breaker(&self, provider_id: &str, app_type: &str) {
        let circuit_key = format!("{app_type}:{provider_id}");
        self.reset_circuit_breaker(&circuit_key).await;
    }

    /// 仅释放 HalfOpen permit，不影响健康统计（neutral 接口）
    ///
    /// 用于整流器等场景：请求结果不应计入 Provider 健康度，
    /// 但仍需释放占用的探测名额，避免 HalfOpen 状态卡死
    pub async fn release_permit_neutral(
        &self,
        provider_id: &str,
        app_type: &str,
        used_half_open_permit: bool,
    ) {
        if !used_half_open_permit {
            return;
        }
        let circuit_key = format!("{app_type}:{provider_id}");
        let breaker = self.get_or_create_circuit_breaker(&circuit_key).await;
        breaker.release_half_open_permit();
    }

    /// 更新所有熔断器的配置（热更新）
    pub async fn update_all_configs(&self, config: CircuitBreakerConfig) {
        let breakers = self.circuit_breakers.read().await;
        for breaker in breakers.values() {
            breaker.update_config(config.clone()).await;
        }
    }

    /// 更新指定应用已创建熔断器的配置（热更新）
    pub async fn update_app_configs(&self, app_type: &str, config: CircuitBreakerConfig) {
        let prefix = format!("{app_type}:");
        let breakers = self.circuit_breakers.read().await;
        for (key, breaker) in breakers.iter() {
            if key.starts_with(&prefix) {
                breaker.update_config(config.clone()).await;
            }
        }
    }

    /// 获取熔断器状态
    #[allow(dead_code)]
    pub async fn get_circuit_breaker_stats(
        &self,
        provider_id: &str,
        app_type: &str,
    ) -> Option<crate::proxy::circuit_breaker::CircuitBreakerStats> {
        let circuit_key = format!("{app_type}:{provider_id}");
        let breakers = self.circuit_breakers.read().await;

        if let Some(breaker) = breakers.get(&circuit_key) {
            Some(breaker.get_stats().await)
        } else {
            None
        }
    }

    /// 获取或创建熔断器
    async fn get_or_create_circuit_breaker(&self, key: &str) -> Arc<CircuitBreaker> {
        self.get_or_create_circuit_breaker_with_config(key, None)
            .await
    }

    async fn get_or_create_circuit_breaker_with_config(
        &self,
        key: &str,
        app_config: Option<&AppProxyConfig>,
    ) -> Arc<CircuitBreaker> {
        // 先尝试读锁获取
        {
            let breakers = self.circuit_breakers.read().await;
            if let Some(breaker) = breakers.get(key) {
                return breaker.clone();
            }
        }

        // 如果不存在，先按需加载配置（不持有写锁执行 DB IO）
        let config = match app_config {
            Some(app_config) => crate::proxy::circuit_breaker::CircuitBreakerConfig {
                failure_threshold: app_config.circuit_failure_threshold,
                success_threshold: app_config.circuit_success_threshold,
                timeout_seconds: app_config.circuit_timeout_seconds as u64,
                error_rate_threshold: app_config.circuit_error_rate_threshold,
                min_requests: app_config.circuit_min_requests,
            },
            None => {
                // 从 key 中提取 app_type (格式: "app_type:provider_id")
                let app_type = key.split(':').next().unwrap_or("claude");
                match self.db.get_proxy_config_for_app(app_type).await {
                    Ok(app_config) => crate::proxy::circuit_breaker::CircuitBreakerConfig {
                        failure_threshold: app_config.circuit_failure_threshold,
                        success_threshold: app_config.circuit_success_threshold,
                        timeout_seconds: app_config.circuit_timeout_seconds as u64,
                        error_rate_threshold: app_config.circuit_error_rate_threshold,
                        min_requests: app_config.circuit_min_requests,
                    },
                    Err(_) => crate::proxy::circuit_breaker::CircuitBreakerConfig::default(),
                }
            }
        };

        // 获取写锁创建
        let mut breakers = self.circuit_breakers.write().await;

        // 双重检查，防止竞争条件
        if let Some(breaker) = breakers.get(key) {
            return breaker.clone();
        }

        let breaker = Arc::new(CircuitBreaker::new(config));
        breakers.insert(key.to_string(), breaker.clone());

        breaker
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::Database;
    use crate::provider::{AuthBinding, AuthBindingSource, ProviderMeta};
    use serde_json::json;
    use serial_test::serial;
    use std::env;
    use tempfile::TempDir;

    fn managed_codex_official(id: &str, account_id: &str) -> Provider {
        let mut provider = Provider::with_id(
            id.to_string(),
            "OpenAI Official".to_string(),
            json!({ "auth": {}, "config": "" }),
            None,
        );
        provider.category = Some("official".to_string());
        provider.meta = Some(ProviderMeta {
            provider_type: Some("codex_oauth".to_string()),
            auth_binding: Some(AuthBinding {
                source: AuthBindingSource::ManagedAccount,
                auth_provider: Some("codex_oauth".to_string()),
                account_id: Some(account_id.to_string()),
            }),
            ..Default::default()
        });
        provider
    }

    struct TempHome {
        #[allow(dead_code)]
        dir: TempDir,
        original_home: Option<String>,
        original_userprofile: Option<String>,
        original_test_home: Option<String>,
    }

    impl TempHome {
        fn new() -> Self {
            let dir = TempDir::new().expect("failed to create temp home");
            let original_home = env::var("HOME").ok();
            let original_userprofile = env::var("USERPROFILE").ok();
            let original_test_home = env::var("CC_SWITCH_TEST_HOME").ok();

            env::set_var("HOME", dir.path());
            env::set_var("USERPROFILE", dir.path());
            env::set_var("CC_SWITCH_TEST_HOME", dir.path());
            crate::settings::reload_settings().expect("reload settings");

            Self {
                dir,
                original_home,
                original_userprofile,
                original_test_home,
            }
        }
    }

    impl Drop for TempHome {
        fn drop(&mut self) {
            match &self.original_home {
                Some(value) => env::set_var("HOME", value),
                None => env::remove_var("HOME"),
            }

            match &self.original_userprofile {
                Some(value) => env::set_var("USERPROFILE", value),
                None => env::remove_var("USERPROFILE"),
            }

            match &self.original_test_home {
                Some(value) => env::set_var("CC_SWITCH_TEST_HOME", value),
                None => env::remove_var("CC_SWITCH_TEST_HOME"),
            }
        }
    }

    #[tokio::test]
    #[serial]
    async fn test_provider_router_creation() {
        let _home = TempHome::new();
        let db = Arc::new(Database::memory().unwrap());
        let router = ProviderRouter::new(db);

        let breaker = router.get_or_create_circuit_breaker("claude:test").await;
        assert!(breaker.allow_request().await.allowed);
    }

    #[tokio::test]
    #[serial]
    async fn test_failover_disabled_uses_current_provider() {
        let _home = TempHome::new();
        let db = Arc::new(Database::memory().unwrap());

        let provider_a =
            Provider::with_id("a".to_string(), "Provider A".to_string(), json!({}), None);
        let provider_b =
            Provider::with_id("b".to_string(), "Provider B".to_string(), json!({}), None);

        db.save_provider("claude", &provider_a).unwrap();
        db.save_provider("claude", &provider_b).unwrap();
        db.set_current_provider("claude", "a").unwrap();
        db.add_to_failover_queue("claude", "b").unwrap();

        let router = ProviderRouter::new(db.clone());
        let providers = router.select_providers("claude").await.unwrap();

        assert_eq!(providers.len(), 1);
        assert_eq!(providers[0].id, "a");
    }

    #[tokio::test]
    #[serial]
    async fn test_failover_enabled_uses_queue_order_ignoring_current() {
        let _home = TempHome::new();
        let db = Arc::new(Database::memory().unwrap());

        // 设置 sort_index 来控制顺序：b=1, a=2
        let mut provider_a =
            Provider::with_id("a".to_string(), "Provider A".to_string(), json!({}), None);
        provider_a.sort_index = Some(2);
        let mut provider_b =
            Provider::with_id("b".to_string(), "Provider B".to_string(), json!({}), None);
        provider_b.sort_index = Some(1);

        db.save_provider("claude", &provider_a).unwrap();
        db.save_provider("claude", &provider_b).unwrap();
        db.set_current_provider("claude", "a").unwrap();

        db.add_to_failover_queue("claude", "b").unwrap();
        db.add_to_failover_queue("claude", "a").unwrap();

        // 启用自动故障转移（使用新的 proxy_config API）
        let mut config = db.get_proxy_config_for_app("claude").await.unwrap();
        config.auto_failover_enabled = true;
        db.update_proxy_config_for_app(config).await.unwrap();

        let router = ProviderRouter::new(db.clone());
        let providers = router.select_providers("claude").await.unwrap();

        assert_eq!(providers.len(), 2);
        // 故障转移开启时：仅按队列顺序选择（忽略当前供应商）
        assert_eq!(providers[0].id, "b");
        assert_eq!(providers[1].id, "a");
    }

    #[tokio::test]
    #[serial]
    async fn test_failover_enabled_uses_queue_only_even_if_current_not_in_queue() {
        let _home = TempHome::new();
        let db = Arc::new(Database::memory().unwrap());

        let provider_a =
            Provider::with_id("a".to_string(), "Provider A".to_string(), json!({}), None);
        let mut provider_b =
            Provider::with_id("b".to_string(), "Provider B".to_string(), json!({}), None);
        provider_b.sort_index = Some(1);

        db.save_provider("claude", &provider_a).unwrap();
        db.save_provider("claude", &provider_b).unwrap();
        db.set_current_provider("claude", "a").unwrap();

        // 只把 b 加入故障转移队列（模拟“当前供应商不在队列里”的常见配置）
        db.add_to_failover_queue("claude", "b").unwrap();

        let mut config = db.get_proxy_config_for_app("claude").await.unwrap();
        config.auto_failover_enabled = true;
        db.update_proxy_config_for_app(config).await.unwrap();

        let router = ProviderRouter::new(db.clone());
        let providers = router.select_providers("claude").await.unwrap();

        assert_eq!(providers.len(), 1);
        assert_eq!(providers[0].id, "b");
    }

    #[tokio::test]
    #[serial]
    async fn codex_official_current_stays_single_route_when_failover_is_stale() {
        let _home = TempHome::new();
        let db = Arc::new(Database::memory().unwrap());
        let official = managed_codex_official("official-a", "account-a");
        let fallback = Provider::with_id(
            "fallback".to_string(),
            "Fallback".to_string(),
            json!({}),
            None,
        );
        db.save_provider("codex", &official).unwrap();
        db.save_provider("codex", &fallback).unwrap();
        db.set_current_provider("codex", &official.id).unwrap();
        db.add_to_failover_queue("codex", &fallback.id).unwrap();

        let mut config = db.get_proxy_config_for_app("codex").await.unwrap();
        config.auto_failover_enabled = true;
        db.update_proxy_config_for_app(config).await.unwrap();

        let providers = ProviderRouter::new(db)
            .select_providers("codex")
            .await
            .unwrap();
        assert_eq!(providers.len(), 1);
        assert_eq!(providers[0].id, official.id);
    }

    #[tokio::test]
    #[serial]
    async fn stale_codex_official_queue_entries_are_not_retry_targets() {
        let _home = TempHome::new();
        let db = Arc::new(Database::memory().unwrap());
        let current = Provider::with_id(
            "third-party".to_string(),
            "Third Party".to_string(),
            json!({}),
            None,
        );
        let official = managed_codex_official("official-a", "account-a");
        let fallback = Provider::with_id(
            "fallback".to_string(),
            "Fallback".to_string(),
            json!({}),
            None,
        );
        db.save_provider("codex", &current).unwrap();
        db.save_provider("codex", &official).unwrap();
        db.save_provider("codex", &fallback).unwrap();
        db.set_current_provider("codex", &current.id).unwrap();
        db.add_to_failover_queue("codex", &official.id).unwrap();
        db.add_to_failover_queue("codex", &fallback.id).unwrap();

        let mut config = db.get_proxy_config_for_app("codex").await.unwrap();
        config.auto_failover_enabled = true;
        db.update_proxy_config_for_app(config).await.unwrap();

        let providers = ProviderRouter::new(db)
            .select_providers("codex")
            .await
            .unwrap();
        assert_eq!(
            providers
                .iter()
                .map(|provider| provider.id.as_str())
                .collect::<Vec<_>>(),
            vec!["fallback"]
        );
    }

    #[tokio::test]
    #[serial]
    async fn test_select_providers_does_not_consume_half_open_permit() {
        let _home = TempHome::new();
        let db = Arc::new(Database::memory().unwrap());

        db.update_circuit_breaker_config(&CircuitBreakerConfig {
            failure_threshold: 1,
            timeout_seconds: 0,
            ..Default::default()
        })
        .await
        .unwrap();

        let provider_a =
            Provider::with_id("a".to_string(), "Provider A".to_string(), json!({}), None);
        let provider_b =
            Provider::with_id("b".to_string(), "Provider B".to_string(), json!({}), None);

        db.save_provider("claude", &provider_a).unwrap();
        db.save_provider("claude", &provider_b).unwrap();

        db.add_to_failover_queue("claude", "a").unwrap();
        db.add_to_failover_queue("claude", "b").unwrap();

        // 启用自动故障转移（使用新的 proxy_config API）
        let mut config = db.get_proxy_config_for_app("claude").await.unwrap();
        config.auto_failover_enabled = true;
        db.update_proxy_config_for_app(config).await.unwrap();

        let router = ProviderRouter::new(db.clone());

        router
            .record_result("b", "claude", false, false, Some("fail".to_string()))
            .await
            .unwrap();

        let providers = router.select_providers("claude").await.unwrap();
        assert_eq!(providers.len(), 2);

        assert!(router.allow_provider_request("b", "claude").await.allowed);
    }

    #[tokio::test]
    #[serial]
    async fn test_release_permit_neutral_frees_half_open_slot() {
        let _home = TempHome::new();
        let db = Arc::new(Database::memory().unwrap());

        // 配置熔断器：1 次失败即熔断，0 秒超时立即进入 HalfOpen
        db.update_circuit_breaker_config(&CircuitBreakerConfig {
            failure_threshold: 1,
            timeout_seconds: 0,
            ..Default::default()
        })
        .await
        .unwrap();

        let provider_a =
            Provider::with_id("a".to_string(), "Provider A".to_string(), json!({}), None);
        db.save_provider("claude", &provider_a).unwrap();
        db.add_to_failover_queue("claude", "a").unwrap();

        // 启用自动故障转移
        let mut config = db.get_proxy_config_for_app("claude").await.unwrap();
        config.auto_failover_enabled = true;
        db.update_proxy_config_for_app(config).await.unwrap();

        let router = ProviderRouter::new(db.clone());

        // 触发熔断：1 次失败
        router
            .record_result("a", "claude", false, false, Some("fail".to_string()))
            .await
            .unwrap();

        // 第一次请求：获取 HalfOpen 探测名额
        let first = router.allow_provider_request("a", "claude").await;
        assert!(first.allowed);
        assert!(first.used_half_open_permit);

        // 第二次请求应被拒绝（名额已被占用）
        let second = router.allow_provider_request("a", "claude").await;
        assert!(!second.allowed);

        // 使用 release_permit_neutral 释放名额（不影响健康统计）
        router
            .release_permit_neutral("a", "claude", first.used_half_open_permit)
            .await;

        // 第三次请求应被允许（名额已释放）
        let third = router.allow_provider_request("a", "claude").await;
        assert!(third.allowed);
        assert!(third.used_half_open_permit);
    }

    fn percentile_ms(samples: &[u128], pct: f64) -> f64 {
        if samples.is_empty() {
            return 0.0;
        }
        let mut sorted = samples.to_vec();
        sorted.sort_unstable();
        let idx = ((pct / 100.0) * (sorted.len().saturating_sub(1) as f64)).round() as usize;
        sorted[idx.min(sorted.len() - 1)] as f64 / 1000.0
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[serial]
    #[ignore = "concurrency benchmark; run with --ignored --nocapture"]
    async fn bench_proxy_routing_under_write_contention() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::{Duration, Instant};

        let _home = TempHome::new();
        let db = Arc::new(Database::init().expect("init file-backed db"));

        let mut provider_a =
            Provider::with_id("a".to_string(), "Provider A".to_string(), json!({}), None);
        provider_a.sort_index = Some(1);
        let mut provider_b =
            Provider::with_id("b".to_string(), "Provider B".to_string(), json!({}), None);
        provider_b.sort_index = Some(2);
        db.save_provider("claude", &provider_a).unwrap();
        db.save_provider("claude", &provider_b).unwrap();
        db.set_current_provider("claude", "a").unwrap();
        db.add_to_failover_queue("claude", "a").unwrap();
        db.add_to_failover_queue("claude", "b").unwrap();

        let mut config = db.get_proxy_config_for_app("claude").await.unwrap();
        config.auto_failover_enabled = true;
        db.update_proxy_config_for_app(config).await.unwrap();

        let router = Arc::new(ProviderRouter::new(db.clone()));
        let stop = Arc::new(AtomicBool::new(false));

        // Sustained background writer holding db.conn for 40ms per write burst
        let writer_db = db.clone();
        let writer_stop = stop.clone();
        let writer = tokio::task::spawn_blocking(move || {
            let mut n = 0i64;
            while !writer_stop.load(Ordering::Relaxed) {
                {
                    let conn = writer_db.conn.lock().expect("lock write conn");
                    conn.execute(
                        "INSERT OR REPLACE INTO settings (key, value) VALUES ('bench_tick', ?1)",
                        [n.to_string()],
                    )
                    .expect("write tick");
                    std::thread::sleep(Duration::from_millis(40));
                }
                n += 1;
                std::thread::sleep(Duration::from_millis(10));
            }
        });

        // Tokio worker timer jitter monitor (5ms interval)
        let jitter_stop = stop.clone();
        let jitter_task = tokio::spawn(async move {
            let target = Duration::from_millis(5);
            let mut jitters_us = Vec::new();
            while !jitter_stop.load(Ordering::Relaxed) {
                let start = Instant::now();
                tokio::time::sleep(target).await;
                let overshoot = start.elapsed().saturating_sub(target);
                jitters_us.push(overshoot.as_micros());
            }
            jitters_us
        });

        // Parallel proxy routing tasks
        let mut workers = Vec::new();
        for _ in 0..4 {
            let r = router.clone();
            let d = db.clone();
            workers.push(tokio::spawn(async move {
                let mut latencies_us = Vec::with_capacity(20);
                for _ in 0..20 {
                    let t0 = Instant::now();
                    let _cfg = d.get_proxy_config_for_app("claude").await.unwrap();
                    let providers = r.select_providers("claude").await.unwrap();
                    assert_eq!(providers.len(), 2);
                    latencies_us.push(t0.elapsed().as_micros());
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                latencies_us
            }));
        }

        let mut all_latencies_us = Vec::new();
        for w in workers {
            all_latencies_us.extend(w.await.unwrap());
        }

        stop.store(true, Ordering::Relaxed);
        let jitters_us = jitter_task.await.unwrap();
        writer.await.unwrap();

        println!(
            "BENCH_RESULT routing_ms p50={:.2} p95={:.2} p99={:.2} max={:.2} (n={})",
            percentile_ms(&all_latencies_us, 50.0),
            percentile_ms(&all_latencies_us, 95.0),
            percentile_ms(&all_latencies_us, 99.0),
            percentile_ms(&all_latencies_us, 100.0),
            all_latencies_us.len(),
        );
        println!(
            "BENCH_RESULT timer_jitter_ms p50={:.2} p95={:.2} p99={:.2} max={:.2} (n={})",
            percentile_ms(&jitters_us, 50.0),
            percentile_ms(&jitters_us, 95.0),
            percentile_ms(&jitters_us, 99.0),
            percentile_ms(&jitters_us, 100.0),
            jitters_us.len(),
        );
    }
}
