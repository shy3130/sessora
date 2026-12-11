use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use sessora_core::demand;
use sessora_core::error::{Result, SessoraError};

pub struct ZstdFrame {
    pub text: String,
    pub end: u64,
    pub bytes: usize,
}

pub fn frame_end(buffer: &[u8], start: usize) -> Result<Option<usize>> {
    let mut at = start;
    if buffer.len().saturating_sub(at) < 4 {
        return Ok(None);
    }
    let magic = u32::from_le_bytes([buffer[at], buffer[at + 1], buffer[at + 2], buffer[at + 3]]);
    demand!(
        magic == 0xfd2f_b528,
        "ZSTD_CORRUPT",
        format!("Invalid zstd frame magic at {at}")
    );
    at += 4;
    if at == buffer.len() {
        return Ok(None);
    }
    let descriptor = buffer[at];
    at += 1;
    demand!((descriptor & 24) == 0, "ZSTD_UNSUPPORTED", "Reserved zstd frame flags");

    let size_flag = descriptor >> 6;
    let single = (descriptor & 32) != 0;
    let checksum = (descriptor & 4) != 0;
    let dict_flag = descriptor & 3;
    at += if single { 0 } else { 1 }
        + match dict_flag {
            3 => 4,
            n => n as usize,
        }
        + match size_flag {
            0 => {
                if single {
                    1
                } else {
                    0
                }
            }
            n => 1usize << n,
        };
    if at > buffer.len() {
        return Ok(None);
    }

    loop {
        if at + 3 > buffer.len() {
            return Ok(None);
        }
        let header = (buffer[at] as u32) | ((buffer[at + 1] as u32) << 8) | ((buffer[at + 2] as u32) << 16);
        at += 3;
        let last = (header & 1) != 0;
        let btype = (header >> 1) & 3;
        let size = (header >> 3) as usize;
        demand!(btype != 3, "ZSTD_CORRUPT", "Reserved zstd block type");
        at += if btype == 1 { 1 } else { size };
        if at > buffer.len() {
            return Ok(None);
        }
        if last {
            break;
        }
    }

    if checksum {
        at += 4;
    }
    Ok(if at <= buffer.len() { Some(at) } else { None })
}

pub fn decode_zstd_bounded(encoded: &[u8]) -> Result<String> {
    let mut decoder = zstd::stream::read::Decoder::new(encoded)
        .map_err(|e| SessoraError::new("ZSTD_CORRUPT", format!("Zstd header error: {e}")))?;
    let mut out = Vec::new();
    let mut chunk = [0u8; 32 * 1024];
    loop {
        let n = decoder
            .read(&mut chunk)
            .map_err(|e| SessoraError::new("ZSTD_CORRUPT", format!("Zstd decode error: {e}")))?;
        if n == 0 {
            break;
        }
        out.extend_from_slice(&chunk[..n]);
        demand!(
            out.len() <= 32 * 1024 * 1024,
            "ZSTD_TOO_LARGE",
            "Decoded zstd frame exceeds 32 MiB budget"
        );
    }
    String::from_utf8(out).map_err(|_| SessoraError::new("ZSTD_CORRUPT", "Zstd output is not valid UTF-8"))
}

pub fn for_each_frame<F>(path: &str, offset: u64, mut on_frame: F) -> Result<()>
where
    F: FnMut(ZstdFrame) -> Result<()>,
{
    let mut file = File::open(path).map_err(|e| SessoraError::new("IO", e.to_string()))?;
    let size = file.metadata().map_err(|e| SessoraError::new("IO", e.to_string()))?.len();
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| SessoraError::new("IO", e.to_string()))?;

    let mut pos = offset;
    let mut base = offset;
    let mut pending: Vec<u8> = Vec::new();
    while pos < size {
        let to_read = (size - pos).min(256 * 1024) as usize;
        let mut chunk = vec![0u8; to_read];
        let n = file.read(&mut chunk).map_err(|e| SessoraError::new("IO", e.to_string()))?;
        if n == 0 {
            break;
        }
        pos += n as u64;
        pending.extend_from_slice(&chunk[..n]);
        demand!(
            pending.len() <= 32 * 1024 * 1024,
            "ZSTD_TOO_LARGE",
            "Compressed frame exceeds memory budget"
        );

        let mut start = 0usize;
        while let Some(end) = frame_end(&pending, start)? {
            let encoded = &pending[start..end];
            let text = decode_zstd_bounded(encoded)?;
            on_frame(ZstdFrame {
                text,
                end: base + end as u64,
                bytes: encoded.len(),
            })?;
            start = end;
            if start == pending.len() {
                break;
            }
        }
        if start > 0 {
            pending.drain(..start);
            base += start as u64;
        }
    }
    Ok(())
}
