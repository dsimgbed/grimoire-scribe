// EPUB import (fork): the capped ZIP reader, the EPUB parser, the layout and the worker's records.
// Every book is built here, in memory: no fixture files.

use grimoire::epubzip::{sane_path, Caps, Zip, ZipErr, CAPS};
use std::io::Write;

// ---- a tiny ZIP writer (stored or deflated entries) ----

fn crc(b: &[u8]) -> u32 {
    let mut c = flate2::Crc::new();
    c.update(b);
    c.sum()
}

fn deflate(b: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
    e.write_all(b).unwrap();
    e.finish().unwrap()
}

/// (name, bytes, deflate?, declared size override)
pub fn zip_raw(files: &[(&str, &[u8], bool, Option<u32>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut cd = Vec::new();
    for (name, data, def, size_override) in files {
        let body = if *def { deflate(data) } else { data.to_vec() };
        let method: u16 = if *def { 8 } else { 0 };
        let size = size_override.unwrap_or(data.len() as u32);
        let off = out.len() as u32;
        let c = crc(data);
        let hdr = |sig: u32, central: bool| {
            let mut h = Vec::new();
            h.extend_from_slice(&sig.to_le_bytes());
            if central {
                h.extend_from_slice(&20u16.to_le_bytes());
            }
            h.extend_from_slice(&20u16.to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            h.extend_from_slice(&method.to_le_bytes());
            h.extend_from_slice(&[0, 0, 0, 0]);
            h.extend_from_slice(&c.to_le_bytes());
            h.extend_from_slice(&(body.len() as u32).to_le_bytes());
            h.extend_from_slice(&size.to_le_bytes());
            h.extend_from_slice(&(name.len() as u16).to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            if central {
                h.extend_from_slice(&[0u8; 6]);
                h.extend_from_slice(&0u32.to_le_bytes());
                h.extend_from_slice(&off.to_le_bytes());
            }
            h.extend_from_slice(name.as_bytes());
            h
        };
        out.extend(hdr(0x0403_4b50, false));
        out.extend_from_slice(&body);
        cd.extend(hdr(0x0201_4b50, true));
    }
    let cd_off = out.len() as u32;
    out.extend_from_slice(&cd);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0u8; 4]);
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(cd.len() as u32).to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

pub fn zip(files: &[(&str, &str)]) -> Vec<u8> {
    let v: Vec<(&str, &[u8], bool, Option<u32>)> =
        files.iter().map(|(n, d)| (*n, d.as_bytes(), *n != "mimetype", None)).collect();
    zip_raw(&v)
}

// ---- epubzip ----

#[test]
fn zip_reads_stored_and_deflated_entries() {
    let z = zip_raw(&[("mimetype", b"application/epub+zip", false, None), ("a/b.txt", &b"hello hello hello hello"[..], true, None)]);
    let mut r = Zip::open(&z, CAPS).unwrap();
    assert_eq!(r.entries().len(), 2);
    assert_eq!(r.read("mimetype").unwrap(), b"application/epub+zip");
    assert_eq!(r.read_text("a/b.txt").unwrap(), "hello hello hello hello");
    assert_eq!(r.read("nope"), Err(ZipErr::NotFound));
}

#[test]
fn zip_bomb_fails_at_the_cap() {
    let zeros = vec![0u8; 4 << 20];
    let caps = Caps { max_entries: 10, max_entry: 1 << 20, max_total: 2 << 20 };
    // honest header: refused before inflating
    let z = zip_raw(&[("bomb", &zeros, true, None)]);
    assert_eq!(Zip::open(&z, caps).unwrap().read("bomb"), Err(ZipErr::TooBig));
    // lying header (declares 1000 bytes): the stream runs past it and stops there
    let z = zip_raw(&[("bomb", &zeros, true, Some(1000))]);
    assert_eq!(Zip::open(&z, caps).unwrap().read("bomb"), Err(ZipErr::TooBig));
    // the total: three entries of 0.9 MB under a 2 MB total
    let part = vec![7u8; 900 << 10];
    let z = zip_raw(&[("a", &part, true, None), ("b", &part, true, None), ("c", &part, true, None)]);
    let mut r = Zip::open(&z, caps).unwrap();
    assert!(r.read("a").is_ok());
    assert!(r.read("b").is_ok());
    assert_eq!(r.read("c"), Err(ZipErr::TooBig));
}

#[test]
fn zip_refuses_bad_paths_counts_and_corruption() {
    for bad in ["../x", "/etc/passwd", "a/../../b", "c:\\x", "a\\b"] {
        let z = zip_raw(&[(bad, b"x", false, None)]);
        assert!(matches!(Zip::open(&z, CAPS), Err(ZipErr::BadPath(_))), "{bad}");
        assert!(!sane_path(bad));
    }
    assert!(sane_path("OEBPS/Text/ch1.xhtml"));
    let names: Vec<String> = (0..20).map(|i| format!("f{i}")).collect();
    let files: Vec<(&str, &[u8], bool, Option<u32>)> = names.iter().map(|n| (n.as_str(), &b"x"[..], false, None)).collect();
    let z = zip_raw(&files);
    let caps = Caps { max_entries: 10, ..CAPS };
    assert!(matches!(Zip::open(&z, caps), Err(ZipErr::TooManyEntries)));
    assert!(matches!(Zip::open(b"not a zip at all, just text....", CAPS), Err(ZipErr::NotZip)));
    // a flipped byte in the data: CRC
    let mut z = zip_raw(&[("t", b"some text here", false, None)]);
    let at = 30 + 1 + 3;
    z[at] ^= 0x20;
    assert_eq!(Zip::open(&z, CAPS).unwrap().read("t"), Err(ZipErr::Crc));
    // truncated: the central directory cut off
    let z = zip_raw(&[("t", b"abc", false, None)]);
    assert!(Zip::open(&z[..z.len() - 30], CAPS).is_err());
}
