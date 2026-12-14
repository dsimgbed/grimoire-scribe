//! Basic markdown in text notes (Rust only, issue #405, Phase 0): what a line of a note is (a heading, a list item,
//! a task with its box, a rule, a code fence or a line of code inside one, or plain text), where its markers are, its
//! **bold** parts and its `code` parts; what Enter carries on to the next line of a list; what a tap on a task's box
//! changes; and what Tab, Shift+Tab, Ctrl+B and Ctrl+I change (issue #453). The note stays plain markdown: the screen
//! styles each line as it is typed (textnote.rs), its markers kept on screen in a lighter gray, so what the caret
//! edits is always what is seen. Italic is not styled: no built-in family has an italic face (Ctrl+I types its
//! markers). Code is drawn in the fixed face (Terminess, whatever the font), and nothing inside a code fence is read
//! as markdown: a fence (three or more backticks or tildes) is open until a line of at least as many of the same
//! closes it, or to the note's end.

/// What a line is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Block {
    #[default]
    Plain,
    /// `#` to `######` and a space: the level
    Heading(u8),
    /// `- `, `* `, `+ `, or a number with `.` or `)` and a space
    Item,
    /// a list item whose text starts with `[ ]` or `[x]`: checked or not
    Task(bool),
    /// a thematic break: three or more of one of `-`, `*` and `_`, spaces between them or not, and nothing else
    /// (`* * *` is a rule, not a list item)
    Rule,
    /// a code fence's line: the one that opens a fence (three or more backticks or tildes, then its info string) or
    /// the one that closes it
    Fence,
    /// a line inside a code fence: code, no markdown
    Code,
}

/// A code fence open: its character (a backtick or a tilde) and how many of it opened it (a line of at least as many
/// closes it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fence {
    pub ch: u8,
    pub len: usize,
}

/// A line read as markdown: what it is, where its marker starts (after the leading white space) and ends (where the
/// line's own text starts, its space included), a task's box (`[`'s place), its bold parts, each the place of its
/// opening `**` and of its closing one, its code parts, each its opening run of backticks (where it starts, how
/// many) and the place of its closing run, and the code fence open after it (None outside any).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MdLine {
    pub block: Block,
    pub marker_start: usize,
    pub marker_end: usize,
    pub box_at: usize,
    pub bold: Vec<(usize, usize)>,
    pub code: Vec<(usize, usize, usize)>,
    pub fence: Option<Fence>,
}

/// A part of a line as drawn: plain or bold, a marker (drawn lighter) or a task's box (drawn as a box, its three
/// characters' width), code (in the fixed face, bold where what holds it is).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub bold: bool,
    pub marker: bool,
    pub boxed: bool,
    pub code: bool,
}

/// One replacement in a text: at a byte, so many bytes taken out and this put in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edit {
    pub at: usize,
    pub del: usize,
    pub ins: &'static str,
}

/// What Tab, Shift+Tab, Ctrl+B and Ctrl+I change: the replacements, from the text's end to its start (each place is
/// as the text was before any of them), and the selection after them, its anchor and its caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edits {
    pub edits: Vec<Edit>,
    pub anchor: usize,
    pub caret: usize,
}

/// One level of a list's indent (Tab), and what Shift+Tab takes away at most.
pub const INDENT: &str = "    ";

/// Where a list item's marker ends (its space included) at `i` in s, the marker being `-`, `*` or `+`, or one to
/// nine digits and `.` or `)`, followed by a space. None for anything else.
fn item_marker(s: &str, i: usize) -> Option<usize> {
    let b = s.as_bytes();
    let mut j = i;
    if matches!(b.get(j), Some(b'-' | b'*' | b'+')) {
        j += 1;
    } else {
        while j < b.len() && j - i < 9 && b[j].is_ascii_digit() {
            j += 1;
        }
        if j == i || !matches!(b.get(j), Some(b'.' | b')')) {
            return None;
        }
        j += 1;
    }
    (b.get(j) == Some(&b' ')).then_some(j + 1)
}

/// The code parts of s from `from` on: a run of backticks opens one, and the next run of exactly as many closes it
/// (a run with none to close it is plain text). Each is (where the opening run starts, how many backticks, where
/// the closing run starts). Linear in s: each run's next of the same length is found once.
fn code_spans(s: &str, from: usize) -> Vec<(usize, usize, usize)> {
    let b = s.as_bytes();
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut i = from;
    while let Some(k) = b[i..].iter().position(|&c| c == b'`') {
        let st = i + k;
        let n = b[st..].iter().take_while(|&&c| c == b'`').count();
        runs.push((st, n));
        i = st + n;
    }
    let mut out = Vec::new();
    if runs.len() < 2 {
        return out;
    }
    // each run's next run of the same length, found from the end
    let mut next = vec![usize::MAX; runs.len()];
    let mut last = std::collections::HashMap::new();
    for k in (0..runs.len()).rev() {
        if let Some(&j) = last.get(&runs[k].1) {
            next[k] = j;
        }
        last.insert(runs[k].1, k);
    }
    let mut k = 0;
    while k < runs.len() {
        match next[k] {
            usize::MAX => k += 1,
            j => {
                out.push((runs[k].0, runs[k].1, runs[j].0));
                k = j + 1;
            }
        }
    }
    out
}

