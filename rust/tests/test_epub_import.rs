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

// ---- epubparse ----

use grimoire::epubparse::{self, parse_book, Align, EpubErr, Href, Kind};

const CONTAINER: &str = r#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;

fn opf(extra_items: &str, spine: &str, spine_attr: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>A Tiny Book</dc:title></metadata><manifest>{extra_items}</manifest><spine{spine_attr}>{spine}</spine></package>"#
    )
}

pub fn tiny_epub3() -> Vec<u8> {
    let ch1 = r#"<?xml version="1.0" encoding="utf-8"?><!DOCTYPE html><html xmlns="http://www.w3.org/1999/xhtml"><head><title>One</title><link rel="stylesheet" href="../css/s.css"/><style>.c { text-align: center } .gone{display:none}</style></head><body><h1 id="top">Chapter&#160;One</h1><p>Hello <b>bold</b> and <i>italic</i> &amp; <span class="em">styled</span> text.</p><p class="c">Centered<br/>two lines</p><div class="gone">secret</div><ul><li>first</li><li><p>second</p></li></ul><ol start="3"><li>three</li></ol><blockquote><p>quoted</p></blockquote><pre>code  line
next</pre><hr/><p>See <a href="ch2.xhtml#n1">note</a> or <a href="https://example.org/x">the web</a>.</p><img src="../img/p.png" alt="pic"/><table><tr><td>a</td><td>b</td></tr></table></body></html>"#;
    let ch2 = r#"<html><body><h2>Two</h2><p id="n1">Note text.</p><!-- comment --><p><![CDATA[raw <x>]]></p></body></html>"#;
    let nav = r#"<html xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="landmarks"><ol><li><a href="text/ch1.xhtml">Land</a></li></ol></nav><nav epub:type="toc"><ol><li><a href="text/ch1.xhtml#top">Chapter One</a><ol><li><a href="text/ch2.xhtml">Two</a></li></ol></li></ol></nav></body></html>"#;
    let items = r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="text/ch2.xhtml" media-type="application/xhtml+xml"/><item id="css" href="css/s.css" media-type="text/css"/><item id="p" href="img/p.png" media-type="image/png"/>"#;
    let o = opf(items, r#"<itemref idref="c1"/><itemref idref="c2"/>"#, "");
    zip(&[
        ("mimetype", "application/epub+zip"),
        ("META-INF/container.xml", CONTAINER),
        ("OEBPS/content.opf", &o),
        ("OEBPS/nav.xhtml", nav),
        ("OEBPS/text/ch1.xhtml", ch1),
        ("OEBPS/text/ch2.xhtml", ch2),
        ("OEBPS/css/s.css", "/* c */ .em { font-style: italic; font-weight: 700 } @media print { p { display: none } } div p > a { display:none }"),
        ("OEBPS/img/p.png", "notreallyapng"),
    ])
}

#[test]
fn parse_epub3_structure_toc_and_blocks() {
    let z = tiny_epub3();
    let mut zr = Zip::open(&z, CAPS).unwrap();
    let b = parse_book(&mut zr).unwrap();
    assert_eq!(b.title, "A Tiny Book");
    assert_eq!(b.chapters.len(), 2);
    assert_eq!(b.chapters[0].path, "OEBPS/text/ch1.xhtml");
    assert_eq!(b.toc.len(), 2, "{:?}", b.toc);
    assert_eq!((b.toc[0].label.as_str(), b.toc[0].frag.as_deref(), b.toc[0].depth), ("Chapter One", Some("top"), 0));
    assert_eq!((b.toc[1].path.as_str(), b.toc[1].depth), ("OEBPS/text/ch2.xhtml", 1));
    let bl = &b.chapters[0].blocks;
    let kinds: Vec<&Kind> = bl.iter().map(|b| &b.kind).collect();
    assert_eq!(bl[0].kind, Kind::Heading(1));
    assert_eq!(bl[0].text(), "Chapter\u{a0}One");
    assert_eq!(bl[0].ids, vec!["top".to_string()]);
    assert_eq!(bl[1].text(), "Hello bold and italic & styled text.");
    assert!(bl[1].spans.iter().any(|s| s.bold && s.text == "bold"));
    assert!(bl[1].spans.iter().any(|s| s.italic && !s.bold && s.text == "italic"));
    assert!(bl[1].spans.iter().any(|s| s.italic && s.bold && s.text == "styled"), "{:?}", bl[1].spans);
    assert_eq!(bl[2].align, Align::Center);
    assert_eq!(bl[2].text(), "Centered\ntwo lines");
    assert!(!bl.iter().any(|b| b.text().contains("secret")));
    assert_eq!(bl[3].kind, Kind::Item("•".into()));
    assert_eq!(bl[3].text(), "first");
    assert_eq!((&bl[4].kind, bl[4].text().as_str()), (&Kind::Item("•".into()), "second"));
    assert_eq!((&bl[5].kind, bl[5].text().as_str()), (&Kind::Item("3.".into()), "three"));
    assert!(bl[6].quote && bl[6].text() == "quoted");
    assert_eq!((&bl[7].kind, bl[7].text().as_str()), (&Kind::Pre, "code  line\nnext"));
    assert_eq!(bl[8].kind, Kind::Rule);
    let link = bl[9].spans.iter().find(|s| s.text == "note").unwrap();
    assert_eq!(link.link, Some(Href::Book("OEBPS/text/ch2.xhtml".into(), Some("n1".into()))));
    let web = bl[9].spans.iter().find(|s| s.text == "the web").unwrap();
    assert_eq!(web.link, Some(Href::Web("https://example.org/x".into())));
    assert_eq!(bl[10].kind, Kind::Image("OEBPS/img/p.png".into(), "pic".into()));
    assert_eq!((&bl[11].kind, bl[11].text().as_str()), (&Kind::Row, "a | b"));
    assert_eq!(kinds.len(), 12, "{kinds:?}");
    assert!(b.images.contains_key("OEBPS/img/p.png"));
    let c2 = &b.chapters[1].blocks;
    assert_eq!(c2[1].ids, vec!["n1".to_string()]);
    assert_eq!(c2[2].text(), "raw <x>");
}

#[test]
fn parse_epub2_ncx_toc() {
    let ncx = r#"<ncx><navMap><navPoint id="a"><navLabel><text>Part I</text></navLabel><content src="c1.html"/><navPoint id="b"><navLabel><text>Sub</text></navLabel><content src="c1.html#s"/></navPoint></navPoint></navMap></ncx>"#;
    let items = r#"<item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/><item id="c1" href="c1.html" media-type="application/xhtml+xml"/>"#;
    let o = opf(items, r#"<itemref idref="c1"/>"#, r#" toc="ncx""#);
    let z = zip(&[
        ("mimetype", "application/epub+zip"),
        ("META-INF/container.xml", CONTAINER),
        ("OEBPS/content.opf", &o),
        ("OEBPS/toc.ncx", ncx),
        ("OEBPS/c1.html", "<html><body><p>x</p><h3 id='s'>S</h3></body></html>"),
    ]);
    let b = parse_book(&mut Zip::open(&z, CAPS).unwrap()).unwrap();
    assert_eq!(b.toc.len(), 2);
    assert_eq!((b.toc[0].label.as_str(), b.toc[0].depth, b.toc[0].path.as_str()), ("Part I", 0, "OEBPS/c1.html"));
    assert_eq!((b.toc[1].label.as_str(), b.toc[1].depth, b.toc[1].frag.as_deref()), ("Sub", 1, Some("s")));
    assert_eq!(b.chapters[0].blocks[1].ids, vec!["s".to_string()]);
}

#[test]
fn parse_refuses_drm_and_non_epubs_but_not_font_obfuscation() {
    let enc = |alg: &str| format!(r#"<encryption><EncryptedData><EncryptionMethod Algorithm="{alg}"/></EncryptedData></encryption>"#);
    assert!(epubparse::drm_in(&enc("http://www.w3.org/2001/04/xmlenc#aes128-cbc")));
    assert!(!epubparse::drm_in(&enc("http://www.idpf.org/2008/embedding")));
    let mut files: Vec<(String, String)> = vec![];
    let z0 = tiny_epub3();
    let mut r = Zip::open(&z0, CAPS).unwrap();
    for e in r.entries().to_vec() {
        files.push((e.name.clone(), r.read_text(&e.name).unwrap()));
    }
    let drm = enc("http://www.w3.org/2001/04/xmlenc#aes128-cbc");
    let mut with: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    with.push(("META-INF/encryption.xml", &drm));
    assert_eq!(parse_book(&mut Zip::open(&zip(&with), CAPS).unwrap()).unwrap_err(), EpubErr::Drm);
    let fonts = enc("http://www.idpf.org/2008/embedding");
    with.pop();
    with.push(("META-INF/encryption.xml", &fonts));
    assert!(parse_book(&mut Zip::open(&zip(&with), CAPS).unwrap()).is_ok());
    let not = zip(&[("mimetype", "application/epub+zip"), ("hello.txt", "x")]);
    assert_eq!(parse_book(&mut Zip::open(&not, CAPS).unwrap()).unwrap_err(), EpubErr::NotEpub);
}

#[test]
fn parse_survives_deep_nesting_and_junk() {
    let deep = format!("<html><body>{}deep{}</body></html>", "<div><span>".repeat(5000), "</span></div>".repeat(5000));
    let toks = epubparse::tokenize(&deep);
    let blocks = epubparse::blocks_of("c.xhtml", &toks, &mut epubparse::Css::default());
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].text(), "deep");
    for junk in ["<", "<<<>>>", "<a href='x", "&#xffffffff; &bogus; <p", "<p>unclosed <b>bold"] {
        let _ = epubparse::blocks_of("c.xhtml", &epubparse::tokenize(junk), &mut epubparse::Css::default());
    }
    assert_eq!(epubparse::resolve("OEBPS/t/c.xhtml", "../i/a%20b.png").as_deref(), Some("OEBPS/i/a b.png"));
    assert_eq!(epubparse::resolve("c.xhtml", "../../x"), None);
}

// ---- epublayout ----

use grimoire::epublayout::{self, Op, Target};

fn png_gray(w: u32, h: u32, v: u8) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(png::ColorType::Grayscale);
        e.set_depth(png::BitDepth::Eight);
        let mut wr = e.write_header().unwrap();
        wr.write_image_data(&vec![v; (w * h) as usize]).unwrap();
    }
    out
}

