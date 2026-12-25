//! Session log binary format tests (src/session_log.rs): record encode/decode round-trip,
//! bad magic, truncation recovery, unknown record kinds, multiset page diffs, and stroke keys.

use grimoire::prelude::*;
use grimoire::session_log::{log_decode, page_diff, rec_encode, stroke_key, Rec, LOG_MAGIC};

fn make_stroke(tool: ToolKind, seed: u32, pts: &[(f32, f32)]) -> Box<Stroke> {
    let mut params = ToolParams::default();
    tool_params_default(tool, &mut params);
    let mut s = stroke_new(tool, &params, seed);
    for (i, &(x, y)) in pts.iter().enumerate() {
        let q = PenSample {
            x,
            y,
            pressure: 0.25 + 0.1 * (i as f32),
            tilt_x: -12.34 + (i as f32),
            tilt_y: 23.45 - (i as f32),
            t_ms: (i as u32) * 16,
        };
        stroke_append(&mut s, &q, 300.0);
    }
    s
}

#[test]
fn roundtrip_every_kind() {
    let stroke = make_stroke(TOOL_INK_PEN, 0x1234_5678, &[(100.5, 200.25), (150.0, 260.75), (210.5, 310.0)]);
    let key = stroke_key(&stroke);
    let mut expected_pts = stroke.pts.clone();
    for q in &mut expected_pts {
        sample_as_stored(q);
    }

    let recs = vec![
        Rec::Anchor { t: 0, boot_ms: 9_876_543_210, real_ms: 1_766_670_123_456 },
        Rec::View { t: 42, page: 7 },
        Rec::Add { t: 150, page: 7, key, stroke: stroke.clone() },
        Rec::Remove { t: 880, page: 7, key },
        Rec::Stop { t: 1200 },
    ];

    let mut buf = Vec::new();
    buf.extend_from_slice(LOG_MAGIC);
    for r in &recs {
        rec_encode(r, 1860, 2480, &mut buf);
    }

    let (got, clean) = log_decode(&buf);
    assert!(clean, "expected clean decode");
    assert_eq!(got.len(), 5);

    match &got[0] {
        Rec::Anchor { t, boot_ms, real_ms } => {
            assert_eq!((*t, *boot_ms, *real_ms), (0, 9_876_543_210, 1_766_670_123_456));
        }
        other => panic!("expected Anchor, got {other:?}"),
    }
    match &got[1] {
        Rec::View { t, page } => assert_eq!((*t, *page), (42, 7)),
        other => panic!("expected View, got {other:?}"),
    }
    match &got[2] {
        Rec::Add { t, page, key: got_key, stroke: got_stroke } => {
            assert_eq!((*t, *page, *got_key), (150, 7, key));
            assert_eq!(got_stroke.tool, stroke.tool);
            assert_eq!(got_stroke.seed, stroke.seed);
            assert_eq!(got_stroke.ext, stroke.ext);
            assert_eq!(got_stroke.params, stroke.params);
            assert_eq!(got_stroke.pts, expected_pts);
            assert_eq!(stroke_key(got_stroke), key);
        }
        other => panic!("expected Add, got {other:?}"),
    }
    match &got[3] {
        Rec::Remove { t, page, key: got_key } => assert_eq!((*t, *page, *got_key), (880, 7, key)),
        other => panic!("expected Remove, got {other:?}"),
    }
    match &got[4] {
        Rec::Stop { t } => assert_eq!(*t, 1200),
        other => panic!("expected Stop, got {other:?}"),
    }
}

#[test]
fn wrong_magic_is_empty() {
    for bad in [
        &b""[..],
        &b"GRSESS0"[..],
        &b"GRSESS02"[..],
        &b"NOTAMAGIC12345678"[..],
    ] {
        let (recs, clean) = log_decode(bad);
        assert!(recs.is_empty(), "expected empty for {bad:?}");
        assert!(!clean, "expected unclean for {bad:?}");
    }

    // Even if valid records follow a wrong magic header, decode rejects the buffer.
    let mut bad_with_rec = b"GRSESS99".to_vec();
    rec_encode(&Rec::Stop { t: 10 }, 1860, 2480, &mut bad_with_rec);
    let (recs, clean) = log_decode(&bad_with_rec);
    assert!(recs.is_empty());
    assert!(!clean);
}

