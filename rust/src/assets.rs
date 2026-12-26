//! assets: what the C build generates into build/gen/ with xxd -i (../Makefile), here taken with
//! include_bytes!, which embeds the files' bytes exactly as xxd does (no NUL added; the C reads
//! each with its _len). The catalogs' table comes from build.rs (po/*.mo in name order).
//!
//!   build/gen/fonts.c          FONT_* (font.rs draws them, httpd.rs serves them as /font/<name>.ttf;
//!                              the Classic fonts, FONTS_CLASSIC in ../Makefile, are the Rust build's)
//!   build/gen/eraser_sample.c  ERASER_SAMPLE (erasersample.h; pensettings.rs's practice ink)
//!   build/gen/web.c            WEB_* (httpd.rs serves the share studio and Live view inline)
//!   build/gen/l10n.c           I18N_CATALOGS (i18n.rs)

// ../Makefile's FONTS, in its order.
pub static FONT_TERMINESS_REGULAR: &[u8] = include_bytes!("../../assets/TerminessNerdFontMono-Regular.ttf");
pub static FONT_TERMINESS_BOLD: &[u8] = include_bytes!("../../assets/TerminessNerdFontMono-Bold.ttf");
pub static FONT_JACQUARD24: &[u8] = include_bytes!("../../assets/Jacquard24-Regular.ttf");
pub static FONT_JERSEY10: &[u8] = include_bytes!("../../assets/Jersey10-Regular.ttf");
pub static FONT_DOTGOTHIC16: &[u8] = include_bytes!("../../assets/DotGothic16-Regular.ttf");
// ../Makefile's FONTS_CLASSIC, in its order: the families the Font sheet offers for Classic (2.1).
pub static FONT_ATKINSON_REGULAR: &[u8] = include_bytes!("../../assets/AtkinsonHyperlegibleNext-Regular.ttf");
pub static FONT_ATKINSON_BOLD: &[u8] = include_bytes!("../../assets/AtkinsonHyperlegibleNext-Bold.ttf");
pub static FONT_NOTO_SANS_REGULAR: &[u8] = include_bytes!("../../assets/NotoSans-Regular.ttf");
pub static FONT_NOTO_SANS_BOLD: &[u8] = include_bytes!("../../assets/NotoSans-Bold.ttf");
pub static FONT_LITERATA_REGULAR: &[u8] = include_bytes!("../../assets/Literata-Regular.ttf");
pub static FONT_LITERATA_BOLD: &[u8] = include_bytes!("../../assets/Literata-Bold.ttf");
// Ask's answer pages (ai_script.rs): Noto Naskh Arabic Regular v2.021, the static unhinted TTF of the notofonts/arabic
// release (https://github.com/notofonts/arabic/releases, tag v2.021, unhinted/ttf; SIL OFL 1.1, assets/NotoNaskhArabic-OFL-1.1.txt). Drawn only through ai_script.rs; not a font the Font sheet offers.
pub static FONT_NOTO_NASKH_ARABIC: &[u8] = include_bytes!("../../assets/NotoNaskhArabic-Regular.ttf");
// fork: Ask — answer-page formulas (ai_mathfont.rs): STIX Two Math 2.13, from Google Fonts' repository (ofl/stixtwomath at
// 823468bd), subset by tools/fonts_classic.py (SIL OFL 1.1, assets/STIXTwoMath-OFL-1.1.txt). Not a font the Font sheet offers.
pub static FONT_STIX_TWO_MATH: &[u8] = include_bytes!("../../assets/STIXTwoMath-Regular.ttf");

/// The licenses of the fonts the share pages use, the texts the release ships in app/licenses, one
/// after another: httpd.rs serves them as /font/licenses.txt beside the fonts (Rust only).
/// Terminess's icons are Material Design Icons under the Apache License 2.0, whose text must go
/// with every copy; Terminus, Jacquard 24, Jersey 10 and the Classic fonts are under the SIL Open
/// Font License 1.1.
pub static FONT_LICENSES: &str = concat!(
    "The licenses of the fonts Grimoire's share pages use (/font/terminess.ttf, terminess-bold.ttf,\n",
    "jacquard24.ttf, jersey10.ttf, and in Classic the font picked in Settings: atkinson.ttf,\n",
    "noto-sans.ttf or literata.ttf and its -bold): Terminess, a subset of Nerd Fonts' Terminess Nerd\n",
    "Font Mono (Terminus), under the SIL Open Font License 1.1, with Material Design Icons inside it\n",
    "under the Apache License 2.0; Jacquard 24, Jersey 10, Atkinson Hyperlegible Next, Noto Sans and\n",
    "Literata under the SIL Open Font License 1.1 (the last three subsets of Google Fonts' releases).\n",
    "\n\n---------- Terminess-OFL-1.1.txt ----------\n\n",
    include_str!("../../assets/Terminess-OFL-1.1.txt"),
    "\n\n\n---------- MaterialDesignIcons-LICENSE.txt ----------\n\n",
    include_str!("../../assets/MaterialDesignIcons-LICENSE.txt"),
    "\n\n---------- MaterialDesignIcons-Apache-2.0.txt ----------\n",
    include_str!("../../assets/MaterialDesignIcons-Apache-2.0.txt"),
    "\n\n---------- Jacquard24-OFL-1.1.txt ----------\n\n",
    include_str!("../../assets/Jacquard24-OFL-1.1.txt"),
    "\n\n---------- Jersey10-OFL-1.1.txt ----------\n\n",
    include_str!("../../assets/Jersey10-OFL-1.1.txt"),
    "\n\n---------- AtkinsonHyperlegibleNext-OFL-1.1.txt ----------\n\n",
    include_str!("../../assets/AtkinsonHyperlegibleNext-OFL-1.1.txt"),
    "\n\n---------- NotoSans-OFL-1.1.txt ----------\n\n",
    include_str!("../../assets/NotoSans-OFL-1.1.txt"),
    "\n\n---------- Literata-OFL-1.1.txt ----------\n\n",
    include_str!("../../assets/Literata-OFL-1.1.txt"),
);

