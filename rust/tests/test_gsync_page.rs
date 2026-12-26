use grimoire::gsync_page::{
    merge_page, page_base, raw_parse, raw_serialize, PageBase, PageMerge, RawChunk, RawPage,
    RawStroke,
};
use grimoire::sha256::sha256;

fn make_stroke(tool: u8, seed: u32, size_max_mm: f32, pts: &[(f32, f32)]) -> RawStroke {
    let mut b = Vec::with_capacity(64 + pts.len() * 18);
    b.push(tool);
    b.extend_from_slice(&[0u8; 3]); // ext
    b.extend_from_slice(&seed.to_le_bytes());
    let mut params = [0.0f32; 13];
    params[0] = size_max_mm.min(0.5); // size_min_mm
    params[1] = size_max_mm; // size_max_mm
    params[2] = 0.8; // opacity_min
    params[3] = 1.0; // opacity_max
    params[4] = 0.05; // pressure_floor
    params[5] = 1.0; // pressure_ceiling
    params[6] = 1.0; // pressure_gamma
    params[7] = 0.0; // tilt_min_deg
    params[8] = 60.0; // tilt_max_deg
    params[9] = 0.0; // tilt_size
    params[10] = 0.0; // tilt_opacity
    params[11] = 0.0; // grain
    params[12] = 0.2; // smoothing
    for p in params {
        b.extend_from_slice(&p.to_le_bytes());
    }
    b.extend_from_slice(&(pts.len() as u32).to_le_bytes());
    for (i, &(x, y)) in pts.iter().enumerate() {
        b.extend_from_slice(&x.to_le_bytes());
        b.extend_from_slice(&y.to_le_bytes());
        b.extend_from_slice(&32768u16.to_le_bytes()); // pressure
        b.extend_from_slice(&0i16.to_le_bytes()); // tilt_x
        b.extend_from_slice(&0i16.to_le_bytes()); // tilt_y
        b.extend_from_slice(&((i as u32) * 10).to_le_bytes()); // t_ms
    }
    RawStroke { bytes: b }
}

fn build_v1_page(
    paper16: u16,
    w: u32,
    h: u32,
    strokes: &[RawStroke],
    chunks: &[RawChunk],
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"QPG1");
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&paper16.to_le_bytes());
    out.extend_from_slice(&w.to_le_bytes());
    out.extend_from_slice(&h.to_le_bytes());
    out.extend_from_slice(&(strokes.len() as u32).to_le_bytes());
    for s in strokes {
        out.extend_from_slice(&s.bytes);
    }
    for c in chunks {
        out.extend_from_slice(&c.tag);
        out.extend_from_slice(&(c.data.len() as u32).to_le_bytes());
        out.extend_from_slice(&c.data);
    }
    out
}

fn build_v2_page(
    paper16: u16,
    paper32: u32,
    w: u32,
    h: u32,
    strokes: &[RawStroke],
    chunks: &[RawChunk],
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"QPG1");
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&paper16.to_le_bytes());
    out.extend_from_slice(&w.to_le_bytes());
    out.extend_from_slice(&h.to_le_bytes());
    out.extend_from_slice(&paper32.to_le_bytes());
    out.extend_from_slice(&(strokes.len() as u32).to_le_bytes());
    for s in strokes {
        out.extend_from_slice(&s.bytes);
    }
    for c in chunks {
        out.extend_from_slice(&c.tag);
        out.extend_from_slice(&(c.data.len() as u32).to_le_bytes());
        out.extend_from_slice(&c.data);
    }
    out
}

fn v2_page(strokes: &[RawStroke]) -> Vec<u8> {
    build_v2_page(4, 0x5000_0001, 1860, 2480, strokes, &[])
}

