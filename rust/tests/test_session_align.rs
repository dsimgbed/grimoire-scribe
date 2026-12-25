//! Line-up maths tests (src/session_align.rs): filename timestamp parsing, boot-clock and
//! wall-clock alignment, phone clock offset cancellation, overlap plausibility, audio position
//! clamping, session selection, and wall-clock jump immunity.

use grimoire::session_align::{
    audio_pos_ms, best_session, line_up, name_start_ms, Recording, SessionTimes, UploadClock,
    NAME_LAG_MS,
};

#[test]
fn owner_sample_name_time_within_50ms() {
    let parsed = name_start_ms("Voice 261225_191640.m4a", -300);
    assert_eq!(parsed, Some(1_798_208_200_000));

    // True start was 1798208201188 (1.188 s after filename time); NAME_LAG_MS is 1200 ms so
    // phone_start = 1798208201200, ago = 77496, rec_start = 1_000_012, offset = -12.
    assert_eq!(NAME_LAG_MS, 1_200);
    let up = UploadClock {
        phone_now_ms: 1_798_208_278_696,
        kindle_boot_ms: 1_000_000 + 77_508,
        kindle_real_ms: 1_798_208_278_696,
        boot_id: "boot-owner".to_string(),
    };
    let rec = Recording {
        last_modified_ms: 1_798_208_263_000,
        duration_ms: 60_000,
        name_start_ms: parsed,
    };
    let s = SessionTimes {
        start_boot_ms: 1_000_000,
        start_real_ms: 1_798_208_201_188,
        dur_ms: 60_000,
        boot_id: "boot-owner".to_string(),
    };

    let lu = line_up(&up, &rec, &s);
    assert_eq!(lu.offset_ms, -12);
    assert!(lu.offset_ms.abs() <= 50, "expected |offset| <= 50 ms, got {}", lu.offset_ms);
    assert!(!lu.approx);
    assert!(lu.plausible);
    assert_eq!(lu.overlap_ms, 59_988);
}

#[test]
fn renamed_file_uses_saved_time_and_is_approx() {
    let parsed = name_start_ms("Test.m4a", -300);
    assert_eq!(parsed, None);

    // phone_start = 2_060_000 - 60_000 = 2_000_000; ago = 2_100_000 - 2_000_000 = 100_000;
    // rec_start = 500_000 - 100_000 = 400_000; offset = 401_500 - 400_000 = 1_500.
    let up = UploadClock {
        phone_now_ms: 2_100_000,
        kindle_boot_ms: 500_000,
        kindle_real_ms: 2_100_000,
        boot_id: "boot-1".to_string(),
    };
    let rec = Recording {
        last_modified_ms: 2_060_000,
        duration_ms: 60_000,
        name_start_ms: parsed,
    };
    let s = SessionTimes {
        start_boot_ms: 401_500,
        start_real_ms: 2_001_500,
        dur_ms: 60_000,
        boot_id: "boot-1".to_string(),
    };

    let lu = line_up(&up, &rec, &s);
    assert_eq!(lu.offset_ms, 1_500);
    assert!(lu.approx);
    assert!(lu.plausible);
    assert_eq!(lu.overlap_ms, 58_500);
}

