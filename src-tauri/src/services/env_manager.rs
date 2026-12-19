use super::env_checker::EnvConflict;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[cfg(target_os = "windows")]
use winreg::enums::*;
#[cfg(target_os = "windows")]
use winreg::RegKey;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupInfo {
    pub backup_path: String,
    pub timestamp: String,
    pub conflicts: Vec<EnvConflict>,
}

/// Validate a POSIX shell environment variable identifier (`^[A-Za-z_][A-Za-z0-9_]*$`, no NUL bytes).
fn validate_env_var_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.contains('\0') {
        return Err("无效的环境变量名".to_string());
    }
    let mut bytes = name.bytes();
    let Some(first) = bytes.next() else {
        return Err("无效的环境变量名".to_string());
    };
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return Err(format!("无效的环境变量名: {name}"));
    }
    if !bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err(format!("无效的环境变量名: {name}"));
    }
    Ok(())
}

/// POSIX single-quote a shell value (wrapping in `'...'` and escaping internal `'` as `'\''`).
#[cfg(not(target_os = "windows"))]
fn posix_single_quote(value: &str) -> Result<String, String> {
    if value.contains('\0') {
        return Err("环境变量值不能包含 NUL 字符".to_string());
    }
    let escaped = value.replace('\'', "'\\''");
    Ok(format!("'{escaped}'"))
}

/// Canonicalize `backup_path` and verify it is a regular `.json` file inside `backup_dir`.
fn resolve_confined_backup_path(backup_path: &str, backup_dir: &Path) -> Result<PathBuf, String> {
    if backup_path.trim().is_empty() || backup_path.contains('\0') {
        return Err("无效的备份文件路径".to_string());
    }

    let canonical_backup_dir = fs::canonicalize(backup_dir)
        .map_err(|e| format!("无法解析备份目录 {}: {e}", backup_dir.display()))?;
    let candidate = Path::new(backup_path);
    let canonical_path = fs::canonicalize(candidate)
        .map_err(|e| format!("无法解析备份文件路径 {backup_path}: {e}"))?;

    if !canonical_path.starts_with(&canonical_backup_dir) {
        return Err("备份文件路径不在允许的备份目录内".to_string());
    }

    if !canonical_path.is_file() {
        return Err("备份路径不是普通文件".to_string());
    }

    let is_json = canonical_path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"));
    if !is_json {
        return Err("备份文件必须是 .json 文件".to_string());
    }

    Ok(canonical_path)
}

/// Parse `"path:line"` with `rsplit_once(':')`, canonicalize the file path, and verify it matches
/// an allowlisted user shell profile path (rejecting symlinks that escape the allowed profile).
#[cfg(not(target_os = "windows"))]
fn resolve_confined_shell_profile_path(
    source_path: &str,
    allowed_paths: &[PathBuf],
) -> Result<PathBuf, String> {
    if source_path.contains('\0') {
        return Err("无效的文件路径格式".to_string());
    }
    let (file_path, line_str) = source_path
        .rsplit_once(':')
        .ok_or_else(|| "无效的文件路径格式".to_string())?;
    if file_path.is_empty() || line_str.parse::<usize>().ok().is_none_or(|n| n == 0) {
        return Err("无效的文件路径格式".to_string());
    }

    let candidate = Path::new(file_path);
    let canonical_candidate = fs::canonicalize(candidate)
        .map_err(|e| format!("无法解析配置文件路径 {file_path}: {e}"))?;
    if !canonical_candidate.is_file() {
        return Err("配置文件路径不是普通文件".to_string());
    }

    // Build canonical allowlist: for each allowed path `<home>/<rc>`, canonicalize its parent
    // directory and join the exact filename so a symlink like `~/.zshrc -> /etc/passwd` does NOT
    // become allowlisted.
    let is_allowed = allowed_paths.iter().any(|allowed| {
        let Some(parent) = allowed.parent() else {
            return false;
        };
        let Some(file_name) = allowed.file_name() else {
            return false;
        };
        let Ok(canonical_parent) = fs::canonicalize(parent) else {
            return false;
        };
        canonical_candidate == canonical_parent.join(file_name)
    });

    if !is_allowed {
        return Err("配置文件路径不在允许的用户 Shell 配置文件列表中".to_string());
    }

    Ok(canonical_candidate)
}

