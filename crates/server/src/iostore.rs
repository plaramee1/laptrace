//! Read-only reader for Unreal Engine 5 IoStore containers (`.utoc` + `.ucas`),
//! enough to pull a few cooked assets out of AC Rally (carpics.rs).
//!
//! Only UNENCRYPTED containers are read: a container whose flags carry
//! `Encrypted`, or whose key GUID is not zero, is refused. laptrace never
//! decrypts game files. AC Rally (build of 2026-11-30) ships 62 containers,
//! all with flags Compressed|Indexed and a zero key GUID; its blocks are
//! Oodle (decoded by the pure-Rust `oozextract`) or stored.
//!
//! Layout (TOC version 8, UE 5.4+): a 144-byte header, then per entry a
//! 12-byte chunk id and a 10-byte offset/length (5+5 bytes, big-endian), the
//! perfect-hash seeds, the compression blocks (12 bytes: 5-byte offset,
//! 3-byte compressed size, 3-byte size, 1-byte method), the method names,
//! signatures when signed, then the directory index (path → entry).

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 16] = b"-==--==--==--==-";
const FLAG_ENCRYPTED: u8 = 2;
const FLAG_SIGNED: u8 = 4;
const FLAG_INDEXED: u8 = 8;
/// The most a single chunk may decompress to (a UI texture is a few MB).
const MAX_CHUNK: u64 = 64 << 20;

#[derive(Debug, Clone, Copy)]
struct Block {
    offset: u64,
    csize: u32,
    size: u32,
    method: u8,
}

/// One opened container.
#[derive(Debug)]
pub struct Toc {
    pub ucas: PathBuf,
    /// Per entry: (offset, length) in the uncompressed stream.
    entries: Vec<(u64, u64)>,
    /// Per entry: the chunk type byte of its id.
    #[allow(dead_code)] // tests; a reader of bulk chunks would use it
    pub kinds: Vec<u8>,
    blocks: Vec<Block>,
    methods: Vec<String>,
    block_size: u64,
    partition_size: u64,
    /// Full path (mount point + directory) → entry index.
    pub files: BTreeMap<String, usize>,
}

fn u32le(b: &[u8], o: usize) -> Result<u32, String> {
    b.get(o..o + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap())).ok_or_else(|| "truncated".to_string())
}

fn u64le(b: &[u8], o: usize) -> Result<u64, String> {
    b.get(o..o + 8).map(|s| u64::from_le_bytes(s.try_into().unwrap())).ok_or_else(|| "truncated".to_string())
}

fn uint(b: &[u8], big_endian: bool) -> u64 {
    let it: Box<dyn Iterator<Item = &u8>> = if big_endian { Box::new(b.iter()) } else { Box::new(b.iter().rev()) };
    it.fold(0u64, |a, &x| (a << 8) | x as u64)
}

/// An Unreal FString: i32 length (negative = UTF-16), then the characters with a NUL.
fn fstring(b: &[u8], o: &mut usize) -> Result<String, String> {
    let n = u32le(b, *o)? as i32;
    *o += 4;
    if n == 0 {
        return Ok(String::new());
    }
    if n < 0 {
        let len = (n.unsigned_abs() as usize).checked_mul(2).ok_or("bad string")?;
        let s = b.get(*o..*o + len).ok_or("truncated string")?;
        *o += len;
        let units: Vec<u16> = s.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return Ok(String::from_utf16_lossy(&units).trim_end_matches('\0').to_string());
    }
    let s = b.get(*o..*o + n as usize).ok_or("truncated string")?;
    *o += n as usize;
    Ok(String::from_utf8_lossy(s).trim_end_matches('\0').to_string())
}

/// Whether a container is plain enough to read: (encrypted, key guid set).
pub fn encryption(head: &[u8]) -> Result<(bool, bool), String> {
    if head.len() < 144 || &head[..16] != MAGIC {
        return Err("not an IoStore table of contents".into());
    }
    let flags = head[80];
    let guid_set = head[64..80].iter().any(|&b| b != 0);
    Ok((flags & FLAG_ENCRYPTED != 0, guid_set))
}

