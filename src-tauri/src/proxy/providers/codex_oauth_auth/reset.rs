//! Optional redemption runs only for explicitly enrolled ChatGPT identities.
//! Use the fresh credit list from a managed quota refresh. Never read cached counts.
use super::{CodexAccountData, CodexOAuthError, CodexOAuthManager, CodexOAuthStore};
use crate::services::subscription::{
    codex_reset_request, CodexResetCreditsResponse, CODEX_RESET_CREDITS_URL,
};
use chrono::Utc;
use serde::Deserialize;
use sha2::{Digest, Sha256};

impl CodexAccountData {
    pub(super) fn reset_binding(&self) -> Option<String> {
        let workspace = self.chatgpt_account_id.as_deref()?.trim();
        if workspace.is_empty() {
            return None;
        }
        let user =
            crate::codex_config::extract_codex_id_token_user_identity(self.id_token.as_deref()?)?;
        Some(format!(
            "{:x}",
            Sha256::digest(format!("{workspace}\0{user}"))
        ))
    }

    fn reset_enabled(&self) -> bool {
        self.auto_reset_binding.is_some() && self.auto_reset_binding == self.reset_binding()
    }
}

pub(crate) struct AutoReset<'a> {
    manager: &'a CodexOAuthManager,
    id: &'a str,
    binding: String,
    workspace: String,
}

// Reuse the same idempotency key even if a response is lost or CCS restarts.
fn request_id(binding: &str, credit_id: &str) -> String {
    let digest = Sha256::digest(format!("cc-switch:codex-reset\0{binding}\0{credit_id}"));
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Builder::from_random_bytes(bytes)
        .into_uuid()
        .to_string()
}

#[derive(Deserialize)]
struct Redemption {
    code: String,
}

impl CodexOAuthManager {
    pub(crate) async fn auto_reset_accounts(&self) -> Vec<String> {
        self.accounts
            .read()
            .await
            .values()
            .filter(|account| account.reset_enabled())
            .map(|account| account.account_id.clone())
            .collect()
    }

    pub(crate) async fn set_auto_reset(
        &self,
        id: &str,
        enabled: bool,
    ) -> Result<(), CodexOAuthError> {
        let _lifecycle = self.lifecycle_lock.read().await;
        let lock = self.get_refresh_lock(id).await;
        let _guard = lock.lock().await;
        let _persist = self.storage_lock.lock().await;
        let mut accounts = self.accounts.read().await.clone();
        let account = accounts
            .get_mut(id)
            .ok_or_else(|| CodexOAuthError::AccountNotFound(id.to_owned()))?;
        let binding = if enabled {
            Some(account.reset_binding().ok_or_else(|| {
                CodexOAuthError::ParseError("Please sign in to ChatGPT again".into())
            })?)
        } else {
            None
        };
        account.auto_reset_binding = binding.clone();
        let store = CodexOAuthStore {
            version: 2,
            accounts,
            default_account_id: self.resolve_default_account_id().await,
        };
        let content = serde_json::to_string_pretty(&store)
            .map_err(|e| CodexOAuthError::ParseError(e.to_string()))?;
        self.write_store_atomic(&content)?;
        // Publish only after the atomic write succeeds. Other accounts may
        // have refreshed while we saved the snapshot.
        if let Some(account) = self.accounts.write().await.get_mut(id) {
            account.auto_reset_binding = binding;
        }
        Ok(())
    }

    pub(crate) async fn auto_reset_for<'a>(&'a self, id: &'a str) -> Option<AutoReset<'a>> {
        let accounts = self.accounts.read().await;
        let account = accounts.get(id)?;
        if !account.reset_enabled() {
            return None;
        }
        Some(AutoReset {
            manager: self,
            id,
            binding: account.auto_reset_binding.clone()?,
            workspace: account.chatgpt_account_id.clone()?,
        })
    }
}

