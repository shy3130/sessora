pub mod antigravity;
pub mod claude;
pub mod codex;
pub mod dsh;
pub mod io;
pub mod zcode;
pub mod zstd_frames;

use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use sessora_core::config::read_source_directory;
use sessora_core::demand;
use sessora_core::error::Result;
use sessora_core::types::{IngestEvent, Source};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Stats {
    pub files: usize,
    pub sessions: usize,
    pub bytes_read: usize,
    pub events: usize,
    pub skipped: usize,
    pub updated: usize,
    pub retracted: usize,
    pub errors: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<f64>,
}

pub trait Sink {
    fn call(&mut self, method: &str, params: Value) -> Result<Value>;
}

pub struct SessionWriter<'a> {
    pub sink: &'a mut dyn Sink,
    pub run: String,
    pub buffer: Vec<IngestEvent>,
    pub size: usize,
    pub stats: &'a mut Stats,
}

impl<'a> SessionWriter<'a> {
    pub fn new(sink: &'a mut dyn Sink, run: String, stats: &'a mut Stats) -> Self {
        Self {
            sink,
            run,
            buffer: Vec::new(),
            size: 0,
            stats,
        }
    }

    pub fn push(&mut self, event: IngestEvent) -> Result<()> {
        self.size += event.text.len();
        self.stats.events += 1;
        self.buffer.push(event);
        if self.buffer.len() >= 64 || self.size >= 128 * 1024 {
            self.flush()?;
        }
        Ok(())
    }

    pub fn flush(&mut self) -> Result<()> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        let batch = std::mem::take(&mut self.buffer);
        self.size = 0;
        self.sink
            .call("ingest.stage", json!({ "run": self.run, "events": batch }))?;
        Ok(())
    }

    pub fn finish(mut self, source: &Source, stream: &str, cursor: Value) -> Result<()> {
        self.flush()?;
        let res = self.sink.call(
            "ingest.finish",
            json!({
                "run": self.run,
                "source_id": source.id,
                "stream": stream,
                "cursor": cursor,
            }),
        )?;
        self.stats.updated += res["updated"].as_u64().unwrap_or(0) as usize;
        self.stats.retracted += res["retracted"].as_u64().unwrap_or(0) as usize;
        self.stats.sessions += 1;
        Ok(())
    }
}

pub fn meta_id(source: &Source, native: &str) -> String {
    format!("{}:{native}", source.id)
}

pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

