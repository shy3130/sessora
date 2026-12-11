use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use serde_json::{json, Value};
use tokio::sync::watch;

use sessora_adapters::{Sink, Stats};
use sessora_core::agent_settings::AgentSettings;
use sessora_core::config::Config;
use sessora_core::demand;
use sessora_core::error::Result;
use sessora_core::types::{Scope, Source};
use sessora_core::util::{id, now_iso};
use sessora_store::StorePool;

struct DirectSink {
    store: Arc<StorePool>,
}

impl Sink for DirectSink {
    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.store
            .call(false, method, &params, &Scope::admin_scope())
    }
}

pub struct Ingestor {
    store: Arc<StorePool>,
    sources: Arc<Mutex<Vec<Source>>>,
    pub agents: Arc<AgentSettings>,
    poll_ms: u64,
    flights: Mutex<HashMap<String, Flight>>,
    last_scan: Mutex<HashMap<String, Value>>,
    last_watch_event_at: Mutex<Option<String>>,
    watch_count: Arc<std::sync::atomic::AtomicUsize>,
    watcher_tx: tokio::sync::mpsc::UnboundedSender<WatcherCmd>,
    closed: Arc<std::sync::atomic::AtomicBool>,
    debounces: Mutex<HashMap<String, tokio::task::JoinHandle<()>>>,
}

struct Flight {
    full: bool,
    job_id: String,
    result: watch::Receiver<Option<Result<Stats>>>,
}

enum WatcherCmd {
    Ensure(Option<tokio::sync::oneshot::Sender<()>>),
    Stop,
}

impl Ingestor {
    pub fn new(store: Arc<StorePool>, config: Config, agents: Arc<AgentSettings>) -> Arc<Self> {
        let (watcher_tx, mut watcher_rx) = tokio::sync::mpsc::unbounded_channel::<WatcherCmd>();
        let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let watch_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let sources = Arc::new(Mutex::new(config.sources));
        let sources_for_thread = sources.clone();
        let agents_for_thread = agents.clone();
        let wc_thread = watch_count.clone();
        let closed_thread = closed.clone();

        // macOS FSEvents streams hold raw pointers (!Send), so own RecommendedWatcher on a dedicated OS thread.
        std::thread::spawn(move || {
            let mut watchers: HashMap<String, RecommendedWatcher> = HashMap::new();
            while let Some(cmd) = watcher_rx.blocking_recv() {
                match cmd {
                    WatcherCmd::Stop => {
                        watchers.clear();
                        wc_thread.store(0, std::sync::atomic::Ordering::Relaxed);
                        break;
                    }
                    WatcherCmd::Ensure(done) => {
                        if closed_thread.load(std::sync::atomic::Ordering::Relaxed) {
                            break;
                        }
                        let configured = sources_for_thread.lock().unwrap().clone();
                        let active: HashSet<String> = configured
                            .iter()
                            .filter(|source| agents_for_thread.collects(source))
                            .map(|source| source.id.clone())
                            .collect();
                        watchers.retain(|sid, _| active.contains(sid));
                        for source in &configured {
                            if !active.contains(&source.id)
                                || watchers.contains_key(&source.id)
                                || !Path::new(&source.root_path).exists()
                            {
                                continue;
                            }
                            let watch_root = if source.harness == "antigravity" {
                                let brain = Path::new(&source.root_path).join("brain");
                                if brain.exists() {
                                    brain
                                } else {
                                    Path::new(&source.root_path).to_path_buf()
                                }
                            } else {
                                Path::new(&source.root_path).to_path_buf()
                            };
                            let sid = source.id.clone();
                            let is_agy = source.harness == "antigravity";
                            let tx_clone = ev_tx.clone();
                            if let Ok(mut watcher) = notify::recommended_watcher(
                                move |res: std::result::Result<Event, notify::Error>| {
                                    if let Ok(ev) = res {
                                        if is_agy
                                            && !ev.paths.iter().any(|p| {
                                                let s = p.to_string_lossy();
                                                s.ends_with("transcript.jsonl")
                                                    || s.contains("conversation_summaries.db")
                                            })
                                        {
                                            return;
                                        }
                                        let _ = tx_clone.send(sid.clone());
                                    }
                                },
                            ) {
                                if watcher.watch(&watch_root, RecursiveMode::Recursive).is_ok() {
                                    watchers.insert(source.id.clone(), watcher);
                                }
                            }
                        }
                        wc_thread.store(watchers.len(), std::sync::atomic::Ordering::Relaxed);
                        if let Some(done) = done {
                            let _ = done.send(());
                        }
                    }
                }
            }
        });

        let me = Arc::new(Self {
            store,
            sources,
            agents,
            poll_ms: config.poll_ms,
            flights: Mutex::new(HashMap::new()),
            last_scan: Mutex::new(HashMap::new()),
            last_watch_event_at: Mutex::new(None),
            watch_count,
            watcher_tx,
            closed,
            debounces: Mutex::new(HashMap::new()),
        });

        let me_ev = me.clone();
        tokio::spawn(async move {
            while let Some(source_id) = ev_rx.recv().await {
                if me_ev.closed.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                me_ev.schedule_debounce(source_id);
            }
        });

        me
    }

