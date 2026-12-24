//! Read access to zip containers (docx, odt, pptx, xlsx, epub, ...).
//!
//! Ported from the reading half of zip-archive by John MacFarlane (BSD-3-Clause,
//! see licenses/zip-archive.txt). It walks the file from the start rather than
//! looking for the central directory first, so that the same files are accepted
//! and the errors read the same.

use flate2::read::DeflateDecoder;
use flate2::{Decompress, FlushDecompress, Status};
use std::collections::HashMap;
use std::io::Read;
use std::ops::Range;

const LOCAL_HEADER: u32 = 0x0403_4b50;
const DATA_DESCRIPTOR: u32 = 0x0807_4b50;
const CENTRAL_HEADER: u32 = 0x0201_4b50;
const DIGITAL_SIGNATURE: u32 = 0x0505_4b50;
const END_OF_DIRECTORY: u32 = 0x0605_4b50;
const TOO_SHORT: &str = "not enough bytes";

struct Entry {
    deflated: bool,
    size: usize,
    /// Position of the compressed data.
    data: Range<usize>,
}

pub struct Archive<'a> {
    bytes: &'a [u8],
    names: Vec<String>,
    /// Entries by normalized path; the first of several with one path counts.
    entries: HashMap<String, Entry>,
}

/// Sequential little-endian reader.
struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.pos.checked_add(n).filter(|end| *end <= self.bytes.len()).ok_or(TOO_SHORT)?;
        let out = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(out)
    }

    fn u16(&mut self) -> Result<u16, String> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, String> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// Consumes a signature if it comes next.
    fn signature(&mut self, expected: u32) -> Result<bool, String> {
        let found = self.u32()? == expected;
        if !found {
            self.pos -= 4;
        }
        Ok(found)
    }

    /// Whether the data is deflated.
    fn method(&mut self) -> Result<bool, String> {
        match self.u16()? {
            0 => Ok(false),
            8 => Ok(true),
            n => Err(format!("Unknown compression method {n}")),
        }
    }

    /// Reads a local file after its signature; returns the position of its data.
    fn local_file(&mut self) -> Result<Range<usize>, String> {
        self.take(2)?;
        let flags = self.u16()?;
        let deflated = self.method()?;
        self.take(8)?;
        let compressed = self.u32()?;
        if compressed == u32::MAX {
            return Err("Can't read ZIP64 archive.".into());
        }
        self.take(4)?;
        let name = self.u16()?;
        let extra = self.u16()?;
        self.take(name as usize)?;
        self.take(extra as usize)?;
        let start = self.pos;
        if flags & 8 == 0 {
            self.take(compressed as usize)?;
            return Ok(start..self.pos);
        }
        // The sizes follow the data, whose end has to be found first.
        let rest = &self.bytes[start..];
        let len = if deflated { deflated_len(rest)? } else { stored_len(rest)? };
        self.take(len)?;
        let data = start..self.pos;
        self.signature(DATA_DESCRIPTOR)?;
        self.take(4)?;
        let expected = self.u32()?;
        self.take(4)?;
        if expected as usize != len {
            return Err(format!(
                "Content size mismatch in data descriptor record: expected {expected}, got {len} bytes"
            ));
        }
        Ok(data)
    }

    /// Reads a central directory record after its signature.
    fn file_header(&mut self, locals: &HashMap<usize, Range<usize>>) -> Result<(String, Entry), String> {
        self.take(2)?;
        if self.u16()? & 0xff > 20 {
            return Err("This archive requires zip >= 2.0 to extract.".into());
        }
        let flags = self.u16()?;
        let deflated = self.method()?;
        self.take(8)?;
        if flags & 0x41 == 0x41 {
            return Err("Strong encryption is not supported".into());
        }
        self.take(4)?;
        let size = self.u32()? as usize;
        let (name, extra, comment) = (self.u16()?, self.u16()?, self.u16()?);
        self.take(8)?;
        let offset = self.u32()? as usize;
        let name = String::from_utf8_lossy(self.take(name as usize)?).into_owned();
        self.take(extra as usize)?;
        self.take(comment as usize)?;
        let data = locals.get(&offset).ok_or_else(|| format!("Unable to find data at offset {offset}"))?;
        Ok((name, Entry { deflated, size, data: data.clone() }))
    }
}

/// Length of the deflate stream at the start of `data`.
fn deflated_len(data: &[u8]) -> Result<usize, String> {
    let mut stream = Decompress::new(false);
    let mut sink = vec![0; 1 << 15];
    loop {
        let read = stream.total_in();
        let written = stream.total_out();
        let status = stream
            .decompress(&data[read as usize..], &mut sink, FlushDecompress::None)
            .map_err(|_| "compressed data stream format error")?;
        if status == Status::StreamEnd {
            return Ok(stream.total_in() as usize);
        }
        if stream.total_in() == read && stream.total_out() == written {
            return Err("premature end of compressed data stream".into());
        }
    }
}