/// The first `**` in s at or after `at` that is not inside a code part (code: in order, each its whole extent).
fn star_pair(s: &str, mut at: usize, code: &[(usize, usize)]) -> Option<usize> {
    loop {
        let o = s[at..].find("**").map(|k| at + k)?;
        // (a code part holding it: on past the part's end)
        let i = code.partition_point(|&(_, e)| e <= o);
        match code.get(i) {
            Some(&(cs, ce)) if cs <= o => at = ce,
            _ => return Some(o),
        }
    }
}

/// The bold parts of s from `from` on: `**` pairs, left to right, each holding text that neither starts nor ends
/// with white space (`** x **` and `****` are not bold), neither `**` inside a code part (`code`, each its whole
/// extent: code is code before it is bold).
fn bold_spans(s: &str, from: usize, code: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = from;
    while let Some(o) = star_pair(s, at, code) {
        let inner = o + 2;
        let Some(c) = star_pair(s, inner, code) else { break };
        let t = &s[inner..c];
        if t.is_empty() || t.starts_with(char::is_whitespace) || t.ends_with(char::is_whitespace) {
            // (not a pair: the closing one may open the next)
            at = if t.is_empty() { c + 2 } else { inner };
            continue;
        }
        out.push((o, c));
        at = c + 2;
    }
    out
}

/// Where a fence's run starts and how long it is, of `ch`, when s is one: no more than three spaces in, then three
/// or more backticks or tildes (`ch` None: either).
fn fence_run(s: &str, ch: Option<u8>) -> Option<(u8, usize, usize)> {
    let b = s.as_bytes();
    let lead = b.iter().take_while(|&&c| c == b' ').count();
    let c = *b.get(lead)?;
    if lead > 3 || !matches!(c, b'`' | b'~') || ch.is_some_and(|ch| ch != c) {
        return None;
    }
    let n = b[lead..].iter().take_while(|&&x| x == c).count();
    (n >= 3).then_some((c, lead, n))
}

/// Whether s (its leading white space at `lead`) is a rule: no more than three in, then three or more of one of `-`,
/// `*` and `_`, with spaces or tabs between them or not, and nothing else.
fn is_rule(s: &str, lead: usize) -> bool {
    let b = s.as_bytes();
    let Some(&c) = b.get(lead) else { return false };
    if lead > 3 || !matches!(c, b'-' | b'*' | b'_') {
        return false;
    }
    let mut n = 0;
    for &x in &b[lead..] {
        if x == c {
            n += 1;
        } else if x != b' ' && x != b'\t' {
            return false;
        }
    }
    n >= 3
}

/// What a line (no line break in it) is, as markdown, with no code fence open above it.
pub fn md_line(s: &str) -> MdLine {
    md_line_after(s, None)
}

/// What a line (no line break in it) is, as markdown, the code fence `open` above it (None for none): inside a fence
/// a line is code, or the fence that closes it, and nothing in it is markdown.
pub fn md_line_after(s: &str, open: Option<Fence>) -> MdLine {
    if let Some(f) = open {
        // a closing fence: as many of the fence's character or more, no more than three in, and nothing after
        let closes = fence_run(s, Some(f.ch)).is_some_and(|(_, lead, n)| n >= f.len && s[lead + n..].trim().is_empty());
        let block = if closes { Block::Fence } else { Block::Code };
        return MdLine { block, marker_end: s.len(), fence: (!closes).then_some(f), ..Default::default() };
    }
    let lead = s.len() - s.trim_start_matches([' ', '\t']).len();
    let b = s.as_bytes();
    let mut m = MdLine { marker_start: lead, marker_end: lead, ..Default::default() };
    // a fence that opens: its info string (what follows its run) holds no backtick when its run is of backticks
    if let Some((ch, lead, n)) = fence_run(s, None) {
        if ch == b'~' || !s[lead + n..].contains('`') {
            return MdLine { block: Block::Fence, marker_end: s.len(), fence: Some(Fence { ch, len: n }), ..Default::default() };
        }
    }
    // a heading: one to six #, then a space or the line's end, no more than three spaces in
    let hashes = b[lead..].iter().take_while(|&&c| c == b'#').count();
    if lead <= 3 && (1..=6).contains(&hashes) && matches!(b.get(lead + hashes), None | Some(b' ')) {
        m.block = Block::Heading(hashes as u8);
        m.marker_end = (lead + hashes + 1).min(s.len());
    } else if is_rule(s, lead) {
        // (before a list item: `* * *` and `- - -` are rules)
        m.block = Block::Rule;
        m.marker_end = s.len();
        return m;
    } else if let Some(e) = item_marker(s, lead) {
        m.block = Block::Item;
        m.marker_end = e;
        let rest = &b[e..];
        if rest.len() >= 3 && rest[0] == b'[' && rest[2] == b']' && matches!(rest[1], b' ' | b'x' | b'X') && matches!(rest.get(3), None | Some(b' ')) {
            m.block = Block::Task(rest[1] != b' ');
            m.box_at = e;
            m.marker_end = (e + 4).min(s.len());
        }
    }
    m.code = code_spans(s, m.marker_end);
    let extents: Vec<(usize, usize)> = m.code.iter().map(|&(o, n, c)| (o, c + n)).collect();
    m.bold = bold_spans(s, m.marker_end, &extents);
    m
}

