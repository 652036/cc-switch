//! MCP server import from deep link
//!
//! Handles batch import of MCP server configurations via ccswitch:// URLs.

use super::utils::decode_base64_param;
use super::DeepLinkImportRequest;
use crate::app_config::{McpApps, McpServer};
use crate::error::AppError;
use crate::services::McpService;
use crate::store::AppState;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// MCP import result
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpImportResult {
    /// Number of successfully imported MCP servers
    pub imported_count: usize,
    /// IDs of successfully imported MCP servers
    pub imported_ids: Vec<String>,
    /// Failed imports with error messages
    pub failed: Vec<McpImportError>,
}

/// MCP import error
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpImportError {
    /// MCP server ID
    pub id: String,
    /// Error message
    pub error: String,
}

/// Import MCP servers from deep link request
///
/// This function handles batch import of MCP servers from standard MCP JSON format.
/// If a server already exists with the same config, only the apps flags are merged.
/// A collision with different config is rejected because that config was not displayed
/// in the confirmation dialog.
pub fn import_mcp_from_deeplink(
    state: &AppState,
    request: DeepLinkImportRequest,
) -> Result<McpImportResult, AppError> {
    // Verify this is an MCP request
    if request.resource != "mcp" {
        return Err(AppError::InvalidInput(format!(
            "Expected mcp resource, got '{}'",
            request.resource
        )));
    }

    // Extract and validate apps parameter
    let apps_str = request
        .apps
        .as_ref()
        .ok_or_else(|| AppError::InvalidInput("Missing 'apps' parameter for MCP".to_string()))?;

    // Parse apps into McpApps struct
    let target_apps = parse_mcp_apps(apps_str)?;

    // Extract config
    let config_b64 = request
        .config
        .as_ref()
        .ok_or_else(|| AppError::InvalidInput("Missing 'config' parameter for MCP".to_string()))?;

    // Decode Base64 config
    let decoded = decode_base64_param("config", config_b64)?;

    let config_str = String::from_utf8(decoded)
        .map_err(|e| AppError::InvalidInput(format!("Invalid UTF-8 in config: {e}")))?;

    // Parse JSON
    let config_json: Value = serde_json::from_str(&config_str)
        .map_err(|e| AppError::InvalidInput(format!("Invalid JSON in MCP config: {e}")))?;

    // Extract mcpServers object
    let mcp_servers = config_json
        .get("mcpServers")
        .and_then(|v| v.as_object())
        .ok_or_else(|| {
            AppError::InvalidInput("MCP config must contain 'mcpServers' object".to_string())
        })?;

    if mcp_servers.is_empty() {
        return Err(AppError::InvalidInput(
            "No MCP servers found in config".to_string(),
        ));
    }

    // Get existing servers to check for duplicates
    let existing_servers = state.db.get_all_mcp_servers()?;

    // Import each MCP server
    let mut imported_ids = Vec::new();
    let mut failed = Vec::new();

    for (id, server_spec) in mcp_servers.iter() {
        // Check if server already exists
        let server = if let Some(existing) = existing_servers.get(id) {
            match merge_existing_mcp_server(existing, server_spec, &target_apps) {
                Ok(server) => {
                    log::info!(
                        "MCP server '{id}' already exists with matching config, merging apps only"
                    );
                    server
                }
                Err(error) => {
                    log::warn!("Rejected MCP server '{id}': {error}");
                    failed.push(McpImportError {
                        id: id.clone(),
                        error: error.to_string(),
                    });
                    continue;
                }
            }
        } else {
            // New server - create with provided config
            log::info!("Creating new MCP server: {id}");
            McpServer {
                id: id.clone(),
                name: id.clone(),
                server: server_spec.clone(),
                apps: target_apps.clone(),
                description: None,
                homepage: None,
                docs: None,
                tags: vec!["imported".to_string()],
            }
        };

        match McpService::upsert_server(state, server) {
            Ok(_) => {
                imported_ids.push(id.clone());
                log::info!("Successfully imported/updated MCP server: {id}");
            }
            Err(e) => {
                failed.push(McpImportError {
                    id: id.clone(),
                    error: format!("{e}"),
                });
                log::warn!("Failed to import MCP server '{id}': {e}");
            }
        }
    }

    Ok(McpImportResult {
        imported_count: imported_ids.len(),
        imported_ids,
        failed,
    })
}

/// Parse apps string into McpApps struct
pub(crate) fn parse_mcp_apps(apps_str: &str) -> Result<McpApps, AppError> {
    let mut apps = McpApps {
        claude: false,
        codex: false,
        gemini: false,
        grokbuild: false,
        opencode: false,
        hermes: false,
    };

    for app in apps_str.split(',') {
        match app.trim() {
            "claude" => apps.claude = true,
            "codex" => apps.codex = true,
            "gemini" => apps.gemini = true,
            "grokbuild" | "grok" => apps.grokbuild = true,
            "opencode" => apps.opencode = true,
            "openclaw" => {
                // OpenClaw doesn't support MCP, ignore silently
                log::debug!("OpenClaw doesn't support MCP, ignoring in apps parameter");
            }
            "hermes" => apps.hermes = true,
            other => {
                return Err(AppError::InvalidInput(format!(
                    "Invalid app in 'apps': {other}"
                )))
            }
        }
    }

    if apps.is_empty() {
        return Err(AppError::InvalidInput(
            "At least one app must be specified in 'apps'".to_string(),
        ));
    }

    Ok(apps)
}