fn long_book() -> Vec<u8> {
    let para = "<p>Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. <i>Ut enim ad minim veniam</i>, quis nostrud exercitation.</p>";
    let ch1 = format!(r#"<html><body><h1 id="c1">First</h1>{}<p>Jump to <a href="ch2.xhtml#end">the end</a> or <a href="http://example.com/">web</a>.</p><img src="p.png" alt="square"/><p dir="rtl">د پښتو ژبه</p></body></html>"#, para.repeat(40));
    let ch2 = format!(r#"<html><body><h1>Second</h1>{}<h2>Late heading</h2><p id="end">The end.</p></body></html>"#, para.repeat(10));
    let nav = r#"<html><body><nav epub:type="toc"><ol><li><a href="ch1.xhtml">First</a></li><li><a href="ch2.xhtml">Second</a></li></ol></nav></body></html>"#;
    let items = r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="ch2.xhtml" media-type="application/xhtml+xml"/><item id="p" href="p.png" media-type="image/png"/>"#;
    let o = opf(items, r#"<itemref idref="c1"/><itemref idref="c2"/>"#, "");
    let png = png_gray(40, 40, 0);
    zip_raw(&[
        ("mimetype", b"application/epub+zip", false, None),
        ("META-INF/container.xml", CONTAINER.as_bytes(), true, None),
        ("OEBPS/content.opf", o.as_bytes(), true, None),
        ("OEBPS/nav.xhtml", nav.as_bytes(), true, None),
        ("OEBPS/ch1.xhtml", ch1.as_bytes(), true, None),
        ("OEBPS/ch2.xhtml", ch2.as_bytes(), true, None),
        ("OEBPS/p.png", &png, false, None),
    ])
}

#[test]
fn layout_pages_outline_links_and_text() {
    let z = long_book();
    let book = parse_book(&mut Zip::open(&z, CAPS).unwrap()).unwrap();
    let (w, h) = (1860, 2480);
    let laid = epublayout::layout(&book, w, h);
    let n = laid.pages.len();
    assert!(n >= 4, "pages: {n}");
    assert_eq!(laid.text.len(), n);
    // the outline: chapter one on page 1, chapter two on a later page that starts with its heading
    assert_eq!(laid.outline.len(), 2);
    assert_eq!((laid.outline[0].0.as_str(), laid.outline[0].2), ("First", 1));
    let p2 = laid.outline[1].2 as usize;
    assert!(p2 > 1 && laid.text[p2 - 1].starts_with("Second"), "{:?}", &laid.text[p2 - 1][..20.min(laid.text[p2 - 1].len())]);
    // a new chapter starts a new page: the page before it does not hold "Second"
    assert!(!laid.text[p2 - 2].contains("Second"));
    // links: the internal one to the page holding "The end.", the web one kept
    let end_page = laid.text.iter().position(|t| t.contains("The end.")).unwrap() as u32 + 1;
    assert!(laid.links.iter().any(|l| l.target == Target::Page(end_page)), "{:?}", laid.links);
    assert!(laid.links.iter().any(|l| l.target == Target::Web("http://example.com/".into())));
    for l in &laid.links {
        let (x, y, lw, lh) = l.rect;
        assert!(x >= 0 && y >= 0 && x + lw <= w && y + lh <= h && l.page >= 1 && l.page as usize <= n);
    }
    // the heading is kept with what follows it: no page ends with "Late heading"
    for t in &laid.text {
        assert!(!t.trim_end().ends_with("Late heading"));
    }
    // italics are sheared runs, the picture is placed, the Pashto run is shaped
    assert!(laid.pages.iter().flatten().any(|o| matches!(o, Op::Text { italic: true, .. })));
    assert!(laid.pages.iter().flatten().any(|o| matches!(o, Op::Image { .. })));
    assert!(laid.pages.iter().flatten().any(|o| matches!(o, Op::Arabic { .. })));
    // drawing: page 1 has ink, every op inside the page
    let px = epublayout::render_page(&laid, 1, &book.images).unwrap();
    assert_eq!(px.len(), (w * h) as usize);
    assert!(px.iter().filter(|&&v| v < 128).count() > 10_000);
    let img_page = laid.pages.iter().position(|p| p.iter().any(|o| matches!(o, Op::Image { .. }))).unwrap();
    let px = epublayout::render_page(&laid, img_page + 1, &book.images).unwrap();
    let (x, y, iw, ih) = laid.pages[img_page].iter().find_map(|o| if let Op::Image { x, y, w, h, .. } = o { Some((*x, *y, *w, *h)) } else { None }).unwrap();
    assert_eq!(px[((y + ih / 2) * w + x + iw / 2) as usize], 0, "the black square is drawn");
    assert!(epublayout::render_page(&laid, n + 1, &book.images).is_none());
}

#[test]
fn layout_images_decoders_refuse_junk() {
    assert_eq!(epublayout::image_size(&png_gray(3, 2, 9)), Some((3, 2)));
    assert_eq!(epublayout::decode_gray(&png_gray(3, 2, 9)).unwrap().2, vec![9; 6]);
    assert_eq!(epublayout::image_size(b"\x89PNG\r\n\x1a\n...."), None);
    assert!(epublayout::decode_gray(b"\xff\xd8\xff\xe0 junk").is_none());
}

// ---- epubwork ----

#[test]
fn work_records_match_the_pdf_protocol() {
    use grimoire::epubwork::{links_records, open_book, text_records};
    let z = long_book();
    let book = open_book(&z).unwrap();
    let laid = epublayout::layout(&book, 1860, 2480);
    let recs = links_records(&laid);
    assert!(recs.lines().any(|l| l.starts_with("L ")), "{recs}");
    assert!(recs.lines().any(|l| l.starts_with("W ") && l.ends_with(" http://example.com/")));
    assert!(recs.lines().any(|l| l == format!("O 1 {}", "First".bytes().map(|b| format!("{b:02x}")).collect::<String>())));
    for l in recs.lines() {
        let f: Vec<&str> = l.split(' ').collect();
        match f[0] {
            "L" => assert_eq!(f.len(), 8),
            "W" => assert_eq!(f.len(), 8),
            "O" => assert_eq!(f.len(), 3),
            _ => panic!("{l}"),
        }
    }
    let t = text_records(&laid);
    assert_eq!(t.lines().count(), laid.text.iter().filter(|x| !x.is_empty()).count());
    assert!(t.starts_with("X 1 "));
    // a DRM'd or broken book does not open
    assert!(open_book(b"junk").is_err());
}

// ---- the import, end to end (a real worker: a fresh exec of the headless runner, as in test_pdfimport.rs) ----

#[cfg(feature = "sim")]
mod e2e {
    use super::*;
    use grimoire::pdfimport::*;
    use grimoire::prelude::*;

    fn setup(name: &str) -> String {
        for h in ["GRIMOIRE_PDF_SLICE_PAGES", "GRIMOIRE_WORK_FAIL_STEP", "GRIMOIRE_SANDBOX", "GRIMOIRE_IMPORT_STABLE"] {
            std::env::remove_var(h);
        }
        let base = std::env::var("GRIMOIRE_TEST_TMP").map(std::path::PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
        let storage = base.join(format!("grimoire-epubimport-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&storage);
        let root = storage.join("grimoire");
        std::fs::create_dir_all(root.join("import")).unwrap();
        std::env::set_var("GRIMOIRE_STORAGE", &storage);
        std::env::set_var("GRIMOIRE_WORK_EXE", env!("CARGO_BIN_EXE_grimoire-headless"));
        assert_eq!(store_init(root.to_str().unwrap()), 0);
        store_set_device(300.0, 600, 800);
        ui_reset();
        root.to_str().unwrap().to_string()
    }

    fn import_all(src: &str) -> (String, Vec<SliceEnd>) {
        let mut id = String::new();
        store_make_id(&mut id);
        let mut ends = Vec::new();
        for _ in 0..400 {
            let e = run_slice(&id, src);
            let more = e == SliceEnd::More;
            ends.push(e);
            if !more {
                break;
            }
        }
        (id, ends)
    }

    fn notebooks() -> Vec<NotebookInfo> {
        let mut v = Vec::new();
        store_list(&mut v);
        v
    }

    #[test]
    fn an_epub_in_import_becomes_a_notebook_once() {
        let root = setup("book");
        let bytes = long_book();
        std::fs::write(format!("{root}/import/Tiny Book.EPUB"), &bytes).unwrap();
        // the scan takes it, whatever the case of its extension
        let found = list_pdfs();
        assert!(found.files.iter().any(|f| f.0 == "Tiny Book.EPUB"), "{:?}", found.files);
        let (id, ends) = import_all("grimoire/import/Tiny Book.EPUB");
        let &SliceEnd::Done { pages, blank: 0 } = ends.last().unwrap() else { panic!("{ends:?}") };
        assert!(pages >= 4, "{pages}");
        let nbs = notebooks();
        assert_eq!(nbs.len(), 1);
        assert_eq!(nbs[0].name.as_str(), "Tiny Book");
        assert_eq!(nbs[0].npages() as u32, pages);
        let dir = format!("{root}/notebooks/{id}");
        let nav = std::fs::read_to_string(format!("{dir}/nav.ini")).unwrap();
        assert!(nav.contains("First") && nav.contains("Second"), "{nav}");
        let doclinks = std::fs::read_to_string(format!("{dir}/doclinks.ini")).unwrap();
        assert!(!doclinks.trim().is_empty());
        let web = std::fs::read_to_string(format!("{dir}/weblinks.ini")).unwrap();
        assert!(web.contains("http://example.com/"), "{web}");
        let text = std::fs::read_to_string(format!("{dir}/epubtext.ini")).unwrap();
        assert!(text.starts_with("1=First") && text.contains("The end."), "{}", &text[..80.min(text.len())]);
        assert!(grimoire::epubtext::whole_text(&dir).unwrap().contains("[Page 1]\nFirst"));
        // a page's picture is drawn: some ink on page 1
        let bgs: Vec<_> = std::fs::read_dir(format!("{dir}/bg")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".png")).collect();
        assert!(bgs.len() as u32 >= pages);
        let done: Vec<String> = std::fs::read_dir(format!("{root}/import/done")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(done.len() == 1 && done[0].starts_with("Tiny Book-") && done[0].ends_with(".epub"), "{done:?}");
        // the same book again, under another name: deduped
        std::fs::write(format!("{root}/import/Again.epub"), &bytes).unwrap();
        let (_, ends) = import_all("grimoire/import/Again.epub");
        assert_eq!(ends.last().unwrap(), &SliceEnd::Already, "{ends:?}");
        assert_eq!(notebooks().len(), 1);
    }

    #[test]
    fn an_awkward_book_keeps_its_names_links_and_text() {
        let root = setup("awkward");
        std::fs::write(format!("{root}/import/Awkward.epub"), awkward_book()).unwrap();
        let (id, ends) = import_all("grimoire/import/Awkward.epub");
        assert!(matches!(ends.last().unwrap(), SliceEnd::Done { blank: 0, .. }), "{ends:?}");
        let dir = format!("{root}/notebooks/{id}");
        let nav = std::fs::read_to_string(format!("{dir}/nav.ini")).unwrap();
        assert!(nav.contains(grimoire::epubwork::name_cut(PASHTO_TITLE)), "{nav}");
        // (its one long link points at its own chapter's first page: the writer refuses links to their own page)
        let web = std::fs::read_to_string(format!("{dir}/weblinks.ini")).unwrap();
        assert!(web.contains("https://ok.example.com/") && !web.contains("aaaa"), "{web}");
        let text = std::fs::read_to_string(format!("{dir}/epubtext.ini")).unwrap();
        assert!(text.contains("word word"));
    }

    #[test]
    fn a_drm_epub_is_refused_with_its_own_reason_and_stays() {
        let root = setup("drm");
        let drm = r#"<encryption><EncryptedData><EncryptionMethod Algorithm="http://www.w3.org/2001/04/xmlenc#aes128-cbc"/></EncryptedData></encryption>"#;
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        let z0 = long_book();
        let mut r = Zip::open(&z0, CAPS).unwrap();
        for e in r.entries().to_vec() {
            files.push((e.name.clone(), r.read(&e.name).unwrap()));
        }
        files.push(("META-INF/encryption.xml".into(), drm.as_bytes().to_vec()));
        let v: Vec<(&str, &[u8], bool, Option<u32>)> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice(), n != "mimetype", None)).collect();
        std::fs::write(format!("{root}/import/Locked.epub"), zip_raw(&v)).unwrap();
        let (_, ends) = import_all("grimoire/import/Locked.epub");
        assert!(matches!(ends.last().unwrap(), SliceEnd::Failed(11, 0)), "{ends:?}"); // R_DRM
        assert!(notebooks().is_empty());
        assert!(std::path::Path::new(&format!("{root}/import/Locked.epub")).exists(), "the book stays where it was");
        // junk named .epub fails whole too
        std::fs::write(format!("{root}/import/Junk.epub"), b"PK\x03\x04 not really").unwrap();
        let (_, ends) = import_all("grimoire/import/Junk.epub");
        assert!(matches!(ends.last().unwrap(), SliceEnd::Failed(..)), "{ends:?}");
    }
}

// ---- review fixes (2026-12-09) ----

const PASHTO_TITLE: &str = "د پښتو ژبې او ادب د تاریخ لومړی ټوک: د لرغونو شاعرانو کلام او ژوند";

/// A book whose records once killed the worker: a long Pashto TOC title, web links the writer refuses, and one
/// link over many words.
fn awkward_book() -> Vec<u8> {
    let long_url = format!("https://example.com/{}", "a".repeat(300));
    let words = "word ".repeat(400);
    let ch1 = format!(
        r#"<html><body><h1>{PASHTO_TITLE}</h1><p><a href="{long_url}">long</a> <a href="https://exämple.com/x">idn</a> <a href="https://user@example.com/">userinfo</a> <a href="https://ok.example.com/">fine</a></p><p><a href="ch1.xhtml">{words}</a></p></body></html>"#
    );
    let nav = format!(r#"<html><body><nav epub:type="toc"><ol><li><a href="ch1.xhtml">{PASHTO_TITLE}</a></li></ol></nav></body></html>"#);
    let items = r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/>"#;
    let o = opf(items, r#"<itemref idref="c1"/>"#, "");
    zip(&[("mimetype", "application/epub+zip"), ("META-INF/container.xml", CONTAINER), ("OEBPS/content.opf", &o), ("OEBPS/nav.xhtml", &nav), ("OEBPS/ch1.xhtml", &ch1)])
}

#[test]
fn work_records_are_only_what_the_writer_takes() {
    use grimoire::epubwork::{links_records, name_cut, open_book, NAME_MAX};
    use grimoire::pdfwork::{parse_record, Collected};
    let book = open_book(&awkward_book()).unwrap();
    let laid = epublayout::layout(&book, 1860, 2480);
    assert!(PASHTO_TITLE.len() > NAME_MAX);
    let cut = name_cut(PASHTO_TITLE);
    assert!(cut.len() <= NAME_MAX && PASHTO_TITLE.starts_with(cut) && !cut.is_empty());
    let recs = links_records(&laid);
    // every record goes through the writer's own grammar
    let mut got = Collected::default();
    for l in recs.lines() {
        let r = parse_record(l.as_bytes()).unwrap_or_else(|_| panic!("{l}"));
        got.take(r, laid.pages.len() as u32).unwrap_or_else(|v| panic!("{l}: {v:?}"));
    }
    let webs: Vec<&str> = recs.lines().filter(|l| l.starts_with("W ")).collect();
    assert_eq!(webs.len(), 1, "{webs:?}");
    assert!(webs[0].ends_with(" https://ok.example.com/"));
    assert!(recs.lines().any(|l| l.starts_with("O 1 ")));
    // the 400 words of one <a> are one area a line, not one a word
    let lines_of_link = laid.links.iter().filter(|l| l.target == Target::Page(1)).count();
    assert!(lines_of_link > 1 && lines_of_link < 60, "{lines_of_link}");
    // never more than LINKS_MAX links, whatever the book has
    let mut many = epublayout::Laid { w: 100, h: 100, pages: vec![vec![]; 2], ..Default::default() };
    for i in 0..70_000 {
        many.links.push(epublayout::Link { page: 1, rect: (i % 50, 0, 1, 1), target: Target::Page(2) });
    }
    assert_eq!(links_records(&many).lines().count(), grimoire::pdfwork::LINKS_MAX);
}

#[test]
fn layout_text_lands_on_its_page_and_pages_stop_at_the_cap() {
    // one long paragraph over several pages: each page's text is the lines on it
    let para = format!("<p>{}</p>", "alpha beta gamma delta epsilon ".repeat(2000));
    let items = r#"<item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>"#;
    let o = opf(items, r#"<itemref idref="c1"/>"#, "");
    let z = zip(&[("mimetype", "application/epub+zip"), ("META-INF/container.xml", CONTAINER), ("OEBPS/content.opf", &o), ("OEBPS/c1.xhtml", &format!("<html><body>{para}</body></html>"))]);
    let book = parse_book(&mut Zip::open(&z, CAPS).unwrap()).unwrap();
    let laid = epublayout::layout(&book, 1860, 2480);
    assert!(laid.pages.len() >= 3);
    for (i, t) in laid.text.iter().enumerate() {
        assert!(!t.is_empty() && t.len() < 20_000, "page {}: {} bytes", i + 1, t.len());
    }
    // more chapters than a notebook holds pages: laid out to the cap and one more, no further
    let n = grimoire::pdfimport::PDF_MAX_PAGES as usize + 50;
    let mut items = String::new();
    let mut spine = String::new();
    let mut files: Vec<(String, String)> = Vec::new();
    for i in 0..n {
        items.push_str(&format!(r#"<item id="c{i}" href="c{i}.xhtml" media-type="application/xhtml+xml"/>"#));
        spine.push_str(&format!(r#"<itemref idref="c{i}"/>"#));
        files.push((format!("OEBPS/c{i}.xhtml"), format!("<html><body><p>{i}</p></body></html>")));
    }
    let o = opf(&items, &spine, "");
    let mut all: Vec<(&str, &str)> = vec![("mimetype", "application/epub+zip"), ("META-INF/container.xml", CONTAINER), ("OEBPS/content.opf", &o)];
    all.extend(files.iter().map(|(a, b)| (a.as_str(), b.as_str())));
    let book = parse_book(&mut Zip::open(&zip(&all), CAPS).unwrap()).unwrap();
    let laid = epublayout::layout(&book, 600, 800);
    assert_eq!(laid.pages.len(), epublayout::MAX_PAGES);
    assert_eq!(laid.text.len(), epublayout::MAX_PAGES);
}

#[test]
fn layout_a_huge_picture_is_a_box() {
    let big = png_gray(3000, 3000, 0); // 9 MP: over the decode cap
    assert_eq!(epublayout::image_size(&big), Some((3000, 3000)));
    assert!(epublayout::decode_gray(&big).is_none());
    let items = r#"<item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>"#;
    let o = opf(items, r#"<itemref idref="c1"/>"#, "");
    let z = zip_raw(&[
        ("mimetype", b"application/epub+zip", false, None),
        ("META-INF/container.xml", CONTAINER.as_bytes(), true, None),
        ("OEBPS/content.opf", o.as_bytes(), true, None),
        ("OEBPS/c1.xhtml", b"<html><body><img src='b.png'/></body></html>", true, None),
        ("OEBPS/b.png", &big, false, None),
    ]);
    let book = parse_book(&mut Zip::open(&z, CAPS).unwrap()).unwrap();
    let laid = epublayout::layout(&book, 600, 800);
    let (x, y, w, h) = laid.pages[0].iter().find_map(|o| if let Op::Image { x, y, w, h, .. } = o { Some((*x, *y, *w, *h)) } else { None }).unwrap();
    let px = epublayout::render_page(&laid, 1, &book.images).unwrap();
    assert!(px[(y * 600 + x + w / 2) as usize] < 200, "the box's top edge");
    assert_eq!(px[((y + h / 2) * 600 + x + w / 2) as usize], 255, "an empty box, not the black picture");
}

#[test]
fn parse_entities_css_at_rules_caps_and_counters() {
    // many `&` without `;`: linear, not quadratic
    let t0 = std::time::Instant::now();
    let amps = "&".repeat(400_000);
    assert_eq!(epubparse::unescape(&amps).len(), 400_000);
    assert!(t0.elapsed().as_secs() < 2);
    assert_eq!(epubparse::unescape("a &amp; b &#x41; &nosuch; &"), "a & b A &nosuch; &");
    // `;`-terminated at-rules before a block rule do not take it with them
    let mut css = epubparse::Css::default();
    css.add("@charset \"utf-8\";\n@import url(x.css);\n@namespace epub url(http://www.idpf.org/2007/ops);\np.b { font-weight: bold }\n@media print { p { display: none } }\n.i { font-style: italic }");
    assert_eq!(css.props("p", "b").bold, Some(true));
    assert_eq!(css.props("p", "").hidden, None);
    assert_eq!(css.props("span", "i").italic, Some(true));
    // specificity: tag.class over class over tag, in one pass
    let mut css = epubparse::Css::default();
    css.add("p.x { font-weight: normal } .x { font-weight: bold } p { font-weight: bold; font-style: italic }");
    let p = css.props("p", "x");
    assert_eq!((p.bold, p.italic), (Some(false), Some(true)));
    // the rule cap holds across sheets
    let mut css = epubparse::Css::default();
    let sheet: String = (0..15_000).map(|i| format!(".c{i} {{ font-weight: bold }}\n")).collect();
    css.add(&sheet);
    css.add(&sheet);
    assert_eq!(css.len(), epubparse::CSS_RULES_MAX);
    // an ordered list counting from u32::MAX does not overflow
    let toks = epubparse::tokenize("<ol start='4294967295'><li>a</li><li>b</li></ol>");
    let bl = epubparse::blocks_of("c.xhtml", &toks, &mut epubparse::Css::default());
    assert_eq!(bl[0].kind, Kind::Item("4294967295.".into()));
    assert_eq!(bl[1].kind, Kind::Item("4294967295.".into()));
}

// ---- the scan's completeness look ----

use grimoire::pdfimport::looks_complete;

#[test]
fn a_whole_epub_looks_complete_and_a_cut_one_does_not() {
    let mut head = b"PK\x03\x04".to_vec();
    head.extend_from_slice(&[0u8; 60]);
    let mut tail = vec![7u8; 100];
    tail.extend_from_slice(b"PK\x05\x06");
    tail.extend_from_slice(&[0u8; 18]);
    assert!(looks_complete(&head, &tail), "an end-of-central-directory record in the tail: complete");
    assert!(!looks_complete(&head, &[7u8; 100]), "a ZIP cut before its end record waits");
    assert!(!looks_complete(b"hello", &tail), "neither a PDF nor a ZIP");
}
