//! 流式健康检查日志 DAO

use crate::database::{lock_conn, Database};
use crate::error::AppError;
use crate::services::stream_check::{StreamCheckConfig, StreamCheckResult};

impl Database {
    /// 保存流式检查日志
    pub fn save_stream_check_log(
        &self,
        provider_id: &str,
        provider_name: &str,
        app_type: &str,
        result: &StreamCheckResult,
    ) -> Result<i64, AppError> {
        let conn = lock_conn!(self.conn);

        conn.execute(
            "INSERT INTO stream_check_logs 
             (provider_id, provider_name, app_type, status, success, message, 
              response_time_ms, http_status, model_used, retry_count, tested_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            rusqlite::params![
                provider_id,
                provider_name,
                app_type,
                format!("{:?}", result.status).to_lowercase(),
                result.success,
                result.message,
                result.response_time_ms.map(|t| t as i64),
                result.http_status.map(|s| s as i64),
                result.model_used,
                result.retry_count as i64,
                result.tested_at,
            ],
        )
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(conn.last_insert_rowid())
    }

    /// 批量保存流式检查日志（单事务提交）
    pub fn save_stream_check_logs(
        &self,
        entries: &[(&str, &str, &str, &StreamCheckResult)],
    ) -> Result<(), AppError> {
        if entries.is_empty() {
            return Ok(());
        }

        let mut conn = lock_conn!(self.conn);
        let tx = conn
            .transaction()
            .map_err(|e| AppError::Database(e.to_string()))?;

        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO stream_check_logs 
                     (provider_id, provider_name, app_type, status, success, message, 
                      response_time_ms, http_status, model_used, retry_count, tested_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                )
                .map_err(|e| AppError::Database(e.to_string()))?;

            for (provider_id, provider_name, app_type, result) in entries {
                stmt.execute(rusqlite::params![
                    provider_id,
                    provider_name,
                    app_type,
                    format!("{:?}", result.status).to_lowercase(),
                    result.success,
                    result.message,
                    result.response_time_ms.map(|t| t as i64),
                    result.http_status.map(|s| s as i64),
                    result.model_used,
                    result.retry_count as i64,
                    result.tested_at,
                ])
                .map_err(|e| AppError::Database(e.to_string()))?;
            }
        }

        tx.commit().map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    /// 获取流式检查配置
    pub fn get_stream_check_config(&self) -> Result<StreamCheckConfig, AppError> {
        match self.get_setting("stream_check_config")? {
            Some(json) => serde_json::from_str(&json)
                .map_err(|e| AppError::Message(format!("解析配置失败: {e}"))),
            None => Ok(StreamCheckConfig::default()),
        }
    }

    /// Delete stream check logs older than `retain_days` days.
    /// Returns the number of deleted rows.
    pub fn cleanup_old_stream_check_logs(&self, retain_days: i64) -> Result<u64, AppError> {
        let cutoff = chrono::Utc::now().timestamp() - retain_days * 86400;
        let conn = lock_conn!(self.conn);
        let deleted = conn
            .execute(
                "DELETE FROM stream_check_logs WHERE tested_at < ?1",
                [cutoff],
            )
            .map_err(|e| AppError::Database(e.to_string()))?;
        if deleted > 0 {
            log::info!("Cleaned up {deleted} stream_check_logs older than {retain_days} days");
        }
        Ok(deleted as u64)
    }

    /// 保存流式检查配置
    pub fn save_stream_check_config(&self, config: &StreamCheckConfig) -> Result<(), AppError> {
        let json = serde_json::to_string(config)
            .map_err(|e| AppError::Message(format!("序列化配置失败: {e}")))?;
        self.set_setting("stream_check_config", &json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::stream_check::HealthStatus;

    fn sample_result(ms: u64, tested_at: i64) -> StreamCheckResult {
        StreamCheckResult {
            status: HealthStatus::Operational,
            success: true,
            message: "ok".to_string(),
            response_time_ms: Some(ms),
            http_status: Some(200),
            model_used: "test-model".to_string(),
            tested_at,
            retry_count: 0,
            error_category: None,
        }
    }

    #[test]
    fn test_save_stream_check_logs_empty_and_batch() {
        let db = Database::memory().expect("memory db");

        // Empty slice is a no-op
        db.save_stream_check_logs(&[]).expect("empty batch");

        let r1 = sample_result(120, 1_700_000_001);
        let r2 = sample_result(240, 1_700_000_002);
        let entries = vec![
            ("p1", "Provider 1", "claude", &r1),
            ("p2", "Provider 2", "claude", &r2),
        ];
        db.save_stream_check_logs(&entries)
            .expect("batch save stream check logs");

        let conn = db.conn.lock().expect("lock conn");
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM stream_check_logs", [], |row| {
                row.get(0)
            })
            .expect("count rows");
        assert_eq!(count, 2);
    }
}
