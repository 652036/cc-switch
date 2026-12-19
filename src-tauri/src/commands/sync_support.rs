use serde_json::{json, Value};

use crate::error::AppError;
use crate::services::{model_pricing, PromptService, ProviderService};
use crate::settings;
use crate::store::AppState;

pub(crate) fn run_post_import_sync(app_state: &AppState) -> Result<(), AppError> {
    let mut failures = Vec::new();

    if let Err(error) = ProviderService::sync_current_to_live(app_state) {
        failures.push(format!("live configuration: {error}"));
    }
    if let Err(error) = PromptService::sync_all_to_live(app_state) {
        failures.push(format!("prompts: {error}"));
    }
    if let Err(error) = model_pricing::sync_local_model_pricing(&app_state.db) {
        failures.push(format!("model pricing: {error}"));
    }
    if let Err(error) = settings::reload_settings() {
        failures.push(format!("settings cache: {error}"));
    }

    match app_state.db.get_log_config() {
        Ok(log_config) => log::set_max_level(log_config.to_level_filter()),
        Err(error) => {
            log::set_max_level(log::LevelFilter::Info);
            failures.push(format!("runtime log level: {error}"));
        }
    }
    app_state.usage_cache.invalidate_all();

    if failures.is_empty() {
        Ok(())
    } else {
        Err(AppError::Message(format!(
            "部分导入后同步失败: {}",
            failures.join("; ")
        )))
    }
}

/// Post-import sync for external SQL imports (local `.sql` file import, WebDAV
/// download, and S3 download).
///
/// Clears device-local `current_provider_*` pointers in `settings` before
/// syncing so an imported provider sharing an existing ID cannot silently
/// overwrite live CLI configuration files until the user explicitly activates
/// a provider. Fails closed if any pointer cannot be cleared so live CLI
/// configurations are never overwritten with quarantined imported data.
pub(crate) fn run_post_import_sync_for_sql_import(app_state: &AppState) -> Result<(), AppError> {
    run_post_import_sync_for_sql_import_with(
        |app_type| settings::set_current_provider(app_type, None),
        || run_post_import_sync(app_state),
    )
}

fn run_post_import_sync_for_sql_import_with<FClear, FSync>(
    mut clear_current_provider: FClear,
    run_sync: FSync,
) -> Result<(), AppError>
where
    FClear: FnMut(&crate::app_config::AppType) -> Result<(), AppError>,
    FSync: FnOnce() -> Result<(), AppError>,
{
    let mut clear_failures = Vec::new();
    for app_type in crate::app_config::AppType::all() {
        if let Err(error) = clear_current_provider(&app_type) {
            log::error!(
                "Failed to clear local current provider for {} after SQL import: {error}",
                app_type.as_str()
            );
            clear_failures.push(format!("{}: {error}", app_type.as_str()));
        }
    }

    if !clear_failures.is_empty() {
        return Err(AppError::Message(format!(
            "Failed to clear local current provider pointers before post-import sync (aborted to keep live configs untouched): {}",
            clear_failures.join("; ")
        )));
    }

    run_sync()
}

fn post_sync_warning<E: std::fmt::Display>(err: E) -> String {
    AppError::localized(
        "sync.post_operation_sync_failed",
        format!("后置同步状态失败: {err}"),
        format!("Post-operation synchronization failed: {err}"),
    )
    .to_string()
}

pub(crate) fn post_sync_warning_from_result(
    result: Result<Result<(), AppError>, String>,
) -> Option<String> {
    match result {
        Ok(Ok(())) => None,
        Ok(Err(err)) => Some(post_sync_warning(err)),
        Err(err) => Some(post_sync_warning(err)),
    }
}

pub(crate) fn attach_warning(mut value: Value, warning: Option<String>) -> Value {
    if let Some(message) = warning {
        if let Some(obj) = value.as_object_mut() {
            obj.insert("warning".to_string(), Value::String(message));
        }
    }
    value
}

pub(crate) fn success_payload_with_warning(backup_id: String, warning: Option<String>) -> Value {
    attach_warning(
        json!({
            "success": true,
            "message": "SQL imported successfully",
            "backupId": backup_id
        }),
        warning,
    )
}

#[cfg(test)]
mod tests {
    use super::{attach_warning, post_sync_warning_from_result};
    use serde_json::json;

    #[test]
    fn post_sync_warning_from_result_returns_none_on_success() {
        let warning = post_sync_warning_from_result(Ok(Ok(())));
        assert!(warning.is_none());
    }

    #[test]
    fn post_sync_warning_from_result_returns_some_on_sync_error() {
        let warning =
            post_sync_warning_from_result(Ok(Err(crate::error::AppError::Config("boom".into()))));
        assert!(warning.is_some());
    }

    #[tokio::test]
    async fn post_sync_warning_from_result_returns_some_on_join_error() {
        let handle = tokio::spawn(async move {
            panic!("forced join error");
        });
        let join_err = handle.await.expect_err("task should panic");
        let warning = post_sync_warning_from_result(Err(join_err.to_string()));
        assert!(warning.is_some());
    }

    #[test]
    fn attach_warning_adds_warning_without_dropping_existing_fields() {
        let payload = json!({ "status": "downloaded" });
        let updated = attach_warning(payload, Some("post sync warning".to_string()));
        assert_eq!(
            updated.get("status").and_then(|v| v.as_str()),
            Some("downloaded")
        );
        assert_eq!(
            updated.get("warning").and_then(|v| v.as_str()),
            Some("post sync warning")
        );
    }

    #[test]
    fn post_import_sync_for_sql_import_fails_closed_when_clearing_current_provider_fails() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let sync_called = AtomicBool::new(false);
        let result = super::run_post_import_sync_for_sql_import_with(
            |app_type| {
                if app_type.as_str() == "claude" {
                    Err(crate::error::AppError::Config(
                        "settings.json read-only".to_string(),
                    ))
                } else {
                    Ok(())
                }
            },
            || {
                sync_called.store(true, Ordering::SeqCst);
                Ok(())
            },
        );

        assert!(
            result.is_err(),
            "post-import sync must fail closed when clearing current provider fails"
        );
        assert!(
            !sync_called.load(Ordering::SeqCst),
            "live sync must not run when clearing current provider pointers failed"
        );
    }
}