impl Toc {
    /// Parse a `.utoc` (its `.ucas` beside it). Refuses an encrypted container.
    pub fn open(utoc: &Path) -> Result<Toc, String> {
        let b = std::fs::read(utoc).map_err(|e| format!("{}: {e}", utoc.display()))?;
        Self::parse(&b, utoc.with_extension("ucas"))
    }

    pub fn parse(b: &[u8], ucas: PathBuf) -> Result<Toc, String> {
        let (enc, guid) = encryption(b)?;
        if enc || guid {
            return Err("container is encrypted; laptrace does not decrypt game files".into());
        }
        let version = b[16];
        if !(5..=8).contains(&version) {
            return Err(format!("IoStore TOC version {version} is not supported"));
        }
        let header_size = u32le(b, 20)? as usize;
        let n = u32le(b, 24)? as usize;
        let nb = u32le(b, 28)? as usize;
        let block_entry = u32le(b, 32)? as usize;
        let method_count = u32le(b, 36)? as usize;
        let method_len = u32le(b, 40)? as usize;
        let block_size = u32le(b, 44)? as u64;
        let dir_size = u32le(b, 48)? as usize;
        let flags = b[80];
        let seeds = u32le(b, 84)? as usize;
        let partition_size = u64le(b, 88)?;
        let no_hash = u32le(b, 96)? as usize;
        if block_entry != 12 || block_size == 0 || n > 10_000_000 || nb > 100_000_000 {
            return Err("unexpected IoStore TOC layout".into());
        }
        let mut o = header_size;
        let ids = b.get(o..o + n * 12).ok_or("truncated chunk ids")?;
        let kinds = ids.chunks_exact(12).map(|c| c[11]).collect();
        o += n * 12;
        let ol = b.get(o..o + n * 10).ok_or("truncated offsets")?;
        let entries = ol.chunks_exact(10).map(|c| (uint(&c[..5], true), uint(&c[5..], true))).collect();
        o += n * 10;
        o += seeds * 4 + no_hash * 4;
        let bl = b.get(o..o + nb * 12).ok_or("truncated blocks")?;
        let blocks = bl
            .chunks_exact(12)
            .map(|c| Block { offset: uint(&c[..5], false), csize: uint(&c[5..8], false) as u32, size: uint(&c[8..11], false) as u32, method: c[11] })
            .collect();
        o += nb * 12;
        let names = b.get(o..o + method_count * method_len).ok_or("truncated method names")?;
        let methods = if method_len == 0 {
            Vec::new()
        } else {
            names.chunks_exact(method_len).map(|c| String::from_utf8_lossy(c.split(|&x| x == 0).next().unwrap_or(&[])).to_string()).collect()
        };
        o += method_count * method_len;
        if flags & FLAG_SIGNED != 0 {
            let hash = u32le(b, o)? as usize;
            o += 4 + 2 * hash + nb * 20;
        }
        let mut files = BTreeMap::new();
        if flags & FLAG_INDEXED != 0 && dir_size > 0 {
            let d = b.get(o..o + dir_size).ok_or("truncated directory index")?;
            files = directory(d)?;
        }
        Ok(Toc { ucas, entries, kinds, blocks, methods, block_size, partition_size, files })
    }

