//! Snip storage tests (src/snip.rs): PNG tEXt metadata round-trip, listing, naming,
//! storage limit, atomic write failure, pin file persistence, rename and trash.

use grimoire::prelude::*;
use std::os::unix::fs::PermissionsExt;

fn with_root(tag: &str) -> std::path::PathBuf {
    let base = std::env::var("GRIMOIRE_TEST_TMP").map(std::path::PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
    let r = base.join(format!("grimoire-snip-{tag}-{}", std::process::id()));
    let snips = r.join(SNIPS_DIR);
    if snips.exists() {
        let _ = std::fs::set_permissions(&snips, std::fs::Permissions::from_mode(0o755));
    }
    let _ = std::fs::remove_dir_all(&r);
    assert_eq!(store_init(r.to_str().unwrap()), 0);
    r
}

fn gray_canvas(w: i32, h: i32, val: u8) -> Canvas {
    let mut c = Canvas::default();
    assert_eq!(canvas_init(&mut c, w, h), 0);
    canvas_fill(&mut c, Rect { x: 0, y: 0, w, h }, val);
    c
}

fn sample_meta() -> SnipMeta {
    SnipMeta {
        v: 1,
        created: "2026-12-14T03:00:00".into(),
        nb: "20261214-010101-abcd".into(),
        page: 7,
        nbname: "Moby Dick".into(),
        pageno: 41,
        rect: Rect { x: 10, y: 20, w: 300, h: 200 },
        zoom: 1.5,
    }
}

#[test]
fn meta_round_trips_through_the_png() {
    let c = gray_canvas(40, 30, 128);
    let raw = snip_encode(&c).expect("encode 40x30 canvas");
    let meta = sample_meta();
    let png = snip_png_with_meta(&raw, &meta).expect("splice tEXt chunk");

    assert_eq!(snip_png_meta(&png), Some(meta.clone()));

    // The PNG still decodes cleanly through bgimage_decode to 40x30.
    let mut pic = BgPicture::default();
    let mut why: &'static str = "";
    assert_eq!(bgimage_decode(&png, &mut pic, &mut why), 0, "decode failed: {why}");
    assert_eq!((pic.w, pic.h, pic.ch), (40, 30, 1));
    assert!(pic.px.iter().all(|&p| p == 128));

    // Percent-encoding of nbname (% , newline, non-ASCII UTF-8) and unknown keys ignored.
    let mut tricky = meta;
    tricky.nbname = "100% Café\nVol. 2 — 日本語".into();
    let text = snip_meta_text(&tricky);
    assert!(text.is_ascii(), "tEXt payload must be pure ASCII/Latin-1: {text:?}");
    let with_extra = format!("{text}future_key=hello\n");
    assert_eq!(snip_meta_parse(&with_extra), Some(tricky.clone()));
    let png2 = snip_png_with_meta(&raw, &tricky).expect("splice tricky meta");
    assert_eq!(snip_png_meta(&png2), Some(tricky));
}

#[test]
fn a_png_without_the_chunk_or_a_later_version_still_lists() {
    let root = with_root("plain_and_later");
    let dir = root.join(SNIPS_DIR);
    std::fs::create_dir_all(&dir).unwrap();

    let c = gray_canvas(40, 30, 128);
    let plain = snip_encode(&c).expect("encode");
    std::fs::write(dir.join("Plain.png"), &plain).unwrap();

    let mut later_meta = sample_meta();
    later_meta.v = 2;
    let later = snip_png_with_meta(&plain, &later_meta).expect("splice v=2");
    std::fs::write(dir.join("Later.png"), &later).unwrap();

    let list = snips_list();
    assert_eq!(list.len(), 2);

    let (c_plain, m_plain) = snip_read("Plain.png").expect("read Plain.png");
    assert_eq!((c_plain.w, c_plain.h), (40, 30));
    assert_eq!(m_plain, None);

    let (c_later, m_later) = snip_read("Later.png").expect("read Later.png");
    assert_eq!((c_later.w, c_later.h), (40, 30));
    assert_eq!(m_later, None);
}

#[test]
fn names_count_from_one_and_skip_taken() {
    assert_eq!(snip_free_name(&[]), Some("Snip 1".into()));
    assert_eq!(snip_free_name(&["snip 1".into()]), Some("Snip 2".into()));
    assert_eq!(snip_free_name(&["SNIP 1.PNG".into(), "Snip 2".into()]), Some("Snip 3".into()));
    assert_eq!(snip_name_shown("Snip 1.png"), "Snip 1");
    assert_eq!(snip_name_shown("Chapter\u{200b} 1.PNG"), "Chapter 1");
}

#[test]
fn write_refuses_at_the_limit() {
    let root = with_root("limit");
    let dir = root.join(SNIPS_DIR);
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..SNIPS_MAX {
        std::fs::write(dir.join(format!("S{i}.png")), b"").unwrap();
    }
    let c = gray_canvas(16, 16, 200);
    assert_eq!(snip_write(&c, &sample_meta()), Err(SnipErr::Full));
}

#[test]
fn a_failed_write_leaves_no_file() {
    // SAFETY: geteuid is a simple read-only POSIX query.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let root = with_root("failed_write");
    let dir = root.join(SNIPS_DIR);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();

    struct Restore(std::path::PathBuf);
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
        }
    }
    let _guard = Restore(dir.clone());

    let c = gray_canvas(16, 16, 100);
    assert_eq!(snip_write(&c, &sample_meta()), Err(SnipErr::Write));
    assert!(snips_list().is_empty());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    assert_eq!(snip_err_text(SnipErr::Write), "Couldn't save the snip.");
}