/// Delete environment variables with automatic backup
pub fn delete_env_vars(conflicts: Vec<EnvConflict>) -> Result<BackupInfo, String> {
    // Step 1: Create backup
    let backup_info = create_backup(&conflicts)?;

    // Step 2: Delete variables
    for conflict in &conflicts {
        match delete_single_env(conflict) {
            Ok(_) => {}
            Err(e) => {
                // If deletion fails, we keep the backup but return error
                return Err(format!(
                    "删除环境变量失败: {}. 备份已保存到: {}",
                    e, backup_info.backup_path
                ));
            }
        }
    }

    Ok(backup_info)
}

/// Create backup file before deletion
fn create_backup(conflicts: &[EnvConflict]) -> Result<BackupInfo, String> {
    let backup_dir = get_backup_dir()?;
    create_backup_in_dir(conflicts, &backup_dir)
}

fn create_backup_in_dir(
    conflicts: &[EnvConflict],
    backup_dir: &Path,
) -> Result<BackupInfo, String> {
    // Ensure `~/.cc-switch` and `~/.cc-switch/backups` have 0o700 permissions on Unix
    if let Some(app_dir) = backup_dir.parent() {
        if app_dir.file_name().and_then(|n| n.to_str()) == Some(".cc-switch") {
            crate::config::ensure_private_dir(app_dir)
                .map_err(|e| format!("创建配置目录失败: {e}"))?;
        }
    }
    crate::config::ensure_private_dir(backup_dir).map_err(|e| format!("创建备份目录失败: {e}"))?;

    // Generate backup file name with timestamp
    let timestamp = Utc::now().format("%Y%m%d_%H%M%S").to_string();
    let backup_file = backup_dir.join(format!("env-backup-{timestamp}.json"));

    // Create backup data
    let backup_info = BackupInfo {
        backup_path: backup_file.to_string_lossy().to_string(),
        timestamp: timestamp.clone(),
        conflicts: conflicts.to_vec(),
    };

    // Write backup file with 0o600 permissions on Unix
    let json = serde_json::to_string_pretty(&backup_info)
        .map_err(|e| format!("序列化备份数据失败: {e}"))?;

    crate::config::atomic_write_private(&backup_file, json.as_bytes())
        .map_err(|e| format!("写入备份文件失败: {e}"))?;

    Ok(backup_info)
}

/// Get backup directory path
fn get_backup_dir() -> Result<PathBuf, String> {
    #[cfg(not(target_os = "windows"))]
    let home = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
        .ok_or("无法获取用户主目录")?;
    #[cfg(target_os = "windows")]
    let home = dirs::home_dir().ok_or("无法获取用户主目录")?;
    Ok(home.join(".cc-switch").join("backups"))
}

/// Delete a single environment variable
#[cfg(target_os = "windows")]
fn delete_single_env(conflict: &EnvConflict) -> Result<(), String> {
    validate_env_var_name(&conflict.var_name)?;
    match conflict.source_type.as_str() {
        "system" => {
            if conflict.source_path.contains("HKEY_CURRENT_USER") {
                let hkcu = RegKey::predef(HKEY_CURRENT_USER)
                    .open_subkey_with_flags("Environment", KEY_ALL_ACCESS)
                    .map_err(|e| format!("打开注册表失败: {}", e))?;

                hkcu.delete_value(&conflict.var_name)
                    .map_err(|e| format!("删除注册表项失败: {}", e))?;
            } else if conflict.source_path.contains("HKEY_LOCAL_MACHINE") {
                let hklm = RegKey::predef(HKEY_LOCAL_MACHINE)
                    .open_subkey_with_flags(
                        "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment",
                        KEY_ALL_ACCESS,
                    )
                    .map_err(|e| format!("打开系统注册表失败 (需要管理员权限): {}", e))?;

                hklm.delete_value(&conflict.var_name)
                    .map_err(|e| format!("删除系统注册表项失败: {}", e))?;
            }
            Ok(())
        }
        "file" => Err("Windows 系统不应该有文件类型的环境变量".to_string()),
        _ => Err(format!("未知的环境变量来源类型: {}", conflict.source_type)),
    }
}