impl MdLine {
    /// The line's parts in order, from its start to its end (len): the leading white space plain, the marker, a task's
    /// box, the text, each bold part's `**` markers and its bold text, each code part's backticks (markers) and its
    /// code. A heading's text is bold throughout. A rule and a fence are markers throughout (a fence in the fixed
    /// face), a line of code is code throughout.
    pub fn spans(&self, len: usize) -> Vec<Span> {
        let heading = matches!(self.block, Block::Heading(_));
        let mut out = Vec::new();
        let mut push = |start: usize, end: usize, bold: bool, marker: bool, boxed: bool, code: bool| {
            if end > start {
                out.push(Span { start, end, bold, marker, boxed, code });
            }
        };
        match self.block {
            Block::Fence => {
                push(0, len, false, true, false, true);
                return out;
            }
            Block::Code => {
                push(0, len, false, false, false, true);
                return out;
            }
            _ => {}
        }
        push(0, self.marker_start, false, false, false, false);
        if let Block::Task(_) = self.block {
            push(self.marker_start, self.box_at, false, true, false, false);
            push(self.box_at, self.box_at + 3, false, false, true, false);
            push(self.box_at + 3, self.marker_end, false, true, false, false);
        } else {
            push(self.marker_start, self.marker_end, heading, true, false, false);
        }
        // the text from `at` to `to`, bold or not, with the code parts that start in it
        let mut code = self.code.iter().peekable();
        let mut text = |push: &mut dyn FnMut(usize, usize, bool, bool, bool, bool), mut at: usize, to: usize, bold: bool| {
            while let Some(&&(o, n, c)) = code.peek().filter(|&&&(o, _, _)| o < to) {
                code.next();
                push(at, o, bold, false, false, false);
                push(o, o + n, bold, true, false, true);
                push(o + n, c, bold, false, false, true);
                push(c, c + n, bold, true, false, true);
                at = c + n;
            }
            push(at, to, bold, false, false, false);
        };
        let mut at = self.marker_end;
        for &(o, c) in &self.bold {
            text(&mut push, at, o, heading);
            push(o, o + 2, heading, true, false, false);
            text(&mut push, o + 2, c, true);
            push(c, c + 2, heading, true, false, false);
            at = c + 2;
        }
        text(&mut push, at, len, heading);
        out
    }
}

/// What Enter does on a list line: carry the marker on to the new line, or end the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Enter {
    /// a plain line break
    Plain,
    /// a line break and then this marker (the same indent and bullet, the next number, an empty box)
    Continue(String),
    /// the item is empty: its marker goes, and no line break is typed (Enter on an empty item ends the list)
    End,
}

/// What Enter does at byte `caret` of line s, the code fence `open` above it: on a list item or a task with the caret
/// after its marker, the next line starts with the same marker (a number one more, a box unchecked); on an item that
/// holds nothing but its marker, the marker goes. Anywhere else, inside a code fence too, a plain line break.
pub fn md_enter(s: &str, caret: usize, open: Option<Fence>) -> Enter {
    let m = md_line_after(s, open);
    if !matches!(m.block, Block::Item | Block::Task(_)) || caret < m.marker_end {
        return Enter::Plain;
    }
    if s[m.marker_end..].trim().is_empty() {
        return Enter::End;
    }
    let indent = &s[..m.marker_start];
    let mark = &s[m.marker_start..];
    let bullet = match mark.as_bytes()[0] {
        c @ (b'-' | b'*' | b'+') => (c as char).to_string(),
        _ => {
            let digits = mark.bytes().take_while(u8::is_ascii_digit).count();
            let n: u64 = mark[..digits].parse().unwrap_or(0);
            format!("{}{}", n.saturating_add(1), &mark[digits..digits + 1])
        }
    };
    let task = if matches!(m.block, Block::Task(_)) { "[ ] " } else { "" };
    Enter::Continue(format!("{indent}{bullet} {task}"))
}

