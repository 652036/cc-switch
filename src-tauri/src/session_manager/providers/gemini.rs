use std::collections::HashSet;
use std::fmt;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::Value;

use crate::session_manager::{cache, SessionMessage, SessionMeta};

use super::utils::{parse_timestamp_to_ms, truncate_summary};

const PROVIDER_ID: &str = "gemini";

pub fn scan_sessions() -> Vec<SessionMeta> {
    let gemini_dir = crate::gemini_config::get_gemini_dir();
    let tmp_dir = gemini_dir.join("tmp");
    if !tmp_dir.exists() {
        cache::prune_provider_files(PROVIDER_ID, &HashSet::new());
        return Vec::new();
    }

    let mut sessions = Vec::new();
    let mut seen_paths = HashSet::new();

    // Iterate over project directories: tmp/<project_name>/chats/session-*.json
    let project_dirs = match std::fs::read_dir(&tmp_dir) {
        Ok(entries) => entries,
        Err(_) => return Vec::new(),
    };

    for entry in project_dirs.flatten() {
        let chats_dir = entry.path().join("chats");
        if !chats_dir.is_dir() {
            continue;
        }

        let chat_files = match std::fs::read_dir(&chats_dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };

        let project_root_file = entry.path().join(".project_root");
        let project_dir = std::fs::read_to_string(project_root_file).ok();

        for file_entry in chat_files.flatten() {
            let path = file_entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            seen_paths.insert(path.clone());
            let fp = cache::file_fingerprint(&path);
            let meta = if let Some(fp) = fp {
                if let Some(cached) = cache::get_file_meta(PROVIDER_ID, &path, fp) {
                    cached
                } else {
                    let parsed = parse_session(&path);
                    cache::put_file_meta(PROVIDER_ID, path, fp, parsed.clone());
                    parsed
                }
            } else {
                parse_session(&path)
            };
            if let Some(meta) = meta {
                sessions.push(SessionMeta {
                    project_dir: project_dir.clone(),
                    ..meta
                });
            }
        }
    }

    cache::prune_provider_files(PROVIDER_ID, &seen_paths);
    sessions
}

pub fn load_messages(path: &Path) -> Result<Vec<SessionMessage>, String> {
    let data = std::fs::read_to_string(path).map_err(|e| format!("Failed to read session: {e}"))?;
    let value: Value =
        serde_json::from_str(&data).map_err(|e| format!("Failed to parse session JSON: {e}"))?;

    let messages = value
        .get("messages")
        .and_then(Value::as_array)
        .ok_or_else(|| "No messages array found".to_string())?;

    let mut result = Vec::new();
    for msg in messages {
        let role = match msg.get("type").and_then(Value::as_str) {
            Some("gemini") => "assistant",
            Some("user") => "user",
            Some("info") | Some("error") => continue,
            Some(_) | None => continue,
        };

        // Gemini content may be a plain string or an array of {text: ...} objects
        let mut content = match msg.get("content") {
            Some(Value::String(s)) => s.to_string(),
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|item| item.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };

        // Append tool call names from the optional toolCalls array
        if let Some(Value::Array(calls)) = msg.get("toolCalls") {
            for call in calls {
                if let Some(name) = call.get("name").and_then(Value::as_str) {
                    if !content.is_empty() {
                        content.push('\n');
                    }
                    content.push_str(&format!("[Tool: {name}]"));
                }
            }
        }

        if content.trim().is_empty() {
            continue;
        }

        let ts = msg.get("timestamp").and_then(parse_timestamp_to_ms);

        result.push(SessionMessage {
            role: role.to_string(),
            content,
            ts,
        });
    }

    Ok(result)
}

pub fn delete_session(_root: &Path, path: &Path, session_id: &str) -> Result<bool, String> {
    let meta = parse_session(path).ok_or_else(|| {
        format!(
            "Failed to parse Gemini session metadata: {}",
            path.display()
        )
    })?;

    if meta.session_id != session_id {
        return Err(format!(
            "Gemini session ID mismatch: expected {session_id}, found {}",
            meta.session_id
        ));
    }

    std::fs::remove_file(path).map_err(|e| {
        format!(
            "Failed to delete Gemini session file {}: {e}",
            path.display()
        )
    })?;

    Ok(true)
}

struct OptionalString(Option<String>);

