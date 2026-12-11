use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::UNIX_EPOCH;

use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};

use sessora_core::demand;
use sessora_core::error::{Result, SessoraError};
use sessora_core::types::Source;
use sessora_core::util::{real_within, sha256_hex};

pub fn files<F>(root: &str, depth: usize, accept: F) -> Vec<String>
where
    F: Fn(&str) -> bool + Copy,
{
    if !Path::new(root).exists() {
        return Vec::new();
    }
    let mut out = Vec::new();
    walk_dir(Path::new(root), depth, &accept, &mut out);
    out
}

fn walk_dir<F>(dir: &Path, remaining: usize, accept: &F, out: &mut Vec<String>)
where
    F: Fn(&str) -> bool,
{
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() && remaining > 0 {
            walk_dir(&path, remaining - 1, accept, out);
        } else if ft.is_file() {
            let name = entry.file_name();
            if accept(&name.to_string_lossy()) {
                out.push(path.to_string_lossy().into_owned());
            }
        }
    }
}

pub fn read_at(path: &str, offset: u64, count: usize) -> Result<Vec<u8>> {
    let mut file = File::open(path).map_err(|e| SessoraError::new("IO", e.to_string()))?;
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| SessoraError::new("IO", e.to_string()))?;
    let mut buf = vec![0u8; count];
    let mut read_total = 0usize;
    while read_total < count {
        let n = file
            .read(&mut buf[read_total..])
            .map_err(|e| SessoraError::new("IO", e.to_string()))?;
        if n == 0 {
            break;
        }
        read_total += n;
    }
    buf.truncate(read_total);
    Ok(buf)
}

pub fn mtime_ms(meta: &fs::Metadata) -> f64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

pub fn signature(path: &str, offset: u64) -> Result<Value> {
    let meta = fs::metadata(path).map_err(|e| SessoraError::new("IO", e.to_string()))?;
    let prefix_len = offset.min(4096) as usize;
    let anchor_start = offset.saturating_sub(4096);
    let anchor_len = offset.min(4096) as usize;
    let prefix = sha256_hex(&read_at(path, 0, prefix_len)?);
    let anchor = sha256_hex(&read_at(path, anchor_start, anchor_len)?);
    Ok(json!({
        "ino": meta.ino(),
        "size": meta.len(),
        "mtime": mtime_ms(&meta),
        "prefix": prefix,
        "anchor": anchor,
    }))
}

pub fn mtime_matches(meta: &fs::Metadata, stored: Option<&Value>) -> bool {
    let Some(val) = stored.and_then(|v| v.as_f64()) else {
        return false;
    };
    (mtime_ms(meta) - val).abs() < 2.0
}

pub fn can_append(path: &str, cursor: Option<&Value>) -> Result<bool> {
    let Some(cur) = cursor else {
        return Ok(false);
    };
    let Some(offset) = cur.get("offset").and_then(|v| v.as_u64()) else {
        return Ok(false);
    };
    let Ok(meta) = fs::metadata(path) else {
        return Ok(false);
    };
    if Some(meta.ino()) != cur.get("ino").and_then(|v| v.as_u64()) || meta.len() < offset {
        return Ok(false);
    }
    if cur.get("size").and_then(|v| v.as_u64()) == Some(meta.len())
        && !mtime_matches(&meta, cur.get("mtime"))
    {
        return Ok(false);
    }
    let sig = signature(path, offset)?;
    Ok(sig["prefix"] == cur["prefix"] && sig["anchor"] == cur["anchor"])
}

pub fn json_lines<F>(path: &str, offset: u64, end_limit: u64, on_line: F) -> Result<()>
where
    F: FnMut(Value, u64) -> Result<()>,
{
    let mut file = File::open(path).map_err(|e| SessoraError::new("IO", e.to_string()))?;
    let file_size = file.metadata().map_err(|e| SessoraError::new("IO", e.to_string()))?.len();
    let bound = file_size.min(end_limit);
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| SessoraError::new("IO", e.to_string()))?;
    read_json_lines(file, offset, bound, on_line)?;
    Ok(())
}

fn compressed_reader(path: &str) -> Result<impl Read> {
    let file = File::open(path).map_err(|e| SessoraError::new("IO", e.to_string()))?;
    let mut decoder = zstd::stream::read::Decoder::new(file)
        .map_err(|e| SessoraError::new("ZSTD_CORRUPT", e.to_string()))?;
    decoder.window_log_max(27)
        .map_err(|e| SessoraError::new("ZSTD_CORRUPT", e.to_string()))?;
    Ok(decoder)
}

pub fn compressed_json_lines<F>(path: &str, end_limit: u64, on_line: F) -> Result<()>
where
    F: FnMut(Value, u64) -> Result<()>,
{
    // The byte limit is measured after decompression, including for a parent
    // archive shared by several forks.
    let (position, consumed) = read_json_lines(compressed_reader(path)?, 0, end_limit, on_line)?;
    demand!(
        end_limit == u64::MAX || position == end_limit && consumed == end_limit,
        "CHAIN_INCOMPLETE",
        "Codex parent segment is truncated"
    );
    demand!(
        position == consumed,
        "INCOMPLETE_SOURCE",
        "Compressed Codex log ends with an incomplete line"
    );
    Ok(())
}

