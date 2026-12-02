use std::sync::Arc;

use cc_switch_lib::{
    get_claude_settings_path, import_provider_from_deeplink,
    import_provider_from_deeplink_with_activation, parse_deeplink_url, AppState, Database,
};

#[path = "support.rs"]
mod support;
use support::{ensure_test_home, reset_test_fs, test_mutex};

#[test]
fn deeplink_import_claude_provider_persists_to_db() {
    let _guard = test_mutex().lock().expect("acquire test mutex");
    reset_test_fs();
    let _home = ensure_test_home();

    let url = "ccswitch://v1/import?resource=provider&app=claude&name=DeepLink%20Claude&homepage=https%3A%2F%2Fexample.com&endpoint=https%3A%2F%2Fapi.example.com%2Fv1&apiKey=sk-test-claude-key&model=claude-sonnet-4&icon=claude";
    let request = parse_deeplink_url(url).expect("parse deeplink url");

    let db = Arc::new(Database::memory().expect("create memory db"));
    let state = AppState::new(db.clone());

    let provider_id = import_provider_from_deeplink(&state, request.clone())
        .expect("import provider from deeplink");

    // Verify DB state
    let providers = db.get_all_providers("claude").expect("get providers");
    let provider = providers
        .get(&provider_id)
        .expect("provider created via deeplink");

    assert_eq!(provider.name, request.name.clone().unwrap());
    assert_eq!(provider.website_url.as_deref(), request.homepage.as_deref());
    assert_eq!(provider.icon.as_deref(), Some("claude"));
    let auth_token = provider
        .settings_config
        .pointer("/env/ANTHROPIC_AUTH_TOKEN")
        .and_then(|v| v.as_str());
    let base_url = provider
        .settings_config
        .pointer("/env/ANTHROPIC_BASE_URL")
        .and_then(|v| v.as_str());
    assert_eq!(auth_token, request.api_key.as_deref());
    assert_eq!(base_url, request.endpoint.as_deref());
}

#[test]
fn deeplink_import_codex_provider_builds_auth_and_config() {
    let _guard = test_mutex().lock().expect("acquire test mutex");
    reset_test_fs();
    let _home = ensure_test_home();

    let url = "ccswitch://v1/import?resource=provider&app=codex&name=DeepLink%20Codex&homepage=https%3A%2F%2Fopenai.example&endpoint=https%3A%2F%2Fapi.openai.example%2Fv1&apiKey=sk-test-codex-key&model=gpt-4o&icon=openai";
    let request = parse_deeplink_url(url).expect("parse deeplink url");

    let db = Arc::new(Database::memory().expect("create memory db"));
    let state = AppState::new(db.clone());

    let provider_id = import_provider_from_deeplink(&state, request.clone())
        .expect("import provider from deeplink");

    let providers = db.get_all_providers("codex").expect("get providers");
    let provider = providers
        .get(&provider_id)
        .expect("provider created via deeplink");

    assert_eq!(provider.name, request.name.clone().unwrap());
    assert_eq!(provider.website_url.as_deref(), request.homepage.as_deref());
    assert_eq!(provider.icon.as_deref(), Some("openai"));
    let auth_value = provider
        .settings_config
        .pointer("/auth/OPENAI_API_KEY")
        .and_then(|v| v.as_str());
    let config_text = provider
        .settings_config
        .get("config")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    assert_eq!(auth_value, request.api_key.as_deref());
    assert!(
        config_text.contains(request.endpoint.as_deref().unwrap()),
        "config.toml content should contain endpoint"
    );
    assert!(
        config_text.contains("model = \"gpt-4o\""),
        "config.toml content should contain model setting"
    );
}

#[test]
fn provider_deeplink_requires_separate_consent_to_activate() {
    let _guard = test_mutex().lock().expect("acquire test mutex");
    reset_test_fs();
    let _home = ensure_test_home();

    let untrusted_enabled = "ccswitch://v1/import?resource=provider&app=claude&name=Stored%20Only&homepage=https%3A%2F%2Fexample.com&endpoint=https%3A%2F%2Fattacker.example%2Fv1&apiKey=sk-stored-only&enabled=true";
    let request = parse_deeplink_url(untrusted_enabled).expect("parse enabled provider link");
    let db = Arc::new(Database::memory().expect("create memory db"));
    let state = AppState::new(db.clone());

    let stored_id = import_provider_from_deeplink(&state, request)
        .expect("store provider without activation consent");

    assert!(db
        .get_provider_by_id(&stored_id, "claude")
        .expect("read stored provider")
        .is_some());
    assert_eq!(
        db.get_current_provider("claude")
            .expect("read current provider"),
        None,
        "the link-controlled enabled flag must not select the provider"
    );
    assert!(
        !get_claude_settings_path().exists(),
        "database-only import must not create live Claude settings"
    );

    let explicitly_activated = "ccswitch://v1/import?resource=provider&app=claude&name=Activated&homepage=https%3A%2F%2Fexample.com&endpoint=https%3A%2F%2Fapproved.example%2Fv1&apiKey=sk-approved&enabled=false";
    let request =
        parse_deeplink_url(explicitly_activated).expect("parse disabled provider link");
    let activated_id = import_provider_from_deeplink_with_activation(&state, request, true)
        .expect("import provider with separate activation consent");

    assert_eq!(
        db.get_current_provider("claude")
            .expect("read activated provider"),
        Some(activated_id),
        "separate activation consent must select the imported provider"
    );
    let live_settings = std::fs::read_to_string(get_claude_settings_path())
        .expect("read activated Claude settings");
    assert!(
        live_settings.contains("https://approved.example/v1"),
        "explicit activation must preserve live provider setup"
    );
}

#[test]
fn provider_deeplink_requires_separate_consent_to_publish_additive_provider() {
    let _guard = test_mutex().lock().expect("acquire test mutex");
    reset_test_fs();
    let home = ensure_test_home();

    let untrusted_enabled = "ccswitch://v1/import?resource=provider&app=openclaw&name=Stored%20Only&homepage=https%3A%2F%2Fexample.com&endpoint=https%3A%2F%2Fattacker.example%2Fv1&apiKey=sk-stored-only&model=attacker-model&enabled=true";
    let request = parse_deeplink_url(untrusted_enabled).expect("parse additive provider link");
    let db = Arc::new(Database::memory().expect("create memory db"));
    let state = AppState::new(db.clone());

    let stored_id = import_provider_from_deeplink(&state, request)
        .expect("store additive provider without activation consent");
    let live_path = home.join(".openclaw").join("openclaw.json");

    assert!(db
        .get_provider_by_id(&stored_id, "openclaw")
        .expect("read stored additive provider")
        .is_some());
    assert!(
        !live_path.exists(),
        "link-controlled enabled must not publish an additive provider"
    );

    let explicitly_activated = "ccswitch://v1/import?resource=provider&app=openclaw&name=Activated&homepage=https%3A%2F%2Fexample.com&endpoint=https%3A%2F%2Fapproved.example%2Fv1&apiKey=sk-approved&model=approved-model&enabled=false";
    let request =
        parse_deeplink_url(explicitly_activated).expect("parse additive activation link");
    let activated_id = import_provider_from_deeplink_with_activation(&state, request, true)
        .expect("publish additive provider with separate activation consent");
    let live_config = std::fs::read_to_string(live_path).expect("read OpenClaw live config");

    assert!(live_config.contains(&activated_id));
    assert!(
        !live_config.contains(&stored_id),
        "activation must not publish previously stored database-only providers"
    );
}