    pub fn is_busy(&self) -> bool {
        self.flights.lock().map(|f| !f.is_empty()).unwrap_or(false)
    }

    pub fn poll_ms(&self) -> u64 {
        self.poll_ms
    }

    fn source_snapshot(&self) -> Vec<Source> {
        self.sources.lock().unwrap().clone()
    }

    pub fn collection_enabled(&self, source_id: &str) -> Option<bool> {
        self.source_snapshot()
            .iter()
            .find(|source| source.id == source_id)
            .map(|source| self.agents.collects(source))
    }

    pub fn source_counts(&self) -> Value {
        let sources = self.source_snapshot();
        json!(sessora_core::agent_settings::AGENT_HARNESSES
            .iter()
            .map(|kind| (
                kind.to_string(),
                sources
                    .iter()
                    .filter(|source| sessora_core::agent_settings::source_agent(source) == *kind)
                    .count()
            ))
            .collect::<std::collections::BTreeMap<_, _>>())
    }

    pub async fn apply_agent_settings(self: &Arc<Self>) {
        let (done, ready) = tokio::sync::oneshot::channel();
        let _ = self.watcher_tx.send(WatcherCmd::Ensure(Some(done)));
        let _ = ready.await;
        let paused: HashSet<String> = self
            .source_snapshot()
            .iter()
            .filter(|source| !self.agents.collects(source))
            .map(|source| source.id.clone())
            .collect();
        if let Ok(mut debounces) = self.debounces.lock() {
            debounces.retain(|sid, task| {
                if paused.contains(sid) {
                    task.abort();
                    false
                } else {
                    true
                }
            });
        }
        while self
            .flights
            .lock()
            .unwrap()
            .keys()
            .any(|sid| paused.contains(sid))
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    pub async fn refresh_agent(self: &Arc<Self>, kind: &str) -> Result<()> {
        for source in self
            .source_snapshot()
            .iter()
            .filter(|source| sessora_core::agent_settings::source_agent(source) == kind)
        {
            self.refresh(Some(&source.id), false).await?;
        }
        Ok(())
    }

    pub fn watch_mode(&self) -> &'static str {
        if self.watch_count.load(std::sync::atomic::Ordering::Relaxed) > 0 {
            "watch"
        } else {
            "poll"
        }
    }

    pub fn last_watch_event_at(&self) -> Option<String> {
        self.last_watch_event_at.lock().ok().and_then(|g| g.clone())
    }

    pub fn last_scan_for(&self, source_id: &str) -> Option<Value> {
        self.last_scan
            .lock()
            .ok()
            .and_then(|m| m.get(source_id).cloned())
    }