#[test]
fn roundtrip_is_byte_identical() {
    let s1 = make_stroke(0, 11, 1.0, &[(10.0, 20.0), (50.0, 80.0)]);
    let s2 = make_stroke(3, 22, 2.5, &[(100.0, 110.0), (140.0, 150.0)]);
    let safe = RawChunk {
        tag: *b"layr",
        data: vec![1, 0, 2, 3],
    };
    let crit = RawChunk {
        tag: *b"CRIT",
        data: b"important".to_vec(),
    };

    // v1 page without chunks
    let v1_bytes = build_v1_page(1, 1860, 2480, &[s1.clone()], &[]);
    let v1_parsed: RawPage = raw_parse(&v1_bytes).expect("parse v1");
    assert_eq!(v1_parsed.version, 1);
    assert_eq!(v1_parsed.paper16, 1);
    assert_eq!(v1_parsed.paper32, None);
    assert_eq!(v1_parsed.w, 1860);
    assert_eq!(v1_parsed.h, 2480);
    assert!(!v1_parsed.trailing_garbage);
    assert_eq!(v1_parsed.strokes.len(), 1);
    assert_eq!(raw_serialize(&v1_parsed), v1_bytes);

    // v2 page without chunks
    let v2_bytes = build_v2_page(3, 0x4100_0012, 1986, 2648, &[s1.clone(), s2.clone()], &[]);
    let v2_parsed = raw_parse(&v2_bytes).expect("parse v2");
    assert_eq!(v2_parsed.version, 2);
    assert_eq!(v2_parsed.paper16, 3);
    assert_eq!(v2_parsed.paper32, Some(0x4100_0012));
    assert_eq!(v2_parsed.w, 1986);
    assert_eq!(v2_parsed.h, 2648);
    assert!(!v2_parsed.trailing_garbage);
    assert_eq!(raw_serialize(&v2_parsed), v2_bytes);

    // v2 page with lowercase (safe) + uppercase (critical) chunks
    let chunked_bytes = build_v2_page(
        4,
        0x5000_0007,
        1860,
        2480,
        &[s1.clone(), s2.clone()],
        &[safe.clone(), crit.clone()],
    );
    let chunked_parsed = raw_parse(&chunked_bytes).expect("parse chunked");
    assert!(!chunked_parsed.trailing_garbage);
    assert_eq!(chunked_parsed.chunks.len(), 2);
    assert!(!chunked_parsed.chunks[0].critical());
    assert!(chunked_parsed.chunks[1].critical());
    assert_eq!(raw_serialize(&chunked_parsed), chunked_bytes);

    // Check RawStroke helpers
    assert_eq!(s1.tool(), 0);
    assert_eq!(s2.tool(), 3);
    let expected_hash = {
        let d = sha256(&s1.bytes);
        u64::from_le_bytes([d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]])
    };
    assert_eq!(s1.hash(), expected_hash);
    assert_eq!(s1.bbox(), Some((10.0, 20.0, 50.0, 80.0)));
    let expected_reach = 2.5f32 * (300.0 / 25.4) + 8.0;
    assert!((s2.reach_px() - expected_reach).abs() < 1e-4);
}

#[test]
fn both_sides_append_merges() {
    let a = make_stroke(0, 1, 1.0, &[(10.0, 10.0), (20.0, 20.0)]);
    let b = make_stroke(0, 2, 1.0, &[(30.0, 30.0), (40.0, 40.0)]);
    let l1 = make_stroke(0, 3, 1.0, &[(50.0, 50.0), (60.0, 60.0)]);
    let r1 = make_stroke(0, 4, 1.0, &[(70.0, 70.0), (80.0, 80.0)]);
    let r2 = make_stroke(0, 5, 1.0, &[(90.0, 90.0), (100.0, 100.0)]);

    let base_bytes = v2_page(&[a.clone(), b.clone()]);
    let base: PageBase = page_base(&base_bytes).expect("base");
    let local = v2_page(&[a.clone(), b.clone(), l1.clone()]);
    let remote = v2_page(&[a.clone(), b.clone(), r1.clone(), r2.clone()]);

    match merge_page(&base, &local, &remote) {
        PageMerge::Merged(out) => {
            let p = raw_parse(&out).expect("merged parse");
            assert_eq!(p.strokes, vec![a, b, r1, r2, l1]);
        }
        PageMerge::Conflict => panic!("expected Merged"),
    }
}

#[test]
fn local_removed_stroke_is_removed() {
    let a = make_stroke(0, 1, 1.0, &[(10.0, 10.0)]);
    let b = make_stroke(0, 2, 1.0, &[(20.0, 20.0)]);
    let c = make_stroke(0, 3, 1.0, &[(30.0, 30.0)]);
    let r1 = make_stroke(0, 4, 1.0, &[(40.0, 40.0)]);

    let base = page_base(&v2_page(&[a.clone(), b.clone(), c.clone()])).expect("base");
    let local = v2_page(&[a.clone(), c.clone()]);
    let remote = v2_page(&[a.clone(), b, c.clone(), r1.clone()]);

    match merge_page(&base, &local, &remote) {
        PageMerge::Merged(out) => {
            let p = raw_parse(&out).expect("merged parse");
            assert_eq!(p.strokes, vec![a, c, r1]);
        }
        PageMerge::Conflict => panic!("expected Merged"),
    }
}