    /// The uncompressed bytes of one entry.
    pub fn read(&self, entry: usize) -> Result<Vec<u8>, String> {
        let &(off, len) = self.entries.get(entry).ok_or("no such entry")?;
        if len > MAX_CHUNK {
            return Err("chunk too large".into());
        }
        let first = (off / self.block_size) as usize;
        let last = ((off + len.max(1) - 1) / self.block_size) as usize;
        let mut out = Vec::with_capacity(len as usize);
        let mut files: BTreeMap<u64, File> = BTreeMap::new();
        let mut ex = oozextract::Extractor::new();
        for bi in first..=last {
            let blk = *self.blocks.get(bi).ok_or("block out of range")?;
            let part = if self.partition_size == 0 || self.partition_size == u64::MAX { 0 } else { blk.offset / self.partition_size };
            let at = if part == 0 { blk.offset } else { blk.offset % self.partition_size };
            if !files.contains_key(&part) {
                let p = if part == 0 { self.ucas.clone() } else { self.ucas.with_file_name(format!("{}_s{part}.ucas", self.ucas.file_stem().unwrap_or_default().to_string_lossy())) };
                files.insert(part, File::open(&p).map_err(|e| format!("{}: {e}", p.display()))?);
            }
            let f = files.get_mut(&part).unwrap();
            f.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
            let mut raw = vec![0u8; blk.csize as usize];
            f.read_exact(&mut raw).map_err(|e| e.to_string())?;
            let data = match blk.method {
                0 => raw,
                m => {
                    let name = self.methods.get(m as usize - 1).map(String::as_str).unwrap_or("");
                    if !name.eq_ignore_ascii_case("oodle") {
                        return Err(format!("compression {name:?} is not supported"));
                    }
                    let mut dec = vec![0u8; blk.size as usize];
                    let got = ex.read_from_slice(&raw, &mut dec).map_err(|e| format!("oodle: {e:?}"))?;
                    if got != dec.len() {
                        return Err("oodle block came out short".into());
                    }
                    dec
                }
            };
            let start = if bi == first { (off % self.block_size) as usize } else { 0 };
            let want = (len as usize - out.len()).min(data.len().saturating_sub(start));
            out.extend_from_slice(&data[start..start + want]);
        }
        Ok(out)
    }

    /// The entry of a file path, if this container holds it.
    #[allow(dead_code)] // tests and the investigation in docs
    pub fn find(&self, path: &str) -> Option<usize> {
        self.files.get(path).copied()
    }
}