impl AutoReset<'_> {
    pub(crate) async fn redeem(
        &self,
        token: &str,
        workspace: &str,
        credits: &mut CodexResetCreditsResponse,
    ) -> Result<bool, &'static str> {
        self.redeem_with(
            token,
            workspace,
            credits,
            || !crate::settings::get_settings().official_quota_manual_only,
            || {
                let client =
                    crate::proxy::http_client::no_redirect().map_err(|_| "client unavailable")?;
                Ok(client.post(format!("{CODEX_RESET_CREDITS_URL}/consume")))
            },
        )
        .await
    }

    async fn redeem_with(
        &self,
        token: &str,
        workspace: &str,
        credits: &mut CodexResetCreditsResponse,
        auto_allowed: impl FnOnce() -> bool,
        post: impl FnOnce() -> Result<reqwest::RequestBuilder, &'static str>,
    ) -> Result<bool, &'static str> {
        if workspace != self.workspace || credits.due(Utc::now()).is_none() {
            return Ok(false);
        }
        // The user may have disabled the option or changed accounts during the GET.
        let _lifecycle = self.manager.lifecycle_lock.read().await;
        let lock = self.manager.get_refresh_lock(self.id).await;
        let _guard = lock.lock().await;
        let Some((index, credit_id)) = credits.due(Utc::now()) else {
            return Ok(false);
        };
        let key = request_id(&self.binding, credit_id);
        {
            let accounts = self.manager.accounts.read().await;
            let Some(account) = accounts.get(self.id) else {
                return Ok(false);
            };
            if !account.reset_enabled()
                || account.auto_reset_binding.as_ref() != Some(&self.binding)
                || !auto_allowed()
            {
                return Ok(false);
            }
            if account.last_auto_reset.as_ref() == Some(&key) {
                credits.mark_used(index);
                return Ok(false);
            }
        }
        let response = codex_reset_request(post()?, token, Some(workspace))
            .json(&serde_json::json!({
                "credit_id": credit_id,
                "redeem_request_id": key,
            }))
            .send()
            .await
            .map_err(|_| "redemption failed")?;
        if !response.status().is_success() {
            return Err("redemption failed");
        }
        let result = response
            .json::<Redemption>()
            .await
            .map_err(|_| "invalid redemption result")?;
        match result.code.as_str() {
            "reset" | "already_redeemed" => {
                if let Some(account) = self.manager.accounts.write().await.get_mut(self.id) {
                    account.last_auto_reset = Some(key);
                }
                credits.mark_used(index);
                Ok(true)
            }
            "nothing_to_reset" | "no_credit" => Ok(false),
            _ => Err("unknown redemption result"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::subscription::query_codex_reset_credits;
    use axum::{
        http::HeaderMap,
        routing::{get, post},
        Json, Router,
    };
    use chrono::{DateTime, TimeDelta};
    use serde_json::{json, Value};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    fn credit(id: &str, expires: DateTime<Utc>) -> Value {
        json!({"id": id, "expires_at": expires, "status": "available", "reset_type": "codex_rate_limits"})
    }

    #[test]
    fn final_hour_only() {
        let now = Utc::now();
        let at = |seconds| credit("one", now + TimeDelta::seconds(seconds));
        let list: CodexResetCreditsResponse =
            serde_json::from_value(json!({"credits":[at(3600)]})).unwrap();
        assert_eq!(list.due(now), Some((0, "one")));
        let mut invalid = vec![at(3601), at(0), at(-1)];
        for (key, value) in [
            ("status", json!("redeemed")),
            ("reset_type", json!("other")),
            ("expires_at", Value::Null),
            ("expires_at", json!("unknown")),
            ("id", json!(" ")),
            ("id", json!(123)),
            ("reset_type", json!(false)),
        ] {
            let mut row = at(10);
            row[key] = value;
            invalid.push(row);
        }
        let list: CodexResetCreditsResponse =
            serde_json::from_value(json!({"credits": invalid})).unwrap();
        assert_eq!(list.due(now), None);
        assert_ne!(request_id("a", "one"), request_id("b", "one"));
        assert_ne!(request_id("a", "one"), request_id("a", "two"));
    }

    #[tokio::test]
    async fn consent_is_local_persistent_and_bound_to_the_user_and_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let manager = CodexOAuthManager::new(dir.path().to_owned());
        manager
            .add_test_account_with_user_identity("a", "fake", "user")
            .await
            .unwrap();
        manager
            .add_test_account_with_user_identity("b", "fake", "another")
            .await
            .unwrap();
        assert!(manager.auto_reset_accounts().await.is_empty());
        manager.set_auto_reset("a", true).await.unwrap();
        let reloaded = CodexOAuthManager::new(dir.path().to_owned());
        assert_eq!(reloaded.auto_reset_accounts().await, ["a"]);
        let mut record = reloaded.accounts.read().await["a"].clone();
        record.chatgpt_account_id = Some("other".into());
        assert!(!record.reset_enabled());
        record.chatgpt_account_id = Some("a".into());
        record.id_token = Some(crate::codex_config::test_codex_id_token("other"));
        assert!(!record.reset_enabled());
        reloaded.set_auto_reset("a", false).await.unwrap();
        assert!(CodexOAuthManager::new(dir.path().to_owned())
            .auto_reset_accounts()
            .await
            .is_empty());
    }

    #[tokio::test]
    async fn failed_redemption_keeps_the_credit_for_the_next_normal_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let manager = CodexOAuthManager::new(dir.path().to_owned());
        manager
            .add_test_account_with_user_identity("local", "fake", "user")
            .await
            .unwrap();
        manager.set_auto_reset("local", true).await.unwrap();
        let reset = manager.auto_reset_for("local").await.unwrap();
        let mut credits: CodexResetCreditsResponse = serde_json::from_value(json!({
            "credits": [credit("soon", Utc::now() + TimeDelta::minutes(20))]
        }))
        .unwrap();
        let result = reset
            .redeem_with("fake", "local", &mut credits, || true, || Err("offline"))
            .await;
        assert_eq!(result, Err("offline"));
        assert_eq!(credits.due(Utc::now()), Some((0, "soon")));
        assert!(manager.accounts.read().await["local"]
            .last_auto_reset
            .is_none());
    }

    #[tokio::test]
    async fn reuses_one_quota_lookup_and_coalesces_overlapping_refreshes() {
        let dir = tempfile::tempdir().unwrap();
        let manager = CodexOAuthManager::new(dir.path().to_owned());
        let token = crate::codex_config::test_codex_id_token("user");
        manager
            .add_test_account_with_workspace_and_access_token(
                "local",
                "workspace",
                "fake",
                Some(&token),
            )
            .await
            .unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let reads = Arc::new(AtomicUsize::new(0));
        let counter = reads.clone();
        let router = Router::new()
            .route(
                "/credits",
                get(move || {
                    counter.fetch_add(1, Ordering::SeqCst);
                    async {
                        let now = Utc::now();
                        Json(json!({"credits": [
                            credit("later", now + TimeDelta::minutes(50)),
                            credit("soon", now + TimeDelta::minutes(10))
                        ]}))
                    }
                }),
            )
            .route(
                "/credits/consume",
                post(
                    move |headers: HeaderMap, Json(body): Json<Value>| async move {
                        tx.send((headers, body)).unwrap();
                        Json(json!({"code":"reset","windows_reset":2}))
                    },
                ),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/credits", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let post = || Ok(client.post(format!("{url}/consume")));
        assert!(manager.auto_reset_for("local").await.is_none());
        manager.set_auto_reset("local", true).await.unwrap();
        let reset = manager.auto_reset_for("local").await.unwrap();
        let mut credits = query_codex_reset_credits(client.get(&url), "fake", Some("workspace"))
            .await
            .unwrap();
        assert!(!reset
            .redeem_with("fake", "other", &mut credits, || true, post)
            .await
            .unwrap());
        assert!(!reset
            .redeem_with("fake", "workspace", &mut credits, || false, post)
            .await
            .unwrap());
        manager.set_auto_reset("local", false).await.unwrap();
        assert!(!reset
            .redeem_with("fake", "workspace", &mut credits, || true, post)
            .await
            .unwrap());
        assert!(rx.try_recv().is_err());
        manager.set_auto_reset("local", true).await.unwrap();
        let mut overlap = credits.clone();
        let (first, second) = tokio::join!(
            reset.redeem_with("fake", "workspace", &mut credits, || true, post),
            reset.redeem_with("fake", "workspace", &mut overlap, || true, post),
        );
        assert_ne!(first.unwrap(), second.unwrap());
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        assert_eq!(credits.due(Utc::now()), Some((0, "later")));
        assert_eq!(overlap.due(Utc::now()), Some((0, "later")));
        let (headers, body) = rx.try_recv().unwrap();
        assert_eq!(headers["chatgpt-account-id"], "workspace");
        assert_eq!(headers["authorization"], "Bearer fake");
        assert_eq!(body["credit_id"], "soon");
        assert_eq!(
            body["redeem_request_id"],
            request_id(&reset.binding, "soon")
        );
        assert!(rx.try_recv().is_err());
        server.abort();
    }
}