#[test]
fn identical_strokes_count_as_multiset() {
    let a = make_stroke(0, 1, 1.0, &[(10.0, 10.0), (20.0, 20.0)]);

    let base = page_base(&v2_page(&[a.clone()])).expect("base");
    let local = v2_page(&[a.clone(), a.clone()]);
    let remote = v2_page(&[a.clone()]);

    match merge_page(&base, &local, &remote) {
        PageMerge::Merged(out) => {
            let p = raw_parse(&out).expect("merged parse");
            assert_eq!(p.strokes, vec![a.clone(), a]);
        }
        PageMerge::Conflict => panic!("expected Merged"),
    }
}

#[test]
fn erase_overlapping_other_sides_new_ink_conflicts() {
    let a = make_stroke(0, 1, 1.0, &[(10.0, 10.0)]);
    let erase = make_stroke(3, 2, 2.0, &[(100.0, 100.0), (140.0, 140.0)]);
    let ink = make_stroke(0, 3, 1.0, &[(120.0, 120.0)]);

    let base = page_base(&v2_page(&[a.clone()])).expect("base");

    // Local adds erase, remote adds overlapping ink
    let local = v2_page(&[a.clone(), erase.clone()]);
    let remote = v2_page(&[a.clone(), ink.clone()]);
    assert_eq!(merge_page(&base, &local, &remote), PageMerge::Conflict);

    // Symmetric: remote adds erase, local adds overlapping ink
    assert_eq!(merge_page(&base, &remote, &local), PageMerge::Conflict);

    // Near-miss within reach_px padding also conflicts:
    // erase reach_px with size_max_mm=4.0 is ~55.2px; ink at (160, 160) is 20px away.
    let wide_erase = make_stroke(3, 4, 4.0, &[(100.0, 100.0), (140.0, 140.0)]);
    let near_ink = make_stroke(0, 5, 1.0, &[(160.0, 160.0)]);
    let local_near = v2_page(&[a.clone(), wide_erase]);
    let remote_near = v2_page(&[a, near_ink]);
    assert_eq!(
        merge_page(&base, &local_near, &remote_near),
        PageMerge::Conflict
    );
}

#[test]
fn erase_far_away_merges() {
    let a = make_stroke(0, 1, 1.0, &[(10.0, 10.0)]);
    let erase = make_stroke(3, 2, 2.0, &[(100.0, 100.0), (140.0, 140.0)]);
    let far_ink = make_stroke(0, 3, 1.0, &[(900.0, 900.0)]);

    let base = page_base(&v2_page(&[a.clone()])).expect("base");
    let local = v2_page(&[a.clone(), erase.clone()]);
    let remote = v2_page(&[a.clone(), far_ink.clone()]);

    match merge_page(&base, &local, &remote) {
        PageMerge::Merged(out) => {
            let p = raw_parse(&out).expect("merged parse");
            assert_eq!(p.strokes, vec![a, far_ink, erase]);
        }
        PageMerge::Conflict => panic!("expected Merged"),
    }
}

#[test]
fn moved_strokes_overlapping_other_erase_conflict() {
    let a = make_stroke(0, 1, 1.0, &[(10.0, 10.0)]);
    let b = make_stroke(0, 2, 1.0, &[(200.0, 200.0), (240.0, 240.0)]);
    // Local moves B -> B' to (500..540, 500..540)
    let b_moved = make_stroke(0, 2, 1.0, &[(500.0, 500.0), (540.0, 540.0)]);
    // Remote adds erase overlapping B'
    let remote_erase = make_stroke(3, 9, 2.0, &[(510.0, 510.0), (530.0, 530.0)]);

    let base = page_base(&v2_page(&[a.clone(), b.clone()])).expect("base");
    let local = v2_page(&[a.clone(), b_moved]);
    let remote = v2_page(&[a, b, remote_erase]);

    assert_eq!(merge_page(&base, &local, &remote), PageMerge::Conflict);
}