#[test]
fn name_parse_variants() {
    assert_eq!(name_start_ms("Voice 261225_191640.m4a", -300), Some(1_798_208_200_000));
    assert_eq!(name_start_ms("20261225_191640.m4a", -300), Some(1_798_208_200_000));
    assert_eq!(name_start_ms("Voice 261399_250000.m4a", -300), None);

    // Positive timezone offset (UTC-5 = +300 min).
    assert_eq!(
        name_start_ms("20261225_191640.m4a", 300),
        Some(1_798_208_200_000 + 600 * 60_000)
    );

    // Leap year validation.
    assert_eq!(name_start_ms("rec_20240229_000000.m4a", 0), Some(1_709_164_800_000));
    assert_eq!(name_start_ms("rec_20260229_000000.m4a", 0), None);
    assert_eq!(name_start_ms("rec_20000229_000000.m4a", 0), Some(951_782_400_000));
    assert_eq!(name_start_ms("rec_19000229_000000.m4a", 0), None);

    // Boundary checks on month/day/hour/min/sec.
    assert_eq!(name_start_ms("260001_000000.m4a", 0), None);
    assert_eq!(name_start_ms("260100_000000.m4a", 0), None);
    assert_eq!(name_start_ms("260431_000000.m4a", 0), None);
    assert_eq!(name_start_ms("261225_240000.m4a", 0), None);
    assert_eq!(name_start_ms("261225_126000.m4a", 0), None);
    assert_eq!(name_start_ms("261225_120060.m4a", 0), None);

    // Must not match inside a longer digit run.
    assert_eq!(name_start_ms("1261225_191640.m4a", -300), None);
    assert_eq!(name_start_ms("261225_1916401.m4a", -300), None);
    assert_eq!(name_start_ms("120261225_191640.m4a", -300), None);
}

#[test]
fn recording_started_2s_before_session() {
    // Session starts at boot 1_000_000; upload at boot 1_120_000 (120 s later).
    // Recording started 2 s before session -> ago = 122_000.
    // phone_start = name_start_ms + 1_200 = phone_now - 122_000.
    let phone_now = 1_798_208_322_000;
    let name_start = phone_now - 122_000 - NAME_LAG_MS;
    let up = UploadClock {
        phone_now_ms: phone_now,
        kindle_boot_ms: 1_120_000,
        kindle_real_ms: phone_now,
        boot_id: "boot-a".to_string(),
    };
    let rec = Recording {
        last_modified_ms: phone_now - 20_000,
        duration_ms: 100_000,
        name_start_ms: Some(name_start),
    };
    let s = SessionTimes {
        start_boot_ms: 1_000_000,
        start_real_ms: phone_now - 120_000,
        dur_ms: 90_000,
        boot_id: "boot-a".to_string(),
    };

    let lu = line_up(&up, &rec, &s);
    assert_eq!(lu.offset_ms, 2_000);
    assert!(!lu.approx);
    assert!(lu.plausible);
    assert_eq!(lu.overlap_ms, 90_000);
}

#[test]
fn phone_clock_5s_ahead_is_cancelled() {
    let base_up = UploadClock {
        phone_now_ms: 1_798_208_300_000,
        kindle_boot_ms: 2_000_000,
        kindle_real_ms: 1_798_208_300_000,
        boot_id: "boot-1".to_string(),
    };
    let base_rec = Recording {
        last_modified_ms: 1_798_208_260_000,
        duration_ms: 60_000,
        name_start_ms: None,
    };
    let s = SessionTimes {
        start_boot_ms: 1_903_000,
        start_real_ms: 1_798_208_203_000,
        dur_ms: 60_000,
        boot_id: "boot-1".to_string(),
    };

    let lu_base = line_up(&base_up, &base_rec, &s);

    // Phone clock runs 5 s ahead: both phone_now_ms and last_modified_ms are +5000 ms.
    let ahead_up = UploadClock {
        phone_now_ms: base_up.phone_now_ms + 5_000,
        ..base_up.clone()
    };
    let ahead_rec = Recording {
        last_modified_ms: base_rec.last_modified_ms + 5_000,
        ..base_rec.clone()
    };

    let lu_ahead = line_up(&ahead_up, &ahead_rec, &s);
    assert_eq!(lu_ahead.offset_ms, lu_base.offset_ms);
    assert_eq!(lu_ahead.overlap_ms, lu_base.overlap_ms);
    assert_eq!(lu_ahead.plausible, lu_base.plausible);
    assert_eq!(lu_ahead.approx, lu_base.approx);
    assert_eq!(lu_base.offset_ms, 3_000);
}