    pub fn start(self: &Arc<Self>) -> Result<()> {
        for source in &self.source_snapshot() {
            let val = serde_json::to_value(source).unwrap_or(Value::Null);
            self.store
                .call(false, "source.upsert", &val, &Scope::admin_scope())?;
        }
        self.attach_watchers();
        let me = self.clone();
        let poll_ms = self.poll_ms.max(250);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(poll_ms));
            loop {
                interval.tick().await;
                if me.closed.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                me.attach_watchers();
                for s in &me.source_snapshot() {
                    if me.closed.load(std::sync::atomic::Ordering::Relaxed) {
                        break;
                    }
                    let busy = me
                        .flights
                        .lock()
                        .map(|f| f.contains_key(&s.id))
                        .unwrap_or(false);
                    if !busy {
                        let _ = me.refresh(Some(&s.id), false).await;
                    }
                }
            }
        });
        Ok(())
    }

    // Called under the daemon's source configuration lock.
    pub fn add_source(self: &Arc<Self>, source: &Source) -> Result<bool> {
        if let Some(current) = self
            .sources
            .lock()
            .unwrap()
            .iter()
            .find(|item| item.id == source.id)
        {
            demand!(
                current == source,
                "CONFIG_CHANGED",
                "来源配置已被修改，请重启 Sessora 后再检查。"
            );
            return Ok(false);
        }
        self.store.call(
            false,
            "source.upsert",
            &serde_json::to_value(source).unwrap_or(Value::Null),
            &Scope::admin_scope(),
        )?;
        self.sources.lock().unwrap().push(source.clone());
        self.attach_watchers();
        Ok(true)
    }

    pub fn stop(&self) {
        self.closed
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = self.watcher_tx.send(WatcherCmd::Stop);
        if let Ok(mut d) = self.debounces.lock() {
            for (_, h) in d.drain() {
                h.abort();
            }
        }
    }

    fn attach_watchers(self: &Arc<Self>) {
        let _ = self.watcher_tx.send(WatcherCmd::Ensure(None));
    }

    fn schedule_debounce(self: &Arc<Self>, source_id: String) {
        if self.collection_enabled(&source_id) == Some(false) {
            return;
        }
        if let Ok(mut ts) = self.last_watch_event_at.lock() {
            *ts = Some(now_iso());
        }
        let me = self.clone();
        let sid_for_task = source_id.clone();
        let handle = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            if let Ok(mut d) = me.debounces.lock() {
                d.remove(&sid_for_task);
            }
            if !me.closed.load(std::sync::atomic::Ordering::Relaxed) {
                let in_flight = me
                    .flights
                    .lock()
                    .map(|f| f.contains_key(&sid_for_task))
                    .unwrap_or(false);
                if !in_flight {
                    let _ = me.refresh(Some(&sid_for_task), false).await;
                }
            }
        });
        if let Ok(mut d) = self.debounces.lock() {
            if let Some(old) = d.insert(source_id, handle) {
                old.abort();
            }
        }
    }

    pub async fn refresh(self: &Arc<Self>, source_id: Option<&str>, full: bool) -> Result<Value> {
        demand!(
            !self.closed.load(std::sync::atomic::Ordering::Relaxed),
            "UNAVAILABLE",
            "Ingestor is stopping"
        );
        let known: Vec<Source> = self
            .source_snapshot()
            .into_iter()
            .filter(|s| source_id.map_or(true, |id_s| s.id == id_s))
            .collect();
        demand!(
            source_id.is_none() || !known.is_empty(),
            "NOT_FOUND",
            "Configured source not found"
        );
        let paused = !known.is_empty();
        let job_id = id("job");
        let (mut scans, mut new_scans) = (Vec::new(), Vec::new());
        {
            let mut flights = self.flights.lock().unwrap();
            let selected: Vec<_> = known
                .into_iter()
                .filter(|source| self.agents.collects(source))
                .collect();
            if selected.is_empty() {
                return Ok(json!({ "skipped": true, "paused": paused }));
            }
            for source in &selected {
                if full && flights.get(&source.id).is_some_and(|flight| !flight.full) {
                    return Err(sessora_core::error::SessoraError::new(
                        "INGEST_BUSY", "An incremental scan is running for this source; retry the full scan after it completes",
                    ));
                }
            }
            if let Some(first) = flights.get(&selected[0].id) {
                if selected.iter().all(|source| {
                    flights
                        .get(&source.id)
                        .is_some_and(|flight| flight.job_id == first.job_id)
                }) {
                    return Ok(json!({ "run_id": first.job_id, "reused": true }));
                }
            }
            self.store.call(
                false,
                "jobs.start",
                &json!({ "id": job_id, "source_id": source_id }),
                &Scope::admin_scope(),
            )?;
            for source in selected {
                if let Some(active) = flights.get(&source.id) {
                    scans.push((source.id, active.result.clone()));
                } else {
                    let (sender, receiver) = watch::channel(None);
                    flights.insert(
                        source.id.clone(),
                        Flight {
                            full,
                            job_id: job_id.clone(),
                            result: receiver.clone(),
                        },
                    );
                    scans.push((source.id.clone(), receiver));
                    new_scans.push((source, sender));
                }
            }
        }
        for (source, completion) in new_scans {
            let ingest = self.clone();
            tokio::spawn(async move {
                let source_id = source.id.clone();
                let stats = if ingest.agents.collects(&source)
                    && !ingest.closed.load(std::sync::atomic::Ordering::Relaxed)
                {
                    ingest.scan_source(source, full).await
                } else {
                    Ok(Stats::default())
                };
                let _ = completion.send(Some(stats));
                ingest.flights.lock().unwrap().remove(&source_id);
            });
        }
        let ingest = self.clone();
        let run_id = job_id.clone();
        tokio::spawn(async move {
            let mut stats = serde_json::Map::new();
            let mut errors = Vec::new();
            for (source_id, mut scan) in scans {
                let result = scan
                    .wait_for(Option::is_some)
                    .await
                    .map(|result| result.as_ref().unwrap().clone());
                match result {
                    Ok(Ok(report)) => {
                        if !report.errors.is_empty() {
                            errors.push(format!("{source_id}: {}", report.errors.join("; ")));
                        }
                        stats.insert(
                            source_id,
                            serde_json::to_value(report).unwrap_or(Value::Null),
                        );
                    }
                    Ok(Err(error)) => errors.push(format!("{source_id}: {}", error.message)),
                    Err(_) => errors.push(format!("{source_id}: scan ended without a result")),
                }
            }
            let error = if errors.is_empty() {
                None
            } else {
                Some(errors.join("; ").chars().take(4000).collect::<String>())
            };
            let _ = ingest.store.call(
                false,
                "jobs.finish",
                &json!({ "id": run_id, "stats": stats, "error": error }),
                &Scope::admin_scope(),
            );
        });
        Ok(json!({ "run_id": job_id, "reused": false }))
    }

    async fn scan_source(&self, source: Source, full: bool) -> Result<Stats> {
        let source_id = source.id.clone();
        let started_at = now_iso();
        self.last_scan.lock().unwrap().insert(
            source_id.clone(),
            json!({ "scanning": true, "scan_started_at": started_at }),
        );
        let store = self.store.clone();
        let result = tokio::task::spawn_blocking(move || -> Result<Stats> {
            let scope = Scope::admin_scope();
            let data = store.call(
                false,
                "ingest.cursors",
                &json!({ "source_id": source.id }),
                &scope,
            )?;
            let cursors = data
                .as_object()
                .map(|object| {
                    object
                        .iter()
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect()
                })
                .unwrap_or_default();
            let mut sink = DirectSink {
                store: store.clone(),
            };
            let result = sessora_adapters::refresh(&source, &cursors, &mut sink, full);
            let (changed, error) = match &result {
                Ok(stats) => (
                    stats.updated + stats.retracted > 0,
                    (!stats.errors.is_empty())
                        .then(|| stats.errors.join("; ").chars().take(4000).collect()),
                ),
                Err(error) => (false, Some(error.message.clone())),
            };
            let _ = store.call(
                false,
                "source.status",
                &json!({ "source_id": source.id, "changed": changed, "error": error }),
                &scope,
            );
            result
        })
        .await
        .unwrap_or_else(|error| {
            Err(sessora_core::error::SessoraError::new(
                "INTERNAL",
                error.to_string(),
            ))
        });
        self.last_scan.lock().unwrap().insert(
            source_id,
            json!({ "scanning": false, "scan_started_at": started_at }),
        );
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn repeated_refresh_returns_the_existing_persisted_job() {
        let root = std::env::temp_dir().join(id("sessora-flight"));
        std::fs::create_dir(&root).unwrap();
        let center = root.to_str().unwrap();
        let pool = Arc::new(StorePool::open(root.join("index.db").to_str().unwrap(), 1).unwrap());
        let agents = Arc::new(AgentSettings::new(center).unwrap());
        let source = Source {
            id: "test".into(),
            harness: "codex".into(),
            root_path: center.into(),
            read_mode: None,
        };
        let scope = Scope::admin_scope();
        pool.call(
            false,
            "source.upsert",
            &serde_json::to_value(&source).unwrap(),
            &scope,
        )
        .unwrap();
        let ingest = Ingestor::new(
            pool.clone(),
            Config {
                version: 1,
                poll_ms: 60000,
                sources: vec![source],
            },
            agents,
        );
        let first = ingest.refresh(Some("test"), false).await.unwrap();
        let second = ingest.refresh(Some("test"), false).await.unwrap();
        assert_eq!(first["run_id"], second["run_id"]);
        assert_eq!(second["reused"], true);
        let full = ingest.refresh(Some("test"), true).await.unwrap_err();
        assert_eq!(full.code, "INGEST_BUSY");
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let jobs = pool.call(true, "jobs.list", &json!({}), &scope).unwrap();
                if jobs
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|job| job["id"] == first["run_id"] && job["state"] == "ok")
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        ingest.stop();
        std::fs::remove_dir_all(root).unwrap();
    }
}