#[test]
fn paper_changed_one_side_taken() {
    let a = make_stroke(0, 1, 1.0, &[(10.0, 10.0)]);
    let l1 = make_stroke(0, 2, 1.0, &[(50.0, 50.0)]);
    let r1 = make_stroke(0, 3, 1.0, &[(90.0, 90.0)]);

    // Base is v1 blank (paper 4); local changes to v2 custom music, remote only appends ink
    let base = page_base(&build_v1_page(4, 1860, 2480, &[a.clone()], &[])).expect("base");
    let local = build_v2_page(3, 0x4100_0001, 1860, 2480, &[a.clone(), l1.clone()], &[]);
    let remote = build_v1_page(4, 1860, 2480, &[a.clone(), r1.clone()], &[]);

    match merge_page(&base, &local, &remote) {
        PageMerge::Merged(out) => {
            let p = raw_parse(&out).expect("merged parse");
            assert_eq!(p.version, 2);
            assert_eq!(p.paper16, 3);
            assert_eq!(p.paper32, Some(0x4100_0001));
            assert_eq!(p.strokes, vec![a.clone(), r1.clone(), l1.clone()]);
        }
        PageMerge::Conflict => panic!("expected Merged"),
    }

    // Symmetric: remote changes paper to v1 lined (1), local keeps base paper
    let local2 = build_v1_page(4, 1860, 2480, &[a.clone(), l1.clone()], &[]);
    let remote2 = build_v1_page(1, 1860, 2480, &[a.clone(), r1.clone()], &[]);
    match merge_page(&base, &local2, &remote2) {
        PageMerge::Merged(out) => {
            let p = raw_parse(&out).expect("merged parse");
            assert_eq!(p.version, 1);
            assert_eq!(p.paper16, 1);
            assert_eq!(p.paper32, None);
            assert_eq!(p.strokes, vec![a, r1, l1]);
        }
        PageMerge::Conflict => panic!("expected Merged"),
    }
}

#[test]
fn paper_changed_both_sides_conflicts() {
    let a = make_stroke(0, 1, 1.0, &[(10.0, 10.0)]);
    let base = page_base(&build_v1_page(4, 1860, 2480, &[a.clone()], &[])).expect("base");
    let local = build_v1_page(1, 1860, 2480, &[a.clone()], &[]);
    let remote = build_v1_page(10, 1860, 2480, &[a], &[]);

    assert_eq!(merge_page(&base, &local, &remote), PageMerge::Conflict);
}

#[test]
fn size_changed_both_conflicts() {
    let a = make_stroke(0, 1, 1.0, &[(10.0, 10.0)]);
    let base = page_base(&build_v1_page(4, 1860, 2480, &[a.clone()], &[])).expect("base");
    let local = build_v1_page(4, 1986, 2648, &[a.clone()], &[]);
    let remote = build_v1_page(4, 2480, 1860, &[a], &[]);

    assert_eq!(merge_page(&base, &local, &remote), PageMerge::Conflict);
}

#[test]
fn critical_chunks_differ_conflicts() {
    let a = make_stroke(0, 1, 1.0, &[(10.0, 10.0)]);
    let base = page_base(&build_v2_page(4, 0x5000_0001, 1860, 2480, &[a.clone()], &[]))
        .expect("base");

    let crit_l = RawChunk {
        tag: *b"EXTA",
        data: vec![1, 2, 3],
    };
    let crit_r = RawChunk {
        tag: *b"EXTA",
        data: vec![4, 5, 6],
    };
    let local = build_v2_page(4, 0x5000_0001, 1860, 2480, &[a.clone()], &[crit_l]);
    let remote = build_v2_page(4, 0x5000_0001, 1860, 2480, &[a], &[crit_r]);

    assert_eq!(merge_page(&base, &local, &remote), PageMerge::Conflict);
}

#[test]
fn critical_chunks_changed_one_side_taken() {
    let a = make_stroke(0, 1, 1.0, &[(10.0, 10.0)]);
    let base = page_base(&build_v2_page(4, 0x5000_0001, 1860, 2480, &[a.clone()], &[]))
        .expect("base");

    let crit_l = RawChunk {
        tag: *b"EXTA",
        data: vec![1, 2, 3],
    };
    let local = build_v2_page(4, 0x5000_0001, 1860, 2480, &[a.clone()], &[crit_l.clone()]);
    let remote = build_v2_page(4, 0x5000_0001, 1860, 2480, &[a], &[]);

    match merge_page(&base, &local, &remote) {
        PageMerge::Merged(out) => {
            let p = raw_parse(&out).expect("merged parse");
            assert_eq!(p.chunks, vec![crit_l]);
        }
        PageMerge::Conflict => panic!("expected Merged"),
    }
}