impl<'de> Deserialize<'de> for OptionalString {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct OptionalStringVisitor;
        impl<'de> Visitor<'de> for OptionalStringVisitor {
            type Value = OptionalString;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("any JSON value")
            }

            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(OptionalString(Some(v.to_string())))
            }

            fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
                Ok(OptionalString(Some(v)))
            }

            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(OptionalString(None))
            }

            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(OptionalString(None))
            }

            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(OptionalString(None))
            }

            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(OptionalString(None))
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(OptionalString(None))
            }

            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(OptionalString(None))
            }

            fn visit_some<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
            where
                D: Deserializer<'de>,
            {
                OptionalString::deserialize(deserializer)
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(OptionalString(None))
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(OptionalString(None))
            }
        }
        deserializer.deserialize_any(OptionalStringVisitor)
    }
}

struct OptionalTimestampMs(Option<i64>);

impl<'de> Deserialize<'de> for OptionalTimestampMs {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct TimestampVisitor;
        impl<'de> Visitor<'de> for TimestampVisitor {
            type Value = OptionalTimestampMs;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a timestamp string or number")
            }

            fn visit_i64<E>(self, n: i64) -> Result<Self::Value, E> {
                Ok(OptionalTimestampMs(Some(if n > 1_000_000_000_000 {
                    n
                } else {
                    n * 1000
                })))
            }

            fn visit_u64<E>(self, n: u64) -> Result<Self::Value, E> {
                let n = n as i64;
                Ok(OptionalTimestampMs(Some(if n > 1_000_000_000_000 {
                    n
                } else {
                    n * 1000
                })))
            }

            fn visit_f64<E>(self, n: f64) -> Result<Self::Value, E> {
                let n = n as i64;
                Ok(OptionalTimestampMs(Some(if n > 1_000_000_000_000 {
                    n
                } else {
                    n * 1000
                })))
            }

            fn visit_str<E>(self, raw: &str) -> Result<Self::Value, E> {
                let ts = chrono::DateTime::parse_from_rfc3339(raw)
                    .ok()
                    .map(|dt| dt.timestamp_millis());
                Ok(OptionalTimestampMs(ts))
            }

            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(OptionalTimestampMs(None))
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(OptionalTimestampMs(None))
            }

            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(OptionalTimestampMs(None))
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(OptionalTimestampMs(None))
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(OptionalTimestampMs(None))
            }
        }
        deserializer.deserialize_any(TimestampVisitor)
    }
}

struct MessageProbe {
    msg_type: Option<String>,
    content: Option<String>,
}

impl<'de> Deserialize<'de> for MessageProbe {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct MessageProbeVisitor;
        impl<'de> Visitor<'de> for MessageProbeVisitor {
            type Value = MessageProbe;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a Gemini message object")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut msg_type = None;
                let mut content = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "type" => msg_type = map.next_value::<OptionalString>()?.0,
                        "content" => content = map.next_value::<OptionalString>()?.0,
                        _ => {
                            let _ = map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(MessageProbe { msg_type, content })
            }

            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(MessageProbe {
                    msg_type: None,
                    content: None,
                })
            }

            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(MessageProbe {
                    msg_type: None,
                    content: None,
                })
            }

            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(MessageProbe {
                    msg_type: None,
                    content: None,
                })
            }

            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(MessageProbe {
                    msg_type: None,
                    content: None,
                })
            }

            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(MessageProbe {
                    msg_type: None,
                    content: None,
                })
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(MessageProbe {
                    msg_type: None,
                    content: None,
                })
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(MessageProbe {
                    msg_type: None,
                    content: None,
                })
            }
        }
        deserializer.deserialize_any(MessageProbeVisitor)
    }
}

struct FirstUserMessageTitle(Option<String>);

impl<'de> Deserialize<'de> for FirstUserMessageTitle {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct MessagesVisitor;
        impl<'de> Visitor<'de> for MessagesVisitor {
            type Value = FirstUserMessageTitle;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a messages array")
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let mut title = None;
                let mut found_first_user = false;
                while let Some(found) = if found_first_user {
                    seq.next_element::<IgnoredAny>()?.map(|_| None)
                } else {
                    seq.next_element::<MessageProbe>()?.map(Some)
                } {
                    if let Some(probe) = found {
                        if probe.msg_type.as_deref() == Some("user") {
                            found_first_user = true;
                            title = probe
                                .content
                                .as_deref()
                                .filter(|s| !s.trim().is_empty())
                                .map(|s| truncate_summary(s, 160));
                        }
                    }
                }
                Ok(FirstUserMessageTitle(title))
            }

            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(FirstUserMessageTitle(None))
            }

            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(FirstUserMessageTitle(None))
            }

            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(FirstUserMessageTitle(None))
            }

            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(FirstUserMessageTitle(None))
            }

            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(FirstUserMessageTitle(None))
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(FirstUserMessageTitle(None))
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(FirstUserMessageTitle(None))
            }
        }
        deserializer.deserialize_any(MessagesVisitor)
    }
}