/// A tap on a task's box: the byte to change (the one between its brackets) and what it becomes, `x` for an empty box
/// and a space for a checked one. None on any other line.
pub fn md_toggle(s: &str) -> Option<(usize, &'static str)> {
    match md_line(s).block {
        Block::Task(done) => Some((md_line(s).box_at + 1, if done { " " } else { "x" })),
        _ => None,
    }
}

/// The lines of text that the selection anchor..caret touches: each line's start and end (its line break not in it).
/// A selection that ends at a line's start leaves that line out; a caret alone touches its own line.
fn lines_touched(text: &str, anchor: usize, caret: usize) -> Vec<(usize, usize)> {
    let (s, e) = (anchor.min(caret), anchor.max(caret));
    let e = if e > s && text[..e].ends_with('\n') { e - 1 } else { e };
    let mut out = Vec::new();
    let mut ls = text[..s].rfind('\n').map_or(0, |i| i + 1);
    loop {
        let le = text[ls..].find('\n').map_or(text.len(), |i| ls + i);
        out.push((ls, le));
        if le >= e || le >= text.len() {
            break;
        }
        ls = le + 1;
    }
    out
}

/// Tab (`out` false) or Shift+Tab on the lines the selection anchor..caret touches (the caret's own line with
/// nothing selected): Tab puts INDENT at the start of each that is not empty, Shift+Tab takes from each a tab or up to
/// INDENT's spaces at its start. The selection follows its text. None when nothing changes.
pub fn md_indent(text: &str, anchor: usize, caret: usize, out: bool) -> Option<Edits> {
    let mut edits = Vec::new();
    for (ls, le) in lines_touched(text, anchor, caret) {
        let line = &text[ls..le];
        if !out && !line.is_empty() {
            edits.push(Edit { at: ls, del: 0, ins: INDENT });
        } else if out {
            let n = if line.starts_with('\t') { 1 } else { line.bytes().take(INDENT.len()).take_while(|&c| c == b' ').count() };
            if n > 0 {
                edits.push(Edit { at: ls, del: n, ins: "" });
            }
        }
    }
    if edits.is_empty() {
        return None;
    }
    // (an end at or after a line's start goes along with its text; one inside what is taken away goes to its start)
    let follow = |x: usize| -> usize {
        let mut y = x as i64;
        for ed in &edits {
            if x >= ed.at + ed.del {
                y += ed.ins.len() as i64 - ed.del as i64;
            } else if x > ed.at {
                y -= (x - ed.at) as i64;
            }
        }
        y as usize
    };
    let (anchor, caret) = (follow(anchor), follow(caret));
    edits.reverse();
    Some(Edits { edits, anchor, caret })
}

/// How many `*` there are in s just before `at` (back to `lo`) and just after `end` (up to `hi`).
fn stars_around(s: &str, at: usize, end: usize, lo: usize, hi: usize) -> (usize, usize) {
    let b = s.as_bytes();
    let l = b[lo..at].iter().rev().take_while(|&&c| c == b'*').count();
    let r = b[end..hi].iter().take_while(|&&c| c == b'*').count();
    (l, r)
}

/// Whether runs of l and r stars hold an emphasis of `mark`: bold (`**`) two or more on each side, italic (`*`) one or
/// three (`***` is both).
fn holds(mark: &str, l: usize, r: usize) -> bool {
    if mark.len() == 2 {
        l >= 2 && r >= 2
    } else {
        matches!(l, 1 | 3) && matches!(r, 1 | 3)
    }
}