#[test]
fn safe_chunks_union_in_order() {
    let a = make_stroke(0, 1, 1.0, &[(10.0, 10.0)]);
    let shared = RawChunk {
        tag: *b"layr",
        data: vec![1, 1],
    };
    let r_only = RawChunk {
        tag: *b"note",
        data: b"remote".to_vec(),
    };
    let l_only_1 = RawChunk {
        tag: *b"meta",
        data: b"local1".to_vec(),
    };
    let l_only_2 = RawChunk {
        tag: *b"tag2",
        data: b"local2".to_vec(),
    };

    let base = page_base(&build_v2_page(
        4,
        0x5000_0001,
        1860,
        2480,
        &[a.clone()],
        &[shared.clone()],
    ))
    .expect("base");
    let local = build_v2_page(
        4,
        0x5000_0001,
        1860,
        2480,
        &[a.clone()],
        &[l_only_1.clone(), shared.clone(), l_only_2.clone()],
    );
    let remote = build_v2_page(
        4,
        0x5000_0001,
        1860,
        2480,
        &[a],
        &[shared.clone(), r_only.clone()],
    );

    match merge_page(&base, &local, &remote) {
        PageMerge::Merged(out) => {
            let p = raw_parse(&out).expect("merged parse");
            assert_eq!(p.chunks, vec![shared, r_only, l_only_1, l_only_2]);
        }
        PageMerge::Conflict => panic!("expected Merged"),
    }
}

#[test]
fn unreadable_either_side_conflicts() {
    let a = make_stroke(0, 1, 1.0, &[(10.0, 10.0)]);
    let good = v2_page(&[a]);
    let base = page_base(&good).expect("base");

    // Bad magic
    let mut bad_magic = good.clone();
    bad_magic[0] = b'X';
    assert!(raw_parse(&bad_magic).is_none());
    assert!(page_base(&bad_magic).is_none());
    assert_eq!(merge_page(&base, &bad_magic, &good), PageMerge::Conflict);
    assert_eq!(merge_page(&base, &good, &bad_magic), PageMerge::Conflict);

    // Trailing garbage (cut-off chunk header)
    let mut trailing_short = good.clone();
    trailing_short.extend_from_slice(&[0x01, 0x02, 0x03]);
    let p_short = raw_parse(&trailing_short).expect("parses with trailing_garbage");
    assert!(p_short.trailing_garbage);
    assert!(page_base(&trailing_short).is_none());
    assert_eq!(
        merge_page(&base, &trailing_short, &good),
        PageMerge::Conflict
    );
    assert_eq!(
        merge_page(&base, &good, &trailing_short),
        PageMerge::Conflict
    );

    // Trailing garbage (invalid tag byte)
    let mut trailing_tag = good.clone();
    trailing_tag.extend_from_slice(b"1bad");
    trailing_tag.extend_from_slice(&0u32.to_le_bytes());
    let p_tag = raw_parse(&trailing_tag).expect("parses with trailing_garbage");
    assert!(p_tag.trailing_garbage);
    assert_eq!(merge_page(&base, &trailing_tag, &good), PageMerge::Conflict);

    // Trailing garbage (chunk length past EOF)
    let mut trailing_len = good.clone();
    trailing_len.extend_from_slice(b"layr");
    trailing_len.extend_from_slice(&100u32.to_le_bytes());
    trailing_len.extend_from_slice(&[0u8; 4]);
    let p_len = raw_parse(&trailing_len).expect("parses with trailing_garbage");
    assert!(p_len.trailing_garbage);
    assert_eq!(merge_page(&base, &good, &trailing_len), PageMerge::Conflict);

    // Unsupported newer version (v3)
    let mut v3 = good.clone();
    v3[4..6].copy_from_slice(&3u16.to_le_bytes());
    assert!(raw_parse(&v3).is_none());
    assert_eq!(merge_page(&base, &v3, &good), PageMerge::Conflict);
}

#[test]
fn identical_pages_converge_without_duplication() {
    let a = make_stroke(0, 1, 1.0, &[(10.0, 10.0)]);
    let erase = make_stroke(3, 2, 2.0, &[(100.0, 100.0)]);
    let ink = make_stroke(0, 3, 1.0, &[(100.0, 100.0)]);

    let base = page_base(&v2_page(&[a.clone()])).expect("base");
    let both = v2_page(&[a, erase, ink]);
    assert_eq!(merge_page(&base, &both, &both), PageMerge::Merged(both));
}

