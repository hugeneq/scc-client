// Хвост установщика: [сжатая программа][длина сжатой u64][длина исходной u64]["SCCPAYLD"]
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

const MAGIC: &[u8; 8] = b"SCCPAYLD";

pub struct Payload {
    pub stub_len: u64,
    pub z_len: u64,
    pub raw_len: u64,
}

pub fn locate(file: &mut File) -> Option<Payload> {
    let len = file.metadata().ok()?.len();
    if len < 24 {
        return None;
    }
    file.seek(SeekFrom::End(-24)).ok()?;
    let mut tail = [0u8; 24];
    file.read_exact(&mut tail).ok()?;
    if &tail[16..] != MAGIC {
        return None;
    }
    let z_len = u64::from_le_bytes(tail[0..8].try_into().ok()?);
    let raw_len = u64::from_le_bytes(tail[8..16].try_into().ok()?);
    if z_len + 24 > len {
        return None;
    }
    Some(Payload {
        stub_len: len - 24 - z_len,
        z_len,
        raw_len,
    })
}

pub fn has_payload() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| File::open(p).ok())
        .map(|mut f| locate(&mut f).is_some())
        .unwrap_or(false)
}
