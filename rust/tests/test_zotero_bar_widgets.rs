//! The floating Zotero PDF bar gives way to widgets: it is drawn and hit-tested above them, so it
//! must never lie over one. One test function: the store root is process-wide.

use grimoire::editor::editor_zotero_bar_refresh;
use grimoire::prelude::*;

const W: i32 = 1860;
const H: i32 = 2480;
const DPI: f32 = 300.0;
const CALC: &str = "com.grimoire.calculator";

fn probe(a: &mut App, key: &str) -> String {
    let mut out = String::new();
    assert_eq!(editor_probe(a, key, &mut out, 512), 0, "editor probe {key}");
    out
}

fn numbers(s: &str) -> Vec<i32> {
    s.split([',', ' ']).filter_map(|n| n.parse().ok()).collect()
}

fn rect_of(a: &mut App, key: &str) -> Rect {
    let v = numbers(&probe(a, key));
    if v.len() == 4 { Rect::new(v[0], v[1], v[2], v[3]) } else { RECT_EMPTY }
}

/// The bar's buttons, together. This notebook has no Back, so Cite and Sync.
fn bar(a: &mut App) -> Rect {
    let cite = rect_of(a, "zotero.bar.cite");
    let sync = rect_of(a, "zotero.bar.sync");
    assert!(!rect_is_empty(cite) && !rect_is_empty(sync), "the bar shows Cite and Sync");
    rect_union(cite, sync)
}

fn widget(a: &mut App, i: usize) -> Rect {
    rect_of(a, &format!("widget.{i}.rect"))
}

fn contact(a: &mut App, type_: InType, x: i32, y: i32, t_ms: u32) {
    editor_event(a, &InEvent { type_, x: x as f32, y: y as f32, t_ms, k_ms: t_ms, ..Default::default() });
}

fn tap(a: &mut App, x: i32, y: i32) {
    let t = now_ms();
    contact(a, InType::TouchDown, x, y, t);
    contact(a, InType::TouchUp, x, y, t + 80);
}

fn tap_name(a: &mut App, name: &str) {
    let (x, y) = editor_panel_point(a, name).unwrap_or_else(|| panic!("no control {name}"));
    tap(a, x as i32, y as i32);
}

fn drag(a: &mut App, from: (i32, i32), to: (i32, i32)) {
    let t = now_ms();
    contact(a, InType::TouchDown, from.0, from.1, t);
    contact(a, InType::TouchMove, (from.0 + to.0) / 2, (from.1 + to.1) / 2, t + 100);
    contact(a, InType::TouchMove, to.0, to.1, t + 200);
    contact(a, InType::TouchUp, to.0, to.1, t + 300);
}

/// The bar is on the screen, clear of every open widget, and what is on the canvas is what a full
/// redraw would put there (nothing of the bar left where it was).
fn check_screen(a: &mut App, widgets: usize, what: &str) {
    let b = bar(a);
    assert!(b.x >= 0 && b.y >= 0 && b.x + b.w <= W && b.y + b.h <= H, "{what}: bar {b:?} is on screen");
    for i in 0..widgets {
        let r = widget(a, i);
        assert!(!rect_overlaps(b, r), "{what}: bar {b:?} lies over widget {i} {r:?}");
    }
    let before = a.screen.clone();
    editor_zotero_bar_refresh(a);
    let differing = before.px.iter().zip(a.screen.px.iter()).filter(|(x, y)| x != y).count();
    assert!(differing == 0, "{what}: {differing} pixels were stale");
}

