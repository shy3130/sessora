use sessora_core::demand;
use sessora_core::error::Result;
use sessora_core::SCHEMA_VERSION;

use crate::helpers::sql_err;
use crate::Store;

const SCHEMA_SQL: &str = include_str!("../sql/schema.sql");
const MIGRATION_002: &str = include_str!("../sql/migrations/002.sql");
const MIGRATION_003: &str = include_str!("../sql/migrations/003.sql");
const MIGRATION_004: &str = include_str!("../sql/migrations/004.sql");
const MIGRATION_005: &str = include_str!("../sql/migrations/005.sql");

pub fn migrate(store: &Store) -> Result<()> {
    let version: i64 = store
        .conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(sql_err)?;
    demand!(
        version <= SCHEMA_VERSION,
        "SCHEMA_NEWER",
        "Database was created by a newer Sessora version"
    );

    if version == 0 {
        store.conn.execute_batch(SCHEMA_SQL).map_err(sql_err)?;
    }
    if version < 2 {
        store.tx(|| store.conn.execute_batch(MIGRATION_002).map_err(sql_err))?;
    }
    if version < 3 {
        store.tx(|| store.conn.execute_batch(MIGRATION_003).map_err(sql_err))?;
    }
    if version < 4 {
        store.tx(|| store.conn.execute_batch(MIGRATION_004).map_err(sql_err))?;
    }
    if version < 5 {
        store.tx(|| {
            let cols = store.query_all("PRAGMA table_info(native_sessions)", [])?;
            let has_col = cols
                .iter()
                .any(|c| c.get("name").and_then(|v| v.as_str()) == Some("share_excluded"));
            if !has_col {
                store
                    .conn
                    .execute_batch("ALTER TABLE native_sessions ADD COLUMN share_excluded INTEGER NOT NULL DEFAULT 0 CHECK(share_excluded IN (0, 1))")
                    .map_err(sql_err)?;
            }
            store.conn.execute_batch(MIGRATION_005).map_err(sql_err)?;
            crate::projects::rebuild(store, false)?;
            Ok(())
        })?;
    }

    store
        .conn
        .execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS project_private_before(event_id TEXT PRIMARY KEY);
             DELETE FROM ingest_sessions;
             UPDATE ingest_runs SET state='error', error='Daemon restarted during ingestion' WHERE state IN ('running','queued');",
        )
        .map_err(sql_err)?;

    Ok(())
}