/// FIoDirectoryIndexResource: mount point, directories, files, string table.
fn directory(b: &[u8]) -> Result<BTreeMap<String, usize>, String> {
    let mut o = 0;
    let mount = fstring(b, &mut o)?;
    let nd = u32le(b, o)? as usize;
    o += 4;
    let dirs: Vec<[u32; 4]> = (0..nd).map(|i| Ok([u32le(b, o + i * 16)?, u32le(b, o + i * 16 + 4)?, u32le(b, o + i * 16 + 8)?, u32le(b, o + i * 16 + 12)?])).collect::<Result<_, String>>()?;
    o += nd * 16;
    let nf = u32le(b, o)? as usize;
    o += 4;
    let files: Vec<[u32; 3]> = (0..nf).map(|i| Ok([u32le(b, o + i * 12)?, u32le(b, o + i * 12 + 4)?, u32le(b, o + i * 12 + 8)?])).collect::<Result<_, String>>()?;
    o += nf * 12;
    let ns = u32le(b, o)? as usize;
    o += 4;
    let mut strings = Vec::with_capacity(ns.min(1 << 20));
    for _ in 0..ns {
        strings.push(fstring(b, &mut o)?);
    }
    const NONE: u32 = u32::MAX;
    let mut out = BTreeMap::new();
    let s = |i: u32| strings.get(i as usize).cloned().unwrap_or_default();
    // Iterative walk: (directory, its path).
    let mut stack = vec![(0u32, String::new())];
    let mut guard = 0usize;
    while let Some((d, path)) = stack.pop() {
        guard += 1;
        if guard > nd + 1 {
            return Err("directory index loops".into());
        }
        let Some(&[name, child, _, first]) = dirs.get(d as usize) else { continue };
        let here = if name == NONE { path } else { format!("{path}{}/", s(name)) };
        let mut f = first;
        let mut fguard = 0;
        while f != NONE && fguard <= nf {
            let Some(&[fname, next, entry]) = files.get(f as usize) else { break };
            out.insert(format!("{mount}{here}{}", s(fname)), entry as usize);
            f = next;
            fguard += 1;
        }
        let mut c = child;
        let mut cguard = 0;
        while c != NONE && cguard <= nd {
            stack.push((c, here.clone()));
            c = dirs.get(c as usize).map(|x| x[2]).unwrap_or(NONE);
            cguard += 1;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-file, stored (uncompressed) container built by hand.
    pub fn sample(payload: &[u8], flags: u8) -> (Vec<u8>, Vec<u8>) {
        let mut h = vec![0u8; 144];
        h[..16].copy_from_slice(MAGIC);
        h[16] = 8;
        h[20..24].copy_from_slice(&144u32.to_le_bytes());
        h[24..28].copy_from_slice(&1u32.to_le_bytes());
        h[28..32].copy_from_slice(&1u32.to_le_bytes());
        h[32..36].copy_from_slice(&12u32.to_le_bytes());
        h[44..48].copy_from_slice(&65536u32.to_le_bytes());
        h[80] = flags;
        h[88..96].copy_from_slice(&u64::MAX.to_le_bytes());
        // directory index: mount "../../../", root dir with one file "a/b.uasset"? keep it flat: root → file
        let mut d = Vec::new();
        let mount = b"../../../\0";
        d.extend((mount.len() as i32).to_le_bytes());
        d.extend(mount);
        d.extend(2i32.to_le_bytes());
        for v in [u32::MAX, 1, u32::MAX, u32::MAX] {
            d.extend(v.to_le_bytes());
        }
        for v in [0u32, u32::MAX, u32::MAX, 0] {
            d.extend(v.to_le_bytes());
        }
        d.extend(1i32.to_le_bytes());
        for v in [1u32, u32::MAX, 0] {
            d.extend(v.to_le_bytes());
        }
        d.extend(2i32.to_le_bytes());
        for s in [&b"Data\0"[..], &b"T_Car.uasset\0"[..]] {
            d.extend((s.len() as i32).to_le_bytes());
            d.extend(s);
        }
        h[48..52].copy_from_slice(&(d.len() as u32).to_le_bytes());
        let mut t = h;
        t.extend([0u8; 11]);
        t.push(1); // chunk type: export bundle
        let len = payload.len() as u64;
        t.extend(&0u64.to_be_bytes()[3..]);
        t.extend(&len.to_be_bytes()[3..]);
        t.extend(&0u64.to_le_bytes()[..5]);
        t.extend(&(len as u32).to_le_bytes()[..3]);
        t.extend(&(len as u32).to_le_bytes()[..3]);
        t.push(0);
        t.extend(d);
        (t, payload.to_vec())
    }

    #[test]
    fn reads_a_stored_container_and_its_paths() {
        let dir = std::env::temp_dir().join(format!("laptrace-iostore-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (toc, cas) = sample(b"hello texture", 8);
        std::fs::write(dir.join("p.utoc"), &toc).unwrap();
        std::fs::write(dir.join("p.ucas"), &cas).unwrap();
        let t = Toc::open(&dir.join("p.utoc")).unwrap();
        assert_eq!(t.files.keys().collect::<Vec<_>>(), vec!["../../../Data/T_Car.uasset"]);
        let e = t.find("../../../Data/T_Car.uasset").unwrap();
        assert_eq!(t.kinds[e], 1);
        assert_eq!(t.read(e).unwrap(), b"hello texture");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn refuses_encrypted_containers() {
        let (toc, _) = sample(b"x", 8 | FLAG_ENCRYPTED);
        assert!(Toc::parse(&toc, PathBuf::new()).unwrap_err().contains("encrypted"));
        let (mut toc, _) = sample(b"x", 8);
        toc[70] = 1; // a key guid
        assert!(Toc::parse(&toc, PathBuf::new()).unwrap_err().contains("encrypted"));
        assert!(Toc::parse(b"nope", PathBuf::new()).is_err());
    }
}
