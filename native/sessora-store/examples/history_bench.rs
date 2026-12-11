use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use serde_json::{json, Value};
use sessora_core::{
    error::Result,
    types::Scope,
    util::{id, now_iso},
};
use sessora_store::{file_size_or_zero, projects, Store};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> std::io::Result<Self> {
        let path = env::temp_dir().join(id("sessora-bench"));
        fs::create_dir(&path)?;
        Ok(Self(fs::canonicalize(path)?))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn call(store: &Store, method: &str, params: Value) -> Result<Value> {
    store.dispatch(method, &params, &Scope::admin_scope())
}

fn seed_catalog(store: &Store, cwd: &Path, completeness: &str) -> Result<()> {
    call(
        store,
        "source.upsert",
        json!({ "id": "bench", "harness": "codex", "root_path": cwd }),
    )?;
    store.tx(|| {
        for i in 0..1000 {
            store.exec(
                "INSERT INTO native_sessions(id,source_id,native_id,title,cwd,updated_at,completeness) VALUES (?,'bench',?,?,?,'2026-01-01T00:00:00Z',?)",
                rusqlite::params![format!("bench:metadata-{i}"), format!("metadata-{i}"), format!("Catalog session {i}"), cwd.to_str().unwrap(), completeness],
            )?;
        }
        projects::rebuild(store, false)?;
        Ok(())
    })
}

fn stage(
    store: &Store,
    name: &str,
    cwd: &Path,
    replace: bool,
    events: impl IntoIterator<Item = Value>,
) -> Result<()> {
    call(
        store,
        "ingest.begin",
        json!({ "run": name, "replace": replace, "session": {
        "id": format!("bench:{name}"), "source_id": "bench", "native_id": name, "cwd": cwd, "updated_at": now_iso()
    } }),
    )?;
    let mut items = events.into_iter();
    loop {
        let batch: Vec<_> = items.by_ref().take(64).collect();
        if batch.is_empty() {
            return Ok(());
        }
        call(
            store,
            "ingest.stage",
            json!({ "run": name, "events": batch }),
        )?;
    }
}

fn publish(store: &Store, name: &str) -> Result<Value> {
    call(
        store,
        "ingest.finish",
        json!({ "run": name, "source_id": "bench", "stream": name, "cursor": {} }),
    )
}

fn text_event(order: i64, text: String) -> Value {
    json!({ "key": order.to_string(), "part": "text", "order": order, "kind": "message.assistant", "text": text })
}

struct Samples(Vec<f64>);
impl Samples {
    fn new(mut observations: Vec<f64>) -> Self {
        observations.sort_by(f64::total_cmp);
        Self(observations)
    }
    fn p95(&self) -> f64 {
        self.0[(self.0.len() * 95 / 100).min(self.0.len() - 1)]
    }
    fn report(&self) -> Value {
        json!({ "samples": self.0.len(), "p50_ms": round(self.0[self.0.len() / 2]), "p95_ms": round(self.p95()), "max_ms": round(*self.0.last().unwrap()) })
    }
}
fn round(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}
fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn ingestion(db: &str, root: &Path, count: usize) -> Result<Value> {
    let writer = Store::open(db, false)?;
    seed_catalog(&writer, root, "metadata_only")?;
    let reader = Store::open(db, true)?;
    let running = AtomicBool::new(true);
    let (list, ingest_ms, commit_ms, phases) = thread::scope(|threads| -> Result<_> {
        let continued = &running;
        let sampler = threads.spawn(move || -> Result<Samples> {
            let mut samples = Vec::new();
            loop {
                let start = Instant::now();
                call(&reader, "sessions.list", json!({ "limit": 20 }))?;
                samples.push(ms(start));
                if !continued.load(Ordering::Relaxed) {
                    return Ok(Samples::new(samples));
                }
                thread::sleep(Duration::from_millis(2));
            }
        });
        let ingest_start = Instant::now();
        let publish_result = (|| {
            stage(
                &writer,
                "session",
                root,
                true,
                (0..count).map(|i| {
                    text_event(
                        i as i64,
                        format!(
                            "Message {i}: Rust history search-needle {}",
                            "Content ".repeat(32)
                        ),
                    )
                }),
            )?;
            let commit = Instant::now();
            let published = publish(&writer, "session")?;
            Ok::<_, sessora_core::error::SessoraError>((ms(commit), published["timing_ms"].clone()))
        })();
        let ingest_ms = ms(ingest_start);
        running.store(false, Ordering::Relaxed);
        let list = sampler.join().unwrap()?;
        let (commit, phases) = publish_result?;
        Ok((list, ingest_ms, commit, phases))
    })?;
    let reader = Store::open(db, true)?;
    let mut read = Vec::new();
    let mut search = Vec::new();
    for _ in 0..100 {
        let start = Instant::now();
        let page = call(
            &reader,
            "sessions.read",
            json!({ "uid": "bench:session", "limit": 20 }),
        )?;
        read.push(ms(start));
        assert_eq!(page["events"].as_array().unwrap().len(), count.min(20));
        let start = Instant::now();
        let hits = call(
            &reader,
            "sessions.search",
            json!({ "uid": "bench:session", "q": "search-needle" }),
        )?;
        search.push(ms(start));
        assert!(!hits["hits"].as_array().unwrap().is_empty());
    }
    let read = Samples::new(read);
    let search = Samples::new(search);
    assert!(
        list.p95() < 50.0 && read.p95() < 100.0 && search.p95() < 300.0,
        "History benchmark budget exceeded: list {}, read {}, search {} ms",
        list.p95(),
        read.p95(),
        search.p95()
    );
    Ok(
        json!({ "runtime": "rust", "synthetic": true, "events": count, "metadata_sessions": 1000,
            "ingest_ms": round(ingest_ms), "atomic_commit_ms": round(commit_ms), "publication_phases_ms": phases,
            "events_per_second": (1000.0 * count as f64 / ingest_ms).round(), "list_during_ingest": list.report(),
            "read": read.report(), "search": search.report(), "db_bytes": file_size_or_zero(db), "wal_bytes": file_size_or_zero(&format!("{db}-wal"))
        }),
    )
}

fn project_queries(db: &str, root: &Path, count: usize) -> Result<Value> {
    let store = Store::open(db, false)?;
    for kind in ["outside", "target", "tiny", "empty", "unregistered"] {
        fs::create_dir(root.join(kind)).unwrap();
    }
    for kind in ["outside", "target", "tiny", "empty"] {
        call(
            &store,
            "project.create",
            json!({ "id": kind, "root": root.join(kind) }),
        )?;
    }
    seed_catalog(&store, &root.join("target"), "metadata_only")?;
    let start = Instant::now();
    // A target row on each side of the outside import exercises interleaved scopes.
    stage(
        &store,
        "target",
        &root.join("target"),
        true,
        [text_event(
            -1,
            "target seed common-needle target-marker".into(),
        )],
    )?;
    publish(&store, "target")?;
    let target_events = (count / 20).max(100);
    for (kind, size) in [
        ("outside", count),
        ("target", target_events),
        ("tiny", 1),
        ("unregistered", 1),
    ] {
        let marker = if kind == "target" {
            "target-marker"
        } else {
            "outside-marker"
        };
        stage(
            &store,
            kind,
            &root.join(kind),
            kind != "target",
            (0..size).map(|i| {
                text_event(
                    i as i64,
                    format!(
                        "{kind} event {i} common-needle {marker} {}",
                        "History ".repeat(24)
                    ),
                )
            }),
        )?;
        publish(&store, kind)?;
    }
    let tools = (1..=5000).map(|i| json!({ "key": i.to_string(), "part": "text", "order": i, "kind": "tool.result", "text": "tool output" }));
    stage(
        &store,
        "sparse",
        &root.join("tiny"),
        true,
        std::iter::once(text_event(0, "Answer before a long tool-only tail".into())).chain(tools),
    )?;
    publish(&store, "sparse")?;

    let reader = Store::open(db, true)?;
    let cases = [
        (
            "list",
            "sessions.list",
            json!({"project_id":"target","limit":20}),
            "sessions",
            true,
        ),
        (
            "context",
            "project.context",
            json!({"project_id":"target"}),
            "recent",
            true,
        ),
        (
            "common_large_project",
            "project.search",
            json!({"project_id":"target","q":"common-needle"}),
            "hits",
            true,
        ),
        (
            "common_tiny_project",
            "project.search",
            json!({"project_id":"tiny","q":"common-needle"}),
            "hits",
            true,
        ),
        (
            "common_empty_project",
            "project.search",
            json!({"project_id":"empty","q":"common-needle"}),
            "hits",
            false,
        ),
        (
            "outside_only",
            "project.search",
            json!({"project_id":"target","q":"outside-marker"}),
            "hits",
            false,
        ),
        (
            "rare",
            "project.search",
            json!({"project_id":"target","q":"target-marker"}),
            "hits",
            true,
        ),
        (
            "directory_search",
            "sessions.search",
            json!({"directory_group":"project:target","q":"common-needle"}),
            "hits",
            true,
        ),
        (
            "directory_outside_only",
            "sessions.search",
            json!({"directory_group":"project:target","q":"outside-marker"}),
            "hits",
            false,
        ),
        (
            "raw_directory_search",
            "sessions.search",
            json!({"directory_group":format!("directory:{}",root.join("unregistered").display()),"q":"common-needle"}),
            "hits",
            true,
        ),
        (
            "messages_only",
            "sessions.read",
            json!({"uid":"bench:target","messages_only":true,"limit":20}),
            "events",
            true,
        ),
        (
            "messages_sparse",
            "sessions.read",
            json!({"uid":"bench:sparse","messages_only":true,"limit":20}),
            "events",
            true,
        ),
        (
            "handoff",
            "handoff.prepare",
            json!({"uid":"bench:target"}),
            "events",
            true,
        ),
        (
            "handoff_sparse",
            "handoff.prepare",
            json!({"uid":"bench:sparse"}),
            "events",
            true,
        ),
    ];
    let mut results = BTreeMap::new();
    for (name, method, params, result_key, has_results) in cases {
        let mut timings = Vec::new();
        for _ in 0..50 {
            let start = Instant::now();
            let result = call(&reader, method, params.clone())?;
            timings.push(ms(start));
            let returned = result[result_key].as_array().unwrap();
            assert_eq!(
                !returned.is_empty(),
                has_results,
                "Incorrect results in {name}"
            );
            if name == "messages_sparse" {
                assert_eq!(returned.len(), 1);
            }
            if name == "messages_only" {
                assert_eq!(returned.len(), 20);
            }
            if method == "handoff.prepare" {
                assert_eq!(result["source"]["uid"], params["uid"]);
                assert!(result["prompt"].as_str().unwrap().chars().count() <= 12_000);
            }
        }
        let samples = Samples::new(timings);
        assert!(
            samples.p95() < 100.0,
            "Project benchmark budget exceeded for {name}: {} ms",
            samples.p95()
        );
        results.insert(name, samples.report());
    }
    Ok(
        json!({ "runtime":"rust", "synthetic":true, "cache":"warm SQLite, direct store calls", "outside_events":count,
        "target_events":target_events, "metadata_sessions":1000, "sparse_tool_events":5000, "total_ms":round(ms(start)), "queries":results }),
    )
}

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let scratch = Scratch::new()?;
    let db = scratch.0.join("bench.db");
    let db = db.to_str().unwrap();
    let count = env::var("SESSORA_BENCH_EVENTS")
        .ok()
        .map(|value| value.parse::<usize>())
        .transpose()?
        .unwrap_or(10_000)
        .max(1);
    let report = match env::args().nth(1).as_deref() {
        Some("ingest") => ingestion(db, &scratch.0, count)?,
        Some("project") => project_queries(db, &scratch.0, count)?,
        _ => return Err("Choose ingest or project".into()),
    };
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