pub fn refresh(
    source: &Source,
    cursors: &HashMap<String, Value>,
    sink: &mut dyn Sink,
    full: bool,
) -> Result<Stats> {
    let started = Instant::now();
    let mut stats = Stats::default();
    read_source_directory(Path::new(&source.root_path))?;
    match source.harness.as_str() {
        "codex" => codex::sync_codex(source, cursors, sink, &mut stats, full)?,
        "dsh" => dsh::sync_dsh(source, cursors, sink, &mut stats, full)?,
        "zcode" => zcode::sync_zcode(source, cursors, sink, &mut stats, full)?,
        "claude" => claude::sync_claude(source, cursors, sink, &mut stats, full)?,
        "antigravity" => antigravity::sync_antigravity(source, cursors, sink, &mut stats, full)?,
        _ => demand!(false, "SOURCE_UNSUPPORTED", "Unsupported harness"),
    }
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    stats.duration_ms = Some((ms * 100.0).round() / 100.0);
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::fs;
    use std::io::Write;

    use serde_json::{json, Value};
    use sessora_core::types::Source;

    use crate::{refresh, Sink};

    struct MemSink {
        sessions: Vec<(String, Vec<Value>)>,
    }

    impl MemSink {
        fn new() -> Self {
            Self { sessions: Vec::new() }
        }
    }

    impl Sink for MemSink {
        fn call(&mut self, method: &str, params: Value) -> sessora_core::error::Result<Value> {
            match method {
                "ingest.begin" => Ok(json!({})),
                "ingest.stage" => {
                    let evs = params["events"].as_array().cloned().unwrap_or_default();
                    let count = evs.len();
                    if let Some((_, list)) = self.sessions.last_mut() {
                        list.extend(evs);
                    } else {
                        self.sessions.push((params["run"].as_str().unwrap_or("").to_string(), evs));
                    }
                    Ok(json!({ "staged": count }))
                }
                "ingest.finish" => {
                    let count = self.sessions.last().map(|(_, v)| v.len()).unwrap_or(0);
                    Ok(json!({ "updated": count, "retracted": 0 }))
                }
                _ => Ok(json!({})),
            }
        }
    }

    #[test]
    fn codex_and_dsh_zstd_and_claude_ingestion() {
        let base = std::env::temp_dir().join(format!("sessora-adapters-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        // 1) Codex JSONL session
        let codex_root = base.join("codex");
        let codex_dir = codex_root.join("sessions/2026/01/01");
        fs::create_dir_all(&codex_dir).unwrap();
        let codex_file = codex_dir.join("rollout-2026-01-01T00-00-00-11111111-1111-1111-1111-111111111111.jsonl");
        fs::write(
            &codex_file,
            concat!(
                r#"{"type":"session_meta","timestamp":"2026-01-01T00:00:00Z","payload":{"id":"11111111-1111-1111-1111-111111111111","cwd":"/tmp/demo","source":"cli","history_mode":"paginated","cli_version":"0.174.0-alpha.17"}}"#, "\n",
                r#"{"type":"event_msg","timestamp":"2026-01-01T00:00:01Z","payload":{"type":"item_completed","turn_id":"t1","item":{"type":"userMessage","content":[{"type":"text","text":"hello codex"}]}}}"#, "\n"
            ),
        )
        .unwrap();
        let src_codex = Source {
            id: "codex-test".into(),
            harness: "codex".into(),
            root_path: codex_root.to_string_lossy().into_owned(),
            read_mode: Some("business_readonly".into()),
        };
        let mut sink = MemSink::new();
        let stats = refresh(&src_codex, &HashMap::new(), &mut sink, true).unwrap();
        assert_eq!(stats.sessions, 1);
        assert_eq!(stats.events, 1);
        assert!(stats.duration_ms.unwrap_or(-1.0) >= 0.0);

        // 2) DSH multi-frame zstd + torn tail resilience
        let dsh_root = base.join("dsh");
        let dsh_sdir = dsh_root.join("sessions/dsh1");
        fs::create_dir_all(&dsh_sdir).unwrap();
        let hdr_line = format!(
            "{}\n",
            json!({
                "type": "session",
                "id": "dsh1",
                "version": 4,
                "cwd": "/tmp/demo",
                "createdAt": 1700000000000i64
            })
        );
        let ev_line = format!(
            "{}\n",
            json!({
                "seq": 0,
                "type": "user/message",
                "time": 1700000001000i64,
                "data": { "content": [{ "type": "text", "text": "hello dsh zstd" }] }
            })
        );
        let f1 = zstd::stream::encode_all(hdr_line.as_bytes(), 3).unwrap();
        let f2 = zstd::stream::encode_all(ev_line.as_bytes(), 3).unwrap();
        let mut f = fs::File::create(dsh_sdir.join("session.jsonl.zstd")).unwrap();
        f.write_all(&f1).unwrap();
        f.write_all(&f2).unwrap();
        // Append torn incomplete next zstd frame (magic + truncated header)
        f.write_all(&f2[..f2.len().min(6)]).unwrap();
        drop(f);
        let src_dsh = Source {
            id: "dsh-test".into(),
            harness: "dsh".into(),
            root_path: dsh_root.to_string_lossy().into_owned(),
            read_mode: Some("strict".into()),
        };
        let mut sink_dsh = MemSink::new();
        let st_dsh = refresh(&src_dsh, &HashMap::new(), &mut sink_dsh, true).unwrap();
        assert!(st_dsh.errors.is_empty(), "dsh errors: {:?}", st_dsh.errors);
        assert_eq!(st_dsh.sessions, 1);
        assert_eq!(st_dsh.events, 1);

        // 3) Claude JSONL (2.1.* version & message envelope validation)
        let claude_root = base.join("claude");
        let claude_proj = claude_root.join("projects/demo");
        fs::create_dir_all(&claude_proj).unwrap();
        fs::write(
            claude_proj.join("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa.jsonl"),
            concat!(
                r#"{"type":"user","version":"2.1.1","uuid":"11111111-1111-1111-1111-111111111111","sessionId":"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa","timestamp":"2026-01-01T00:00:00Z","message":{"role":"user","content":"hello claude"}}"#, "\n",
                r#"{"type":"assistant","version":"2.1.1","uuid":"22222222-2222-2222-2222-222222222222","parentUuid":"11111111-1111-1111-1111-111111111111","sessionId":"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa","timestamp":"2026-01-01T00:00:01Z","message":{"role":"assistant","content":[{"type":"text","text":"hi there"}]}}"#, "\n"
            ),
        )
        .unwrap();
        let src_claude = Source {
            id: "claude-local".into(),
            harness: "claude".into(),
            root_path: claude_root.to_string_lossy().into_owned(),
            read_mode: Some("strict".into()),
        };
        let mut sink_claude = MemSink::new();
        let st_claude = refresh(&src_claude, &HashMap::new(), &mut sink_claude, true).unwrap();
        assert!(st_claude.errors.is_empty(), "claude errors: {:?}", st_claude.errors);
        assert_eq!(st_claude.sessions, 1);
        assert_eq!(st_claude.events, 2);

        // 4) ZCode SQLite ingestion with revert filtering
        let zcode_root = base.join("zcode");
        fs::create_dir_all(zcode_root.join("cli/db")).unwrap();
        {
            let conn = rusqlite::Connection::open(zcode_root.join("cli/db/db.sqlite")).unwrap();
            conn.execute_batch(
                "CREATE TABLE session(id TEXT PRIMARY KEY,time_updated INTEGER,title TEXT,revert TEXT,time_deleted INTEGER,time_archived INTEGER);
                 CREATE TABLE message(id TEXT PRIMARY KEY,session_id TEXT,sequence INTEGER,data TEXT);
                 CREATE TABLE part(id TEXT PRIMARY KEY,session_id TEXT,message_id TEXT,sequence INTEGER,data TEXT,time_updated INTEGER);
                 INSERT INTO session VALUES ('z1',1700000001000,'ZCode Demo','{\"keptMessageIDs\":[\"m1\"],\"branchCutAfterMessageID\":\"m1\"}',NULL,NULL);
                 INSERT INTO message VALUES ('m1','z1',1,'{\"role\":\"user\"}');
                 INSERT INTO message VALUES ('m2','z1',2,'{\"role\":\"user\"}');
                 INSERT INTO part VALUES ('p1','z1','m1',1,'{\"type\":\"text\",\"text\":\"kept zcode text\"}',1700000001000);
                 INSERT INTO part VALUES ('p2','z1','m2',1,'{\"type\":\"text\",\"text\":\"reverted zcode text\"}',1700000002000);",
            )
            .unwrap();
        }
        let src_zcode = Source {
            id: "zcode-local".into(),
            harness: "zcode".into(),
            root_path: zcode_root.to_string_lossy().into_owned(),
            read_mode: Some("business_readonly".into()),
        };
        let mut sink_zcode = MemSink::new();
        let st_zcode = refresh(&src_zcode, &HashMap::new(), &mut sink_zcode, true).unwrap();
        assert!(st_zcode.errors.is_empty(), "zcode errors: {:?}", st_zcode.errors);
        assert_eq!(st_zcode.sessions, 1);
        assert_eq!(st_zcode.events, 1);

        // 5) Antigravity read-only summaries + transcript.jsonl
        let agy_root = base.join("antigravity");
        let agy_logs = agy_root.join("brain/conv-1/.system_generated/logs");
        fs::create_dir_all(&agy_logs).unwrap();
        {
            let conn = rusqlite::Connection::open(agy_root.join("conversation_summaries.db")).unwrap();
            conn.execute_batch(
                "CREATE TABLE conversation_summaries(conversation_id TEXT PRIMARY KEY,title TEXT,workspace_uris TEXT,last_modified_time TEXT,parent_conversation_id TEXT,nesting_depth INTEGER);
                 INSERT INTO conversation_summaries VALUES ('conv-1','Agy Test','[\"file:///tmp/repo\"]','2026-12-07 03:36:01+00:00','',0);",
            )
            .unwrap();
        }
        fs::write(
            agy_logs.join("transcript.jsonl"),
            concat!(
                r#"{"step_index":0,"type":"USER_INPUT","created_at":"2026-12-07T03:30:00Z","content":"<USER_REQUEST>\nhello agy\n</USER_REQUEST>\n<ADDITIONAL_METADATA>ignored</ADDITIONAL_METADATA>"}"#, "\n",
                r#"{"step_index":1,"type":"GENERIC","created_at":"2026-12-07T03:30:01Z","content":"internal prompt noise"}"#, "\n",
                r#"{"step_index":2,"type":"PLANNER_RESPONSE","created_at":"2026-12-07T03:30:02Z","content":"hi from agy","thinking":"hidden"}"#, "\n"
            ),
        )
        .unwrap();
        let src_agy = Source {
            id: "antigravity-local".into(),
            harness: "antigravity".into(),
            root_path: agy_root.to_string_lossy().into_owned(),
            read_mode: Some("business_readonly".into()),
        };
        let mut sink_agy = MemSink::new();
        let st_agy = refresh(&src_agy, &HashMap::new(), &mut sink_agy, true).unwrap();
        assert!(st_agy.errors.is_empty(), "agy errors: {:?}", st_agy.errors);
        assert_eq!(st_agy.sessions, 1);
        assert_eq!(st_agy.events, 2);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn codex_reads_compressed_catalog_tail_and_bounds_its_parent() {
        let root = std::env::temp_dir().join(format!("sessora-codex-archive-{}", std::process::id()));
        let sessions = root.join("sessions");
        fs::create_dir_all(&sessions).unwrap();
        let native = "11111111-1111-4111-8111-111111111112";
        let segment = "11111111-1111-4111-8111-111111111113";
        let parent = sessions.join(format!("rollout-test-{native}.jsonl.zst"));
        let indexed_tail = sessions.join(format!("rollout-test-{native}_{segment}.jsonl"));
        let archive = indexed_tail.with_extension("jsonl.zst");
        let line = |row: Value| format!("{row}\n");
        let message = |ordinal, text: &str| line(json!({
            "ordinal": ordinal, "type": "event_msg",
            "payload": { "type": "agent_message", "message": text },
        }));
        let prefix = line(json!({
            "ordinal": 0, "type": "session_meta",
            "payload": { "session_id": native, "cwd": "/tmp/demo", "cli_version": "0.167.0-alpha.3.2" },
        })) + &message(1, &"retained parent ".repeat(128));
        let parent_body = prefix.clone() + &message(2, "abandoned branch");
        let parent_bytes = zstd::stream::encode_all(parent_body.as_bytes(), 1).unwrap();
        assert!(parent_bytes.len() < prefix.len());
        fs::write(&parent, &parent_bytes).unwrap();
        let tail_body = line(json!({
            "ordinal": 2, "type": "session_meta",
            "payload": {
                "session_id": native, "cwd": "/tmp/demo", "cli_version": "0.171.0",
                "history_base": { "thread_id": native, "end_byte_offset": prefix.len() },
            },
        })) + &message(3, "current reply");
        let tail_bytes = zstd::stream::encode_all(tail_body.as_bytes(), 1).unwrap();
        fs::write(&archive, &tail_bytes).unwrap();
        {
            let catalog = rusqlite::Connection::open(root.join("state_5.sqlite")).unwrap();
            catalog.execute("CREATE TABLE threads(id TEXT PRIMARY KEY, rollout_path TEXT)", []).unwrap();
            catalog.execute(
                "INSERT INTO threads VALUES (?,?)",
                [native, indexed_tail.to_str().unwrap()],
            ).unwrap();
        }
        let source = Source {
            id: "codex-archive-test".into(),
            harness: "codex".into(),
            root_path: root.to_string_lossy().into_owned(),
            read_mode: Some("business_readonly".into()),
        };
        let mut sink = MemSink::new();
        let stats = refresh(&source, &HashMap::new(), &mut sink, true).unwrap();
        assert!(stats.errors.is_empty(), "{:?}", stats.errors);
        assert_eq!(stats.sessions, 1);
        assert_eq!(stats.events, 2);
        let rows = &sink.sessions[0].1;
        assert!(rows[0]["text"].as_str().unwrap().starts_with("retained parent"));
        assert_eq!(rows[1]["text"], "current reply");
        assert_eq!(fs::read(&parent).unwrap(), parent_bytes);
        assert_eq!(fs::read(&archive).unwrap(), tail_bytes);
        fs::remove_dir_all(root).unwrap();
    }
}