/// Ctrl+B (`mark` `**`) or Ctrl+I (`*`) on the selection anchor..caret. With text selected, each line's part of it
/// (past a list's or a heading's marker, its white space at either end left out, as emphasis must hold none there)
/// is wrapped in the marks, or, when every part already is (the marks just outside it, or the first and last of it),
/// unwrapped; the selection stays on the text. With nothing selected the marks go in as a pair, the caret between,
/// and an empty pair around the caret goes. None when nothing changes.
pub fn md_emphasis(text: &str, anchor: usize, caret: usize, mark: &'static str) -> Option<Edits> {
    let m = mark.len();
    let pair: &'static str = if m == 2 { "****" } else { "**" };
    if anchor == caret {
        let (ls, le) = lines_touched(text, caret, caret)[0];
        let (l, r) = stars_around(text, caret, caret, ls, le);
        if holds(mark, l, r) && (m == 1 || (l == 2 && r == 2)) {
            let edits = vec![Edit { at: caret, del: m, ins: "" }, Edit { at: caret - m, del: m, ins: "" }];
            return Some(Edits { edits, anchor: caret - m, caret: caret - m });
        }
        return Some(Edits { edits: vec![Edit { at: caret, del: 0, ins: pair }], anchor: caret + m, caret: caret + m });
    }
    let (s, e) = (anchor.min(caret), anchor.max(caret));
    // each line's part: (start, end, how it is wrapped now: 0 not, 1 by its own first and last, 2 by what is around it)
    let mut parts = Vec::new();
    for (ls, le) in lines_touched(text, s, e) {
        let line = &text[ls..le];
        let mut a = s.max(ls);
        let ml = md_line(line);
        if !matches!(ml.block, Block::Plain | Block::Code | Block::Fence) {
            a = a.max(ls + ml.marker_end);
        }
        let b = e.min(le).max(a);
        let part = &text[a..b];
        let a = a + (part.len() - part.trim_start().len());
        let b = b - (part.len() - part.trim_end().len());
        if a >= b {
            continue;
        }
        let p = &text[a..b];
        let (il, ir) = (p.bytes().take_while(|&c| c == b'*').count(), p.bytes().rev().take_while(|&c| c == b'*').count());
        let (ol, or) = stars_around(text, a, b, ls, le);
        let how = if b - a > 2 * m && il < b - a && holds(mark, il, ir) {
            1
        } else if holds(mark, ol, or) {
            2
        } else {
            0
        };
        parts.push((a, b, how));
    }
    if parts.is_empty() {
        return None;
    }
    let unwrap = parts.iter().all(|&(_, _, how)| how != 0);
    let mut edits = Vec::new();
    let mut shift: i64 = 0;
    let (mut first, mut last) = (0usize, 0usize);
    for (k, &(a, b, how)) in parts.iter().enumerate() {
        let (na, nb) = match (unwrap, how) {
            (true, 1) => {
                edits.push(Edit { at: a, del: m, ins: "" });
                edits.push(Edit { at: b - m, del: m, ins: "" });
                (a as i64 + shift, b as i64 - 2 * m as i64 + shift)
            }
            (true, _) => {
                edits.push(Edit { at: a - m, del: m, ins: "" });
                edits.push(Edit { at: b, del: m, ins: "" });
                (a as i64 - m as i64 + shift, b as i64 - m as i64 + shift)
            }
            (false, 0) => {
                edits.push(Edit { at: a, del: 0, ins: mark });
                edits.push(Edit { at: b, del: 0, ins: mark });
                (a as i64 + m as i64 + shift, b as i64 + m as i64 + shift)
            }
            // (wrapping: a part that already is stays as it is)
            (false, _) => (a as i64 + shift, b as i64 + shift),
        };
        shift = match (unwrap, how) {
            (true, _) => shift - 2 * m as i64,
            (false, 0) => shift + 2 * m as i64,
            _ => shift,
        };
        if k == 0 {
            first = na as usize;
        }
        last = nb as usize;
    }
    edits.reverse();
    let (anchor, caret) = if caret >= anchor { (first, last) } else { (last, first) };
    Some(Edits { edits, anchor, caret })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_need_a_space_and_at_most_six_hashes() {
        assert_eq!(md_line("# Title").block, Block::Heading(1));
        assert_eq!(md_line("### Sub").block, Block::Heading(3));
        assert_eq!(md_line("###").block, Block::Heading(3));
        assert_eq!(md_line("#hashtag").block, Block::Plain);
        assert_eq!(md_line("####### seven").block, Block::Plain);
        assert_eq!(md_line("   # three in").block, Block::Heading(1));
        assert_eq!(md_line("    # four in").block, Block::Plain);
        let m = md_line("## Two");
        assert_eq!((m.marker_start, m.marker_end), (0, 3));
    }

    #[test]
    fn list_items_take_bullets_and_numbers() {
        for s in ["- a", "* a", "+ a", "1. a", "12) a", "  - nested"] {
            assert_eq!(md_line(s).block, Block::Item, "{s}");
        }
        for s in ["-a", "1.a", "x. a", "1234567890. a", "--- rule"] {
            assert_eq!(md_line(s).block, Block::Plain, "{s}");
        }
        let m = md_line("  10. ten");
        assert_eq!((m.marker_start, m.marker_end), (2, 6));
    }

    #[test]
    fn a_task_is_an_item_with_a_box() {
        let m = md_line("- [ ] milk");
        assert_eq!((m.block, m.box_at, m.marker_end), (Block::Task(false), 2, 6));
        assert_eq!(md_line("- [x] done").block, Block::Task(true));
        assert_eq!(md_line("* [X] done").block, Block::Task(true));
        assert_eq!(md_line("- [ ]").block, Block::Task(false));
        assert_eq!(md_line("- [y] no").block, Block::Item);
        assert_eq!(md_line("- [ ]x").block, Block::Item);
    }

    #[test]
    fn bold_pairs_hold_text_that_does_not_start_or_end_with_space() {
        assert_eq!(md_line("a **b** c").bold, [(2, 5)]);
        assert_eq!(md_line("**one** and **two**").bold, [(0, 5), (12, 17)]);
        assert!(md_line("a ** b ** c").bold.is_empty());
        assert!(md_line("****").bold.is_empty());
        assert!(md_line("**open").bold.is_empty());
        // the marker of a list item is no bold opener
        assert_eq!(md_line("* **x**").bold, [(2, 5)]);
        assert_eq!(md_line("**ä** ñ").bold, [(0, 4)]);
    }

    #[test]
    fn spans_cover_the_line_in_order() {
        let s = "- [x] buy **milk** now";
        let sp = md_line(s).spans(s.len());
        assert_eq!(sp.first().unwrap().start, 0);
        assert_eq!(sp.last().unwrap().end, s.len());
        for w in sp.windows(2) {
            assert_eq!(w[0].end, w[1].start);
        }
        let boxed: Vec<&str> = sp.iter().filter(|p| p.boxed).map(|p| &s[p.start..p.end]).collect();
        assert_eq!(boxed, ["[x]"]);
        let bold: Vec<&str> = sp.iter().filter(|p| p.bold).map(|p| &s[p.start..p.end]).collect();
        assert_eq!(bold, ["milk"]);
        let markers: Vec<&str> = sp.iter().filter(|p| p.marker).map(|p| &s[p.start..p.end]).collect();
        assert_eq!(markers, ["- ", " ", "**", "**"]);
        // a heading is bold throughout, its marker too
        let h = "## Big **b**";
        let sp = md_line(h).spans(h.len());
        assert!(sp.iter().all(|p| p.bold));
        assert_eq!(md_line("").spans(0), []);
    }

    #[test]
    fn enter_carries_the_marker_on_and_ends_an_empty_item() {
        assert_eq!(md_enter("- one", 5, None), Enter::Continue("- ".into()));
        assert_eq!(md_enter("  * one", 7, None), Enter::Continue("  * ".into()));
        assert_eq!(md_enter("9. nine", 7, None), Enter::Continue("10. ".into()));
        assert_eq!(md_enter("3) c", 4, None), Enter::Continue("4) ".into()));
        assert_eq!(md_enter("- [x] done", 10, None), Enter::Continue("- [ ] ".into()));
        assert_eq!(md_enter("- ", 2, None), Enter::End);
        assert_eq!(md_enter("- [ ] ", 6, None), Enter::End);
        assert_eq!(md_enter("plain", 5, None), Enter::Plain);
        assert_eq!(md_enter("# Head", 6, None), Enter::Plain);
        // the caret inside the marker: a plain break
        assert_eq!(md_enter("- one", 1, None), Enter::Plain);
        // inside a code fence, and on a fence, a plain break
        let open = Some(Fence { ch: b'`', len: 3 });
        assert_eq!(md_enter("- one", 5, open), Enter::Plain);
        assert_eq!(md_enter("```", 3, None), Enter::Plain);
    }

    #[test]
    fn a_tap_on_a_box_flips_the_byte_between_its_brackets() {
        assert_eq!(md_toggle("- [ ] a"), Some((3, "x")));
        assert_eq!(md_toggle("  - [x] a"), Some((5, " ")));
        assert_eq!(md_toggle("- a"), None);
    }

    /// The edits applied in their order (each place as the text was before any of them: from its end to its start).
    fn applied(text: &str, e: &Edits) -> String {
        let mut t = text.to_string();
        for w in e.edits.windows(2) {
            assert!(w[0].at >= w[1].at + w[1].del, "{:?}", e.edits);
        }
        for ed in &e.edits {
            t.replace_range(ed.at..ed.at + ed.del, ed.ins);
        }
        t
    }

    #[test]
    fn rules_are_three_of_one_mark_and_nothing_else() {
        for s in ["---", "***", "___", "* * *", "- - -", "  _ _ _", "-----", "*\t*\t*", "---  "] {
            let m = md_line(s);
            assert_eq!(m.block, Block::Rule, "{s:?}");
            assert_eq!(m.marker_end, s.len(), "{s:?}");
            assert!(m.bold.is_empty() && m.code.is_empty());
        }
        for s in ["--", "* *", "--- rule", "*-*", "    ---", "-- x", "* * x"] {
            assert_ne!(md_line(s).block, Block::Rule, "{s:?}");
        }
        // a rule's marks are markers throughout, after its indent
        let sp = md_line(" * * *").spans(6);
        assert_eq!(sp.len(), 2);
        assert!(!sp[0].marker && sp[1].marker && (sp[1].start, sp[1].end) == (1, 6));
        // a rule comes before a list item (`* * *`), but an item with more than the marks in it is one
        assert_eq!(md_line("- x -").block, Block::Item);
        assert_eq!(md_line("- - -").block, Block::Rule);
    }

    #[test]
    fn a_code_fence_holds_lines_that_are_not_markdown() {
        // each line read with the fence open above it, as the layout reads them
        let lines = ["# Title", "```rust", "# not a heading", "- not an item", "**not bold** `x`", "``", "````", "- [ ] a task", "~~~~ py", "~~~", "~~~~", "- after"];
        let mut open = None;
        let mut got = Vec::new();
        for l in lines {
            let m = md_line_after(l, open);
            open = m.fence;
            got.push(m.block);
        }
        use Block::*;
        assert_eq!(got, [Heading(1), Fence, Code, Code, Code, Code, Fence, Task(false), Fence, Code, Fence, Item]);
        // a closing fence: as many of the same mark or more, nothing after it, no more than three in
        let f = Some(super::Fence { ch: b'`', len: 4 });
        assert_eq!(md_line_after("```", f).block, Code);
        assert_eq!(md_line_after("   `````  ", f).block, Fence);
        assert_eq!(md_line_after("```` x", f).block, Code);
        assert_eq!(md_line_after("~~~~", f).block, Code);
        assert_eq!(md_line_after("    ````", f).block, Code);
        assert_eq!(md_line_after("````", f).fence, None);
        assert_eq!(md_line_after("x", f).fence, f);
        // an opening fence: three or more, its info string free of backticks when its run is of them
        assert_eq!(md_line("```").fence, Some(super::Fence { ch: b'`', len: 3 }));
        assert_eq!(md_line("``` a`b").block, Plain);
        assert_eq!(md_line("~~~ a`b").block, Fence);
        assert_eq!(md_line("``").block, Plain);
        assert_eq!(md_line("    ```").block, Plain);
        // drawn: a fence a marker in the fixed face, code in the fixed face, nothing else in either
        let sp = md_line("```js").spans(5);
        assert_eq!(sp, [Span { start: 0, end: 5, marker: true, code: true, ..Default::default() }]);
        let sp = md_line_after("  # x", Some(super::Fence { ch: b'~', len: 3 })).spans(5);
        assert_eq!(sp, [Span { start: 0, end: 5, code: true, ..Default::default() }]);
        assert_eq!(md_line_after("", Some(super::Fence { ch: b'~', len: 3 })).spans(0), []);
    }

    #[test]
    fn code_spans_close_on_a_run_as_long_and_come_before_bold() {
        assert_eq!(md_line("a `b` c").code, [(2, 1, 4)]);
        assert_eq!(md_line("``a`b`` and `c`").code, [(0, 2, 5), (12, 1, 14)]);
        assert!(md_line("`open").code.is_empty());
        assert_eq!(md_line("`` x ` y").code, []);
        // a run with none of its length after it is text, and the runs after it pair as they would
        assert_eq!(md_line("``` `a` ``").code, [(4, 1, 6)]);
        // no bold inside code, bold around it
        let m = md_line("`**x**`");
        assert!(m.bold.is_empty());
        let m = md_line("**a `b` c**");
        assert_eq!((m.bold.clone(), m.code.clone()), (vec![(0, 9)], vec![(4, 1, 6)]));
        // a `**` in code closes nothing
        assert!(md_line("**a `b** c`").bold.is_empty());
        // a list's marker is no code: code starts after it
        assert_eq!(md_line("- `x`").code, [(2, 1, 4)]);
        let s = "- **a `b` c** `d`";
        let sp = md_line(s).spans(s.len());
        for w in sp.windows(2) {
            assert_eq!(w[0].end, w[1].start);
        }
        assert_eq!(sp.last().unwrap().end, s.len());
        let code: Vec<(&str, bool, bool)> = sp.iter().filter(|p| p.code).map(|p| (&s[p.start..p.end], p.bold, p.marker)).collect();
        assert_eq!(code, [("`", true, true), ("b", true, false), ("`", true, true), ("`", false, true), ("d", false, false), ("`", false, true)]);
        // as long as a text may be, in bounded time: runs of every length, none closed
        let mut long = String::new();
        let mut n = 1;
        while long.len() < 200_000 {
            long.push_str(&"`".repeat(n));
            long.push('a');
            n += 1;
        }
        let t = std::time::Instant::now();
        assert!(md_line(&long).code.is_empty());
        assert!(t.elapsed().as_secs() < 5, "{:?}", t.elapsed());
    }

    #[test]
    fn tab_and_shift_tab_indent_and_outdent_the_lines_touched() {
        let t = "- a\n- b\n\nplain\n";
        // the caret alone: its line, the caret along with its text
        let e = md_indent(t, 2, 2, false).unwrap();
        assert_eq!(applied(t, &e), "    - a\n- b\n\nplain\n");
        assert_eq!((e.anchor, e.caret), (6, 6));
        // a selection from the first line into the fourth: each line but the empty one; a selection from a line's
        // start begins after the indent, so it holds the same text
        let e = md_indent(t, 0, 11, false).unwrap();
        assert_eq!(applied(t, &e), "    - a\n    - b\n\n    plain\n");
        assert_eq!((e.anchor, e.caret), (4, 23));
        // a selection that ends at a line's start leaves that line out
        let e = md_indent(t, 0, 4, false).unwrap();
        assert_eq!(applied(t, &e), "    - a\n- b\n\nplain\n");
        assert_eq!((e.anchor, e.caret), (4, 8));
        // back the other way: the caret first
        let e = md_indent(t, 5, 1, false).unwrap();
        assert_eq!((e.anchor, e.caret), (13, 5));
        // Shift+Tab: up to four spaces, or one tab; an end inside what goes goes to the line's start
        let t = "      - a\n\t- b\n  c\nd";
        let e = md_indent(t, 3, 18, true).unwrap();
        assert_eq!(applied(t, &e), "  - a\n- b\nc\nd");
        assert_eq!((e.anchor, e.caret), (0, 11));
        let e = md_indent(t, 1, 1, true).unwrap();
        assert_eq!((applied(t, &e).as_str(), e.caret), ("  - a\n\t- b\n  c\nd", 0));
        // nothing to take away, an empty line to indent: nothing
        assert_eq!(md_indent("d", 1, 1, true), None);
        assert_eq!(md_indent("a\n\nb", 2, 2, false), None);
    }

    #[test]
    fn ctrl_b_and_ctrl_i_wrap_and_unwrap_the_selection() {
        let t = "say hello there";
        // wrapped, the selection on the text
        let e = md_emphasis(t, 4, 9, "**").unwrap();
        assert_eq!(applied(t, &e), "say **hello** there");
        assert_eq!((e.anchor, e.caret), (6, 11));
        // again: the marks just outside go
        let w = applied(t, &e);
        let e2 = md_emphasis(&w, 6, 11, "**").unwrap();
        assert_eq!((applied(&w, &e2).as_str(), e2.anchor, e2.caret), (t, 4, 9));
        // the marks selected with it go too
        let e3 = md_emphasis(&w, 4, 13, "**").unwrap();
        assert_eq!((applied(&w, &e3).as_str(), e3.anchor, e3.caret), (t, 4, 9));
        // italic: one star; inside bold it adds its own, and bold is not italic
        let e = md_emphasis(&w, 6, 11, "*").unwrap();
        assert_eq!(applied(&w, &e), "say ***hello*** there");
        let i = "an *odd* one";
        let e = md_emphasis(i, 4, 7, "*").unwrap();
        assert_eq!((applied(i, &e).as_str(), e.anchor, e.caret), ("an odd one", 3, 6));
        let e = md_emphasis(i, 4, 7, "**").unwrap();
        assert_eq!(applied(i, &e), "an ***odd*** one");
        // white space at the selection's ends is left out, and the direction kept
        let e = md_emphasis(t, 10, 3, "**").unwrap();
        assert_eq!(applied(t, &e), "say **hello** there");
        assert_eq!((e.anchor, e.caret), (11, 6));
        // over lines: each line's part, past a list's marker and a heading's
        let l = "- milk\n# eggs\n\nbread";
        let e = md_emphasis(l, 0, l.len(), "**").unwrap();
        let w = applied(l, &e);
        assert_eq!(w, "- **milk**\n# **eggs**\n\n**bread**");
        assert_eq!((e.anchor, e.caret), (4, w.len() - 2));
        // every part wrapped: all unwrapped; one not: that one wrapped, the others left
        let e = md_emphasis(&w, 0, w.len(), "**").unwrap();
        assert_eq!(applied(&w, &e), l);
        let half = "**a**\nb";
        let e = md_emphasis(half, 0, half.len(), "**").unwrap();
        assert_eq!(applied(half, &e), "**a**\n**b**");
        // nothing selected: a pair with the caret between, and an empty pair around the caret goes
        let e = md_emphasis("ab", 1, 1, "**").unwrap();
        assert_eq!((applied("ab", &e).as_str(), e.caret), ("a****b", 3));
        let e = md_emphasis("a****b", 3, 3, "**").unwrap();
        assert_eq!((applied("a****b", &e).as_str(), e.caret), ("ab", 1));
        let e = md_emphasis("a**b", 2, 2, "*").unwrap();
        assert_eq!((applied("a**b", &e).as_str(), e.caret), ("ab", 1));
        let e = md_emphasis("a****b", 3, 3, "*").unwrap();
        assert_eq!(applied("a****b", &e), "a******b");
        // only white space selected: nothing
        assert_eq!(md_emphasis("a   b", 1, 4, "**"), None);
    }
}