#[test]
fn truncated_log_keeps_good_records() {
    let s = make_stroke(TOOL_PENCIL, 99, &[(10.0, 20.0), (50.0, 60.0)]);
    let key = stroke_key(&s);

    let mut buf = Vec::new();
    buf.extend_from_slice(LOG_MAGIC);
    rec_encode(&Rec::Anchor { t: 0, boot_ms: 1000, real_ms: 2000 }, 1860, 2480, &mut buf);
    rec_encode(&Rec::View { t: 15, page: 2 }, 1860, 2480, &mut buf);
    let after_two = buf.len();
    rec_encode(&Rec::Add { t: 30, page: 2, key, stroke: s }, 1860, 2480, &mut buf);
    let cut = after_two + (buf.len() - after_two) / 2;

    let (recs, clean) = log_decode(&buf[..cut]);
    assert!(!clean, "truncated log must report unclean end");
    assert_eq!(recs.len(), 2);
    assert!(matches!(recs[0], Rec::Anchor { t: 0, boot_ms: 1000, real_ms: 2000 }));
    assert!(matches!(recs[1], Rec::View { t: 15, page: 2 }));

    // Truncated inside the third record's 5-byte header also keeps the first two records.
    let (recs_hdr, clean_hdr) = log_decode(&buf[..after_two + 2]);
    assert!(!clean_hdr);
    assert_eq!(recs_hdr.len(), 2);
}

#[test]
fn unknown_kind_stops_decode() {
    let mut buf = Vec::new();
    buf.extend_from_slice(LOG_MAGIC);
    rec_encode(&Rec::Anchor { t: 0, boot_ms: 500, real_ms: 600 }, 1860, 2480, &mut buf);
    rec_encode(&Rec::View { t: 25, page: 1 }, 1860, 2480, &mut buf);

    // Append an unknown record kind (99) with a 4-byte payload, followed by a valid Stop.
    buf.push(99u8);
    buf.extend_from_slice(&4u32.to_le_bytes());
    buf.extend_from_slice(&0xDEAD_BEEFu32.to_le_bytes());
    rec_encode(&Rec::Stop { t: 100 }, 1860, 2480, &mut buf);

    let (recs, clean) = log_decode(&buf);
    assert!(!clean, "unknown kind must report unclean end");
    assert_eq!(recs.len(), 2);
    assert!(matches!(recs[0], Rec::Anchor { t: 0, boot_ms: 500, real_ms: 600 }));
    assert!(matches!(recs[1], Rec::View { t: 25, page: 1 }));
}

#[test]
fn diff_add_and_erase() {
    let sa = make_stroke(TOOL_PENCIL, 1, &[(10.0, 10.0), (20.0, 20.0)]);
    let sb = make_stroke(TOOL_BALLPOINT, 2, &[(30.0, 30.0), (40.0, 40.0)]);
    let sc = make_stroke(TOOL_MARKER, 3, &[(50.0, 50.0), (60.0, 60.0)]);
    let (ka, kb, kc) = (stroke_key(&sa), stroke_key(&sb), stroke_key(&sc));
    assert_ne!(ka, kb);
    assert_ne!(kb, kc);
    assert_ne!(ka, kc);

    let prev = vec![ka, kb];
    let mut page = page_new(1860, 2480, PAPER_BLANK);
    page_add(&mut page, sb);
    page_add(&mut page, sc);

    let (added, removed, new_keys) = page_diff(&prev, &page);
    assert_eq!(added, vec![1]);
    assert_eq!(removed, vec![ka]);
    assert_eq!(new_keys, vec![kb, kc]);
}

#[test]
fn diff_duplicate_keys_are_counted() {
    let sa = make_stroke(TOOL_PENCIL, 7, &[(15.0, 25.0), (35.0, 45.0)]);
    let ka = stroke_key(&sa);

    // prev [a], page [a, a] -> one added
    let mut page = page_new(1860, 2480, PAPER_BLANK);
    page_add(&mut page, sa.clone());
    page_add(&mut page, sa.clone());

    let (added, removed, new_keys) = page_diff(&[ka], &page);
    assert_eq!(added.len(), 1);
    assert_eq!(added, vec![1]);
    assert!(removed.is_empty());
    assert_eq!(new_keys, vec![ka, ka]);

    // Reverse: prev [a, a], page [a] -> one removed
    let mut page_one = page_new(1860, 2480, PAPER_BLANK);
    page_add(&mut page_one, sa);
    let (added2, removed2, new_keys2) = page_diff(&[ka, ka], &page_one);
    assert!(added2.is_empty());
    assert_eq!(removed2, vec![ka]);
    assert_eq!(new_keys2, vec![ka]);
}

#[test]
fn key_changes_when_stroke_moves() {
    let s1 = make_stroke(TOOL_FOUNTAIN, 42, &[(100.0, 200.0), (150.0, 250.0), (200.0, 300.0)]);
    let k1 = stroke_key(&s1);

    let mut s2 = s1.clone();
    for p in &mut s2.pts {
        p.x += 1.0;
        p.y += 1.0;
    }
    let k2 = stroke_key(&s2);
    assert_ne!(k1, k2);

    let mut s3 = s1.clone();
    for p in &mut s3.pts {
        p.x += 1.0;
    }
    assert_ne!(k1, stroke_key(&s3));

    let mut s4 = s1.clone();
    for p in &mut s4.pts {
        p.y += 1.0;
    }
    assert_ne!(k1, stroke_key(&s4));
}
