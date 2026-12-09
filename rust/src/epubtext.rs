//! EPUB import: the notebook's text layer, epubtext.ini (fork: EPUB import).
//!
//! An imported EPUB's pages are pictures, but the book had text: the worker hands each page's plain text back
//! (epubwork.rs, TEXT) and the import keeps it beside notebook.ini as one line a page, `<page>=<text>`, with
//! `\` written `\\` and a line break `\n`. Ask sends it as the whole book's text when there is no source PDF
//! (ai_context.rs). Pages are the notebook's page numbers from 1, as imported.

/// The file in the notebook's folder.
pub const EPUBTEXT_FILE: &str = "epubtext.ini";
/// The most text a notebook keeps (a long novel is 1 to 2 MB).
pub const EPUBTEXT_MAX: usize = 8 << 20;
/// The most of it one Ask request carries (about 300k tokens: a long novel, at roughly the cost of a PDF book).
pub const EPUB_ASK_TEXT_MAX: usize = 1200 << 10;

/// The file's text for (page, text) pairs.
pub fn epubtext_ini(pages: &[(u32, String)]) -> String {
    let mut out = String::new();
    for (p, t) in pages {
        out.push_str(&format!("{p}="));
        for c in t.chars() {
            match c {
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => {}
                c => out.push(c),
            }
        }
        out.push('\n');
    }
    out
}

/// The pairs back from the file's text (lines that do not read are skipped).
pub fn epubtext_parse(s: &str) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    for line in s.lines() {
        let Some((p, t)) = line.split_once('=') else { continue };
        let Ok(p) = p.parse::<u32>() else { continue };
        let mut text = String::with_capacity(t.len());
        let mut esc = false;
        for c in t.chars() {
            match (esc, c) {
                (false, '\\') => esc = true,
                (true, 'n') => {
                    text.push('\n');
                    esc = false;
                }
                (true, c) => {
                    text.push(c);
                    esc = false;
                }
                (false, c) => text.push(c),
            }
        }
        out.push((p, text));
    }
    out
}

/// The notebook's whole text, pages in order and marked, when it has a text layer (an imported EPUB).
pub fn whole_text(nb_dir: &str) -> Option<String> {
    let path = format!("{nb_dir}/{EPUBTEXT_FILE}");
    let md = std::fs::metadata(&path).ok()?;
    if !md.is_file() || md.len() as usize > EPUBTEXT_MAX * 2 {
        return None;
    }
    let pages = epubtext_parse(&std::fs::read_to_string(&path).ok()?);
    if pages.is_empty() {
        return None;
    }
    Some(pages.iter().map(|(p, t)| format!("[Page {p}]\n{t}\n")).collect::<Vec<_>>().join("\n"))
}