#[test]
fn stroke_reach_px_and_bbox_clamping() {
    // Clamped low (0.0 -> 0.10) and high (99.0 -> 12.0) and NaN (-> 0.10)
    let s_low = make_stroke(0, 1, 0.0, &[]);
    assert_eq!(s_low.bbox(), None);
    let expected_low = 0.10f32 * (300.0 / 25.4) + 8.0;
    assert!((s_low.reach_px() - expected_low).abs() < 1e-4);

    let s_high = make_stroke(0, 2, 99.0, &[(-20000.0, 50000.0), (f32::NAN, 100.0)]);
    let expected_high = 12.0f32 * (300.0 / 25.4) + 8.0;
    assert!((s_high.reach_px() - expected_high).abs() < 1e-4);
    assert_eq!(s_high.bbox(), Some((-10000.0, 100.0, 0.0, 30000.0)));

    // make_stroke sets size_min_mm = size_max_mm.min(0.5) = 0.5 for NaN; with brush_max_radius
    // included in reach_px(), size_min_mm = 0.5mm produces radius 0.5 * 300/25.4 * 0.5 + 8.
    let s_nan = make_stroke(0, 3, f32::NAN, &[(1.0, 2.0)]);
    let expected_min_half = 0.5f32 * (300.0 / 25.4) * 0.5 + 8.0;
    assert!((s_nan.reach_px() - expected_min_half).abs() < 1e-4);

    // When both size_min_mm and size_max_mm are NaN, both clamp to 0.10mm.
    let s_both_nan = make_stroke_ex(0, [0, 0, 0], 4, f32::NAN, 0.0, 0.0, &[(1.0, 2.0)]);
    assert!((s_both_nan.reach_px() - expected_low).abs() < 1e-4);
}

fn make_stroke_ex(
    tool: u8,
    ext: [u8; 3],
    seed: u32,
    size_max_mm: f32,
    tilt_size: f32,
    grain: f32,
    pts: &[(f32, f32)],
) -> RawStroke {
    let mut b = Vec::with_capacity(64 + pts.len() * 18);
    b.push(tool);
    b.extend_from_slice(&ext);
    b.extend_from_slice(&seed.to_le_bytes());
    let mut params = [0.0f32; 13];
    params[0] = if size_max_mm.is_finite() {
        size_max_mm.min(0.5)
    } else {
        size_max_mm
    };
    params[1] = size_max_mm;
    params[2] = 0.8;
    params[3] = 1.0;
    params[4] = 0.05;
    params[5] = 1.0;
    params[6] = 1.0;
    params[7] = 0.0;
    params[8] = 60.0;
    params[9] = tilt_size;
    params[10] = 0.0;
    params[11] = grain;
    params[12] = 0.2;
    for v in params {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&(pts.len() as u32).to_le_bytes());
    for (i, &(x, y)) in pts.iter().enumerate() {
        b.extend_from_slice(&x.to_le_bytes());
        b.extend_from_slice(&y.to_le_bytes());
        b.extend_from_slice(&32768u16.to_le_bytes());
        b.extend_from_slice(&0i16.to_le_bytes());
        b.extend_from_slice(&0i16.to_le_bytes());
        b.extend_from_slice(&((i as u32) * 10).to_le_bytes());
    }
    RawStroke { bytes: b }
}

#[test]
fn tilted_wide_erase_near_other_ink_conflicts() {
    let a = make_stroke(0, 1, 1.0, &[(10.0, 10.0)]);
    // White-ink pencil-texture erase: tool 3, texture = 0 (pencil) -> seed top byte = 1.
    // size_max_mm = 2.0, tilt_size = 4.0 -> real brush max radius ~59.1px (+8 = 67.1px),
    // while old formula was 2.0 * 300/25.4 + 8 = 31.6px.
    let erase = make_stroke_ex(
        3,
        [0, 0, 0],
        (1u32 << 24) | 7,
        2.0,
        4.0,
        0.0,
        &[(100.0, 100.0), (140.0, 100.0)],
    );
    // Ink 50px away from erase points (reach ~13.9px): old sum 45.5 < 50, real sum 81.0 >= 50.
    let ink = make_stroke(0, 8, 0.5, &[(120.0, 150.0)]);

    let base = page_base(&v2_page(&[a.clone()])).expect("base");
    let local = v2_page(&[a.clone(), erase]);
    let remote = v2_page(&[a.clone(), ink]);
    assert_eq!(merge_page(&base, &local, &remote), PageMerge::Conflict);
    assert_eq!(merge_page(&base, &remote, &local), PageMerge::Conflict);

    // Cell white-ink erase uses texture tool=ballpoint (seed top byte 3) and tip=1 from ext[2].
    // size_max_mm = 1.875 (3 cells, pitch ~22.15px): brush_max_radius = 1.5*pitch = 33.22px (+8 = 41.22px),
    // while old formula is 30.15px. Ink (size 0.1mm, reach 9.18px) at 45px away conflicts only with real bound.
    let cell_erase = make_stroke_ex(
        3,
        [0, 0, 1],
        (3u32 << 24) | 9,
        1.875,
        0.0,
        0.0,
        &[(200.0, 200.0)],
    );
    let near_cell_ink = make_stroke(0, 10, 0.1, &[(245.0, 200.0)]);
    let local_cell = v2_page(&[a.clone(), cell_erase]);
    let remote_cell = v2_page(&[a, near_cell_ink]);
    assert_eq!(
        merge_page(&base, &local_cell, &remote_cell),
        PageMerge::Conflict
    );
}

