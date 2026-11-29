//! Phase 4 integration tests: two-way Zotero ink sync (coordinates, simplification, create/update/delete,
//! remote highlights + ink overlays, conflicts, offline) against a stateful mock `zk-sync`, plus layout
//! invariants of the `<- Essay | Cite p. N | Sync` PDF bar and optional screenshots when
//! `GRIMOIRE_PHASE4_SHOT_DIR` is set.

mod testlib;

use grimoire::editor::{editor_replay_point, editor_zotero_bar_refresh, editor_zotero_control};
use grimoire::prelude::*;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use testlib::*;

const W: i32 = 1860;
const H: i32 = 2480;
const DPI: f32 = 300.0;

static CUTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn overflow_hook(text: &str, need: i32, have: i32) {
    CUTS.lock().unwrap().push(format!("{text:?} needs {need} has {have}"));
}

fn scratch_root() -> PathBuf {
    let base = std::env::var("GRIMOIRE_TEST_TMP")
        .unwrap_or_else(|_| std::env::temp_dir().to_string_lossy().into_owned());
    let root = PathBuf::from(base).join(format!("zotero-ink-sync-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

// ---------------------------------------------------------------------------------------------
// Mock zk-sync: a tiny stateful stand-in for the Zotero SQLite (python3), state in $ZK_HOME/mock
// ---------------------------------------------------------------------------------------------

const MOCK_ZK_SYNC: &str = r#"#!/usr/bin/env python3
import os, sys, json, shutil

H = os.path.join(os.environ["ZK_HOME"], "mock")
os.makedirs(H, exist_ok=True)
ALPHA = "23456789ABCDEFGHIJKLMNPQRSTUVWXYZ"
STATE = os.path.join(H, "state.json")

with open(os.path.join(H, "calls.log"), "a") as f:
    f.write(" ".join(sys.argv[1:]) + "\n")

def load():
    try:
        with open(STATE) as f:
            return json.load(f)
    except Exception:
        return {"ink": [], "highlights": [], "seq": 0, "pushes": 0, "upserts": 0}

def save(st):
    with open(STATE, "w") as f:
        json.dump(st, f)

def fail(msg, code=1):
    sys.stderr.write(msg + "\n")
    sys.exit(code)

def rnd(v):
    r = round(float(v) * 100) / 100.0
    return 0.0 if r == 0 else r

def canon(pi, width, paths, color, comment, tags):
    return [int(pi), rnd(width), [[rnd(v) for v in p] for p in paths], color, comment, list(tags)]

def rec_canon(r):
    return canon(r["pageIndex"], r["width"], r["paths"], r["color"], r["comment"], r["tags"])

def sort_index(pi):
    return "%05d|000000|%05d" % (pi, 0)

def mint(st):
    k = "GRMA222" + ALPHA[st["seq"] % len(ALPHA)]
    st["seq"] += 1
    return k

args = sys.argv[1:]
offline = os.path.exists(os.path.join(H, "offline"))
if not args:
    fail("usage", 2)
cmd = args[0]

def pub_hl(h):
    o = dict(h)
    o.pop("deleted", None)
    o.pop("dirty", None)
    return o

if cmd == "capabilities":
    if os.path.exists(os.path.join(H, "oldzk")):
        fail("unknown command", 2)
    sys.stdout.write(json.dumps({"schema_version": 1, "features": ["ink-pull.deleted-since", "ink-upsert.highlight"]}))
elif cmd == "ink-pull":
    local_only = "--local-only" in args
    if offline and not local_only:
        fail("network error: connection refused apiKey=SECRET123 (https://api.zotero.org/users/1/items?key=SECRET123)")
    since = "--deleted-since" in args
    if since and not local_only:
        import time
        t0 = time.time()
        while os.path.exists(os.path.join(H, "hold")) and time.time() - t0 < 20:
            time.sleep(0.05)
    st = load()
    ink = []
    for r in st["ink"]:
        if r.get("deleted"):
            continue
        o = dict(r)
        o.pop("deleted", None)
        o["conflict"] = bool(r.get("conflict", False))
        o["conflictOf"] = r.get("conflictOf", "")
        o["localOnly"] = bool(r.get("localOnly", False))
        ink.append(o)
    out = {"schema_version": 1, "attachment_key": args[1], "synced": not local_only, "ink": ink,
           "highlights": [pub_hl(h) for h in st["highlights"] if not h.get("deleted")],
           "other_counts": {"note": 0, "image": 0, "text": 0}}
    if since and not local_only:
        out["deleted_checked"] = True
        out["deleted_keys"] = st.get("deleted_keys", [])
    else:
        out["deleted_checked"] = False
        out["deleted_keys"] = []
    sys.stdout.write(json.dumps(out))
elif cmd == "ink-upsert":
    st = load()
    with open(args[2]) as f:
        payload = json.load(f)
    st["upserts"] += 1
    n = st["upserts"]
    os.makedirs(os.path.join(H, "upserts"), exist_ok=True)
    os.makedirs(os.path.join(H, "results"), exist_ok=True)
    shutil.copy(args[2], os.path.join(H, "upserts", "%d.json" % n))
    by_key = {r["key"]: r for r in st["ink"]}
    res = []
    counts = {"created": 0, "updated": 0, "deleted": 0, "unchanged": 0}
    matched = set()

    def delete(r):
        if r["version"] == 0:
            st["ink"] = [x for x in st["ink"] if x["key"] != r["key"]]
        else:
            r["deleted"] = True
            r["dirty"] = True

    hby = {h["key"]: h for h in st["highlights"]}
    for i, a in enumerate(payload.get("annotations", [])):
        key = a.get("key", "")
        paths = a.get("paths", [])
        if a.get("type") == "highlight":
            rects = [[rnd(v) for v in r] for r in a.get("rects", [])]
            if key and key in hby:
                h = hby[key]
                if rects == []:
                    if h.get("deleted"):
                        act = "unchanged"
                    else:
                        if h["version"] == 0:
                            st["highlights"] = [x for x in st["highlights"] if x["key"] != key]
                        else:
                            h["deleted"] = True; h["dirty"] = True
                        act = "deleted"
                elif h["rects"] == rects and h["color"] == a["color"] and h["pageIndex"] == a["pageIndex"]:
                    act = "unchanged"
                else:
                    h.update({"rects": rects, "color": a["color"], "pageIndex": a["pageIndex"], "dirty": True})
                    act = "updated"
                res.append({"index": i, "key": key, "action": act, "version": h["version"], "dirty": h.get("dirty", False)})
                counts[act] += 1
                continue
            if rects == []:
                res.append({"index": i, "key": key, "action": "unchanged", "version": 0, "dirty": False})
                counts["unchanged"] += 1
                continue
            hit = None
            for h in st["highlights"]:
                if not h.get("deleted") and h["key"] not in matched and h["rects"] == rects and h["color"] == a["color"] and h["pageIndex"] == a["pageIndex"]:
                    hit = h; break
            if hit is None:
                k = key or mint(st)
                hit = {"key": k, "version": 0, "type": "highlight", "pageIndex": a["pageIndex"],
                       "pageLabel": str(a["pageIndex"] + 1), "sortIndex": a.get("sortIndex") or sort_index(a["pageIndex"]),
                       "color": a["color"], "text": a.get("text", ""), "comment": a.get("comment", ""),
                       "tags": a.get("tags", []), "rects": rects, "dirty": True}
                st["highlights"].append(hit); hby[k] = hit
                act = "created"
            else:
                act = "unchanged"
            matched.add(hit["key"])
            res.append({"index": i, "key": hit["key"], "action": act, "version": hit["version"], "dirty": hit.get("dirty", False)})
            counts[act] += 1
            continue
        if key:
            r = by_key.get(key)
            if r is not None:
                if paths == []:
                    if r.get("deleted"):
                        act = "unchanged"
                    else:
                        delete(r); act = "deleted"
                else:
                    if r.get("deleted"):
                        fail("annotation is deleted")
                    new = canon(a["pageIndex"], a["width"], paths, a["color"], a.get("comment", ""), a.get("tags", []))
                    if new == rec_canon(r):
                        act = "unchanged"
                    else:
                        r.update({"pageIndex": a["pageIndex"], "width": rnd(a["width"]),
                                  "paths": [[rnd(v) for v in p] for p in paths], "color": a["color"],
                                  "comment": a.get("comment", ""), "tags": a.get("tags", []), "dirty": True})
                        act = "updated"
                res.append({"index": i, "key": key, "action": act, "version": r["version"], "dirty": r["dirty"]})
                counts[act] += 1
            else:
                if paths == []:
                    res.append({"index": i, "key": key, "action": "unchanged", "version": 0, "dirty": False})
                    counts["unchanged"] += 1
                else:
                    r = {"key": key, "version": 0, "pageIndex": a["pageIndex"], "width": rnd(a["width"]),
                         "paths": [[rnd(v) for v in p] for p in paths], "color": a["color"],
                         "comment": a.get("comment", ""), "tags": a.get("tags", []),
                         "sortIndex": a.get("sortIndex") or sort_index(a["pageIndex"]),
                         "pageLabel": a.get("pageLabel") or str(a["pageIndex"] + 1), "dirty": True}
                    st["ink"].append(r); by_key[key] = r
                    res.append({"index": i, "key": key, "action": "created", "version": 0, "dirty": True})
                    counts["created"] += 1
        else:
            if paths == []:
                res.append({"index": i, "key": "", "action": "unchanged", "version": 0, "dirty": False})
                counts["unchanged"] += 1
                continue
            new = canon(a["pageIndex"], a["width"], paths, a["color"], a.get("comment", ""), a.get("tags", []))
            hit = None
            for r in st["ink"]:
                if not r.get("deleted") and r["key"] not in matched and rec_canon(r) == new:
                    hit = r; break
            if hit is not None:
                matched.add(hit["key"])
                res.append({"index": i, "key": hit["key"], "action": "unchanged", "version": hit["version"], "dirty": hit["dirty"]})
                counts["unchanged"] += 1
            else:
                k = mint(st)
                r = {"key": k, "version": 0, "pageIndex": a["pageIndex"], "width": rnd(a["width"]),
                     "paths": [[rnd(v) for v in p] for p in paths], "color": a["color"],
                     "comment": a.get("comment", ""), "tags": a.get("tags", []),
                     "sortIndex": a.get("sortIndex") or sort_index(a["pageIndex"]),
                     "pageLabel": a.get("pageLabel") or str(a["pageIndex"] + 1), "dirty": True}
                st["ink"].append(r); by_key[k] = r
                matched.add(k)
                res.append({"index": i, "key": k, "action": "created", "version": 0, "dirty": True})
                counts["created"] += 1
    for k in payload.get("delete_keys", []):
        r = by_key.get(k)
        h = hby.get(k)
        if r is None and h is not None and not h.get("deleted"):
            if h["version"] == 0:
                st["highlights"] = [x for x in st["highlights"] if x["key"] != k]
            else:
                h["deleted"] = True; h["dirty"] = True
            res.append({"key": k, "action": "deleted", "version": h["version"], "dirty": True})
            counts["deleted"] += 1
            continue
        if r is None or r.get("deleted"):
            res.append({"key": k, "action": "unchanged", "version": 0, "dirty": False})
            counts["unchanged"] += 1
        else:
            delete(r)
            res.append({"key": k, "action": "deleted", "version": r["version"], "dirty": True})
            counts["deleted"] += 1
    save(st)
    out = {"schema_version": 1, "attachment_key": args[1], "created": counts["created"], "updated": counts["updated"],
           "deleted": counts["deleted"], "unchanged": counts["unchanged"], "results": res}
    with open(os.path.join(H, "results", "%d.json" % n), "w") as f:
        json.dump(out, f)
    sys.stdout.write(json.dumps(out))
elif cmd == "push":
    if offline:
        fail("push failed: cannot reach server apiKey=SECRET123")
    st = load()
    st["pushes"] += 1
    mx = max([r["version"] for r in st["ink"]] + [h["version"] for h in st["highlights"]] + [0])
    v = mx + 1
    keep = []
    for r in st["ink"]:
        if r.get("deleted"):
            continue
        if r.get("dirty"):
            r["version"] = v
            r["dirty"] = False
        keep.append(r)
    st["ink"] = keep
    keeph = []
    for h in st["highlights"]:
        if h.get("deleted"):
            continue
        if h.get("dirty"):
            h["version"] = v
            h["dirty"] = False
        keeph.append(h)
    st["highlights"] = keeph
    save(st)
    sys.stdout.write("pushed\n")
elif cmd == "_edit":
    # a remote edit (by Zotero) of ink KEY: different paths, library version bump, nothing dirty
    st = load()
    mx = max([r["version"] for r in st["ink"]] + [0])
    for r in st["ink"]:
        if r["key"] == args[1]:
            r["paths"] = [[rnd(v) + 10.0 for v in p] for p in r["paths"]]
            r["version"] = mx + 1
            r["dirty"] = False
    save(st)
elif cmd == "_delete":
    # a confirmed remote permanent delete of KEY: row gone, key listed by /deleted
    st = load()
    st["ink"] = [r for r in st["ink"] if r["key"] != args[1]]
    st["highlights"] = [h for h in st["highlights"] if h["key"] != args[1]]
    st.setdefault("deleted_keys", []).append(args[1])
    save(st)
elif cmd == "_vanish":
    # KEY disappears without /deleted knowing (unconfirmed)
    st = load()
    st["ink"] = [r for r in st["ink"] if r["key"] != args[1]]
    st["highlights"] = [h for h in st["highlights"] if h["key"] != args[1]]
    save(st)
elif cmd == "_conflict":
    # a dirty Grimoire key deleted remotely: zk-sync's removeKey leaves a local-only conflict copy
    st = load()
    for r in list(st["ink"]):
        if r["key"] == args[1]:
            st["ink"].remove(r)
            c = dict(r)
            c.update({"key": "CNFC222" + ALPHA[st["seq"] % len(ALPHA)], "version": 0, "dirty": False,
                      "conflict": True, "conflictOf": args[1], "localOnly": True})
            st["seq"] += 1
            st["ink"].append(c)
    save(st)
elif cmd == "_erase_paths":
    # Zotero's eraser removed whole paths KEY i,j,... of an ink annotation (version bump, nothing dirty)
    st = load()
    mx = max([r["version"] for r in st["ink"]] + [0])
    gone = set(int(x) for x in args[2].split(","))
    for r in st["ink"]:
        if r["key"] == args[1]:
            r["paths"] = [p for i, p in enumerate(r["paths"]) if i not in gone]
            r["version"] = mx + 1
            r["dirty"] = False
    save(st)
elif cmd == "_trim":
    # Zotero's eraser cut path i of KEY down to its first two points
    st = load()
    mx = max([r["version"] for r in st["ink"]] + [0])
    for r in st["ink"]:
        if r["key"] == args[1]:
            i = int(args[2])
            r["paths"][i] = r["paths"][i][:4]
            r["version"] = mx + 1
            r["dirty"] = False
    save(st)
elif cmd == "_shift":
    # KEY moved by DX user-space points
    st = load()
    mx = max([r["version"] for r in st["ink"]] + [0])
    for r in st["ink"]:
        if r["key"] == args[1]:
            dx = float(args[2])
            r["paths"] = [[v + dx if i % 2 == 0 else v for i, v in enumerate(p)] for p in r["paths"]]
            r["version"] = mx + 1
            r["dirty"] = False
    save(st)
else:
    fail("unknown command", 2)
"#;

fn write_mock_zk_sync(bin_path: &Path) {
    if let Some(parent) = bin_path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(bin_path, MOCK_ZK_SYNC.as_bytes()).unwrap();
    let mut perms = std::fs::metadata(bin_path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(bin_path, perms).unwrap();
}

struct Mock {
    bin: PathBuf,
    home: PathBuf,
}

impl Mock {
    fn dir(&self) -> PathBuf {
        self.home.join("mock")
    }
    /// Empty the mock Zotero and seed its state JSON.
    fn reset(&self, seed: &str) {
        let _ = std::fs::remove_dir_all(self.dir());
        std::fs::create_dir_all(self.dir()).unwrap();
        std::fs::write(self.dir().join("state.json"), seed).unwrap();
    }
    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir().join("calls.log"))
            .unwrap_or_default()
            .lines()
            .map(|l| l.to_string())
            .collect()
    }
    fn count(&self, prefix: &str) -> usize {
        self.calls().iter().filter(|l| l.starts_with(prefix)).count()
    }
    fn upsert_files(&self) -> Vec<String> {
        let mut out = Vec::new();
        for n in 1..200 {
            match std::fs::read_to_string(self.dir().join("upserts").join(format!("{n}.json"))) {
                Ok(s) => out.push(s),
                Err(_) => break,
            }
        }
        out
    }
    fn result(&self, n: usize) -> String {
        std::fs::read_to_string(self.dir().join("results").join(format!("{n}.json"))).unwrap_or_default()
    }
    fn set_offline(&self, on: bool) {
        let f = self.dir().join("offline");
        if on {
            std::fs::write(&f, b"1").unwrap();
        } else {
            let _ = std::fs::remove_file(&f);
        }
    }
    fn flag(&self, name: &str, on: bool) {
        let f = self.dir().join(name);
        if on {
            std::fs::write(&f, b"1").unwrap();
        } else {
            let _ = std::fs::remove_file(&f);
        }
    }
    fn remote_edit(&self, key: &str) {
        self.cmd("_edit", key);
    }
    fn cmd3(&self, name: &str, key: &str, arg: &str) {
        let st = std::process::Command::new(&self.bin)
            .args([name, key, arg])
            .env("ZK_HOME", &self.home)
            .status()
            .unwrap();
        assert!(st.success());
    }
    fn cmd(&self, name: &str, key: &str) {
        let st = std::process::Command::new(&self.bin)
            .args([name, key])
            .env("ZK_HOME", &self.home)
            .status()
            .unwrap();
        assert!(st.success());
    }
}

const SEED_EMPTY: &str = r#"{"ink":[],"highlights":[],"seq":0,"pushes":0,"upserts":0}"#;

const SEED_REMOTE: &str = r##"{"ink":[{"key":"RMTA2222","version":7,"pageIndex":0,"paths":[[100,300,200,320,400,300]],"width":2.0,"color":"#222222","comment":"","tags":[],"sortIndex":"00000|000000|00300","pageLabel":"1","dirty":false,"deleted":false}],"highlights":[{"key":"HLTA2222","version":5,"type":"highlight","pageIndex":0,"pageLabel":"1","sortIndex":"00000|000120|00210","color":"#ffd400","text":"Normal science","comment":"","tags":[],"rects":[[72,500,300,514]]},{"key":"HLTA2223","version":5,"type":"underline","pageIndex":0,"pageLabel":"1","sortIndex":"00000|000220|00250","color":"#2ea8e5","text":"paradigm","comment":"","tags":[],"rects":[[72,450,300,464]]}],"seq":0,"pushes":0,"upserts":0}"##;

// ---------------------------------------------------------------------------------------------
// harness helpers
// ---------------------------------------------------------------------------------------------

fn make_notebook(name: &str, paper: PaperKind, pages: u32) -> NotebookInfo {
    let mut nb = NotebookInfo::default();
    assert_eq!(store_create(name, "", paper, &mut nb), 0);
    nb.page_ids = (1..=pages).collect();
    nb.next_page_id = pages + 1;
    assert_eq!(store_save_info(&mut nb), 0);
    nb
}

fn make_pdf_page_geo(page_index: u32, page_label: &str) -> ZkPdfPageGeometry {
    ZkPdfPageGeometry {
        page_index,
        width_pt: 612.0,
        height_pt: 792.0,
        rotation: 0,
        page_label: page_label.to_string(),
        crop_box: [0.0, 0.0, 612.0, 792.0],
        user_to_page: [1.0, 0.0, 0.0, -1.0, 0.0, 792.0],
    }
}

/// A Zotero-bound PDF notebook: `pages` document-image pages (distinct papers) + zotero_source.json.
fn make_pdf_nb(name: &str, att_key: &str, pages: u32, base_id: u32) -> NotebookInfo {
    let nb = make_notebook(name, PAPER_BLANK, pages);
    for i in 0..pages {
        let pg = page_new(W, H, paper_image(PAPER_ROLE_DOCUMENT, base_id + i));
        assert_eq!(store_save_page(&nb, i as i32, &pg), 0);
    }
    let src = ZoteroNotebookSource {
        schema_version: 1,
        item_key: format!("ITM{att_key}"),
        attachment_key: att_key.to_string(),
        citation_key: "Test 2026".to_string(),
        title: name.to_string(),
        authors: "A. Tester".to_string(),
        year: "2026".to_string(),
        pdf_local_path: format!("/mnt/us/zotero-bridge/storage/{att_key}/t.pdf"),
        page_count: pages,
        pages: (0..pages).map(|i| make_pdf_page_geo(i, &(i + 1).to_string())).collect(),
    };
    assert!(zotero_source_save(nb.id.as_str(), &src).is_ok());
    nb
}

fn probe(a: &mut App, key: &str) -> String {
    let mut out = String::new();
    assert_eq!(app_probe(a, key, &mut out, 512), 0, "probe {key}");
    out
}

fn probe_n(a: &mut App, key: &str) -> i64 {
    probe(a, key).trim().parse().unwrap_or(-1)
}

fn contact(a: &mut App, type_: InType, x: f32, y: f32, t_ms: u32) {
    app_event(
        a,
        &InEvent { type_, x, y, t_ms, k_ms: t_ms, pressure: 0.5, ..Default::default() },
    );
}

fn draw_sample_ink(a: &mut App, y_start: f32, lines: u32) {
    for line in 0..lines {
        let y = y_start + line as f32 * 90.0;
        let x0 = 260.0;
        let t = now_ms();
        contact(a, InType::PenDown, x0, y, t);
        for k in 1..=36u32 {
            let wave = if (k / 3) % 2 == 0 { 16.0 } else { -16.0 };
            contact(a, InType::PenMove, x0 + 28.0 * k as f32, y + wave, t.wrapping_add(8 * k));
        }
        contact(a, InType::PenUp, x0 + 28.0 * 36.0, y, t.wrapping_add(320));
    }
    app_flush(a);
}

fn parse_rect_csv(s: &str) -> Rect {
    let nums: Vec<i32> = s.split(',').filter_map(|p| p.trim().parse().ok()).collect();
    assert_eq!(nums.len(), 4, "expected csv rect, got {s:?}");
    Rect::new(nums[0], nums[1], nums[2], nums[3])
}

fn parse_rect_ws(s: &str) -> Rect {
    let nums: Vec<i32> = s.split_whitespace().filter_map(|p| p.parse().ok()).collect();
    assert_eq!(nums.len(), 4, "expected whitespace rect, got {s:?}");
    Rect::new(nums[0], nums[1], nums[2], nums[3])
}

fn assert_no_overflow(theme: UiTheme, where_: &str) {
    let cuts = std::mem::take(&mut *CUTS.lock().unwrap());
    if !cuts.is_empty() {
        eprintln!("  overflow ({theme:?}, {where_}): {cuts:?}");
    }
    check!(cuts.is_empty());
}

fn save_png(a: &App, path: &Path) {
    let c = &a.screen;
    let name = std::ffi::CString::new(path.to_string_lossy().into_owned()).unwrap();
    // SAFETY: `name` is NUL-terminated; `c.px` holds `c.h` rows of `c.w` grayscale bytes spaced by `c.stride`.
    let rc = unsafe {
        grimoire::ffi_stb::stbi_write_png(name.as_ptr(), c.w, c.h, 1, c.px.as_ptr() as *const _, c.stride)
    };
    check!(rc != 0);
    let bytes = std::fs::read(path).unwrap_or_default();
    check!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
}

/// Open a notebook at its first page with the editor composed.
fn open_nb(a: &mut App, nb: &NotebookInfo) {
    editor_open_notebook_at(a, nb.id.as_str(), nb.page_ids[0], false);
    app_toast_dismiss(a);
    app_flush(a);
    check!(probe(a, "editor.notebook_id") == nb.id.as_str());
}

/// Sync ink, run to the end on this thread; the toast it left.
fn sync(a: &mut App) -> String {
    app_toast_dismiss(a);
    check!(editor_zotero_control(a, "ink.sync_blocking", ""));
    app_flush(a);
    probe(a, "toast")
}

fn screen_px(a: &App, sx: f32, sy: f32) -> u8 {
    let c = &a.screen;
    let (x, y) = ((sx as i32).clamp(0, c.w - 1), (sy as i32).clamp(0, c.h - 1));
    c.px[(y * c.stride + x) as usize]
}

fn page_screen_px(a: &mut App, px: f64, py: f64) -> u8 {
    let (sx, sy) = editor_replay_point(a, px as f32, py as f32);
    screen_px(a, sx, sy)
}

/// A test body that prints one PASS line when none of its checks failed.
fn run_test(name: &str, f: impl FnOnce()) {
    eprintln!("- {name}");
    let before = FAILURES.load(Ordering::Relaxed);
    f();
    if FAILURES.load(Ordering::Relaxed) == before {
        println!("PASS {name}");
    } else {
        println!("FAIL {name}");
    }
}

// ---------------------------------------------------------------------------------------------
// Test 1: coordinate round trips
// ---------------------------------------------------------------------------------------------

/// A geometry for a page with crop box `crop` (user space) and /Rotate `rot`; user_to_page as PDF viewers build it.
fn geom_for(rot: i32, crop: [f64; 4]) -> ZkPdfPageGeometry {
    let (cx, cy) = (crop[0], crop[1]);
    let (w, h) = (crop[2] - crop[0], crop[3] - crop[1]);
    let (dw, dh, m) = match rot {
        0 => (w, h, [1.0, 0.0, 0.0, -1.0, -cx, h + cy]),
        90 => (h, w, [0.0, 1.0, 1.0, 0.0, -cy, -cx]),
        180 => (w, h, [-1.0, 0.0, 0.0, 1.0, w + cx, -cy]),
        _ => (h, w, [0.0, -1.0, -1.0, 0.0, h + cy, w + cx]),
    };
    ZkPdfPageGeometry {
        page_index: 0,
        width_pt: dw,
        height_pt: dh,
        rotation: rot,
        page_label: "1".to_string(),
        crop_box: crop,
        user_to_page: m,
    }
}

fn test_1_coordinate_round_trip() {
    let a4 = [0.0, 0.0, 595.28, 841.89];
    let letter_l = [0.0, 0.0, 792.0, 612.0];
    let letter = [0.0, 0.0, 612.0, 792.0];
    let cropped = [36.0, 36.0, 576.0, 756.0];
    let cases: Vec<(&str, ZkPdfPageGeometry)> = vec![
        ("A4 portrait", geom_for(0, a4)),
        ("letter landscape", geom_for(0, letter_l)),
        ("rotate 0", geom_for(0, letter)),
        ("rotate 90", geom_for(90, letter)),
        ("rotate 180", geom_for(180, letter)),
        ("rotate 270", geom_for(270, letter)),
        ("crop origin 36,36", geom_for(0, cropped)),
        ("crop origin + rotate 90", geom_for(90, cropped)),
        ("crop origin + rotate 270", geom_for(270, cropped)),
    ];
    for (name, g) in &cases {
        let fit = page_fit_for(g, W, H);
        check!(fit.scale > 0.0);
        let mut worst = 0.0f64;
        for iy in 0..=8 {
            for ix in 0..=8 {
                let q = (g.width_pt * ix as f64 / 8.0, g.height_pt * iy as f64 / 8.0);
                let (px, py) = (fit.ox + q.0 * fit.scale, fit.oy + q.1 * fit.scale);
                let Some((ux, uy)) = grimoire_to_user(g, &fit, px, py) else {
                    check!(false);
                    continue;
                };
                let (bx, by) = user_to_grimoire(g, &fit, ux, uy);
                worst = worst.max((bx - px).abs()).max((by - py).abs());
            }
        }
        if worst >= 0.5 {
            eprintln!("  {name}: worst round-trip error {worst}");
        }
        check!(worst < 0.5);
        // user-space origin of the crop box lands on the expected display corner
        let (cx, cy) = (g.crop_box[0], g.crop_box[1]);
        let (dw, dh) = (g.width_pt, g.height_pt);
        let want = match g.rotation {
            0 => (0.0, dh),
            90 => (0.0, 0.0),
            180 => (dw, 0.0),
            _ => (dw, dh),
        };
        let (gx, gy) = user_to_grimoire(g, &fit, cx, cy);
        let (ex, ey) = (fit.ox + want.0 * fit.scale, fit.oy + want.1 * fit.scale);
        if (gx - ex).abs() >= 0.5 || (gy - ey).abs() >= 0.5 {
            eprintln!("  {name}: origin maps to ({gx},{gy}), want ({ex},{ey})");
        }
        check!((gx - ex).abs() < 0.5 && (gy - ey).abs() < 0.5);
        // the whole page lies inside the Scribe page
        for (qx, qy) in [(0.0, 0.0), (dw, dh)] {
            let (px, py) = (fit.ox + qx * fit.scale, fit.oy + qy * fit.scale);
            check!(px >= -0.5 && py >= -0.5 && px <= W as f64 + 0.5 && py <= H as f64 + 0.5);
        }
        // a rect: bbox of the four mapped corners, never degenerate
        let r = [cx + 40.0, cy + 60.0, cx + 140.0, cy + 110.0];
        let b = rect_user_to_grimoire(g, &fit, r);
        check!(b[2] - b[0] > 1.0 && b[3] - b[1] > 1.0);
        for (ux, uy) in [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])] {
            let (x, y) = user_to_grimoire(g, &fit, ux, uy);
            check!(x >= b[0] - 1e-6 && x <= b[2] + 1e-6 && y >= b[1] - 1e-6 && y <= b[3] + 1e-6);
        }
        // a 90/270 rotation swaps the rect's sides relative to an unrotated page at the same scale
        if g.rotation == 90 || g.rotation == 270 {
            let (bw, bh) = (b[2] - b[0], b[3] - b[1]);
            check_near!(bw, 50.0 * fit.scale, 0.01);
            check_near!(bh, 100.0 * fit.scale, 0.01);
        } else {
            check_near!(b[2] - b[0], 100.0 * fit.scale, 0.01);
            check_near!(b[3] - b[1], 50.0 * fit.scale, 0.01);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Test 2: simplification, width conversion, exclusion
// ---------------------------------------------------------------------------------------------

fn test_2_simplify_width_exclusion() {
    let g = make_pdf_page_geo(3, "4");
    let fit = page_fit_for(&g, W, H);
    let mut page = page_new(W, H, PAPER_BLANK);

    let mut pen = ToolParams::default();
    tool_params_default(TOOL_FINELINER, &mut pen);
    let mut s = stroke_new(TOOL_FINELINER, &pen, 1);
    for i in 0..500 {
        stroke_append(&mut s, &PenSample { x: 300.0 + i as f32 * 2.0, y: 1000.0, pressure: 0.5, ..Default::default() }, DPI);
    }
    page_add(&mut page, s);

    let mut hl = ToolParams::default();
    tool_params_default(TOOL_HIGHLIGHTER, &mut hl);
    let mut h = stroke_new(TOOL_HIGHLIGHTER, &hl, 2);
    for i in 0..60 {
        stroke_append(&mut h, &PenSample { x: 300.0 + i as f32 * 10.0, y: 1400.0, pressure: 0.5, ..Default::default() }, DPI);
    }
    page_add(&mut page, h);

    let mut er = ToolParams::default();
    tool_params_default(TOOL_ERASER, &mut er);
    let mut e = stroke_new(TOOL_ERASER, &er, 3);
    for i in 0..40 {
        stroke_append(&mut e, &PenSample { x: 300.0 + i as f32 * 10.0, y: 1200.0, pressure: 0.5, ..Default::default() }, DPI);
    }
    page_add(&mut page, e);
    page_add(&mut page, floor_marker_new(1));
    check!(page.strokes.len() == 4);

    let buckets = page_local_buckets(&page, 7, 3, &g, DPI);
    check!(buckets.len() == 1); // eraser + floor marker excluded; the highlighter is a highlight, not a bucket
    check!(buckets.iter().all(|b| b.page_id == 7 && b.page_index == 3));

    let pen_b = buckets.iter().find(|b| b.color == "#000000");
    let hl_b = buckets.iter().find(|b| b.color == ZOTERO_HIGHLIGHTER_COLOR);
    check!(pen_b.is_some() && hl_b.is_none());
    if let Some(b) = pen_b {
        let paths = b.paths.as_ref().expect("paths loaded");
        check!(paths.len() == 1);
        check!(paths[0].len() == 4); // a dense straight stroke is a 2-point path
        // endpoints are the first/last sample in PDF user space
        let (u0x, u0y) = grimoire_to_user(&g, &fit, 300.0, 1000.0).unwrap();
        let (u1x, u1y) = grimoire_to_user(&g, &fit, 300.0 + 499.0 * 2.0, 1000.0).unwrap();
        check_near!(paths[0][0], u0x, 0.01);
        check_near!(paths[0][1], u0y, 0.01);
        check_near!(paths[0][2], u1x, 0.01);
        check_near!(paths[0][3], u1y, 0.01);
        // width: mm -> px -> pt, rounded to 2 decimals and clamped
        let px = stroke_width_px(&pen, DPI);
        let want = (((px / fit.scale).clamp(0.5, 200.0)) * 100.0).round() / 100.0;
        check_near!(width_px_to_pt(px, &fit), want, 1e-9);
        let quant = ((want / 0.25).round() * 0.25 * 100.0).round() / 100.0;
        check_near!(b.width, quant, 1e-9);
        check!(b.bucket == format!("#000000|{:.2}|c1", b.width) && b.members.len() == 1);
        check!(b.hash.len() == 16 && b.hash.bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    }
    check!(grimoire::zotero_ink::page_local_highlights(&page, 7, 3, &g, DPI).len() == 1);
    // the width clamp
    check_near!(width_px_to_pt(0.0001, &fit), 0.5, 1e-9);
    check_near!(width_px_to_pt(1.0e9, &fit), 200.0, 1e-9);
}

// ---------------------------------------------------------------------------------------------
// Test 3: end-to-end create / unchanged / update / delete
// ---------------------------------------------------------------------------------------------

fn test_3_e2e_round_trip(a: &mut App, mock: &Mock) {
    mock.reset(SEED_EMPTY);
    let nb = make_pdf_nb("Ink E2E", "ATTINK03", 3, 0x301);
    open_nb(a, &nb);
    check!(probe(a, "editor.zotero.bar.sync").len() > 0);

    // create
    draw_sample_ink(a, 600.0, 2);
    check!(probe_n(a, "editor.strokes") == 2);
    let t = sync(a);
    check!(t.contains("synced") && t.contains('\u{2191}'));
    check!(mock.count("ink-upsert") == 1);
    check!(mock.count("push") == 1);
    let r1 = mock.result(1);
    check!(r1.contains("\"created\": 1"));
    let st = ink_sync_load(nb.id.as_str()).expect("sidecar written");
    check!(st.local.len() == 1);
    let key = st.local.first().map(|b| b.key.clone()).unwrap_or_default();
    check!(key == "GRMA2222");
    check!(st.local[0].page_index == 0 && st.local[0].page_id == nb.page_ids[0]);
    check!(st.attachment_key == "ATTINK03");
    check!(probe_n(a, "editor.zotero.ink.local") == 1);
    check!(probe_n(a, "editor.zotero.ink.remote") == 0);
    check!(mock.upsert_files()[0].contains("\"key\":\"\""));

    // nothing changed: no upsert, no push
    let t = sync(a);
    check!(t == "Zotero: up to date");
    check!(mock.count("ink-upsert") == 1);
    check!(mock.count("push") == 1);

    // more ink with the same pen next to the first (within the cluster gap): the SAME key is updated
    draw_sample_ink(a, 780.0, 1);
    check!(probe_n(a, "editor.strokes") == 3);
    let t = sync(a);
    check!(t.contains("synced"));
    check!(mock.count("ink-upsert") == 2);
    check!(mock.count("push") == 2);
    let ups = mock.upsert_files();
    check!(ups[1].contains(&format!("\"key\":\"{key}\"")));
    let r2 = mock.result(2);
    check!(r2.contains("\"updated\": 1") && r2.contains("\"created\": 0"));
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(st.local.len() == 1 && st.local[0].key == key);

    // erase everything on the page: the key is deleted, the binding goes
    check!(editor_shortcut(a, SHORTCUT_CLEAR_PAGE));
    app_flush(a);
    check!(probe_n(a, "editor.strokes") == 0);
    let t = sync(a);
    check!(t.contains("synced"));
    let ups = mock.upsert_files();
    check!(ups.len() == 3);
    check!(ups[2].contains("\"delete_keys\":[") && ups[2].contains(&key));
    check!(mock.result(3).contains("\"deleted\": 1"));
    check!(mock.count("push") == 3);
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(st.local.is_empty());
    check!(probe_n(a, "editor.zotero.ink.local") == 0);
    // and then it is quiet again
    check!(sync(a) == "Zotero: up to date");
    check!(mock.count("ink-upsert") == 3);
}

// ---------------------------------------------------------------------------------------------
// Test 4: remote highlights + remote ink as non-destructive overlays
// ---------------------------------------------------------------------------------------------

fn test_4_remote_overlays(a: &mut App, mock: &Mock) {
    mock.reset(SEED_REMOTE);
    let nb = make_pdf_nb("Ink Overlays", "ATTINK04", 3, 0x401);
    open_nb(a, &nb);
    draw_sample_ink(a, 1700.0, 1);
    let strokes0 = probe_n(a, "editor.strokes");
    check!(strokes0 == 1);

    let t = sync(a);
    check!(t.contains("synced"));
    check!(probe_n(a, "editor.zotero.ink.remote") == 1);
    check!(probe_n(a, "editor.zotero.ink.highlights") == 2);
    check!(probe_n(a, "editor.zotero.ink.overlay") > 0);
    check!(probe_n(a, "editor.strokes") == strokes0); // overlays never enter Page.strokes
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(st.remote_ink.len() == 1 && st.remote_ink[0].key == "RMTA2222");
    check!(st.remote_highlights.len() == 2);
    check!(st.local.len() == 1);

    // pixels: the highlight washes the page, remote ink is dark
    check!(probe(a, "editor.screen_composed") == "1");
    let g = make_pdf_page_geo(0, "1");
    let fit = page_fit_for(&g, W, H);
    let hr = rect_user_to_grimoire(&g, &fit, [72.0, 500.0, 300.0, 514.0]);
    let (cx, cy) = ((hr[0] + hr[2]) / 2.0, (hr[1] + hr[3]) / 2.0);
    let inside = page_screen_px(a, cx, cy);
    let outside = page_screen_px(a, hr[2] + 400.0, cy);
    if !(inside < outside) {
        eprintln!("  highlight pixel {inside} vs paper {outside}");
    }
    check!(inside < outside && inside < 250);
    check!(outside >= 240);
    let (ix, iy) = user_to_grimoire(&g, &fit, 200.0, 320.0);
    let mut darkest = 255u8;
    for dy in -3..=3 {
        for dx in -3..=3 {
            darkest = darkest.min(page_screen_px(a, ix + dx as f64, iy + dy as f64));
        }
    }
    if darkest >= 100 {
        eprintln!("  remote ink darkest pixel {darkest}");
    }
    check!(darkest < 100);
    check!(darkest < inside);

    // later syncs never send the remote key back
    draw_sample_ink(a, 1800.0, 1);
    let t = sync(a);
    check!(t.contains("synced"));
    let ups = mock.upsert_files();
    check!(ups.len() == 2);
    for u in &ups {
        check!(!u.contains("RMTA2222") && !u.contains("HLTA2222") && !u.contains("HLTA2223"));
    }
    check!(probe_n(a, "editor.zotero.ink.remote") == 1);
    check!(probe_n(a, "editor.strokes") == 2);

    // reopening reads the cached overlays without any network
    let pulls = mock.count("ink-pull");
    open_nb(a, &nb);
    check!(probe_n(a, "editor.zotero.ink.highlights") == 2);
    check!(probe_n(a, "editor.zotero.ink.overlay") > 0);
    check!(mock.count("ink-pull") == pulls);
}

// ---------------------------------------------------------------------------------------------
// Test 5: conflict -> Grimoire wins: the same key takes the Grimoire strokes
// ---------------------------------------------------------------------------------------------

fn test_5_conflict(a: &mut App, mock: &Mock) {
    mock.reset(SEED_EMPTY);
    let nb = make_pdf_nb("Ink Conflict", "ATTINK05", 3, 0x501);
    open_nb(a, &nb);
    draw_sample_ink(a, 700.0, 1);
    check!(sync(a).contains("synced"));
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(st.local.len() == 1);
    let k1 = st.local[0].key.clone();
    check!(k1 == "GRMA2222");

    mock.remote_edit(&k1); // edited in Zotero meanwhile
    draw_sample_ink(a, 780.0, 1); // and edited here (next to the first line: the same cluster)
    let t = sync(a);
    if !t.contains("kept Grimoire's") {
        eprintln!("  conflict toast: {t:?}");
    }
    // Grimoire wins: the same annotation takes the Grimoire strokes; no second annotation, nothing drawn over the page
    check!(t.contains("1 conflict") && t.contains("kept Grimoire's"));
    check!(probe_n(a, "editor.zotero.ink.remote") == 0);
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(st.remote_ink.is_empty());
    check!(st.local.len() == 1 && st.local[0].key == k1);
    let ups = mock.upsert_files();
    check!(ups.len() == 2);
    check!(ups[1].contains(&format!("\"key\":\"{k1}\"")) && !ups[1].contains("\"key\":\"\""));
    let state = std::fs::read_to_string(mock.dir().join("state.json")).unwrap();
    check!(state.contains("GRMA2222") && !state.contains("GRMA2223"));
    check!(probe_n(a, "editor.strokes") == 2);
    check!(sync(a) == "Zotero: up to date");

    // edited in Zotero while every stroke of that pen was erased here: Grimoire wins, the annotation goes
    mock.remote_edit(&k1);
    check!(editor_shortcut(a, SHORTCUT_CLEAR_PAGE));
    app_flush(a);
    check!(probe_n(a, "editor.strokes") == 0);
    let t = sync(a);
    check!(t.contains("kept Grimoire's"));
    let state = std::fs::read_to_string(mock.dir().join("state.json")).unwrap();
    check!(!state.contains("GRMA2222"));
    check!(ink_sync_load(nb.id.as_str()).unwrap().remote_ink.is_empty());
}

// ---------------------------------------------------------------------------------------------
// Test 6: offline -> saved locally, no secret leaks
// ---------------------------------------------------------------------------------------------

fn test_6_offline(a: &mut App, mock: &Mock) {
    mock.reset(SEED_EMPTY);
    mock.set_offline(true);
    let nb = make_pdf_nb("Ink Offline", "ATTINK06", 3, 0x601);
    open_nb(a, &nb);
    draw_sample_ink(a, 700.0, 2);
    let t = sync(a);
    check!(t == "Offline \u{2014} saved locally");
    check!(!t.contains("SECRET123") && !t.contains("apiKey"));
    check!(probe_n(a, "editor.strokes") == 2);
    check!(mock.count("push") == 0);
    check!(mock.count("ink-pull") >= 2 && mock.calls().iter().any(|l| l.contains("--local-only")));
    check!(mock.count("ink-upsert") == 1);
    let st = ink_sync_load(nb.id.as_str()).expect("sidecar written offline");
    check!(st.local.len() == 1);
    let sidecar = std::fs::read_to_string(
        Path::new(&std::env::var("GRIMOIRE_TEST_STORE").unwrap_or_default())
            .join("notebooks")
            .join(nb.id.as_str())
            .join("zotero_ink_sync.json"),
    )
    .unwrap_or_default();
    check!(sidecar.contains("\"attachment_key\""));
    check!(!sidecar.contains("SECRET123"));
    check!(!probe(a, "toast").contains("SECRET123"));

    // back online: the dirty local annotation goes up
    mock.set_offline(false);
    let t = sync(a);
    check!(!t.contains("Offline"));
    check!(mock.count("push") == 1);
    check!(mock.count("ink-upsert") == 1); // nothing more to write
    check!(probe_n(a, "editor.strokes") == 2);
}

// ---------------------------------------------------------------------------------------------
// Test 7: layout invariants + screenshots (Gothic / Classic)
// ---------------------------------------------------------------------------------------------

// ---------------------------------------------------------------------------------------------
// Test 8: the real path: a finger tap on [Sync] runs the sync on the background worker thread (whose
// store root is not the main thread's) and app_tick delivers it. Regression for the live Kindle run, where
// zotero_ink_sync.json was not written ("store root is not initialized").
// ---------------------------------------------------------------------------------------------

fn test_8_background_sync_tap(a: &mut App, mock: &Mock) {
    mock.reset(SEED_EMPTY);
    let nb = make_pdf_nb("Ink Background", "ATTINK08", 2, 0x801);
    open_nb(a, &nb);
    draw_sample_ink(a, 700.0, 1);
    let Some((sx, sy)) = editor_zotero_bar_point(a, "sync") else {
        check!(false);
        return;
    };
    app_toast_dismiss(a);
    zk_bg_reset();
    let t = now_ms();
    contact(a, InType::TouchDown, sx, sy, t);
    contact(a, InType::TouchUp, sx, sy, t.wrapping_add(60));
    app_flush(a);
    check!(probe_n(a, "editor.zotero.ink.busy") == 1);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while probe_n(a, "editor.zotero.ink.busy") == 1 && std::time::Instant::now() < deadline {
        app_tick(a, now_ms());
        app_flush(a);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    check!(probe_n(a, "editor.zotero.ink.busy") == 0);
    let toast = probe(a, "toast");
    check!(toast.contains("synced") && !toast.contains("not saved"));
    check!(mock.count("ink-upsert") == 1);
    let st = ink_sync_load(nb.id.as_str());
    check!(st.as_ref().is_some_and(|s| s.local.len() == 1 && s.attachment_key == "ATTINK08"));
}

// ---------------------------------------------------------------------------------------------
// Test 17: a page with a kept drawing (.page-previews/pN.full, which Grimoire reads back instead of drawing a
// slow page) shows the overlays as they are after a sync, not as they were when the drawing was kept. Seen on the
// Kindle: an orphan conflict copy deleted by a sync stayed on screen, baked into p3.full.
// ---------------------------------------------------------------------------------------------

fn darkest_near(a: &mut App, x: f64, y: f64) -> u8 {
    let mut d = 255u8;
    for dy in -3..=3 {
        for dx in -3..=3 {
            d = d.min(page_screen_px(a, x + dx as f64, y + dy as f64));
        }
    }
    d
}

fn test_17_kept_drawing_follows_overlays(a: &mut App, mock: &Mock) {
    mock.reset(SEED_REMOTE);
    let nb = make_pdf_nb("Ink Kept Drawing", "ATTINK17", 2, 0x1101);
    open_nb(a, &nb);
    check!(sync(a).contains("synced"));
    check!(probe_n(a, "editor.zotero.ink.remote") == 1);
    let g = make_pdf_page_geo(0, "1");
    let fit = page_fit_for(&g, W, H);
    let (ix, iy) = user_to_grimoire(&g, &fit, 200.0, 320.0);
    check!(darkest_near(a, ix, iy) < 100); // the remote ink shows
    // keep a drawing of the page as it is now (with the overlay in it), as a slow page's open or leave does
    let pid = nb.page_ids[0];
    check!(store_save_page_render(&nb, pid, &a.screen, false));
    // the remote ink goes away in Zotero; the next sync must show the page without it
    mock.cmd("_vanish", "RMTA2222");
    let t = sync(a);
    check!(!t.contains("failed"));
    check!(probe_n(a, "editor.zotero.ink.remote") == 0);
    let d = darkest_near(a, ix, iy);
    if d < 200 {
        eprintln!("  stale overlay pixel {d} after the sync");
    }
    check!(d >= 200);
    // and reopening the notebook does not bring the old drawing back
    open_nb(a, &nb);
    check!(darkest_near(a, ix, iy) >= 200);
    // a drawing kept with other overlays than the cached ones now (an older build kept it, or the sidecar changed
    // while the notebook was closed) is not read back at open either
    mock.reset(SEED_REMOTE);
    check!(sync(a).contains("synced"));
    check!(darkest_near(a, ix, iy) < 100);
    check!(store_save_page_render(&nb, pid, &a.screen, false));
    let mut st = ink_sync_load(nb.id.as_str()).unwrap();
    st.remote_ink.clear();
    check!(ink_sync_save(nb.id.as_str(), &st).is_ok());
    open_nb(a, &nb);
    let d = darkest_near(a, ix, iy);
    if d < 200 {
        eprintln!("  stale kept drawing pixel {d} at open");
    }
    check!(d >= 200);
}

fn test_7_bar_layout_and_screenshots(a: &mut App, mock: &Mock) {
    // The sync toasts' arrows and dash must exist in every UI face (no tofu on the Scribe).
    for face in [FontFace::Regular, FontFace::Bold, FontFace::Caps] {
        for cp in [0x2191u32, 0x2193, 0x2014] {
            assert!(font_has_glyph(face, cp), "{face:?} lacks U+{cp:04X} used by the Zotero sync toasts");
        }
    }
    let shot_dir = std::env::var_os("GRIMOIRE_PHASE4_SHOT_DIR").filter(|d| !d.is_empty()).map(PathBuf::from);
    if let Some(ref d) = shot_dir {
        std::fs::create_dir_all(d).unwrap();
    }
    mock.reset(SEED_REMOTE);
    let essay = make_notebook("Philosophy Essay", PAPER_WIDE, 2);
    let nb = make_pdf_nb("Structure of Revolutions", "ATTINK07", 3, 0x701);
    open_nb(a, &nb);
    draw_sample_ink(a, 1450.0, 3);
    check!(sync(a).contains("synced"));

    let orig_theme = ui_theme();
    let orig_status_on = a.settings.status_on;
    let orig_status_corner = a.settings.status_corner;
    a.settings.status_on = true;
    for (theme, suffix) in [(UiTheme::Gothic, "gothic"), (UiTheme::Classic, "classic")] {
        a.settings.theme = theme as i32;
        ui_set_theme(theme);
        for corner in [0, 1] {
            a.settings.status_corner = corner;
            editor_open_notebook_at(a, essay.id.as_str(), essay.page_ids[0], false);
            app_flush(a);
            zotero_open_bound_notebook(
                a,
                nb.id.as_str(),
                1,
                Some(ReturnPlace {
                    notebook_id: essay.id.to_string(),
                    page_id: essay.page_ids[0],
                    page_index: 0,
                    ..Default::default()
                }),
            );
            app_toast_dismiss(a);
            editor_zotero_bar_refresh(a);
            status_tick(a, now_ms());
            app_flush(a);

            CUTS.lock().unwrap().clear();
            check!(probe(a, "editor.screen_composed") == "1");
            assert_no_overflow(theme, "PDF bar with Sync");
            check!(probe(a, "editor.zotero.bar") == "1");
            check!(probe_n(a, "editor.zotero.ink.highlights") == 2);
            check!(probe_n(a, "editor.zotero.ink.remote") == 1);
            check!(probe_n(a, "editor.zotero.ink.overlay") > 0);
            check!(probe_n(a, "editor.strokes") == 3);

            let back = parse_rect_csv(&probe(a, "editor.zotero.bar.back"));
            let cite = parse_rect_csv(&probe(a, "editor.zotero.bar.cite"));
            let sync_r = parse_rect_csv(&probe(a, "editor.zotero.bar.sync"));
            let bar = rect_union(rect_union(back, cite), sync_r);
            let panel = parse_rect_ws(&probe(a, "editor.panel_rect"));
            let status = status_zone(a);
            check!(!rect_is_empty(back) && !rect_is_empty(cite) && !rect_is_empty(sync_r));
            check!(!rect_overlaps(back, cite));
            check!(!rect_overlaps(back, sync_r));
            check!(!rect_overlaps(cite, sync_r));
            check!(bar.x >= 0 && bar.y >= 0 && bar.x + bar.w <= W && bar.y + bar.h <= H);
            check!(!rect_overlaps(bar, status));
            check!(!rect_overlaps(bar, panel));
            check!(editor_zotero_bar_point(a, "sync").is_some());
            check!(editor_zotero_bar_point(a, "back").is_some() && editor_zotero_bar_point(a, "cite").is_some());

            if corner == 0 {
                if let Some(ref dir) = shot_dir {
                    save_png(a, &dir.join(format!("phase4_zotero_ink_{suffix}.png")));
                }
            }
        }
    }
    a.settings.theme = orig_theme as i32;
    ui_set_theme(orig_theme);
    a.settings.status_on = orig_status_on;
    a.settings.status_corner = orig_status_corner;
}


// ---------------------------------------------------------------------------------------------
// Phase 5: highlights, precise erase, remote deletions
// ---------------------------------------------------------------------------------------------

/// A straight stroke of `tool` along `pts`, `size_mm` wide.
fn poly_stroke(tool: ToolKind, pts: &[(f32, f32)], size_mm: f32, seed: u32) -> Box<Stroke> {
    let mut prm = ToolParams::default();
    tool_params_default(tool, &mut prm);
    prm.size_min_mm = size_mm;
    prm.size_max_mm = size_mm;
    let mut s = stroke_new(tool, &prm, seed);
    let mut k = 0;
    for w in pts.windows(2) {
        for j in 0..16 {
            let f = j as f32 / 16.0;
            let pt = PenSample {
                x: w[0].0 + (w[1].0 - w[0].0) * f,
                y: w[0].1 + (w[1].1 - w[0].1) * f,
                pressure: 0.8,
                t_ms: k * 8,
                ..Default::default()
            };
            stroke_append(&mut s, &pt, DPI);
            k += 1;
        }
    }
    if let Some(l) = pts.last() {
        stroke_append(&mut s, &PenSample { x: l.0, y: l.1, pressure: 0.8, t_ms: k * 8, ..Default::default() }, DPI);
    }
    s
}

fn ink_line(y: f32, seed: u32) -> Box<Stroke> {
    poly_stroke(TOOL_BALLPOINT, &[(300.0, y), (900.0, y)], 0.6, seed)
}

fn hl_line(y: f32, seed: u32) -> Box<Stroke> {
    poly_stroke(TOOL_HIGHLIGHTER, &[(300.0, y), (900.0, y)], 6.0, seed)
}

/// Rewrite page `idx` of `nb` from `strokes` (a Zotero-bound document-image page keeps its paper).
fn write_page(nb: &NotebookInfo, idx: i32, base_id: u32, strokes: Vec<Box<Stroke>>) {
    let mut pg = page_new(W, H, paper_image(PAPER_ROLE_DOCUMENT, base_id + idx as u32));
    for s in strokes {
        page_add(&mut pg, s);
    }
    assert_eq!(store_save_page(nb, idx, &pg), 0);
}

fn stroke_count_on_disk(nb: &NotebookInfo, idx: i32) -> usize {
    let mut out: Option<Box<Page>> = None;
    assert_eq!(store_load_page(nb, idx, W, H, &mut out), 0);
    out.map(|p| p.strokes.len()).unwrap_or(0)
}

fn nb_dir_of(nb: &NotebookInfo) -> PathBuf {
    Path::new(&std::env::var("GRIMOIRE_TEST_STORE").unwrap_or_default()).join("notebooks").join(nb.id.as_str())
}

fn backups(nb: &NotebookInfo) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(nb_dir_of(nb).join("zotero-erased"))
        .map(|d| d.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

fn mock_state(mock: &Mock) -> String {
    std::fs::read_to_string(mock.dir().join("state.json")).unwrap_or_default()
}

fn test_9_partial_erase_updates(a: &mut App, mock: &Mock) {
    mock.reset(SEED_EMPTY);
    let nb = make_pdf_nb("Ink Precise", "ATTINK09", 2, 0x901);
    write_page(&nb, 1, 0x901, vec![ink_line(900.0, 1)]);
    open_nb(a, &nb);
    check!(sync(a).contains("synced"));
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(st.local.len() == 1);
    let key = st.local[0].key.clone();
    // the precise eraser cut the middle of the line (an erase stroke, the ink stays in the file)
    write_page(
        &nb,
        1,
        0x901,
        vec![ink_line(900.0, 1), poly_stroke(TOOL_ERASER, &[(600.0, 800.0), (600.0, 1000.0)], 3.0, erase_seed(TOOL_ERASER, 3))],
    );
    let t = sync(a);
    check!(t.contains("synced"));
    let ups = mock.upsert_files();
    check!(ups.len() == 2);
    check!(ups[1].contains(&format!("\"key\":\"{key}\"")));
    let paths = ups[1].split("\"paths\":").nth(1).unwrap_or("");
    check!(paths.starts_with("[[") && paths.contains("],["));
    check!(mock.result(2).contains("\"updated\": 1"));
    check!(stroke_count_on_disk(&nb, 1) == 2); // nothing local was removed
    check!(sync(a) == "Zotero: up to date");
}

fn test_10_highlighter_is_a_highlight(a: &mut App, mock: &Mock) {
    // an old Grimoire uploaded a highlighter stroke as #ffd400 ink: that binding goes away
    mock.reset(
        r##"{"ink":[{"key":"OLDY2222","version":3,"pageIndex":0,"paths":[[100,300,200,320]],"width":25.0,"color":"#ffd400","comment":"","tags":[],"sortIndex":"00000|000000|00300","pageLabel":"1","dirty":false}],"highlights":[],"seq":0,"pushes":0,"upserts":0}"##,
    );
    let nb = make_pdf_nb("Ink Highlight", "ATTINK10", 2, 0xA01);
    write_page(&nb, 0, 0xA01, vec![hl_line(700.0, 1)]);
    let old = InkSyncState {
        schema_version: 1,
        attachment_key: "ATTINK10".to_string(),
        local: vec![InkBinding {
            key: "OLDY2222".to_string(),
            page_id: nb.page_ids[0],
            page_index: 0,
            bucket: "#ffd400|25.00".to_string(),
            hash: grimoire::zotero_ink::canonical_hash(0, 25.0, "#ffd400", &[vec![100.0, 300.0, 200.0, 320.0]]),
            version: 3,
            members: vec![],
        }],
        ..Default::default()
    };
    check!(ink_sync_save(nb.id.as_str(), &old).is_ok());
    open_nb(a, &nb);
    check!(sync(a).contains("synced"));
    let ups = mock.upsert_files();
    check!(ups.len() == 1);
    check!(ups[0].contains("\"type\":\"highlight\"") && ups[0].contains("\"rects\":[["));
    check!(ups[0].contains("\"delete_keys\":[") && ups[0].contains("OLDY2222"));
    check!(!ups[0].contains("\"paths\":[["));
    let state = mock_state(mock);
    check!(state.contains("\"type\": \"highlight\"") && !state.contains("OLDY2222"));
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(st.local.is_empty() && st.local_highlights.len() == 1);
    check!(probe_n(a, "editor.zotero.ink.highlights") == 0); // Grimoire's own highlight is not drawn twice
    check!(probe_n(a, "editor.zotero.ink.remote") == 0);
    check!(sync(a) == "Zotero: up to date");
    check!(mock.count("ink-upsert") == 1);
}

/// Two pages (0 open, 1 not open), one ink line each, synced; both keys returned.
fn two_synced_pages(a: &mut App, mock: &Mock, name: &str, att: &str, base: u32) -> (NotebookInfo, Vec<String>) {
    mock.reset(SEED_EMPTY);
    let nb = make_pdf_nb(name, att, 2, base);
    write_page(&nb, 0, base, vec![ink_line(700.0, 1)]);
    write_page(&nb, 1, base, vec![ink_line(900.0, 2)]);
    open_nb(a, &nb);
    check!(sync(a).contains("synced"));
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(st.local.len() == 2 && st.local.iter().all(|b| b.version > 0));
    let keys = st.local.iter().map(|b| b.key.clone()).collect();
    (nb, keys)
}

fn test_11_confirmed_remote_delete_erases(a: &mut App, mock: &Mock) {
    let (nb, keys) = two_synced_pages(a, mock, "Ink Erase", "ATTINK11", 0xB01);
    check!(probe_n(a, "editor.strokes") == 1 && stroke_count_on_disk(&nb, 1) == 1);
    for k in &keys {
        mock.cmd("_delete", k);
    }
    let t = sync(a);
    check!(t.contains("erased"));
    check!(mock.calls().iter().any(|l| l.starts_with("ink-pull") && l.contains("--deleted-since")));
    check!(probe_n(a, "editor.strokes") == 0); // open page
    check!(stroke_count_on_disk(&nb, 1) == 0); // non-open page
    let b = backups(&nb);
    check!(b.len() == 2 && b.iter().all(|n| n.ends_with(".qpg") && n.starts_with('p')));
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(st.local.is_empty());
    check!(mock.count("ink-upsert") == 1); // nothing re-uploaded
    check!(sync(a) == "Zotero: up to date");
}

fn test_12_remote_delete_with_local_change_is_conflict(a: &mut App, mock: &Mock) {
    mock.reset(SEED_EMPTY);
    let nb = make_pdf_nb("Ink Conflict Del", "ATTINK12", 2, 0xC01);
    write_page(&nb, 1, 0xC01, vec![ink_line(900.0, 1)]);
    open_nb(a, &nb);
    check!(sync(a).contains("synced"));
    let k = ink_sync_load(nb.id.as_str()).unwrap().local[0].key.clone();
    mock.cmd("_delete", &k);
    write_page(&nb, 1, 0xC01, vec![ink_line(900.0, 1), ink_line(930.0, 2)]); // drawn more meanwhile, next to it: the same cluster
    let t = sync(a);
    check!(t.contains("conflict"));
    check!(!t.contains("erased"));
    check!(stroke_count_on_disk(&nb, 1) == 2);
    check!(backups(&nb).is_empty());
    let ups = mock.upsert_files();
    check!(ups.len() == 2 && ups[1].contains("\"key\":\"\""));
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(st.local.len() == 1 && st.local[0].key != k);
}

fn test_13_missing_key_unconfirmed_is_recreated(a: &mut App, mock: &Mock) {
    mock.reset(SEED_EMPTY);
    let nb = make_pdf_nb("Ink Vanish", "ATTINK13", 2, 0xD01);
    write_page(&nb, 1, 0xD01, vec![ink_line(900.0, 1)]);
    open_nb(a, &nb);
    check!(sync(a).contains("synced"));
    let k = ink_sync_load(nb.id.as_str()).unwrap().local[0].key.clone();
    mock.cmd("_vanish", &k); // gone, but /deleted does not list it
    let t = sync(a);
    check!(!t.contains("erased"));
    // the page came from the stamp cache: the same tap's follow-up pass reads it and sends the strokes again
    check!(stroke_count_on_disk(&nb, 1) == 1);
    check!(backups(&nb).is_empty());
    check!(mock.count("ink-upsert") == 2);
    check!(mock_state(mock).contains("\"paths\""));
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(st.local.len() == 1);
}

fn test_14_drawn_since_the_job_is_not_erased(a: &mut App, mock: &Mock) {
    mock.reset(SEED_EMPTY);
    let nb = make_pdf_nb("Ink Race", "ATTINK14", 2, 0xE01);
    open_nb(a, &nb);
    draw_sample_ink(a, 700.0, 1);
    check!(sync(a).contains("synced"));
    let k = ink_sync_load(nb.id.as_str()).unwrap().local[0].key.clone();
    mock.cmd("_delete", &k);
    // the sync is under way (held in ink-pull) while the user draws more with the same pen
    mock.flag("hold", true);
    zk_bg_reset();
    check!(editor_zotero_control(a, "ink.sync", ""));
    std::thread::sleep(std::time::Duration::from_millis(300));
    draw_sample_ink(a, 790.0, 1); // next to the line: it joins the cluster
    check!(probe_n(a, "editor.strokes") == 2);
    mock.flag("hold", false);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while probe_n(a, "editor.zotero.ink.busy") == 1 && std::time::Instant::now() < deadline {
        app_tick(a, now_ms());
        app_flush(a);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    check!(probe_n(a, "editor.zotero.ink.busy") == 0);
    check!(probe_n(a, "editor.strokes") == 2); // nothing erased
    check!(backups(&nb).is_empty());
    check!(!probe(a, "toast").contains("erased"));
    // the bucket is simply uploaded again
    check!(sync(a).contains("synced"));
    check!(mock.count("ink-upsert") == 2);
    check!(probe_n(a, "editor.strokes") == 2);
}

fn test_15_orphan_conflict_copy_deleted(a: &mut App, mock: &Mock) {
    mock.reset(SEED_EMPTY);
    let nb = make_pdf_nb("Ink Orphan", "ATTINK15", 2, 0xF01);
    write_page(&nb, 1, 0xF01, vec![ink_line(900.0, 1)]);
    open_nb(a, &nb);
    check!(sync(a).contains("synced"));
    let k = ink_sync_load(nb.id.as_str()).unwrap().local[0].key.clone();
    mock.cmd("_conflict", &k);
    check!(mock_state(mock).contains("CNFC222"));
    let t = sync(a);
    check!(t.contains("conflict") && !t.contains("erased"));
    check!(!mock_state(mock).contains("CNFC222")); // the copy was deleted...
    // (one tap: its follow-up pass reads the page the stamp cache skipped and sends its strokes)
    let state = mock_state(mock);
    check!(state.contains("\"paths\"")); // ...and the strokes are up again under a new key
    check!(probe_n(a, "editor.zotero.ink.remote") == 0); // never drawn as someone else's ink
    check!(stroke_count_on_disk(&nb, 1) == 1 && backups(&nb).is_empty());
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(st.remote_ink.is_empty() && st.local.len() == 1 && st.local[0].key != k);
    check!(sync(a) == "Zotero: up to date");
}

// ---------------------------------------------------------------------------------------------
// Tests 18-22: clusters, migration, delete by members, Zotero eraser, moved in Zotero
// ---------------------------------------------------------------------------------------------

fn zig(y: f32, seed: u32) -> Box<Stroke> {
    poly_stroke(TOOL_BALLPOINT, &[(300.0, y), (500.0, y + 60.0), (700.0, y), (900.0, y + 60.0)], 0.6, seed)
}

fn page_strokes(nb: &NotebookInfo, idx: i32) -> Vec<Box<Stroke>> {
    let mut out: Option<Box<Page>> = None;
    assert_eq!(store_load_page(nb, idx, W, H, &mut out), 0);
    out.map(|p| p.strokes).unwrap_or_default()
}

fn key_of(s: &Stroke) -> String {
    grimoire::zotero_ink::stroke_key(s)
}

fn binding_with(st: &InkSyncState, stroke: &Stroke) -> Option<InkBinding> {
    let k = key_of(stroke);
    st.local.iter().find(|b| b.members.contains(&k)).cloned()
}

fn test_18_clusters(a: &mut App, mock: &Mock) {
    mock.reset(SEED_EMPTY);
    let nb = make_pdf_nb("Ink Clusters", "ATTINK18", 2, 0x1201);
    // two "words" far apart (one made of two strokes) on page 1
    write_page(&nb, 1, 0x1201, vec![ink_line(900.0, 1), ink_line(930.0, 2), ink_line(1700.0, 3)]);
    open_nb(a, &nb);
    check!(sync(a).contains("synced"));
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(st.local.len() == 2 && st.local.iter().all(|b| b.bucket.contains("|c") && !b.members.is_empty()));
    check!(mock.upsert_files()[0].matches("\"paths\":[[").count() == 2);
    let word = binding_with(&st, &ink_line(900.0, 1)).unwrap();
    let far = binding_with(&st, &ink_line(1700.0, 3)).unwrap();
    check!(word.members.len() == 2 && far.members.len() == 1 && word.key != far.key);
    check!(binding_with(&st, &ink_line(930.0, 2)).map(|b| b.key) == Some(word.key.clone()));

    // the same strokes in another order: the same names and keys (the path order of the word may differ, so an
    // update of the same keys is allowed, a create is not)
    write_page(&nb, 1, 0x1201, vec![ink_line(1700.0, 3), ink_line(930.0, 2), ink_line(900.0, 1)]);
    sync(a);
    let st2 = ink_sync_load(nb.id.as_str()).unwrap();
    let mut k1: Vec<String> = st.local.iter().map(|b| format!("{}={}", b.key, b.bucket)).collect();
    let mut k2: Vec<String> = st2.local.iter().map(|b| format!("{}={}", b.key, b.bucket)).collect();
    k1.sort();
    k2.sort();
    check!(k1 == k2);
    check!((1..=mock.count("ink-upsert")).all(|n| !mock.result(n).contains("\"created\": 1") || n == 1));
    check!(sync(a) == "Zotero: up to date");
    let base = mock.count("ink-upsert");

    // a stroke next to the word updates the word's annotation; a new far stroke creates a new one
    write_page(&nb, 1, 0x1201, vec![ink_line(900.0, 1), ink_line(930.0, 2), ink_line(960.0, 4), ink_line(1700.0, 3)]);
    check!(sync(a).contains("synced"));
    let r = mock.result(base + 1);
    check!(r.contains("\"updated\": 1") && r.contains("\"created\": 0"));
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(binding_with(&st, &ink_line(960.0, 4)).map(|b| b.key) == Some(word.key.clone()));
    check!(binding_with(&st, &ink_line(1700.0, 3)).map(|b| b.key) == Some(far.key.clone()));
    write_page(&nb, 1, 0x1201, vec![ink_line(900.0, 1), ink_line(930.0, 2), ink_line(960.0, 4), ink_line(1700.0, 3), ink_line(2200.0, 5)]);
    check!(sync(a).contains("synced"));
    let r = mock.result(base + 2);
    check!(r.contains("\"created\": 1") && r.contains("\"updated\": 0"));
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(st.local.len() == 3);
    check!(sync(a) == "Zotero: up to date");
}

fn test_19_migration_from_color_width_bindings(a: &mut App, mock: &Mock) {
    mock.reset(
        r##"{"ink":[{"key":"OLDK2222","version":3,"pageIndex":1,"paths":[[300,200,500,200]],"width":1.5,"color":"#000000","comment":"","tags":[],"sortIndex":"00001|000000|00300","pageLabel":"2","dirty":false}],"highlights":[],"seq":0,"pushes":0,"upserts":0}"##,
    );
    let nb = make_pdf_nb("Ink Migrate", "ATTINK19", 2, 0x1301);
    write_page(&nb, 1, 0x1301, vec![ink_line(900.0, 1), ink_line(1700.0, 3)]);
    let old = InkSyncState {
        schema_version: 1,
        attachment_key: "ATTINK19".to_string(),
        local: vec![InkBinding {
            key: "OLDK2222".to_string(),
            page_id: nb.page_ids[1],
            page_index: 1,
            bucket: "#000000|1.50".to_string(),
            hash: grimoire::zotero_ink::canonical_hash(1, 1.5, "#000000", &[vec![300.0, 200.0, 500.0, 200.0]]),
            version: 3,
            members: vec![],
        }],
        ..Default::default()
    };
    check!(ink_sync_save(nb.id.as_str(), &old).is_ok());
    open_nb(a, &nb);
    check!(sync(a).contains("synced"));
    let ups = mock.upsert_files();
    check!(ups.len() == 1 && ups[0].contains("\"delete_keys\":[") && ups[0].contains("OLDK2222"));
    check!(ups[0].matches("\"paths\":[[").count() == 2);
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(st.local.len() == 2 && st.local.iter().all(|b| b.bucket.contains("|c") && b.key != "OLDK2222"));
    check!(stroke_count_on_disk(&nb, 1) == 2 && backups(&nb).is_empty()); // nothing erased in Grimoire
    check!(sync(a) == "Zotero: up to date");
    // the old key reported deleted later erases nothing either
    mock.cmd("_delete", "OLDK2222");
    check!(!sync(a).contains("erased"));
    check!(stroke_count_on_disk(&nb, 1) == 2);
}

fn test_20_delete_one_cluster_erases_its_members_only(a: &mut App, mock: &Mock) {
    mock.reset(SEED_EMPTY);
    let nb = make_pdf_nb("Ink Cluster Delete", "ATTINK20", 2, 0x1401);
    write_page(&nb, 1, 0x1401, vec![ink_line(900.0, 1), ink_line(930.0, 2), ink_line(1700.0, 3)]);
    open_nb(a, &nb);
    check!(sync(a).contains("synced"));
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    let word = binding_with(&st, &ink_line(900.0, 1)).unwrap();
    let far = binding_with(&st, &ink_line(1700.0, 3)).unwrap();
    mock.cmd("_delete", &word.key);
    // drawn after the last sync, in reach of nothing (its own cluster): it is no member of the deleted annotation
    write_page(&nb, 1, 0x1401, vec![ink_line(900.0, 1), ink_line(930.0, 2), ink_line(1700.0, 3), ink_line(1250.0, 6)]);
    let t = sync(a);
    check!(t.contains("erased"));
    let left: Vec<String> = page_strokes(&nb, 1).iter().map(|s| key_of(s)).collect();
    check!(left.len() == 2 && left.contains(&key_of(&ink_line(1700.0, 3))) && left.contains(&key_of(&ink_line(1250.0, 6))));
    check!(backups(&nb).len() == 1);
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(st.local.iter().any(|b| b.key == far.key) && st.local.iter().all(|b| b.key != word.key));
    sync(a); // the new stroke goes up as its own annotation (in the follow-up pass or this one)
    check!(ink_sync_load(nb.id.as_str()).unwrap().local.len() == 2);
    check!(sync(a) == "Zotero: up to date");
}

fn test_21_zotero_eraser_removes_strokes_in_grimoire(a: &mut App, mock: &Mock) {
    mock.reset(SEED_EMPTY);
    let nb = make_pdf_nb("Ink Zotero Eraser", "ATTINK21", 2, 0x1501);
    write_page(&nb, 1, 0x1501, vec![zig(900.0, 1), zig(940.0, 2), zig(980.0, 3)]);
    open_nb(a, &nb);
    check!(sync(a).contains("synced"));
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(st.local.len() == 1 && st.local[0].members.len() == 3);
    let key = st.local[0].key.clone();
    let s1 = key_of(&zig(940.0, 2));
    let s2 = key_of(&zig(980.0, 3));
    mock.cmd3("_trim", &key, "0"); // stroke 1 cut to its first segment
    mock.cmd3("_erase_paths", &key, "1"); // stroke 2 erased
    let t = sync(a);
    check!(t.contains("erased"));
    let after = page_strokes(&nb, 1);
    check!(after.len() == 2);
    check!(after.iter().any(|s| key_of(s) == s2) && after.iter().all(|s| key_of(s) != s1));
    let cut = after.iter().find(|s| key_of(s) != s2);
    check!(cut.is_some_and(|c| c.seed == 1 && c.pts.len() >= 2 && c.pts.iter().all(|p| p.x <= 505.0)));
    check!(backups(&nb).len() == 1);
    // Grimoire now exports exactly what Zotero holds: nothing to send, no conflict, same key
    let t = sync(a);
    check!(t == "Zotero: up to date");
    check!(mock.count("ink-upsert") == 1);
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(st.local.len() == 1 && st.local[0].key == key && st.remote_ink.is_empty());
    check!(stroke_count_on_disk(&nb, 1) == 2);
    // a stroke added next to the trimmed ones is uploaded to the SAME key, again without a conflict
    let mut strokes = page_strokes(&nb, 1);
    strokes.push(zig(1020.0, 9));
    write_page(&nb, 1, 0x1501, strokes);
    let t = sync(a);
    check!(t.contains("synced") && !t.contains("conflict"));
    check!(mock.upsert_files().last().is_some_and(|u| u.contains(&format!("\"key\":\"{key}\""))));
    check!(ink_sync_load(nb.id.as_str()).unwrap().local[0].key == key);
    check!(sync(a) == "Zotero: up to date");
}

fn test_22_moved_in_zotero_leaves_grimoire_alone(a: &mut App, mock: &Mock) {
    mock.reset(SEED_EMPTY);
    let nb = make_pdf_nb("Ink Zotero Move", "ATTINK22", 2, 0x1601);
    write_page(&nb, 1, 0x1601, vec![zig(900.0, 1), zig(940.0, 2)]);
    open_nb(a, &nb);
    check!(sync(a).contains("synced"));
    let key = ink_sync_load(nb.id.as_str()).unwrap().local[0].key.clone();
    let before: Vec<String> = page_strokes(&nb, 1).iter().map(|s| key_of(s)).collect();
    mock.cmd3("_shift", &key, "40");
    let t = sync(a);
    check!(!t.contains("erased"));
    let after: Vec<String> = page_strokes(&nb, 1).iter().map(|s| key_of(s)).collect();
    check!(before == after);
    check!(backups(&nb).is_empty());
    check!(mock.count("ink-upsert") == 1); // Zotero's move is not overwritten
}

/// A legacy ("<color>|<width>", no cluster, no members) binding of page 1 over `strokes`, with Zotero's annotation
/// `OLDK2222` holding exactly what that binding exported; the page is then rewritten to `page_now`.
fn legacy_setup(mock: &Mock, name: &str, att: &str, base: u32, strokes: Vec<Box<Stroke>>, page_now: Vec<Box<Stroke>>) -> NotebookInfo {
    let nb = make_pdf_nb(name, att, 2, base);
    let g = make_pdf_page_geo(1, "2");
    let mut pg = page_new(W, H, paper_image(PAPER_ROLE_DOCUMENT, base + 1));
    for s in strokes {
        page_add(&mut pg, s);
    }
    let cl = grimoire::zotero_ink::page_local_buckets(&pg, nb.page_ids[1], 1, &g, DPI);
    let prefix = cl[0].bucket.rsplit_once("|c").unwrap().0.to_string();
    let hash = cl[0].legacy_hash.clone().unwrap();
    let paths: Vec<Vec<f64>> = cl.iter().flat_map(|c| c.paths.clone().unwrap()).collect();
    let paths_json = format!("{paths:?}");
    mock.reset(&format!(
        r##"{{"ink":[{{"key":"OLDK2222","version":3,"pageIndex":1,"paths":{paths_json},"width":{},"color":"#000000","comment":"","tags":[],"sortIndex":"00001|000000|00300","pageLabel":"2","dirty":false}}],"highlights":[],"seq":0,"pushes":0,"upserts":0}}"##,
        cl[0].width
    ));
    write_page(&nb, 1, base, page_now);
    let old = InkSyncState {
        schema_version: 1,
        attachment_key: att.to_string(),
        local: vec![InkBinding { key: "OLDK2222".to_string(), page_id: nb.page_ids[1], page_index: 1, bucket: prefix, hash, version: 3, members: vec![] }],
        ..Default::default()
    };
    assert!(ink_sync_save(nb.id.as_str(), &old).is_ok());
    nb
}

fn test_23_legacy_binding_trimmed_in_zotero(a: &mut App, mock: &Mock) {
    let orig = || vec![zig(900.0, 1), zig(940.0, 2), zig(980.0, 3), ink_line(1700.0, 4)];
    let nb = legacy_setup(mock, "Ink Legacy Trim", "ATTINK23", 0x1701, orig(), orig());
    mock.cmd3("_trim", "OLDK2222", "0");
    mock.cmd3("_erase_paths", "OLDK2222", "1");
    open_nb(a, &nb);
    let t = sync(a);
    check!(t.contains("erased"));
    let left = page_strokes(&nb, 1);
    check!(left.len() == 3 && left.iter().all(|s| key_of(s) != key_of(&zig(940.0, 2))));
    check!(left.iter().any(|s| key_of(s) == key_of(&zig(980.0, 3))) && left.iter().any(|s| key_of(s) == key_of(&ink_line(1700.0, 4))));
    check!(left.iter().any(|s| s.seed == 1 && s.pts.iter().all(|p| p.x <= 505.0)));
    check!(backups(&nb).len() == 1);
    let ups = mock.upsert_files();
    check!(ups.len() == 1 && ups[0].contains("\"delete_keys\":[") && ups[0].contains("OLDK2222"));
    check!(ups[0].matches("\"paths\":[[").count() == 2); // clusters from the trimmed strokes
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(st.local.len() == 2 && st.local.iter().all(|b| b.bucket.contains("|c") && b.key != "OLDK2222"));
    let members: Vec<String> = st.local.iter().flat_map(|b| b.members.clone()).collect();
    check!(members.len() == 3 && !members.contains(&key_of(&zig(940.0, 2))));
    check!(sync(a) == "Zotero: up to date");
}

fn test_24_legacy_binding_changed_page_is_plain_migration(a: &mut App, mock: &Mock) {
    let orig = || vec![zig(900.0, 1), zig(940.0, 2), zig(980.0, 3), ink_line(1700.0, 4)];
    let mut now = orig();
    now.push(zig(1020.0, 9)); // drawn after the legacy sync
    let nb = legacy_setup(mock, "Ink Legacy Added", "ATTINK24", 0x1801, orig(), now);
    mock.cmd3("_trim", "OLDK2222", "0");
    mock.cmd3("_erase_paths", "OLDK2222", "1");
    open_nb(a, &nb);
    let t = sync(a);
    check!(!t.contains("erased"));
    check!(stroke_count_on_disk(&nb, 1) == 5 && backups(&nb).is_empty());
    let ups = mock.upsert_files();
    check!(ups.len() == 1 && ups[0].contains("OLDK2222") && ups[0].matches("\"paths\":[[").count() == 2);
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(st.local.len() == 2 && st.local.iter().map(|b| b.members.len()).sum::<usize>() == 5);
    check!(sync(a) == "Zotero: up to date");
}

fn test_16_old_zk_sync_no_highlights_no_erase(a: &mut App, mock: &Mock) {
    mock.reset(SEED_EMPTY);
    mock.flag("oldzk", true);
    let nb = make_pdf_nb("Ink Old ZK", "ATTINK16", 2, 0x1001);
    write_page(&nb, 0, 0x1001, vec![ink_line(700.0, 1), hl_line(1000.0, 2)]);
    write_page(&nb, 1, 0x1001, vec![ink_line(900.0, 3)]);
    open_nb(a, &nb);
    check!(sync(a).contains("synced"));
    let ups = mock.upsert_files();
    check!(ups.len() == 1 && !ups[0].contains("highlight") && ups[0].contains("\"paths\":[["));
    check!(!mock.calls().iter().any(|l| l.contains("--deleted-since")));
    let st = ink_sync_load(nb.id.as_str()).unwrap();
    check!(st.local.len() == 2 && st.local_highlights.is_empty());
    for b in st.local.iter() {
        mock.cmd("_delete", &b.key);
    }
    let t = sync(a);
    check!(!t.contains("erased"));
    check!(!mock.calls().iter().any(|l| l.contains("--deleted-since")));
    check!(probe_n(a, "editor.strokes") == 2 && stroke_count_on_disk(&nb, 1) == 1);
    check!(backups(&nb).is_empty());
    mock.flag("oldzk", false);
}

fn main() {
    if std::env::args().any(|a| a == "--list") {
        println!("zotero_ink_sync: test");
        return;
    }

    let root = scratch_root();
    let bridge = root.join("bridge");
    let store = root.join("store");
    let zk_home = root.join("zk-home");
    let zk_cfg = root.join("zk-config");
    let bin_path = root.join("bin").join("zk-sync");
    for d in [&bridge, &bridge.join("inbox"), &store, &zk_home, &zk_cfg] {
        std::fs::create_dir_all(d).unwrap();
    }
    write_mock_zk_sync(&bin_path);
    std::env::set_var("GRIMOIRE_TEST_STORE", &store);
    let mock = Mock { bin: bin_path.clone(), home: zk_home.clone() };

    let bridge_str = bridge.to_string_lossy().into_owned();
    let store_str = store.to_string_lossy().into_owned();
    std::env::set_var("GRIMOIRE_SCRIPT", "/dev/null");
    bridge_set_dir(Some(&bridge_str));
    zk_sync_set_test_config(Some(ZkSyncConfig {
        bin: bin_path.to_string_lossy().into_owned(),
        zk_home: zk_home.to_string_lossy().into_owned(),
        zk_config_dir: zk_cfg.to_string_lossy().into_owned(),
        local_timeout_ms: 10_000,
        network_timeout_ms: 10_000,
    }));
    zk_bg_reset();
    check!(zk_sync_available());

    let (mut dw, mut dh, mut ddpi) = (0, 0, 0.0);
    let _ = display_open(&mut dw, &mut dh, &mut ddpi);
    assert_eq!(store_init(&store_str), 0);
    let mut a = App::default();
    assert_eq!(app_init(&mut a, W, H, DPI), 0);
    app_toast_dismiss(&mut a);
    app_flush(&mut a);
    font_set_overflow_hook(Some(overflow_hook));

    run_test("test_1_coordinate_round_trip", test_1_coordinate_round_trip);
    run_test("test_2_simplify_width_exclusion", test_2_simplify_width_exclusion);
    run_test("test_3_e2e_round_trip", || test_3_e2e_round_trip(&mut a, &mock));
    run_test("test_4_remote_overlays", || test_4_remote_overlays(&mut a, &mock));
    run_test("test_5_conflict", || test_5_conflict(&mut a, &mock));
    run_test("test_6_offline", || test_6_offline(&mut a, &mock));
    run_test("test_7_bar_layout_and_screenshots", || test_7_bar_layout_and_screenshots(&mut a, &mock));
    run_test("test_8_background_sync_tap", || test_8_background_sync_tap(&mut a, &mock));
    run_test("test_17_kept_drawing_follows_overlays", || test_17_kept_drawing_follows_overlays(&mut a, &mock));
    run_test("test_9_partial_erase_updates", || test_9_partial_erase_updates(&mut a, &mock));
    run_test("test_10_highlighter_is_a_highlight", || test_10_highlighter_is_a_highlight(&mut a, &mock));
    run_test("test_11_confirmed_remote_delete_erases", || test_11_confirmed_remote_delete_erases(&mut a, &mock));
    run_test("test_12_remote_delete_with_local_change_is_conflict", || test_12_remote_delete_with_local_change_is_conflict(&mut a, &mock));
    run_test("test_13_missing_key_unconfirmed_is_recreated", || test_13_missing_key_unconfirmed_is_recreated(&mut a, &mock));
    run_test("test_14_drawn_since_the_job_is_not_erased", || test_14_drawn_since_the_job_is_not_erased(&mut a, &mock));
    run_test("test_15_orphan_conflict_copy_deleted", || test_15_orphan_conflict_copy_deleted(&mut a, &mock));
    run_test("test_16_old_zk_sync_no_highlights_no_erase", || test_16_old_zk_sync_no_highlights_no_erase(&mut a, &mock));

    run_test("test_18_clusters", || test_18_clusters(&mut a, &mock));
    run_test("test_19_migration_from_color_width_bindings", || test_19_migration_from_color_width_bindings(&mut a, &mock));
    run_test("test_20_delete_one_cluster_erases_its_members_only", || test_20_delete_one_cluster_erases_its_members_only(&mut a, &mock));
    run_test("test_21_zotero_eraser_removes_strokes_in_grimoire", || test_21_zotero_eraser_removes_strokes_in_grimoire(&mut a, &mock));
    run_test("test_22_moved_in_zotero_leaves_grimoire_alone", || test_22_moved_in_zotero_leaves_grimoire_alone(&mut a, &mock));

    run_test("test_23_legacy_binding_trimmed_in_zotero", || test_23_legacy_binding_trimmed_in_zotero(&mut a, &mock));
    run_test("test_24_legacy_binding_changed_page_is_plain_migration", || test_24_legacy_binding_changed_page_is_plain_migration(&mut a, &mock));

    font_set_overflow_hook(None);
    let wait_deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while bg_busy() && std::time::Instant::now() < wait_deadline {
        app_tick(&mut a, now_ms());
        app_flush(&mut a);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    app_shutdown(&mut a);
    display_close();
    zk_sync_set_test_config(None);
    bridge_set_dir(None);
    std::env::remove_var("GRIMOIRE_SCRIPT");
    std::env::remove_var("GRIMOIRE_TEST_STORE");
    let _ = std::fs::remove_dir_all(&root);
    done();
}