struct StreamingGeminiMeta {
    session_id: Option<String>,
    created_at: Option<i64>,
    last_active_at: Option<i64>,
    title: Option<String>,
}

impl<'de> Deserialize<'de> for StreamingGeminiMeta {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct GeminiRootVisitor;
        impl<'de> Visitor<'de> for GeminiRootVisitor {
            type Value = StreamingGeminiMeta;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a Gemini session JSON object")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut session_id = None;
                let mut created_at = None;
                let mut last_active_at = None;
                let mut title = None;

                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "sessionId" => session_id = map.next_value::<OptionalString>()?.0,
                        "startTime" => created_at = map.next_value::<OptionalTimestampMs>()?.0,
                        "lastUpdated" => {
                            last_active_at = map.next_value::<OptionalTimestampMs>()?.0;
                        }
                        "messages" => title = map.next_value::<FirstUserMessageTitle>()?.0,
                        _ => {
                            let _ = map.next_value::<IgnoredAny>()?;
                        }
                    }
                }

                Ok(StreamingGeminiMeta {
                    session_id,
                    created_at,
                    last_active_at,
                    title,
                })
            }
        }
        deserializer
            .deserialize_map(GeminiRootVisitor)
            .map_err(de::Error::custom)
    }
}

fn parse_session(path: &Path) -> Option<SessionMeta> {
    let file = File::open(path).ok()?;
    let reader = BufReader::new(file);
    let parsed: StreamingGeminiMeta = serde_json::from_reader(reader).ok()?;

    let session_id = parsed.session_id?;
    let created_at = parsed.created_at;
    let last_active_at = parsed.last_active_at;
    let title = parsed.title;
    let source_path = path.to_string_lossy().to_string();

    Some(SessionMeta {
        provider_id: PROVIDER_ID.to_string(),
        session_id: session_id.clone(),
        title: title.clone(),
        summary: title,
        project_dir: None, // (optionally) populated later
        created_at,
        last_active_at: last_active_at.or(created_at),
        source_path: Some(source_path),
        resume_command: crate::session_manager::terminal::build_resume_command(
            "gemini",
            &["--resume"],
            &session_id,
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn delete_session_removes_json_file() {
        let temp = tempdir().expect("tempdir");
        let path = temp.path().join("session-2026-03-06T10-17-test.json");
        std::fs::write(
            &path,
            r#"{
              "sessionId": "gemini-session-123",
              "startTime": "2026-03-06T10:17:58.000Z",
              "lastUpdated": "2026-03-06T10:20:00.000Z",
              "messages": [
                {
                  "id": "msg-1",
                  "timestamp": "2026-03-06T10:17:58.000Z",
                  "type": "user",
                  "content": "hello"
                }
              ]
            }"#,
        )
        .expect("write session");

        delete_session(temp.path(), &path, "gemini-session-123").expect("delete session");

        assert!(!path.exists());
    }

    #[test]
    fn load_messages_handles_array_content() {
        let temp = tempdir().expect("tempdir");
        let path = temp.path().join("session.json");
        std::fs::write(
            &path,
            r#"{
              "sessionId": "test",
              "messages": [
                {"id":"1","timestamp":"2026-03-06T10:00:00Z","type":"user","content":[{"text":"hello"}]},
                {"id":"2","timestamp":"2026-03-06T10:00:01Z","type":"gemini","content":"world"},
                {"id":"3","timestamp":"2026-03-06T10:00:02Z","type":"info","content":"system info"},
                {"id":"4","timestamp":"2026-03-06T10:00:03Z","type":"error","content":"MCP ERROR"}
              ]
            }"#,
        )
        .expect("write");

        let msgs = load_messages(&path).expect("load");
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].role, "user");
        assert_eq!(msgs[0].content, "hello");
        assert_eq!(msgs[1].role, "assistant");
        assert_eq!(msgs[1].content, "world");
    }

    #[test]
    fn load_messages_includes_tool_calls() {
        let temp = tempdir().expect("tempdir");
        let path = temp.path().join("session.json");
        std::fs::write(
            &path,
            r#"{
              "sessionId": "test",
              "messages": [
                {"id":"1","timestamp":"2026-03-10T08:24:50Z","type":"gemini","content":"","toolCalls":[{"id":"call_1","name":"web_search","args":{"query":"test"}}]},
                {"id":"2","timestamp":"2026-03-10T08:25:00Z","type":"gemini","content":"Here are the results.","toolCalls":[{"id":"call_2","name":"web_fetch","args":{"url":"http://example.com"}}]}
              ]
            }"#,
        )
        .expect("write");

        let msgs = load_messages(&path).expect("load");
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].role, "assistant");
        assert!(msgs[0].content.contains("[Tool: web_search]"));
        assert_eq!(msgs[1].role, "assistant");
        assert!(msgs[1].content.contains("Here are the results."));
        assert!(msgs[1].content.contains("[Tool: web_fetch]"));
    }

    #[test]
    fn streaming_parse_session_matches_full_value_parse() {
        let temp = tempdir().expect("tempdir");
        let path = temp.path().join("large-session.json");
        let big_payload = "a".repeat(4096);
        let mut msgs = Vec::new();
        msgs.push(serde_json::json!({
            "id": "0",
            "timestamp": "2026-03-10T08:00:00Z",
            "type": "info",
            "content": "system banner"
        }));
        msgs.push(serde_json::json!({
            "id": "1",
            "timestamp": "2026-03-10T08:00:01Z",
            "type": "user",
            "content": "Explain streaming serde visitors in Rust"
        }));
        for i in 2..200 {
            msgs.push(serde_json::json!({
                "id": i.to_string(),
                "timestamp": "2026-03-10T08:01:00Z",
                "type": if i % 2 == 0 { "gemini" } else { "user" },
                "content": format!("msg {i}: {big_payload}"),
                "toolCalls": [{"id": "c1", "name": "read_file", "args": {"blob": big_payload}}]
            }));
        }
        let doc = serde_json::json!({
            "sessionId": "gemini-stream-parity-1",
            "startTime": "2026-03-10T08:00:00.000Z",
            "lastUpdated": "2026-03-10T08:30:00.000Z",
            "extraNested": {"ignored": [1, 2, 3]},
            "messages": msgs,
        });
        std::fs::write(&path, serde_json::to_string(&doc).unwrap()).expect("write");

        let streamed = parse_session(&path).expect("streamed parse");

        // Reference full-Value parse
        let data = std::fs::read_to_string(&path).unwrap();
        let value: Value = serde_json::from_str(&data).unwrap();
        let ref_session_id = value.get("sessionId").and_then(Value::as_str).unwrap();
        let ref_created = value.get("startTime").and_then(parse_timestamp_to_ms);
        let ref_updated = value.get("lastUpdated").and_then(parse_timestamp_to_ms);
        let ref_title = value
            .get("messages")
            .and_then(Value::as_array)
            .and_then(|arr| {
                arr.iter()
                    .find(|m| m.get("type").and_then(Value::as_str) == Some("user"))
                    .and_then(|m| m.get("content").and_then(Value::as_str))
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| truncate_summary(s, 160))
            });

        assert_eq!(streamed.session_id, ref_session_id);
        assert_eq!(streamed.created_at, ref_created);
        assert_eq!(streamed.last_active_at, ref_updated.or(ref_created));
        assert_eq!(streamed.title, ref_title);
        assert_eq!(streamed.summary, ref_title);
        assert_eq!(
            streamed.resume_command.as_deref(),
            Some("gemini --resume gemini-stream-parity-1")
        );
    }

    #[test]
    fn parse_session_escapes_shell_metacharacters_in_resume_command() {
        let temp = tempdir().expect("tempdir");
        let path = temp.path().join("session-inject.json");
        std::fs::write(
            &path,
            r#"{
              "sessionId": "gem;$(touch /tmp/pwn)`id`'quote'",
              "startTime": "2026-03-06T10:00:00Z",
              "messages": []
            }"#,
        )
        .expect("write");

        let meta = parse_session(&path).expect("parse");
        let expected = crate::session_manager::terminal::build_resume_command(
            "gemini",
            &["--resume"],
            "gem;$(touch /tmp/pwn)`id`'quote'",
        );
        assert!(expected.is_some());
        assert_eq!(meta.resume_command, expected);
        #[cfg(not(target_os = "windows"))]
        assert_eq!(
            meta.resume_command.as_deref(),
            Some("gemini --resume 'gem;$(touch /tmp/pwn)`id`'\\''quote'\\'''")
        );
    }
}
