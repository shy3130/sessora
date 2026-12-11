pub mod backup;
pub mod helpers;
pub mod ingest;
pub mod migrations;
pub mod projects;
pub mod queries;
pub mod sharing;

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OpenFlags, Params};
use serde_json::Value;

use sessora_core::demand;
use sessora_core::error::{Result, SessoraError};
use sessora_core::types::Scope;

use crate::helpers::row_to_json;

pub const VISIBLE_NATIVE: &str = "NOT EXISTS (SELECT 1 FROM source_cursors v WHERE v.source_id=n.source_id AND v.stream_key='session:'||n.native_id AND json_extract(v.cursor_json,'$.visibility')='internal')";

pub struct Store {
    pub conn: Connection,
    pub path: String,
    pub readonly: bool,
    pub completed_jobs: AtomicU64,
    pub root_cache: Mutex<(i64, Option<Vec<projects::CachedRoot>>)>,
}

impl Store {
    pub fn open(path: &str, readonly: bool) -> Result<Self> {
        let flags = if readonly {
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX
        } else {
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX
        };

        let conn = if path == ":memory:" {
            Connection::open_in_memory()
        } else {
            Connection::open_with_flags(path, flags)
        }
        .map_err(|e| SessoraError::new("DB_ERROR", format!("Failed opening SQLite {path}: {e}")))?;

        if !readonly && path != ":memory:" {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        }

        if readonly {
            conn.execute_batch(
                "PRAGMA foreign_keys=ON; PRAGMA query_only=ON; PRAGMA busy_timeout=1000; PRAGMA cache_size=-8192;",
            )
            .map_err(|e| SessoraError::new("DB_ERROR", format!("SQLite readonly setup failed: {e}")))?;
            let ver: i64 = conn
                .query_row("PRAGMA user_version", [], |r| r.get(0))
                .map_err(|e| SessoraError::new("DB_ERROR", e.to_string()))?;
            demand!(
                ver == sessora_core::SCHEMA_VERSION,
                "SCHEMA_UNSUPPORTED",
                "Initialize the database before opening a query worker"
            );
            return Ok(Self {
                conn,
                path: path.to_string(),
                readonly,
                completed_jobs: AtomicU64::new(0),
                root_cache: Mutex::new((-1, None)),
            });
        }

        conn.execute_batch(
            "PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA busy_timeout=3000; PRAGMA cache_size=-32768; PRAGMA temp_store=MEMORY;",
        )
        .map_err(|e| SessoraError::new("DB_ERROR", format!("SQLite setup failed: {e}")))?;

        let store = Self {
            conn,
            path: path.to_string(),
            readonly,
            completed_jobs: AtomicU64::new(0),
            root_cache: Mutex::new((-1, None)),
        };

        migrations::migrate(&store)?;
        Ok(store)
    }