fn read_json_lines<F>(
    mut input: impl Read,
    offset: u64,
    bound: u64,
    mut on_line: F,
) -> Result<(u64, u64)>
where
    F: FnMut(Value, u64) -> Result<()>,
{
    let mut pos = offset;
    let mut consumed = offset;
    let mut pending: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; (bound.saturating_sub(offset)).min(256 * 1024) as usize];
    while pos < bound {
        let to_read = (bound - pos).min(chunk.len() as u64) as usize;
        let n = input
            .read(&mut chunk[..to_read])
            .map_err(|e| SessoraError::new("IO", e.to_string()))?;
        if n == 0 {
            break;
        }
        pos += n as u64;
        pending.extend_from_slice(&chunk[..n]);

        let mut start = 0usize;
        while let Some(rel) = pending[start..].iter().position(|&b| b == b'\n') {
            let newline = start + rel;
            let line = &pending[start..newline];
            consumed += (newline - start + 1) as u64;
            start = newline + 1;
            if !line.is_empty() {
                let row: Value = serde_json::from_slice(line)
                    .map_err(|_| SessoraError::new("SYNTAX", "Invalid source JSON; original content is not logged"))?;
                on_line(row, consumed)?;
            }
        }
        if start > 0 {
            pending.drain(..start);
        }
        demand!(
            pending.len() <= 32 * 1024 * 1024,
            "LINE_TOO_LARGE",
            "Source JSONL line exceeds 32 MiB"
        );
    }
    Ok((pos, consumed))
}

pub fn first_line(path: &str) -> Result<Value> {
    let file = File::open(path).map_err(|e| SessoraError::new("IO", e.to_string()))?;
    read_first_line(file)
}

pub fn compressed_first_line(path: &str) -> Result<Value> {
    read_first_line(compressed_reader(path)?)
}

fn read_first_line(mut input: impl Read) -> Result<Value> {
    let mut pending = Vec::new();
    let mut chunk = [0u8; 4096];
    while pending.len() < 32 * 1024 * 1024 {
        let n = input
            .read(&mut chunk)
            .map_err(|e| SessoraError::new("IO", e.to_string()))?;
        demand!(n > 0, "INCOMPLETE_SOURCE", "Source header is incomplete");
        if let Some(end) = chunk[..n].iter().position(|&b| b == b'\n') {
            pending.extend_from_slice(&chunk[..end]);
            return serde_json::from_slice(&pending)
                .map_err(|_| SessoraError::new("SYNTAX", "Invalid source JSON; original content is not logged"));
        }
        pending.extend_from_slice(&chunk[..n]);
    }
    demand!(false, "LINE_TOO_LARGE", "Source header exceeds 32 MiB");
    unreachable!()
}

pub fn read_only_database(source: &Source, path: &str) -> Result<Connection> {
    demand!(
        source.read_mode.as_deref() != Some("strict"),
        "STRICT_UNSUPPORTED",
        "Live SQLite requires business_readonly; strict mode needs a verified offline snapshot"
    );
    let safe = real_within(&source.root_path, path)?;
    let db = Connection::open_with_flags(safe, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| SessoraError::new("DB_ERROR", e.to_string()))?;
    db.busy_timeout(std::time::Duration::from_millis(1000))
        .map_err(|e| SessoraError::new("DB_ERROR", e.to_string()))?;
    db.execute_batch("PRAGMA query_only=ON")
        .map_err(|e| SessoraError::new("DB_ERROR", e.to_string()))?;
    Ok(db)
}

pub fn iso(val: Option<&Value>) -> Option<String> {
    let v = val?;
    if v.is_null() {
        return None;
    }
    if let Some(s) = v.as_str() {
        if !s.is_empty() && !s.bytes().all(|b| b.is_ascii_digit()) {
            return Some(s.to_string());
        }
        if let Ok(num) = s.parse::<i64>() {
            return millis_to_iso(num);
        }
        return None;
    }
    if let Some(n) = v.as_i64() {
        return millis_to_iso(n);
    }
    v.as_f64().and_then(|f| millis_to_iso(f as i64))
}

pub fn millis_to_iso(number: i64) -> Option<String> {
    let ms = if number < 100_000_000_000 {
        number.saturating_mul(1000)
    } else {
        number
    };
    DateTime::<Utc>::from_timestamp_millis(ms).map(|dt| dt.to_rfc3339_opts(SecondsFormat::Millis, true))
}

pub fn text_blocks(val: &Value) -> String {
    if let Some(s) = val.as_str() {
        return s.to_string();
    }
    if let Some(arr) = val.as_array() {
        let mut parts = Vec::new();
        for item in arr {
            if let Some(t) = item.get("type").and_then(|v| v.as_str()) {
                let low = t.to_ascii_lowercase();
                if matches!(low.as_str(), "text" | "input_text" | "output_text") {
                    if let Some(txt) = item.get("text").and_then(|v| v.as_str()) {
                        if !txt.is_empty() {
                            parts.push(txt.to_string());
                        }
                    }
                }
            }
        }
        return parts.join("\n");
    }
    val.get("text")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}