#[test]
fn local_mid_insert_with_erase_conflicts() {
    let s = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (200.0, 100.0)]);
    let e = make_stroke(3, 2, 2.0, &[(150.0, 80.0), (150.0, 120.0)]);
    let s1 = make_stroke(0, 3, 1.0, &[(100.0, 100.0), (130.0, 100.0)]);
    let s2 = make_stroke(0, 4, 1.0, &[(170.0, 100.0), (200.0, 100.0)]);
    let r_far = make_stroke(0, 5, 1.0, &[(900.0, 900.0)]);

    let base = page_base(&v2_page(&[s.clone(), e.clone()])).expect("base");
    let local = v2_page(&[s1, e.clone(), s2]);
    let remote = v2_page(&[s, e, r_far]);

    assert_eq!(merge_page(&base, &local, &remote), PageMerge::Conflict);
}

#[test]
fn remote_unchanged_takes_local_verbatim() {
    let s = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (200.0, 100.0)]);
    let e = make_stroke(3, 2, 2.0, &[(150.0, 80.0), (150.0, 120.0)]);
    let s1 = make_stroke(0, 3, 1.0, &[(100.0, 100.0), (130.0, 100.0)]);
    let s2 = make_stroke(0, 4, 1.0, &[(170.0, 100.0), (200.0, 100.0)]);

    let base_bytes = v2_page(&[s, e.clone()]);
    let base = page_base(&base_bytes).expect("base");
    let local = v2_page(&[s1, e, s2]);

    assert_eq!(
        merge_page(&base, &local, &base_bytes),
        PageMerge::Merged(local)
    );
}

#[test]
fn one_sided_safe_chunk_change_kept() {
    let a = make_stroke(0, 1, 1.0, &[(10.0, 10.0)]);
    let r1 = make_stroke(0, 2, 1.0, &[(50.0, 50.0)]);
    let l1 = make_stroke(0, 3, 1.0, &[(90.0, 90.0)]);
    let layr_old = RawChunk {
        tag: *b"layr",
        data: vec![1, 0, 1],
    };
    let layr_new = RawChunk {
        tag: *b"layr",
        data: vec![1, 0, 2],
    };

    let base = page_base(&build_v2_page(
        4,
        0x5000_0001,
        1860,
        2480,
        &[a.clone()],
        &[layr_old.clone()],
    ))
    .expect("base");

    let base_empty = page_base(&build_v2_page(
        4,
        0x5000_0001,
        1860,
        2480,
        &[a.clone()],
        &[],
    ))
    .expect("base_empty");
    assert_ne!(base.safe, base_empty.safe);

    // Local changes layr, remote only adds strokes -> merged has local's chunk only, once.
    let local = build_v2_page(
        4,
        0x5000_0001,
        1860,
        2480,
        &[a.clone()],
        &[layr_new.clone()],
    );
    let remote = build_v2_page(
        4,
        0x5000_0001,
        1860,
        2480,
        &[a.clone(), r1.clone()],
        &[layr_old.clone()],
    );
    match merge_page(&base, &local, &remote) {
        PageMerge::Merged(out) => {
            let p = raw_parse(&out).expect("merged parse");
            assert_eq!(p.strokes, vec![a.clone(), r1.clone()]);
            assert_eq!(p.chunks, vec![layr_new.clone()]);
        }
        PageMerge::Conflict => panic!("expected Merged"),
    }

    // Symmetric: remote changes layr, local only adds strokes -> remote's chunk only, once.
    let local2 = build_v2_page(
        4,
        0x5000_0001,
        1860,
        2480,
        &[a.clone(), l1.clone()],
        &[layr_old],
    );
    let remote2 = build_v2_page(
        4,
        0x5000_0001,
        1860,
        2480,
        &[a.clone()],
        &[layr_new.clone()],
    );
    match merge_page(&base, &local2, &remote2) {
        PageMerge::Merged(out) => {
            let p = raw_parse(&out).expect("merged parse");
            assert_eq!(p.strokes, vec![a, l1]);
            assert_eq!(p.chunks, vec![layr_new]);
        }
        PageMerge::Conflict => panic!("expected Merged"),
    }
}

