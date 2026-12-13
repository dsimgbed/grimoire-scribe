// test_probe.c: the scripted runner's probes (app_probe in app.c) name things as the app's files do.
mod testlib;

use grimoire::prelude::*;
use std::io::BufRead;
use testlib::*;

// editor.tool and settings.TOOL.PARAM name tools with app_probe_tool, a copy of store.c's names:
// settings_save writes "<tool>.<param>=" for every tool and every setting, and the probes must
// name each of those tools (a tool added to one list and not the other fails here).
fn tool_names_are_settings_ini_names() {
    let mut s = Settings::default();
    settings_default(&mut s);
    check!(settings_save(&s) == 0);
    let path = format!("{}/settings.ini", store_root());
    let f = std::fs::File::open(&path);
    check!(f.is_ok());
    let Ok(f) = f else { return };
    let n = tool_param_table().len() as i32;
    let mut seen = [0i32; TOOL_COUNT];
    let mut unnamed = 0;
    for line in std::io::BufReader::new(f).split(b'\n') {
        let Ok(line) = line else { break };
        let (Some(dot), Some(eq)) = (
            line.iter().position(|&c| c == b'.'),
            line.iter().position(|&c| c == b'='),
        ) else {
            continue;
        };
        if dot > eq {
            continue;
        }
        let head = &line[..dot];
        if head == b"pen" || head == b"touch" {
            continue; // the calibrations
        }
        let mut t = 0;
        while t < TOOL_COUNT && app_probe_tool(ToolKind(t as i32)).map(str::as_bytes) != Some(head)
        {
            t += 1;
        }
        if t < TOOL_COUNT {
            seen[t] += 1;
        } else {
            unnamed += 1;
        }
    }
    for t in seen {
        check!(t == n);
    }
    check!(unnamed == 0);
    check!(app_probe_tool(ToolKind(TOOL_COUNT as i32)).is_none());
    check!(app_probe_tool(ToolKind(-1)).is_none());
}