#[cfg(not(target_os = "windows"))]
fn delete_single_env(conflict: &EnvConflict) -> Result<(), String> {
    let allowed = super::env_checker::allowed_user_shell_config_paths();
    delete_single_env_with_allowed(conflict, &allowed)
}

#[cfg(not(target_os = "windows"))]
fn delete_single_env_with_allowed(
    conflict: &EnvConflict,
    allowed_paths: &[PathBuf],
) -> Result<(), String> {
    validate_env_var_name(&conflict.var_name)?;
    match conflict.source_type.as_str() {
        "file" => {
            let file_path =
                resolve_confined_shell_profile_path(&conflict.source_path, allowed_paths)?;

            // Read file content
            let content = fs::read_to_string(&file_path)
                .map_err(|e| format!("读取文件失败 {}: {e}", file_path.display()))?;

            // Filter out the line containing the environment variable
            let new_content: Vec<String> = content
                .lines()
                .filter(|line| {
                    let trimmed = line.trim();
                    let export_line = trimmed.strip_prefix("export ").unwrap_or(trimmed);

                    // Check if this line sets the target variable
                    if let Some(eq_pos) = export_line.find('=') {
                        let var_name = export_line[..eq_pos].trim();
                        var_name != conflict.var_name
                    } else {
                        true
                    }
                })
                .map(|s| s.to_string())
                .collect();

            // Write back to file
            fs::write(&file_path, new_content.join("\n"))
                .map_err(|e| format!("写入文件失败 {}: {e}", file_path.display()))?;

            Ok(())
        }
        "system" => {
            // On Unix, we can't directly delete process environment variables
            Ok(())
        }
        _ => Err(format!("未知的环境变量来源类型: {}", conflict.source_type)),
    }
}

/// Restore environment variables from backup
pub fn restore_from_backup(backup_path: String) -> Result<(), String> {
    let backup_dir = get_backup_dir()?;
    restore_from_backup_in_dir(&backup_path, &backup_dir)
}

fn restore_from_backup_in_dir(backup_path: &str, backup_dir: &Path) -> Result<(), String> {
    let confined_path = resolve_confined_backup_path(backup_path, backup_dir)?;

    // Read backup file
    let content =
        fs::read_to_string(&confined_path).map_err(|e| format!("读取备份文件失败: {e}"))?;

    let backup_info: BackupInfo =
        serde_json::from_str(&content).map_err(|e| format!("解析备份文件失败: {e}"))?;

    // Restore each variable
    for conflict in &backup_info.conflicts {
        restore_single_env(conflict)?;
    }

    Ok(())
}

/// Restore a single environment variable
#[cfg(target_os = "windows")]
fn restore_single_env(conflict: &EnvConflict) -> Result<(), String> {
    validate_env_var_name(&conflict.var_name)?;
    match conflict.source_type.as_str() {
        "system" => {
            if conflict.source_path.contains("HKEY_CURRENT_USER") {
                let (hkcu, _) = RegKey::predef(HKEY_CURRENT_USER)
                    .create_subkey("Environment")
                    .map_err(|e| format!("打开注册表失败: {}", e))?;

                hkcu.set_value(&conflict.var_name, &conflict.var_value)
                    .map_err(|e| format!("恢复注册表项失败: {}", e))?;
            } else if conflict.source_path.contains("HKEY_LOCAL_MACHINE") {
                let (hklm, _) = RegKey::predef(HKEY_LOCAL_MACHINE)
                    .create_subkey(
                        "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment",
                    )
                    .map_err(|e| format!("打开系统注册表失败 (需要管理员权限): {}", e))?;

                hklm.set_value(&conflict.var_name, &conflict.var_value)
                    .map_err(|e| format!("恢复系统注册表项失败: {}", e))?;
            }
            Ok(())
        }
        _ => Err(format!(
            "无法恢复类型为 {} 的环境变量",
            conflict.source_type
        )),
    }
}