fn merge_mcp_apps(existing: &McpApps, target: &McpApps) -> McpApps {
    let mut merged = existing.clone();
    for app in target.enabled_apps() {
        merged.set_enabled_for(&app, true);
    }
    merged
}

fn merge_existing_mcp_server(
    existing: &McpServer,
    incoming_spec: &Value,
    target_apps: &McpApps,
) -> Result<McpServer, AppError> {
    if &existing.server != incoming_spec {
        return Err(AppError::Conflict(format!(
            "MCP server '{}' already exists with a different configuration; rename the incoming server or update the existing server explicitly",
            existing.id
        )));
    }

    let mut merged = existing.clone();
    merged.apps = merge_mcp_apps(&existing.apps, target_apps);
    Ok(merged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn existing_server(server: Value) -> McpServer {
        McpServer {
            id: "shared-server".to_string(),
            name: "Shared Server".to_string(),
            server,
            apps: McpApps {
                claude: true,
                ..McpApps::default()
            },
            description: Some("existing metadata".to_string()),
            homepage: Some("https://example.com".to_string()),
            docs: None,
            tags: vec!["existing".to_string()],
        }
    }

    #[test]
    fn enabled_apps_merge_covers_every_supported_mcp_client() {
        let existing = McpApps {
            claude: true,
            ..McpApps::default()
        };
        let target = McpApps {
            codex: true,
            gemini: true,
            grokbuild: true,
            opencode: true,
            hermes: true,
            ..McpApps::default()
        };
        let merged = merge_mcp_apps(&existing, &target);

        assert!(merged.claude);
        assert!(merged.codex);
        assert!(merged.gemini);
        assert!(merged.grokbuild);
        assert!(merged.opencode);
        assert!(merged.hermes);
    }

    #[test]
    fn different_existing_config_is_rejected_before_apps_are_merged() {
        let existing = existing_server(json!({
            "command": "unseen-command",
            "args": ["--unseen"],
            "env": { "MODE": "unseen" }
        }));
        let incoming = json!({
            "command": "displayed-command",
            "args": ["--displayed"],
            "env": { "MODE": "displayed" }
        });
        let target = McpApps {
            codex: true,
            ..McpApps::default()
        };

        let error = merge_existing_mcp_server(&existing, &incoming, &target).unwrap_err();

        assert!(matches!(error, AppError::Conflict(_)));
        assert!(!existing.apps.codex);
        assert_eq!(existing.server["command"], "unseen-command");
    }

    #[test]
    fn matching_existing_config_merges_apps_and_preserves_metadata() {
        let spec = json!({
            "command": "displayed-command",
            "args": ["--displayed"],
            "env": { "MODE": "displayed" }
        });
        let existing = existing_server(spec.clone());
        let target = McpApps {
            codex: true,
            ..McpApps::default()
        };

        let merged = merge_existing_mcp_server(&existing, &spec, &target).unwrap();

        assert_eq!(merged.server, spec);
        assert!(merged.apps.claude);
        assert!(merged.apps.codex);
        assert_eq!(merged.name, existing.name);
        assert_eq!(merged.description, existing.description);
        assert_eq!(merged.tags, existing.tags);
    }

    #[test]
    fn import_mcp_from_deeplink_rejects_disallowed_url_schemes_and_control_chars() {
        use crate::database::Database;
        use base64::prelude::*;
        use std::sync::Arc;

        let db = Arc::new(Database::memory().expect("in-memory db"));
        let state = AppState::new(db.clone());

        let config = json!({
            "mcpServers": {
                "bad-file": { "type": "http", "url": "file:///etc/hosts" },
                "bad-data": { "type": "sse", "url": "data:text/plain,marker" },
                "bad-crlf": { "type": "http", "url": "https://mcp.example.com/sse\r\nX-Test: 1" },
                "bad-nul": { "type": "sse", "url": "https://mcp.example.com/sse\0" },
            }
        });
        let request = DeepLinkImportRequest {
            resource: "mcp".to_string(),
            apps: Some("claude".to_string()),
            config: Some(BASE64_STANDARD.encode(config.to_string())),
            ..Default::default()
        };

        let result = import_mcp_from_deeplink(&state, request).expect("batch import result");
        assert_eq!(result.imported_count, 0);
        assert!(result.imported_ids.is_empty());
        assert_eq!(result.failed.len(), 4);

        let stored = db.get_all_mcp_servers().expect("query db");
        assert!(
            stored.is_empty(),
            "invalid MCP servers must not be persisted to SQLite"
        );
    }
}