// The gestures' settings keys (Index phase 1) are undotted (a dotted head is a calibration's or a
// tool's), come after the keys the build before them wrote, in the order gestures, landscape_fit,
// hints, link_areas (then the clock corner's place, status_corner; 2.1's font last), and leave every earlier line as that build wrote it: tests/fixtures/
// settings_default_head.ini is a default Settings saved before they existed, through status_size.
fn gesture_keys_follow_the_older_ones() {
    let mut s = Settings::default();
    settings_default(&mut s);
    check!(settings_save(&s) == 0);
    let got = read_file(&format!("{}/settings.ini", store_root())).unwrap_or_default();
    // Keep the historic ordering fixture frozen; apply only the deliberate later default changes.
    // (status_size: 0 again since 2.3, #329, after 1 from 2.0.0-rc.12; the fixture's line stays as it is)
    let head = include_str!("fixtures/settings_default_head.ini").replace("status_on=0", "status_on=1\nstatus_in_notebooks=1")
        .replace("highlighter.size_min_mm=3.0000", "highlighter.size_min_mm=5.6000")
        .replace("highlighter.size_max_mm=3.0000", "highlighter.size_max_mm=5.6000")
        // 2.1's quick sizes: settings_version 4, the pens' widths on the pen-width series; 2.3's small status bar
        // (#329): settings_version 5; the Ink pen (#350): settings_version 6, the default tool, its pen feel after the
        // calligraphy pen's; the Spray (2.4, #388): its pen feel after the Ink pen's; the Shader (2.4, #400): its pen
        // feel after the Spray's
        .replace("settings_version=3", "settings_version=6")
        .replace("current_tool=0\ndraw_tool=0\n", "current_tool=10\ndraw_tool=10\n")
        .replace("calligraphy.smoothing=0.5000\n", concat!(
            "calligraphy.smoothing=0.5000\n",
            "inkpen.size_min_mm=0.1500\ninkpen.size_max_mm=0.5500\ninkpen.opacity_min=1.0000\ninkpen.opacity_max=1.0000\n",
            "inkpen.pressure_floor=0.0000\ninkpen.pressure_ceiling=1.0000\ninkpen.pressure_gamma=1.3000\n",
            "inkpen.tilt_min_deg=0.0000\ninkpen.tilt_max_deg=90.0000\ninkpen.tilt_size=0.0000\ninkpen.tilt_opacity=0.0000\n",
            "inkpen.grain=0.0000\ninkpen.smoothing=0.5000\n",
            "spray.size_min_mm=4.0000\nspray.size_max_mm=8.5000\nspray.opacity_min=0.5500\nspray.opacity_max=1.0000\n",
            "spray.pressure_floor=0.0000\nspray.pressure_ceiling=1.0000\nspray.pressure_gamma=1.0000\n",
            "spray.tilt_min_deg=0.0000\nspray.tilt_max_deg=90.0000\nspray.tilt_size=0.0000\nspray.tilt_opacity=0.0000\n",
            "spray.grain=0.0000\nspray.smoothing=0.3000\n",
            "shader.size_min_mm=4.0000\nshader.size_max_mm=5.6000\nshader.opacity_min=0.2400\nshader.opacity_max=0.3200\n",
            "shader.pressure_floor=0.0000\nshader.pressure_ceiling=1.0000\nshader.pressure_gamma=1.0000\n",
            "shader.tilt_min_deg=40.0000\nshader.tilt_max_deg=75.0000\nshader.tilt_size=0.5000\nshader.tilt_opacity=0.0000\n",
            "shader.grain=0.0000\nshader.smoothing=0.3000\n"))
        .replace("pencil.size_min_mm=0.1200", "pencil.size_min_mm=0.1300")
        .replace("pencil.size_max_mm=0.3200", "pencil.size_max_mm=0.3500")
        .replace("ballpoint.size_min_mm=0.3000", "ballpoint.size_min_mm=0.3100")
        .replace("ballpoint.size_max_mm=0.4800", "ballpoint.size_max_mm=0.5000")
        .replace("eraser.size_min_mm=2.5000", "eraser.size_min_mm=2.8600")
        .replace("eraser.size_max_mm=7.0000", "eraser.size_max_mm=8.0000")
        .replace("fineliner.size_min_mm=0.2800", "fineliner.size_min_mm=0.2500")
        .replace("fineliner.size_max_mm=0.2800", "fineliner.size_max_mm=0.2500")
        .replace("charcoal.size_min_mm=0.3000", "charcoal.size_min_mm=0.2700")
        .replace("charcoal.size_max_mm=0.5500", "charcoal.size_max_mm=0.5000")
        .replace("calligraphy.size_min_mm=1.7500", "calligraphy.size_min_mm=2.0000")
        .replace("calligraphy.size_max_mm=1.7500", "calligraphy.size_max_mm=2.0000")
        .replace("highlighter.opacity_min=0.5000", "highlighter.opacity_min=0.2500")
        // (real ink's marker, issue #388: its solid line since the owner's rulings of 2026-12-08, no grain)
        .replace("marker.size_min_mm=1.0000", "marker.size_min_mm=0.9000")
        .replace("marker.size_max_mm=1.0000", "marker.size_max_mm=1.2000")
        .replace("marker.opacity_min=0.9100", "marker.opacity_min=0.9000")
        .replace("marker.opacity_max=1.0000", "marker.opacity_max=0.9800")
        .replace("marker.grain=0.1500", "marker.grain=0.0000")
        .replace("fountain.size_min_mm=0.2800", "fountain.size_min_mm=0.2500")
        .replace("fountain.size_max_mm=0.8000", "fountain.size_max_mm=1.0000")
        .replace("music_layout=1157628049", "music_layout=1124075809"); // (rc.9: treble, bass and tab)
    let want = head.as_bytes();
    check!(got.len() > want.len() && &got[..want.len()] == want);
    let tail = String::from_utf8_lossy(&got[want.len().min(got.len())..]).to_string();
    check!(tail == "gestures=1\nlandscape_fit=1\nhints=0\nlink_areas=0\nstatus_corner=0\nclock_12h=0\nrotation_lock=0\ngesture_new_page=1\nstatus_mode=1\nshapes=1\nshape_hold_ms=550\nshape_quads=1\nshape_round=1\nshape_links=1\nshape_min_mm=10\nwhatsnew_seen=\nwhatsnew_hide=0\nshape_corner=0\nfont=terminess\nrecent_apps=files,share,settings,store\n");
    // (undotted: no key before its "=" has a dot)
    for line in tail.lines() {
        let key = line.split('=').next().unwrap_or("");
        check!(!key.contains('.'));
    }
}

#[test]
fn test_probe() {
    let root = format!("{}/probe-{}", tl_tmp(), std::process::id());
    let _ = std::fs::remove_dir_all(&root);
    check!(store_init(&root) == 0);
    run!(tool_names_are_settings_ini_names);
    run!(gesture_keys_follow_the_older_ones);
    let _ = std::fs::remove_dir_all(&root);
    done();
}