#[cfg(not(target_os = "windows"))]
fn restore_single_env(conflict: &EnvConflict) -> Result<(), String> {
    let allowed = super::env_checker::allowed_user_shell_config_paths();
    restore_single_env_with_allowed(conflict, &allowed)
}

#[cfg(not(target_os = "windows"))]
fn restore_single_env_with_allowed(
    conflict: &EnvConflict,
    allowed_paths: &[PathBuf],
) -> Result<(), String> {
    validate_env_var_name(&conflict.var_name)?;
    match conflict.source_type.as_str() {
        "file" => {
            let file_path =
                resolve_confined_shell_profile_path(&conflict.source_path, allowed_paths)?;

            // Read file content
            let mut content = fs::read_to_string(&file_path)
                .map_err(|e| format!("读取文件失败 {}: {e}", file_path.display()))?;

            // Append the environment variable line using POSIX single-quoting
            let quoted_value = posix_single_quote(&conflict.var_value)?;
            let export_line = format!("\nexport {}={quoted_value}", conflict.var_name);
            content.push_str(&export_line);

            // Write back to file
            fs::write(&file_path, content)
                .map_err(|e| format!("写入文件失败 {}: {e}", file_path.display()))?;

            Ok(())
        }
        _ => Err(format!(
            "无法恢复类型为 {} 的环境变量",
            conflict.source_type
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_backup_dir_creation() {
        let backup_dir = get_backup_dir();
        assert!(backup_dir.is_ok());
    }

    #[test]
    fn validate_env_var_name_accepts_valid_and_rejects_invalid() {
        assert!(validate_env_var_name("ANTHROPIC_API_KEY").is_ok());
        assert!(validate_env_var_name("_PRIVATE_1").is_ok());

        for invalid in [
            "", "1INVALID", "FOO;id", "FOO=BAR", "FOO BAR", "FOO\0BAR", "FOO\nBAR",
        ] {
            assert!(
                validate_env_var_name(invalid).is_err(),
                "expected invalid var name to be rejected: {invalid:?}"
            );
        }
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn restore_single_env_posix_single_quotes_special_chars_and_round_trips() {
        let temp = tempfile::tempdir().expect("tempdir");
        let profile = temp.path().join(".zshrc");
        fs::write(&profile, "# existing\n").expect("write profile");

        let tricky_value = "val with spaces; $(touch /tmp/pwn) `id` 'single' \"double\"\nline2";
        let conflict = EnvConflict {
            var_name: "ANTHROPIC_API_KEY".to_string(),
            var_value: tricky_value.to_string(),
            source_type: "file".to_string(),
            source_path: format!("{}:1", profile.display()),
        };

        restore_single_env_with_allowed(&conflict, std::slice::from_ref(&profile))
            .expect("restore should succeed");

        let content = fs::read_to_string(&profile).expect("read profile");
        let expected_quoted = posix_single_quote(tricky_value).unwrap();
        assert!(
            content.contains(&format!("\nexport ANTHROPIC_API_KEY={expected_quoted}")),
            "expected POSIX single-quoted export in profile:\n{content}"
        );
        assert_eq!(
            super::super::env_checker::parse_shell_value(&expected_quoted),
            tricky_value
        );
    }

    #[test]
    fn resolve_confined_backup_path_rejects_escape_and_non_json() {
        let temp = tempfile::tempdir().expect("tempdir");
        let backup_dir = temp.path().join("backups");
        fs::create_dir_all(&backup_dir).expect("mkdir backups");

        let valid = backup_dir.join("env-backup-20260101_000000.json");
        fs::write(&valid, "{}").expect("write valid");
        let outside = temp.path().join("outside.json");
        fs::write(&outside, "{}").expect("write outside");
        let wrong_ext = backup_dir.join("notes.txt");
        fs::write(&wrong_ext, "hi").expect("write txt");

        assert!(resolve_confined_backup_path(&valid.to_string_lossy(), &backup_dir).is_ok());
        assert!(resolve_confined_backup_path(&outside.to_string_lossy(), &backup_dir).is_err());
        assert!(resolve_confined_backup_path(&wrong_ext.to_string_lossy(), &backup_dir).is_err());

        #[cfg(unix)]
        {
            let link = backup_dir.join("escape.json");
            std::os::unix::fs::symlink(&outside, &link).expect("symlink");
            assert!(resolve_confined_backup_path(&link.to_string_lossy(), &backup_dir).is_err());
        }
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn resolve_confined_shell_profile_path_enforces_allowlist_and_line_suffix() {
        let temp = tempfile::tempdir().expect("tempdir");
        let allowed_rc = temp.path().join(".zshrc");
        fs::write(&allowed_rc, "export ANTHROPIC_API_KEY=old\n").expect("write rc");
        let other_file = temp.path().join("secret.txt");
        fs::write(&other_file, "secret").expect("write secret");

        let allowed = vec![allowed_rc.clone()];

        // Valid allowlisted profile with line number
        assert!(resolve_confined_shell_profile_path(
            &format!("{}:1", allowed_rc.display()),
            &allowed
        )
        .is_ok());

        // Missing or non-numeric line number rejected
        assert!(
            resolve_confined_shell_profile_path(&allowed_rc.to_string_lossy(), &allowed).is_err()
        );
        assert!(resolve_confined_shell_profile_path(
            &format!("{}:abc", allowed_rc.display()),
            &allowed
        )
        .is_err());

        // Non-allowlisted file rejected
        assert!(resolve_confined_shell_profile_path(
            &format!("{}:1", other_file.display()),
            &allowed
        )
        .is_err());

        // Directory with colon in name works via rsplit_once(':')
        let colon_home = temp.path().join("dir:with:colon");
        fs::create_dir_all(&colon_home).expect("mkdir colon dir");
        let colon_rc = colon_home.join(".bashrc");
        fs::write(&colon_rc, "export ANTHROPIC_API_KEY=old\n").expect("write colon rc");
        assert!(resolve_confined_shell_profile_path(
            &format!("{}:1", colon_rc.display()),
            std::slice::from_ref(&colon_rc)
        )
        .is_ok());

        // Symlink ~/.profile -> secret.txt must be rejected
        #[cfg(unix)]
        {
            let symlink_rc = temp.path().join(".profile");
            std::os::unix::fs::symlink(&other_file, &symlink_rc).expect("symlink");
            assert!(resolve_confined_shell_profile_path(
                &format!("{}:1", symlink_rc.display()),
                std::slice::from_ref(&symlink_rc)
            )
            .is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn create_backup_sets_0700_dir_and_0600_file_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().expect("tempdir");
        let app_dir = temp.path().join(".cc-switch");
        let backup_dir = app_dir.join("backups");

        let conflict = EnvConflict {
            var_name: "ANTHROPIC_API_KEY".to_string(),
            var_value: "sk-ant-secret".to_string(),
            source_type: "file".to_string(),
            source_path: "/tmp/.zshrc:1".to_string(),
        };

        let info = create_backup_in_dir(&[conflict], &backup_dir).expect("create backup");
        let backup_file = PathBuf::from(&info.backup_path);

        assert_eq!(
            fs::metadata(&app_dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&backup_dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&backup_file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