#[test]
fn restart_uses_wall_clock_and_is_approx() {
    // Kindle restarted between session and upload: different boot_id and boot clock reset to 5_000.
    let phone_now = 1_798_208_320_000;
    let name_start = phone_now - 120_000 - NAME_LAG_MS;
    let up = UploadClock {
        phone_now_ms: phone_now,
        kindle_boot_ms: 5_000, // reset after reboot
        kindle_real_ms: phone_now,
        boot_id: "boot-2".to_string(),
    };
    let rec = Recording {
        last_modified_ms: phone_now - 20_000,
        duration_ms: 100_000,
        name_start_ms: Some(name_start),
    };
    let s = SessionTimes {
        start_boot_ms: 9_000_000, // from previous boot
        start_real_ms: phone_now - 118_500,
        dur_ms: 90_000,
        boot_id: "boot-1".to_string(),
    };

    let lu = line_up(&up, &rec, &s);
    assert_eq!(lu.offset_ms, 1_500);
    assert!(lu.approx);
    assert!(lu.plausible);
    assert_eq!(lu.overlap_ms, 90_000);
}

#[test]
fn no_overlap_falls_back_to_zero() {
    let phone_now = 1_798_208_500_000;
    // Recording happened 2 hours ago; session happened 2 minutes ago.
    let up = UploadClock {
        phone_now_ms: phone_now,
        kindle_boot_ms: 10_000_000,
        kindle_real_ms: phone_now,
        boot_id: "boot-1".to_string(),
    };
    let rec = Recording {
        last_modified_ms: phone_now - 7_200_000,
        duration_ms: 60_000,
        name_start_ms: Some(phone_now - 7_260_000 - NAME_LAG_MS),
    };
    let s = SessionTimes {
        start_boot_ms: 9_880_000,
        start_real_ms: phone_now - 120_000,
        dur_ms: 60_000,
        boot_id: "boot-1".to_string(),
    };

    let lu = line_up(&up, &rec, &s);
    assert!(!lu.plausible);
    assert_eq!(lu.overlap_ms, 0);
    assert_eq!(lu.offset_ms, 0);
    assert!(lu.approx);
}

#[test]
fn audio_pos_clamps_at_zero() {
    assert_eq!(audio_pos_ms(1_000, -5_000, 0), 0);
    assert_eq!(audio_pos_ms(1_000, 2_000, -4_000), 0);
    assert_eq!(audio_pos_ms(0, 0, -500), 0);
    assert_eq!(audio_pos_ms(1_000, 2_000, 500), 3_500);
    assert_eq!(audio_pos_ms(10_000, -2_500, -500), 7_000);
}

#[test]
fn best_session_picks_largest_overlap() {
    // Recording spans boot [1_000_000, 1_100_000] (100 s).
    let phone_now = 1_798_208_300_000;
    let up = UploadClock {
        phone_now_ms: phone_now,
        kindle_boot_ms: 1_200_000,
        kindle_real_ms: phone_now,
        boot_id: "boot-1".to_string(),
    };
    let rec = Recording {
        last_modified_ms: phone_now - 100_000,
        duration_ms: 100_000,
        name_start_ms: Some(phone_now - 200_000 - NAME_LAG_MS),
    };

    let sessions = vec![
        // No overlap: [500_000, 560_000]
        SessionTimes {
            start_boot_ms: 500_000,
            start_real_ms: phone_now - 700_000,
            dur_ms: 60_000,
            boot_id: "boot-1".to_string(),
        },
        // 40 s overlap: [960_000, 1_040_000]
        SessionTimes {
            start_boot_ms: 960_000,
            start_real_ms: phone_now - 240_000,
            dur_ms: 80_000,
            boot_id: "boot-1".to_string(),
        },
        // 90 s overlap: [1_005_000, 1_095_000]
        SessionTimes {
            start_boot_ms: 1_005_000,
            start_real_ms: phone_now - 195_000,
            dur_ms: 90_000,
            boot_id: "boot-1".to_string(),
        },
    ];

    assert_eq!(best_session(&up, &rec, &sessions), (Some(2), false));
    assert_eq!(best_session(&up, &rec, &[]), (None, false));
    assert_eq!(best_session(&up, &rec, &sessions[..1]), (None, false));
}

