//! Reading and writing zip archives held in memory.

use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use std::io::{Read, Write};

#[derive(Debug, Clone)]
pub struct Entry {
    pub path: String,
    /// Seconds since 1970.
    pub modtime: i64,
    pub contents: Vec<u8>,
    /// Unix mode in the upper half, as in the central directory.
    pub external_attributes: u32,
    /// Encrypted entries cannot be read.
    pub encrypted: bool,
}

impl Entry {
    pub fn new(path: &str, modtime: i64, contents: Vec<u8>) -> Entry {
        Entry { path: zip_path(path), modtime, contents, external_attributes: 0, encrypted: false }
    }
    /// Target of a symbolic link.
    pub fn symlink(&self) -> Option<String> {
        let is_link = (self.external_attributes >> 16) & 0o170000 == 0o120000;
        is_link.then(|| String::from_utf8_lossy(&self.contents).into_owned())
    }
}

/// Archive paths have no `.` components.
pub fn zip_path(p: &str) -> String {
    let parts: Vec<&str> = p.split('/').filter(|c| !c.is_empty() && *c != ".").collect();
    let mut s = String::from(if p.starts_with('/') { "//" } else { "" });
    s.push_str(&parts.join("/"));
    if p.ends_with('/') && !parts.is_empty() {
        s.push('/');
    }
    s
}

fn from_dos(date: u16, time: u16) -> i64 {
    let (y, m, d) = (1980 + i64::from(date >> 9), i64::from(date >> 5 & 15).max(1), i64::from(date & 31).max(1));
    // Days since 1970 of a proleptic Gregorian date.
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    days * 86400 + i64::from(time >> 11) * 3600 + i64::from(time >> 5 & 63) * 60 + i64::from(time & 31) * 2
}

fn to_dos(t: i64) -> (u16, u16) {
    let (y, m, d, h, min, s) = panoxide_core::time::civil(t.max(315_532_800));
    (((y - 1980) as u16) << 9 | (m as u16) << 5 | d as u16, (h as u16) << 11 | (min as u16) << 5 | (s / 2) as u16)
}

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

/// Parses an archive.
pub fn read(b: &[u8]) -> Result<Vec<Entry>, String> {
    let bad = || "not enough bytes".to_string();
    let end = b.windows(4).rposition(|w| w == b"PK\x05\x06").ok_or_else(bad)?;
    let count = u16_at(b, end + 10).ok_or_else(bad)?;
    let mut at = u32_at(b, end + 16).ok_or_else(bad)? as usize;
    let mut out = Vec::new();
    for _ in 0..count {
        if b.get(at..at + 4) != Some(b"PK\x01\x02") {
            return Err(bad());
        }
        let entry = (|| {
            let flags = u16_at(b, at + 8)?;
            let method = u16_at(b, at + 10)?;
            let (time, date) = (u16_at(b, at + 12)?, u16_at(b, at + 14)?);
            let packed = u32_at(b, at + 20)? as usize;
            let (n, x, c) = (u16_at(b, at + 28)? as usize, u16_at(b, at + 30)? as usize, u16_at(b, at + 32)? as usize);
            let external_attributes = u32_at(b, at + 38)?;
            let local = u32_at(b, at + 42)? as usize;
            let path = String::from_utf8_lossy(b.get(at + 46..at + 46 + n)?).into_owned();
            at += 46 + n + x + c;
            let start = local + 30 + u16_at(b, local + 26)? as usize + u16_at(b, local + 28)? as usize;
            let data = b.get(start..start.checked_add(packed)?)?;
            let encrypted = flags & 1 != 0;
            let contents = match method {
                8 if !encrypted => {
                    let mut v = Vec::new();
                    DeflateDecoder::new(data).read_to_end(&mut v).ok()?;
                    v
                }
                _ => data.to_vec(),
            };
            Some(Entry { path, modtime: from_dos(date, time), contents, external_attributes, encrypted })
        })();
        out.push(entry.ok_or_else(bad)?);
    }
    Ok(out)
}

/// Serializes an archive; entries are deflated when that makes them smaller.
pub fn write(entries: &[Entry]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for e in entries {
        let mut enc = DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        let packed = enc.write_all(&e.contents).and_then(|_| enc.finish()).unwrap_or_default();
        let (method, data) = if packed.len() < e.contents.len() { (8u16, &packed) } else { (0, &e.contents) };
        let mut crc = flate2::Crc::new();
        crc.update(&e.contents);
        let (date, time) = to_dos(e.modtime);
        let offset = out.len() as u32;
        // Fields shared by the local and the central header; bit 11 marks UTF-8 names.
        let mut common = Vec::new();
        for x in [20u16, 0x800, method, time, date] {
            common.extend(x.to_le_bytes());
        }
        for x in [crc.sum(), data.len() as u32, e.contents.len() as u32] {
            common.extend(x.to_le_bytes());
        }
        common.extend((e.path.len() as u16).to_le_bytes());
        common.extend(0u16.to_le_bytes());
        out.extend(b"PK\x03\x04");
        out.extend(&common);
        out.extend(e.path.as_bytes());
        out.extend(data);
        central.extend(b"PK\x01\x02");
        central.extend(0x0314u16.to_le_bytes());
        central.extend(&common);
        central.extend([0u8; 6]);
        central.extend(e.external_attributes.to_le_bytes());
        central.extend(offset.to_le_bytes());
        central.extend(e.path.as_bytes());
    }
    let start = out.len() as u32;
    out.extend(&central);
    out.extend(b"PK\x05\x06\0\0\0\0");
    for _ in 0..2 {
        out.extend((entries.len() as u16).to_le_bytes());
    }
    out.extend((central.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0, 0]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let e = Entry::new("a/./b.txt", 1_600_000_001, b"hello hello hello hello".to_vec());
        let r = read(&write(&[e, Entry::new("x", 0, vec![])])).unwrap();
        assert_eq!((r[0].path.as_str(), r[0].modtime), ("a/b.txt", 1_600_000_000));
        assert_eq!(r[0].contents, b"hello hello hello hello");
        assert_eq!(r[1].modtime, 315_532_800);
        assert!(read(b"foo").is_err());
    }
}