#[test]
fn pin_forgets_a_missing_file() {
    let root = with_root("pin");
    let missing = SnipPin { file: "Gone.png".into(), bottom: true };
    assert_eq!(snip_pin_save(Some(&missing)), 0);
    assert!(root.join(SNIP_PIN_FILE).exists());
    assert_eq!(snip_pin_load(), None);
    assert!(!root.join(SNIP_PIN_FILE).exists());

    // Pinning an existing snip round-trips and clears on None.
    let c = gray_canvas(16, 16, 180);
    let file = snip_write(&c, &sample_meta()).expect("write snip");
    let pin = SnipPin { file, bottom: true };
    assert_eq!(snip_pin_save(Some(&pin)), 0);
    assert_eq!(snip_pin_load(), Some(pin));
    assert_eq!(snip_pin_save(None), 0);
    assert!(!root.join(SNIP_PIN_FILE).exists());
    assert_eq!(snip_pin_load(), None);
}

#[test]
fn rename_and_trash_go_through_the_storage_layer() {
    let _root = with_root("rename_trash");
    let c = gray_canvas(24, 24, 96);
    let written = snip_write(&c, &sample_meta()).expect("write Snip 1.png");
    assert_eq!(written, "Snip 1.png");

    assert_eq!(snip_rename("Snip 1.png", "Chapter one"), Ok(Some("Chapter one.png".into())));
    assert_eq!(snip_rename("Chapter one.png", "Chapter one"), Ok(None));
    assert_eq!(snip_rename("Chapter one.png", ""), Ok(None));

    // Second snip cannot take the same name (case-insensitively).
    let second = snip_write(&c, &sample_meta()).expect("write second snip");
    let err = snip_rename(&second, "CHAPTER ONE").unwrap_err();
    assert!(err.keep_typing);
    assert_eq!(err.text, "That name is taken.");
    assert!(snip_trash(&second).is_ok());

    assert!(snip_trash("Chapter one.png").is_ok());
    assert!(snips_list().is_empty());
}

#[test]
fn read_refuses_too_large_file() {
    let root = with_root("too_large");
    let dir = root.join(SNIPS_DIR);
    std::fs::create_dir_all(&dir).unwrap();
    let big = std::fs::File::create(dir.join("Huge.png")).unwrap();
    big.set_len((SNIP_READ_MAX + 1) as u64).unwrap();
    drop(big);
    assert!(matches!(snip_read("Huge.png"), Err(SnipErr::TooLarge)));
}

// ---- the owner's order (snip drawer) ----

fn entry(name: &str, t: i64) -> SnipEntry {
    SnipEntry { file: format!("{name}.png"), name: name.into(), mtime: (t, 0) }
}

fn files(v: &[SnipEntry]) -> Vec<String> {
    v.iter().map(|e| e.file.clone()).collect()
}

#[test]
fn order_apply_puts_unlisted_first_then_the_owners_order() {
    let by_time = vec![entry("A", 4), entry("B", 3), entry("C", 2), entry("D", 1)];
    let order = vec!["C.png".to_string(), "A.png".to_string(), "gone.png".to_string()];
    let got = snip_order_apply(by_time, &order);
    assert_eq!(files(&got), ["B.png", "D.png", "C.png", "A.png"]);
}

#[test]
fn order_moved_takes_the_tapped_place() {
    let v: Vec<String> = ["a", "b", "c", "d"].iter().map(|s| s.to_string()).collect();
    assert_eq!(snip_order_moved(&v, 3, 0), ["d", "a", "b", "c"]);
    assert_eq!(snip_order_moved(&v, 0, 2), ["b", "c", "a", "d"]);
    assert_eq!(snip_order_moved(&v, 1, 4), ["a", "c", "d", "b"]);
    assert_eq!(snip_order_moved(&v, 2, 2), v);
}

#[test]
fn snips_list_follows_the_saved_order() {
    let _root = with_root("order-list");
    let c = gray_canvas(40, 30, 128);
    let first = snip_write(&c, &sample_meta()).expect("write 1");
    let second = snip_write(&c, &sample_meta()).expect("write 2");
    let third = snip_write(&c, &sample_meta()).expect("write 3");
    assert_eq!(snip_order_save(&[first.clone(), third.clone()]), 0);
    assert_eq!(files(&snips_list()), [second.clone(), first.clone(), third.clone()]);
    let fourth = snip_write(&c, &sample_meta()).expect("write 4");
    assert_eq!(snips_list()[0].file, fourth);
}

#[test]
fn rename_keeps_the_place_in_the_order() {
    let _root = with_root("order-rename");
    let c = gray_canvas(40, 30, 128);
    let x = snip_write(&c, &sample_meta()).expect("write x");
    let y = snip_write(&c, &sample_meta()).expect("write y");
    assert_eq!(snip_order_save(&[x.clone(), y.clone()]), 0);
    assert_eq!(snip_rename(&x, "Zed"), Ok(Some("Zed.png".into())));
    assert_eq!(snip_order_load(), ["Zed.png".to_string(), y.clone()]);
    assert_eq!(files(&snips_list()), ["Zed.png".to_string(), y]);
}

#[test]
fn png_size_reads_the_header() {
    let _root = with_root("png-size");
    let c = gray_canvas(300, 120, 200);
    let f = snip_write(&c, &sample_meta()).expect("write");
    assert_eq!(snip_png_size(&f), Some((300, 120)));
    assert_eq!(snip_png_size("nothing here.png"), None);
}