#[test]
fn same_addition_on_both_sides_not_duplicated() {
    let a = make_stroke(0, 1, 1.0, &[(10.0, 10.0)]);
    let shared = make_stroke(0, 2, 1.0, &[(30.0, 30.0)]);
    let r0 = make_stroke(0, 3, 1.0, &[(50.0, 50.0)]);
    let r1 = make_stroke(0, 4, 1.0, &[(70.0, 70.0)]);
    let l1 = make_stroke(0, 5, 1.0, &[(90.0, 90.0)]);

    let base = page_base(&v2_page(&[a.clone()])).expect("base");
    let local = v2_page(&[a.clone(), shared.clone(), l1.clone()]);
    let remote = v2_page(&[a.clone(), r0.clone(), shared.clone(), r1.clone()]);

    match merge_page(&base, &local, &remote) {
        PageMerge::Merged(out) => {
            let p = raw_parse(&out).expect("merged parse");
            assert_eq!(p.strokes, vec![a.clone(), r0, shared.clone(), r1.clone(), l1.clone()]);
        }
        PageMerge::Conflict => panic!("expected Merged"),
    }

    // Multiset intersection: local adds shared twice, remote adds shared once -> kept twice total.
    let local_dup = v2_page(&[a.clone(), shared.clone(), shared.clone(), l1.clone()]);
    let remote_one = v2_page(&[a.clone(), shared.clone(), r1.clone()]);
    match merge_page(&base, &local_dup, &remote_one) {
        PageMerge::Merged(out) => {
            let p = raw_parse(&out).expect("merged parse");
            assert_eq!(p.strokes, vec![a, shared.clone(), r1, shared, l1]);
        }
        PageMerge::Conflict => panic!("expected Merged"),
    }
}

#[test]
fn size_change_with_other_side_strokes_conflicts() {
    let a = make_stroke(0, 1, 1.0, &[(10.0, 10.0)]);
    let r1 = make_stroke(0, 2, 1.0, &[(50.0, 50.0)]);
    let l1 = make_stroke(0, 3, 1.0, &[(90.0, 90.0)]);

    let base = page_base(&build_v1_page(4, 1860, 2480, &[a.clone()], &[])).expect("base");

    // Local changes width & height, remote adds stroke -> Conflict.
    let local_resized = build_v1_page(4, 1986, 2648, &[a.clone()], &[]);
    let remote_stroked = build_v1_page(4, 1860, 2480, &[a.clone(), r1.clone()], &[]);
    assert_eq!(
        merge_page(&base, &local_resized, &remote_stroked),
        PageMerge::Conflict
    );

    // Symmetric: remote changes height, local adds stroke -> Conflict.
    let local_stroked = build_v1_page(4, 1860, 2480, &[a.clone(), l1], &[]);
    let remote_resized = build_v1_page(4, 1860, 2648, &[a], &[]);
    assert_eq!(
        merge_page(&base, &local_stroked, &remote_resized),
        PageMerge::Conflict
    );
}

#[test]
fn critical_chunk_present_both_changed_conflicts() {
    let a = make_stroke(0, 1, 1.0, &[(10.0, 10.0)]);
    let l1 = make_stroke(0, 2, 1.0, &[(50.0, 50.0)]);
    let r1 = make_stroke(0, 3, 1.0, &[(90.0, 90.0)]);
    let crit = RawChunk {
        tag: *b"EXTA",
        data: vec![1, 2, 3],
    };

    // Unchanged critical chunk present on both pages + both sides changed strokes -> Conflict.
    let base_with_crit = page_base(&build_v2_page(
        4,
        0x5000_0001,
        1860,
        2480,
        &[a.clone()],
        &[crit.clone()],
    ))
    .expect("base");
    let local_with_crit = build_v2_page(
        4,
        0x5000_0001,
        1860,
        2480,
        &[a.clone(), l1.clone()],
        &[crit.clone()],
    );
    let remote_with_crit = build_v2_page(
        4,
        0x5000_0001,
        1860,
        2480,
        &[a.clone(), r1.clone()],
        &[crit.clone()],
    );
    assert_eq!(
        merge_page(&base_with_crit, &local_with_crit, &remote_with_crit),
        PageMerge::Conflict
    );

    // Critical chunk added on only one side + both sides changed strokes -> Conflict.
    let base_no_crit =
        page_base(&build_v2_page(4, 0x5000_0001, 1860, 2480, &[a.clone()], &[])).expect("base");
    let remote_no_crit =
        build_v2_page(4, 0x5000_0001, 1860, 2480, &[a.clone(), r1], &[]);
    assert_eq!(
        merge_page(&base_no_crit, &local_with_crit, &remote_no_crit),
        PageMerge::Conflict
    );
    let local_no_crit = build_v2_page(4, 0x5000_0001, 1860, 2480, &[a, l1], &[]);
    assert_eq!(
        merge_page(&base_no_crit, &local_no_crit, &remote_with_crit),
        PageMerge::Conflict
    );
}