#[test]
fn the_zotero_bar_gives_way_to_widgets() {
    let base = std::env::var("GRIMOIRE_TEST_TMP").map(std::path::PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
    let root = base.join(format!("zotero-bar-widgets-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    assert_eq!(store_init(root.to_str().unwrap()), 0);
    // The simulator build (--features sim) presents into the display's own buffer: it has to be open, headless.
    std::env::set_var("GRIMOIRE_SCRIPT", "/dev/null");
    let (mut dw, mut dh, mut ddpi) = (0, 0, 0.0);
    let _ = display_open(&mut dw, &mut dh, &mut ddpi);
    ui_init(DPI);
    assert_eq!(font_init(), 0);

    // A bridge folder and a zk-sync that is there but never asked anything, so the bar has its Sync
    // button, as on the Kindle.
    let bridge = root.join("bridge");
    std::fs::create_dir_all(&bridge).unwrap();
    bridge_set_dir(Some(bridge.to_str().unwrap()));
    let bin = root.join("zk-sync");
    std::fs::write(&bin, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    zk_sync_set_test_config(Some(ZkSyncConfig {
        bin: bin.to_string_lossy().into_owned(),
        zk_home: bridge.to_string_lossy().into_owned(),
        zk_config_dir: bridge.to_string_lossy().into_owned(),
        local_timeout_ms: 1000,
        network_timeout_ms: 1000,
    }));

    let pkg = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/widgetcalc/packages/widgets").join(CALC);
    let manifest = std::fs::read_to_string(pkg.join("package.yaml")).unwrap();
    let module = std::fs::read(pkg.join("calculator.bin")).unwrap();
    widget_package_install(&manifest, &module, "", W, H).unwrap();
    widget_catalog_invalidate();

    let mut nb = NotebookInfo::default();
    assert_eq!(store_create("A paper", "", PAPER_BLANK, &mut nb), 0);
    let src = ZoteroNotebookSource {
        schema_version: 1,
        item_key: "ABCD1234".to_string(),
        attachment_key: "EFGH5678".to_string(),
        citation_key: "Test 2026".to_string(),
        title: "A paper".to_string(),
        authors: "A. Tester".to_string(),
        year: "2026".to_string(),
        pdf_local_path: "/nowhere/t.pdf".to_string(),
        page_count: 1,
        pages: vec![ZkPdfPageGeometry {
            page_index: 0,
            width_pt: 612.0,
            height_pt: 792.0,
            rotation: 0,
            page_label: "1".to_string(),
            crop_box: [0.0, 0.0, 612.0, 792.0],
            user_to_page: [1.0, 0.0, 0.0, -1.0, 0.0, 792.0],
        }],
    };
    assert!(zotero_source_save(nb.id.as_str(), &src).is_ok());

    let mut a = App { w: W, h: H, dpi: DPI, ..Default::default() };
    assert_eq!(canvas_init(&mut a.screen, W, H), 0);
    editor_init(&mut a);
    library_init(&mut a);
    a.scr = ScreenId::Editor;
    a.running = true;
    // The shared status bar is on in a notebook, as on the Kindle (both are on by default; an `App` made by
    // hand has them off): it spans the top, and the bar and a new widget both start under it.
    a.settings.status_on = true;
    a.settings.status_in_notebooks = true;
    grimoire::globalui::gui_status_shown(true);
    editor_open_notebook(&mut a, nb.id.as_str());
    editor_zotero_bar_refresh(&mut a);

    // With no widget the bar keeps its usual place, at the top right, just under the status bar (which
    // spans the top and is never covered by it).
    let home = bar(&mut a);
    let status = status_zone(&a);
    assert!(!rect_is_empty(status), "the status bar is shown");
    assert!(!rect_overlaps(home, status), "the bar {home:?} lies over the status bar {status:?}");
    assert!(home.x + home.w > W - ui_px(60.0) && home.y >= status.h && home.y < status.h + ui_px(60.0), "{home:?}");

    // A new widget opens in the same corner; the bar moves aside.
    tap_name(&mut a, "widgets");
    tap_name(&mut a, &format!("widgets.{CALC}"));
    assert!(probe(&mut a, "widgets") == format!("1 {CALC}"));
    let opened = widget(&mut a, 0);
    assert!(rect_overlaps(home, opened), "the widget opened where the bar was: {opened:?}, bar {home:?}");
    check_screen(&mut a, 1, "opened");

    // Dragged down by its title bar, the widget leaves the corner and the bar comes back.
    let grab = (opened.x + opened.w / 3, opened.y + ui_px(30.0));
    drag(&mut a, grab, (grab.0, grab.1 + 900));
    assert!(widget(&mut a, 0).y > home.y + home.h);
    assert!(bar(&mut a) == home, "back to its place: {:?}", bar(&mut a));
    check_screen(&mut a, 1, "moved down");

    // And back up.
    let r = widget(&mut a, 0);
    drag(&mut a, (r.x + r.w / 3, r.y + ui_px(30.0)), grab);
    assert!(widget(&mut a, 0) == opened, "{:?}", widget(&mut a, 0));
    check_screen(&mut a, 1, "moved back");

    // Resized from the grip: the frame grows leftward off nothing, rightward to the screen's edge.
    drag(&mut a, (opened.x + opened.w - ui_px(36.0), opened.y + opened.h - ui_px(36.0)), (W, H / 2));
    check_screen(&mut a, 1, "resized");

    // Minimized to its square, and restored.
    let r = widget(&mut a, 0);
    tap(&mut a, r.x + r.w - ui_px(96.0), r.y + ui_px(32.0));
    assert!(probe(&mut a, "widget.0.state") == "minimized");
    check_screen(&mut a, 1, "minimized");
    let r = widget(&mut a, 0);
    tap(&mut a, r.x + r.w / 2, r.y + r.h / 2);
    assert!(probe(&mut a, "widget.0.state") == "normal");
    check_screen(&mut a, 1, "restored");

    // The reported fault: the close button was under the bar. Now the tap reaches it.
    let r = widget(&mut a, 0);
    tap(&mut a, r.x + r.w - ui_px(32.0), r.y + ui_px(32.0));
    assert!(probe(&mut a, "widgets") == "0", "closed: {}", probe(&mut a, "widgets"));
    assert!(bar(&mut a) == home);
    check_screen(&mut a, 0, "closed");

    // A widget dragged across the whole top: the bar finds room beside or under it.
    tap_name(&mut a, "widgets");
    tap_name(&mut a, &format!("widgets.{CALC}"));
    let r = widget(&mut a, 0);
    let middle = (W / 2 - r.w / 2 + r.w / 3, r.y + ui_px(30.0));
    drag(&mut a, (r.x + r.w / 3, r.y + ui_px(30.0)), middle);
    check_screen(&mut a, 1, "top middle");

    // With the status bar hidden the bar goes back up to the top edge, still clear of the widget.
    a.settings.status_on = false;
    grimoire::globalui::gui_status_shown(false);
    editor_zotero_bar_refresh(&mut a);
    assert!(rect_is_empty(status_zone(&a)));
    assert!(bar(&mut a).y < ui_px(60.0), "hidden status bar: {:?}", bar(&mut a));
    check_screen(&mut a, 1, "status bar hidden");

    display_close();
    std::env::remove_var("GRIMOIRE_SCRIPT");
    let _ = std::fs::remove_dir_all(&root);
}