/// The maintainer's handwritten eraser practice, kept as strokes rather than a flat picture
/// (assets/eraser-sample.qpg; the C's grimoire_eraser_sample).
pub static ERASER_SAMPLE: &[u8] = include_bytes!("../../assets/eraser-sample.qpg");

/// The stickers that come with Grimoire (2.4, issue #470; stickers.rs sticker_defaults_at_start): pixel art pieces the
/// maintainer drew, each a sticker file as Save sticker writes one (docs/FORMAT.md, Stickers), with its set and the
/// name it is written under (its file's, as the maintainer gave it, in every language), in the order they are written.
/// The set is the version that first gave it: 1 for 2.4's five. Stickers added later go in a higher set, and a start
/// writes only those of a set higher than the data root's record, so one of an earlier set never comes back. Rust only.
pub static STICKERS: [(i64, &str, &[u8]); 5] = [
    (1, "Apple", include_bytes!("../../assets/stickers/Apple.qpg")),
    (1, "Eye", include_bytes!("../../assets/stickers/Eye.qpg")),
    (1, "Flower Pot", include_bytes!("../../assets/stickers/Flower Pot.qpg")),
    (1, "Fountain Pen", include_bytes!("../../assets/stickers/Fountain Pen.qpg")),
    (1, "Guitar", include_bytes!("../../assets/stickers/Guitar.qpg")),
];

// ../Makefile's WEB, in its order: the share studio's page and Live view's, served inline by httpd.c.
pub static WEB_STUDIO_JS: &[u8] = include_bytes!("../../web/studio.js");
pub static WEB_STUDIO_CSS: &[u8] = include_bytes!("../../web/studio.css");
pub static WEB_DOWNLOAD_JS: &[u8] = include_bytes!("../../web/download.js");
pub static WEB_LIVE_JS: &[u8] = include_bytes!("../../web/live.js");
pub static WEB_LIVE_CSS: &[u8] = include_bytes!("../../web/live.css");
/// The Share page's Send a PDF box (issue #175; Rust only, so not in ../Makefile's WEB).
pub static WEB_UPLOAD_JS: &[u8] = include_bytes!("../../web/upload.js");
pub static WEB_UPLOAD_AUDIO_JS: &[u8] = include_bytes!("../../web/upload_audio.js"); // fork: Sessions

// The catalogs of po/*.mo (build.rs writes the table).
include!(concat!(env!("OUT_DIR"), "/l10n.rs"));

#[cfg(test)]
mod tests {
    #[test]
    fn embedded_as_the_files() {
        let top = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
        assert_eq!(super::FONT_JERSEY10, &std::fs::read(format!("{top}/assets/Jersey10-Regular.ttf")).unwrap()[..]);
        assert_eq!(super::FONT_LITERATA_BOLD, &std::fs::read(format!("{top}/assets/Literata-Bold.ttf")).unwrap()[..]);
        assert_eq!(super::WEB_LIVE_JS, &std::fs::read(format!("{top}/web/live.js")).unwrap()[..]);
        assert!(super::I18N_CATALOGS.iter().any(|c| c.code == "es"));
    }

    #[test]
    fn the_font_licenses_are_the_shipped_texts() {
        let top = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
        let mut at = 0;
        for name in ["Terminess-OFL-1.1.txt", "MaterialDesignIcons-LICENSE.txt", "MaterialDesignIcons-Apache-2.0.txt",
                     "Jacquard24-OFL-1.1.txt", "Jersey10-OFL-1.1.txt", "AtkinsonHyperlegibleNext-OFL-1.1.txt",
                     "NotoSans-OFL-1.1.txt", "Literata-OFL-1.1.txt"] {
            let text = std::fs::read_to_string(format!("{top}/assets/{name}")).unwrap();
            let found = super::FONT_LICENSES[at..].find(&text).unwrap_or_else(|| panic!("{name} is not in FONT_LICENSES"));
            at += found + text.len();
        }
    }
}