    pub fn tx<F, R>(&self, op: F) -> Result<R>
    where
        F: FnOnce() -> Result<R>,
    {
        if !self.conn.is_autocommit() {
            return op();
        }
        self.conn
            .execute_batch("BEGIN IMMEDIATE")
            .map_err(helpers::sql_err)?;
        match op() {
            Ok(val) => {
                self.conn
                    .execute_batch("COMMIT")
                    .map_err(helpers::sql_err)?;
                Ok(val)
            }
            Err(err) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    pub fn snapshot<F, R>(&self, op: F) -> Result<R>
    where
        F: FnOnce() -> Result<R>,
    {
        if !self.conn.is_autocommit() {
            return op();
        }
        self.conn
            .execute_batch("BEGIN")
            .map_err(helpers::sql_err)?;
        match op() {
            Ok(val) => {
                self.conn
                    .execute_batch("COMMIT")
                    .map_err(helpers::sql_err)?;
                Ok(val)
            }
            Err(err) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    pub fn catalog_changed(&self) -> Result<()> {
        self.conn
            .prepare_cached(
                "INSERT INTO meta(key,value) VALUES ('catalog_meta_seq','1') ON CONFLICT(key) DO UPDATE SET value=CAST(value AS INTEGER)+1",
            )
            .map_err(helpers::sql_err)?
            .execute([])
            .map_err(helpers::sql_err)?;
        Ok(())
    }

    pub fn admin(&self, scope: &Scope) -> Result<()> {
        demand!(
            scope.is_admin(),
            "FORBIDDEN",
            "This operation is only available through the operator CLI"
        );
        Ok(())
    }

    pub fn query_all<P: Params>(&self, sql: &str, params: P) -> Result<Vec<Value>> {
        let mut stmt = self.conn.prepare_cached(sql).map_err(helpers::sql_err)?;
        let col_names: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
        let mut rows = stmt.query(params).map_err(helpers::sql_err)?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().map_err(helpers::sql_err)? {
            out.push(row_to_json(row, &col_names)?);
        }
        Ok(out)
    }

    pub fn query_one<P: Params>(&self, sql: &str, params: P) -> Result<Option<Value>> {
        let mut stmt = self.conn.prepare_cached(sql).map_err(helpers::sql_err)?;
        let col_names: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
        let mut rows = stmt.query(params).map_err(helpers::sql_err)?;
        if let Some(row) = rows.next().map_err(helpers::sql_err)? {
            Ok(Some(row_to_json(row, &col_names)?))
        } else {
            Ok(None)
        }
    }

    pub fn exec<P: Params>(&self, sql: &str, params: P) -> Result<usize> {
        self.conn
            .prepare_cached(sql)
            .map_err(helpers::sql_err)?
            .execute(params)
            .map_err(helpers::sql_err)
    }

    pub fn dispatch(&self, method: &str, params: &Value, scope: &Scope) -> Result<Value> {
        queries::dispatch(self, method, params, scope)
    }
}

/// Multi-reader / single-writer handle isolating query paths from ingestion writes.
pub struct StorePool {
    writer: Arc<Mutex<Store>>,
    readers: Vec<Arc<Mutex<Store>>>,
    rr: AtomicUsize,
}

impl StorePool {
    pub fn open(db_path: &str, read_pool_size: usize) -> Result<Self> {
        let writer = Store::open(db_path, false)?;
        let count = read_pool_size.max(1);
        let mut readers = Vec::with_capacity(count);
        for _ in 0..count {
            readers.push(Arc::new(Mutex::new(Store::open(db_path, true)?)));
        }
        Ok(Self {
            writer: Arc::new(Mutex::new(writer)),
            readers,
            rr: AtomicUsize::new(0),
        })
    }

    pub fn with_writer<F, R>(&self, op: F) -> Result<R>
    where
        F: FnOnce(&Store) -> Result<R>,
    {
        let guard = self
            .writer
            .lock()
            .map_err(|_| SessoraError::new("INTERNAL", "Store writer lock poisoned"))?;
        op(&guard)
    }

    pub fn with_reader<F, R>(&self, op: F) -> Result<R>
    where
        F: FnOnce(&Store) -> Result<R>,
    {
        let idx = self.rr.fetch_add(1, Ordering::Relaxed) % self.readers.len();
        let guard = self.readers[idx]
            .lock()
            .map_err(|_| SessoraError::new("INTERNAL", "Store reader lock poisoned"))?;
        op(&guard)
    }

    pub fn call(&self, readonly: bool, method: &str, params: &Value, scope: &Scope) -> Result<Value> {
        if readonly {
            self.with_reader(|s| s.dispatch(method, params, scope))
        } else {
            self.with_writer(|s| s.dispatch(method, params, scope))
        }
    }
}

pub fn file_size_or_zero(path: &str) -> u64 {
    if path == ":memory:" || !Path::new(path).exists() {
        return 0;
    }
    fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

pub fn map_from_rows(rows: Vec<(String, String)>) -> HashMap<String, Value> {
    let mut map = HashMap::with_capacity(rows.len());
    for (k, v) in rows {
        if let Ok(parsed) = serde_json::from_str::<Value>(&v) {
            map.insert(k, parsed);
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use std::fs;

    use rusqlite::{Connection, OpenFlags};
    use serde_json::json;

    use sessora_core::config::initialize;
    use sessora_core::types::Scope;

    use crate::backup::{create_backup, restore_backup};
    use crate::sharing::import_legacy_sharing;
    use crate::{Store, StorePool};

    fn temp_home(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("sessora-store-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn ingest_unicode_search_sharing_and_pool() {
        let dir = temp_home("core");
        let db_path = dir.join("sessora.db");
        let work = dir.join("repo");
        fs::create_dir_all(&work).unwrap();
        let admin = Scope::admin_scope();

        let store = Store::open(db_path.to_str().unwrap(), false).unwrap();
        store
            .exec(
                "INSERT INTO sources(id,harness,root_path,read_mode,health,observed_at) VALUES ('codex-local','codex',?,'business_readonly','ok','2026-01-01T00:00:00.000Z')",
                [work.to_str().unwrap()],
            )
            .unwrap();
        let proj = store
            .dispatch("project.create", &json!({ "root": work.to_str().unwrap(), "name": "Demo" }), &admin)
            .unwrap();
        let pid = proj["id"].as_str().unwrap().to_string();

        let uid = "codex-local:s1";
        let uid2 = "codex-local:s2";
        // Session 1 with Unicode message and tool output
        store
            .dispatch(
                "ingest.begin",
                &json!({
                    "run": "r1",
                    "session": {
                        "id": uid,
                        "source_id": "codex-local",
                        "native_id": "s1",
                        "title": "Unicode & Tool Test",
                        "cwd": work.to_str().unwrap(),
                        "updated_at": "2026-01-01T00:01:00.000Z"
                    }
                }),
                &admin,
            )
            .unwrap();
        let unicode_msg = "你好🌍世界 RustRewriteMarker middle tail";
        store
            .dispatch(
                "ingest.stage",
                &json!({
                    "run": "r1",
                    "events": [
                        {
                            "key": "k1",
                            "part": "msg",
                            "order": 1,
                            "kind": "message.user",
                            "role": "user",
                            "ts": "2026-01-01T00:00:10.000Z",
                            "text": unicode_msg
                        },
                        {
                            "key": "k2",
                            "part": "tool",
                            "order": 2,
                            "kind": "tool.output",
                            "ts": "2026-01-01T00:00:20.000Z",
                            "text": "ToolOnlySecretXYZ"
                        }
                    ]
                }),
                &admin,
            )
            .unwrap();
        let fin = store
            .dispatch(
                "ingest.finish",
                &json!({ "run": "r1", "source_id": "codex-local", "stream": "session:s1", "cursor": { "offset": 10 } }),
                &admin,
            )
            .unwrap();
        assert_eq!(fin["updated"], 2);

        // Session 2 excluded from sharing
        store
            .dispatch(
                "ingest.begin",
                &json!({
                    "run": "r2",
                    "session": { "id": uid2, "source_id": "codex-local", "native_id": "s2", "cwd": work.to_str().unwrap() }
                }),
                &admin,
            )
            .unwrap();
        store
            .dispatch(
                "ingest.stage",
                &json!({
                    "run": "r2",
                    "events": [{ "key": "k1", "part": "msg", "order": 1, "kind": "message.user", "text": "ExcludedAlphaKeyword" }]
                }),
                &admin,
            )
            .unwrap();
        store
            .dispatch("ingest.finish", &json!({ "run": "r2" }), &admin)
            .unwrap();
        store
            .dispatch("sessions.exclude", &json!({ "uid": uid2, "excluded": true }), &admin)
            .unwrap();

        // FTS indexes messages, NOT tool outputs
        let hit_msg = store
            .dispatch("project.search", &json!({ "project_id": pid, "q": "RustRewriteMarker" }), &admin)
            .unwrap();
        assert_eq!(hit_msg["hits"].as_array().unwrap().len(), 1);
        let hit_tool = store
            .dispatch("project.search", &json!({ "project_id": pid, "q": "ToolOnlySecretXYZ" }), &admin)
            .unwrap();
        assert_eq!(hit_tool["hits"].as_array().unwrap().len(), 0);

        // Excluded session does not leak into project.search
        let hit_excl = store
            .dispatch("project.search", &json!({ "project_id": pid, "q": "ExcludedAlphaKeyword" }), &admin)
            .unwrap();
        assert_eq!(hit_excl["hits"].as_array().unwrap().len(), 0);

        // Short query without uid fails; with uid succeeds
        assert!(store.dispatch("sessions.search", &json!({ "q": "你好" }), &admin).is_err());
        let short_ok = store
            .dispatch("sessions.search", &json!({ "uid": uid, "q": "你好" }), &admin)
            .unwrap();
        assert_eq!(short_ok["hits"].as_array().unwrap().len(), 1);

        // Unicode char offset read parity
        let event_id = hit_msg["hits"][0]["event_id"].as_str().unwrap();
        let read_res = store
            .dispatch(
                "sessions.read",
                &json!({ "uid": uid, "event_id": event_id, "offset": 2, "max_chars": 512 }),
                &admin,
            )
            .unwrap();
        let chunk = read_res["events"][0]["text"].as_str().unwrap();
        assert!(chunk.starts_with("🌍世界"));

        // Sharing OCC & project updates cursor
        let def = store.dispatch("sharing.default.get", &json!({}), &admin).unwrap();
        assert_eq!(def["enabled"], false);
        assert!(store
            .dispatch("sharing.default.set", &json!({ "enabled": true, "base_revision": 99 }), &admin)
            .is_err());
        let ctx = store.dispatch("project.context", &json!({ "project_id": pid }), &admin).unwrap();
        let upd = store
            .dispatch("project.updates", &json!({ "project_id": pid, "cursor": ctx["cursor"] }), &admin)
            .unwrap();
        assert_eq!(upd["changes"].as_array().unwrap().len(), 0);
        assert!(store
            .dispatch("project.updates", &json!({ "project_id": pid, "cursor": "bad-cursor" }), &admin)
            .is_err());

        // Pool reader works concurrently & sees same committed WAL rows
        let pool = StorePool::open(db_path.to_str().unwrap(), 2).unwrap();
        let info = pool.call(true, "db.metrics", &json!({}), &admin).unwrap();
        assert_eq!(info["native_sessions"], 2);
        assert_eq!(info["excluded_sessions"], 1);
        drop(pool);
        drop(store);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_restore_and_legacy_coordination_import() {
        use sessora_core::agent_settings::AgentSettings;
        let dir = temp_home("bak");
        let home = dir.join("home1");
        let home_str = home.to_str().unwrap();
        initialize(Some(home_str)).unwrap();
        let agents = AgentSettings::new(home_str).unwrap();
        assert!(!agents.update(&json!({ "harness": "zcode", "share": false, "collect": false, "base_revision": 0 })).unwrap()["agents"]["zcode"]["share"].as_bool().unwrap());

        let legacy_coord = home.join("coordination.db");
        {
            let c = Connection::open(&legacy_coord).unwrap();
            c.execute_batch(
                "CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT);
                 INSERT INTO settings VALUES ('sharing.default','1');
                 CREATE TABLE history_policies(project_id TEXT PRIMARY KEY,enabled INTEGER,revision INTEGER,updated_at INTEGER);
                 INSERT INTO history_policies VALUES ('proj_legacy',1,3,1700000000);",
            )
            .unwrap();
        }
        let store = Store::open(home.join("sessora.db").to_str().unwrap(), false).unwrap();
        import_legacy_sharing(&store, legacy_coord.to_str().unwrap()).unwrap();
        let (en, _) = crate::sharing::sharing_default(&store).unwrap();
        assert!(en);
        assert!(legacy_coord.exists()); // Read-only untouched backup preserved
        drop(store);

        let bak_dir = dir.join("backup1");
        let manifest = create_backup(Some(home_str), bak_dir.to_str().unwrap()).unwrap();
        assert_eq!(manifest["kind"], "sessora-index");

        let home2 = dir.join("home2");
        let restored = restore_backup(bak_dir.to_str().unwrap(), Some(home2.to_str().unwrap())).unwrap();
        assert_eq!(restored["schema"], 5);
        assert_eq!(AgentSettings::new(home2.to_str().unwrap()).unwrap().snapshot(), agents.snapshot());
        let c2 = Connection::open_with_flags(home2.join("sessora.db"), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let qc: String = c2.query_row("PRAGMA quick_check", [], |r| r.get(0)).unwrap();
        assert_eq!(qc, "ok");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn opens_an_old_index_with_projects_and_archived_tool_bodies() {
        let dir = temp_home("migration");
        let path = dir.join("sessora.db");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(include_str!("../sql/schema.sql")).unwrap();
        old.execute_batch(
            "INSERT INTO projects VALUES ('old','Old project',NULL,'[]','2026-01-01');
             INSERT INTO sources(id,harness) VALUES ('test','codex');
             INSERT INTO native_sessions(id,source_id,native_id) VALUES ('test:s1','test','s1');
             INSERT INTO content_objects(id,media_type,body,byte_length,created_at) VALUES ('body','text/plain','legacy tool noise',17,'2026-01-01');
             INSERT INTO content_chunks(content_ref,chunk_no,text) VALUES ('body',0,'legacy tool noise');
             INSERT INTO source_records(id,native_session_id,source_record_key,source_hash) VALUES ('record','test:s1','key','hash');
             INSERT INTO native_events(event_id,native_session_id,source_record_id,derivation_key,native_order_major,native_order_minor,kind,observed_at,body_ref,normalized_hash,event_revision,projection_version)
             VALUES ('e1','test:s1','record','call',0,0,'tool.call','2026-01-01','body','hash',1,1);",
        ).unwrap();
        drop(old);

        let admin = Scope::admin_scope();
        let store = Store::open(path.to_str().unwrap(), false).unwrap();
        assert_eq!(store.dispatch("info", &json!({}), &admin).unwrap()["schema"], sessora_core::SCHEMA_VERSION);
        assert_eq!(store.dispatch("project.list", &json!({}), &admin).unwrap()[0]["id"], "old");
        assert_eq!(store.dispatch("sessions.read", &json!({"uid":"test:s1"}), &admin).unwrap()["events"][0]["text"], "legacy tool noise");
        assert_eq!(store.query_one("SELECT count(*) AS n FROM content_chunks", []).unwrap().unwrap()["n"], 0);
        drop(store);
        assert!(Store::open(path.to_str().unwrap(), true).is_ok());
        fs::remove_dir_all(dir).unwrap();
    }
}