#[test]
fn best_session_flags_ambiguous() {
    // Recording spans boot [1_000_000, 1_100_000] (100 s).
    let phone_now = 1_798_208_300_000;
    let up = UploadClock {
        phone_now_ms: phone_now,
        kindle_boot_ms: 1_200_000,
        kindle_real_ms: phone_now,
        boot_id: "boot-1".to_string(),
    };
    let rec = Recording {
        last_modified_ms: phone_now - 100_000,
        duration_ms: 100_000,
        name_start_ms: Some(phone_now - 200_000 - NAME_LAG_MS),
    };

    // Session 0: 100 s overlap; Session 1: 80 s overlap (exact 80% -> ambiguous).
    let exact_80 = vec![
        SessionTimes {
            start_boot_ms: 1_000_000,
            start_real_ms: phone_now - 200_000,
            dur_ms: 100_000,
            boot_id: "boot-1".to_string(),
        },
        SessionTimes {
            start_boot_ms: 1_020_000,
            start_real_ms: phone_now - 180_000,
            dur_ms: 100_000,
            boot_id: "boot-1".to_string(),
        },
    ];
    assert_eq!(best_session(&up, &rec, &exact_80), (Some(0), true));

    // Session 0: 100 s overlap; Session 1: 79 s overlap (< 80% -> not ambiguous).
    let under_80 = vec![
        exact_80[0].clone(),
        SessionTimes {
            start_boot_ms: 1_021_000,
            start_real_ms: phone_now - 179_000,
            dur_ms: 100_000,
            boot_id: "boot-1".to_string(),
        },
    ];
    assert_eq!(best_session(&up, &rec, &under_80), (Some(0), false));
}

#[test]
fn wall_clock_jump_does_not_move_lineup() {
    // Ruling R3: same boot_id in UploadClock and SessionTimes; changing kindle_real_ms
    // (and start_real_ms) by +3_600_000 leaves offset_ms unchanged.
    let phone_now = 1_798_208_300_000;
    let up = UploadClock {
        phone_now_ms: phone_now,
        kindle_boot_ms: 1_120_000,
        kindle_real_ms: phone_now,
        boot_id: "boot-same".to_string(),
    };
    let rec = Recording {
        last_modified_ms: phone_now - 20_000,
        duration_ms: 100_000,
        name_start_ms: Some(phone_now - 122_000 - NAME_LAG_MS),
    };
    let s = SessionTimes {
        start_boot_ms: 1_000_000,
        start_real_ms: phone_now - 120_000,
        dur_ms: 90_000,
        boot_id: "boot-same".to_string(),
    };

    let base = line_up(&up, &rec, &s);

    // Jump kindle_real_ms alone (e.g. NTP stepped wall clock by +1 h after session start).
    let up_jumped = UploadClock {
        kindle_real_ms: up.kindle_real_ms + 3_600_000,
        ..up.clone()
    };
    let after_upload_jump = line_up(&up_jumped, &rec, &s);
    assert_eq!(after_upload_jump.offset_ms, base.offset_ms);
    assert_eq!(after_upload_jump, base);

    // Jump both kindle_real_ms and start_real_ms by +1 h.
    let s_jumped = SessionTimes {
        start_real_ms: s.start_real_ms + 3_600_000,
        ..s.clone()
    };
    let after_both_jump = line_up(&up_jumped, &rec, &s_jumped);
    assert_eq!(after_both_jump.offset_ms, base.offset_ms);
    assert_eq!(after_both_jump, base);
}