/// Length of stored data, which ends at the signature of its data descriptor.
fn stored_len(data: &[u8]) -> Result<usize, String> {
    let end = data.windows(4).position(|w| w == DATA_DESCRIPTOR.to_le_bytes());
    end.ok_or_else(|| "getCompressedData can't find data descriptor signature".into())
}

/// Removes `.` components and repeated slashes.
fn normalize(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    if path.starts_with('/') {
        out.push('/');
    }
    let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
    for part in dir.split('/').filter(|p| !matches!(*p, "" | ".")) {
        out.push_str(part);
        out.push('/');
    }
    out + file
}

impl<'a> Archive<'a> {
    /// Reads all headers.
    pub fn open(bytes: &'a [u8]) -> Result<Self, String> {
        let mut cursor = Cursor { bytes, pos: 0 };
        let mut locals = HashMap::new();
        while cursor.signature(LOCAL_HEADER)? {
            let offset = cursor.pos - 4;
            locals.insert(offset, cursor.local_file()?);
        }
        let mut archive = Archive { bytes, names: Vec::new(), entries: HashMap::new() };
        while cursor.signature(CENTRAL_HEADER)? {
            let (name, entry) = cursor.file_header(&locals)?;
            archive.entries.entry(normalize(&name)).or_insert(entry);
            archive.names.push(name);
        }
        if cursor.signature(DIGITAL_SIGNATURE)? {
            let len = cursor.u16()?;
            cursor.take(len as usize)?;
        }
        if cursor.u32()? != END_OF_DIRECTORY {
            return Err("Did not find end of central directory signature".into());
        }
        cursor.take(16)?;
        let comment = cursor.u16()?;
        cursor.take(comment as usize)?;
        Ok(archive)
    }

    /// Paths of all entries, in directory order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.names.iter().map(String::as_str)
    }

    pub fn contains(&self, name: &str) -> bool {
        self.entry(name).is_some()
    }

    /// Looks up a path, ignoring `.` components.
    fn entry(&self, name: &str) -> Option<&Entry> {
        self.entries.get(name).or_else(|| self.entries.get(&normalize(name)))
    }

    /// Uncompressed contents of an entry; `None` if it is missing or damaged.
    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        let e = self.entry(name)?;
        let data = &self.bytes[e.data.clone()];
        if !e.deflated {
            return Some(data.to_vec());
        }
        let mut out = Vec::with_capacity(e.size.min(data.len().saturating_mul(16)));
        DeflateDecoder::new(data).read_to_end(&mut out).ok()?;
        Some(out)
    }

    /// An entry decoded as UTF-8, without byte order mark.
    pub fn text(&self, name: &str) -> Option<String> {
        let s = self.text_with_bom(name)?;
        Some(match s.strip_prefix('\u{feff}') {
            Some(rest) => rest.to_string(),
            None => s,
        })
    }

    /// An entry decoded as UTF-8, with its byte order mark if it has one.
    pub fn text_with_bom(&self, name: &str) -> Option<String> {
        Some(String::from_utf8(self.read(name)?).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One stored entry `a/b` with the contents `hi`.
    fn sample() -> Vec<u8> {
        let mut z = Vec::new();
        z.extend(LOCAL_HEADER.to_le_bytes());
        z.extend([20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0]);
        z.extend(b"a/bhi");
        let directory = z.len() as u32;
        z.extend(CENTRAL_HEADER.to_le_bytes());
        z.extend([20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 0, 0]);
        z.extend([0; 12]);
        z.extend(b"a/b");
        z.extend(END_OF_DIRECTORY.to_le_bytes());
        z.extend([0, 0, 0, 0, 1, 0, 1, 0, 49, 0, 0, 0]);
        z.extend(directory.to_le_bytes());
        z.extend([0, 0]);
        z
    }

    #[test]
    fn reads_entries() {
        let z = sample();
        let a = Archive::open(&z).unwrap();
        assert_eq!(a.names().collect::<Vec<_>>(), ["a/b"]);
        assert_eq!(a.text("a/b").as_deref(), Some("hi"));
        assert_eq!(a.read("c"), None);
    }

    #[test]
    fn paths_are_normalized() {
        assert_eq!(normalize("./a/.//b"), "a/b");
        assert_eq!(normalize("../a"), "../a");
        assert_eq!(normalize("a"), "a");
    }

    #[test]
    fn sizes_may_follow_the_data() {
        let mut z = sample();
        z[6] = 8;
        z[18..26].fill(0);
        let descriptor = [0x50, 0x4b, 7, 8, 0, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0];
        z.splice(35..35, descriptor);
        assert_eq!(Archive::open(&z).unwrap().text("a/b").as_deref(), Some("hi"));
    }

    #[test]
    fn damaged_archives_do_not_panic() {
        let z = sample();
        for n in 0..z.len() {
            if let Ok(a) = Archive::open(&z[..n]) {
                a.read("a/b");
            }
            let mut broken = z.clone();
            broken[n] ^= 0xff;
            if let Ok(a) = Archive::open(&broken) {
                a.read("a/b");
            }
        }
    }
}
