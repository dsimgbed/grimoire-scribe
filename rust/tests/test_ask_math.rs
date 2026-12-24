//! Ask (formulas on answer pages): the LaTeX subset's parser, layout and drawing, and finding math in answer
//! text (ai_math.rs). The strings are the ones Gemini wrote in the owner's Thermodynamics answers.

use grimoire::ai_math::MathNode::*;
use grimoire::ai_math::*;

fn ords(s: &str) -> Vec<MathNode> {
    s.chars().map(Ord).collect()
}

#[test]
fn parses_frac_and_text() {
    let got = parse_math(r"W = \frac{m \cdot c}{c_{\text{water}}}").unwrap();
    let want = vec![
        Ord('W'),
        Rel('='),
        Frac(vec![Ord('m'), Bin('\u{b7}'), Ord('c')], vec![Scripts { base: Box::new(Ord('c')), sup: None, sub: Some(vec![Text("water".into())]) }]),
    ];
    assert_eq!(got, want);
}

#[test]
fn degree_from_circ() {
    let got = parse_math(r"1\text{ cal}/(\text{g}\cdot^\circ\text{C})").unwrap();
    assert!(got.contains(&Ord('\u{b0}')), "{got:?}");
    assert!(!format!("{got:?}").contains('\u{2218}'), "{got:?}");
}

#[test]
fn greek_ops_rels() {
    let got = parse_math(r"\Delta U \approx Q - W \le \infty").unwrap();
    assert_eq!(got, vec![Ord('\u{394}'), Ord('U'), Rel('\u{2248}'), Ord('Q'), Bin('\u{2212}'), Ord('W'), Rel('\u{2264}'), Ord('\u{221e}')]);
}

#[test]
fn scripts_any_order() {
    let a = parse_math("x_i^2").unwrap();
    let b = parse_math("x^2_i").unwrap();
    assert_eq!(a, b);
    assert_eq!(a, vec![Scripts { base: Box::new(Ord('x')), sup: Some(ords("2")), sub: Some(ords("i")) }]);
}

#[test]
fn bigop_limits() {
    let got = parse_math(r"\int_0^1 f\,dx").unwrap();
    assert_eq!(
        got,
        vec![
            Scripts { base: Box::new(BigOp { sym: '\u{222b}', limits: false }), sup: Some(ords("1")), sub: Some(ords("0")) },
            Ord('f'),
            Space(0.167),
            Ord('d'),
            Ord('x'),
        ]
    );
    let sum = parse_math(r"\sum_{i=1}^n").unwrap();
    assert!(matches!(&sum[0], Scripts { base, .. } if **base == BigOp { sym: '\u{2211}', limits: true }), "{sum:?}");
}

#[test]
fn sqrt_index() {
    assert_eq!(parse_math(r"\sqrt[3]{x}").unwrap(), vec![Sqrt { index: Some(ords("3")), body: ords("x") }]);
    assert_eq!(parse_math(r"\sqrt{x}").unwrap(), vec![Sqrt { index: None, body: ords("x") }]);
}

#[test]
fn left_right() {
    let got = parse_math(r"\left( \frac{a}{b} \right)").unwrap();
    assert_eq!(got, vec![Delim { open: '(', close: ')', body: vec![Frac(ords("a"), ords("b"))] }]);
    let dot = parse_math(r"\left. x \right|").unwrap();
    assert_eq!(dot, vec![Delim { open: '\0', close: '|', body: ords("x") }]);
}

#[test]
fn aligned_rows() {
    let got = parse_math(r"\begin{aligned} a &= b \\ &= c \end{aligned}").unwrap();
    match &got[..] {
        [Rows(rows)] => {
            assert_eq!(rows.len(), 2);
            assert!(rows.iter().all(|r| r.len() == 2), "{rows:?}");
            assert_eq!(rows[0][0], ords("a"));
            assert_eq!(rows[1][1], vec![Rel('='), Ord('c')]);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn unknown_command_keeps_args() {
    assert_eq!(parse_math(r"\foo{xy}").unwrap(), ords("xy"));
}

#[test]
fn unbalanced_is_err() {
    assert!(parse_math(r"\frac{a}{b").is_err());
    assert!(parse_math(r"x}").is_err());
}

#[test]
fn plain_text() {
    assert_eq!(math_plain(r"W = \frac{m \cdot c}{c_{\text{water}}}"), "W = (m · c)/c_water");
    assert_eq!(math_plain(r"c_p \approx 4.18\text{ kJ/(kg}\cdot\text{K)}"), "c_p ≈ 4.18 kJ/(kg·K)");
    assert_eq!(math_plain(r"x^{2}"), "x^2");
    assert_eq!(math_plain(r"x^{n+1}"), "x^(n + 1)");
    let broken = math_plain(r"\frac{a}{b");
    assert!(!broken.contains(['\\', '{', '}']), "{broken}");
    assert!(broken.contains('a') && broken.contains('b'), "{broken}");
}

// ---- layout and drawing (Task 3) ----

use grimoire::canvas::*;

const PX: f32 = 43.0;

fn setup() {
    grimoire::font::font_init();
}

/// The ink of `src` drawn at (20, 150) on a 400x300 canvas: (top row, bottom row) of the ink at or right of `from_x`.
fn ink_rows(src: &str, from_x: i32) -> (i32, i32) {
    let b = math_layout(src, PX, false);
    let mut c = Canvas::default();
    assert_eq!(canvas_init(&mut c, 400, 300), 0);
    math_draw(&mut c, &b, 20, 150, 0);
    let (mut top, mut bottom) = (i32::MAX, i32::MIN);
    for y in 0..300 {
        for x in from_x..400 {
            if c.px[(y * c.stride + x) as usize] < 128 {
                top = top.min(y);
                bottom = bottom.max(y);
            }
        }
    }
    (top, bottom)
}

#[test]
fn frac_is_taller_than_text() {
    setup();
    let f = math_layout(r"\frac{a}{b}", PX, true);
    let a = math_layout("a", PX, true);
    assert!(f.ascent > a.ascent, "{} {}", f.ascent, a.ascent);
    assert!(f.depth > 0);
}

#[test]
fn inline_frac_smaller() {
    setup();
    let d = math_layout(r"\frac{a}{b}", PX, true);
    let t = math_layout(r"\frac{a}{b}", PX, false);
    assert!(t.ascent + t.depth < d.ascent + d.depth, "{} {}", t.ascent + t.depth, d.ascent + d.depth);
}

#[test]
fn sub_lowers_sup_raises() {
    setup();
    let x = math_layout("x", PX, false);
    assert!(math_layout("x_i", PX, false).width > x.width);
    let from = 20 + x.width;
    let (_, sub_bottom) = ink_rows("x_i", from);
    assert!(sub_bottom > 150 + 3, "sub bottom {sub_bottom}");
    let (_, sup_bottom) = ink_rows("x^i", from);
    assert!(sup_bottom < 150 - 5, "sup bottom {sup_bottom}");
}

#[test]
fn bigop_display_limits_stack() {
    setup();
    let d = math_layout(r"\sum_{i=1}^{n}", PX, true);
    let t = math_layout(r"\sum_{i=1}^{n}", PX, false);
    assert!(d.width < t.width + (PX as i32), "{} {}", d.width, t.width);
    assert!(d.ascent > t.ascent && d.depth > t.depth);
    let i = math_layout(r"\int_0^1", PX, true);
    assert!(i.ascent + i.depth > math_layout(r"\int_0^1", PX, false).ascent);
}

#[test]
fn delims_grow() {
    setup();
    let f = math_layout(r"\frac{a}{b}", PX, true);
    let d = math_layout(r"\left(\frac{a}{b}\right)", PX, true);
    assert!(d.ascent + d.depth >= (f.ascent + f.depth) * 9 / 10, "{} {}", d.ascent + d.depth, f.ascent + f.depth);
    let (top, bottom) = ink_rows(r"\left(\frac{a}{b}\right)", 0);
    let (ftop, fbottom) = ink_rows(r"\frac{a}{b}", 0);
    assert!(bottom - top >= (fbottom - ftop) * 9 / 10);
}

#[test]
fn fallback_on_err() {
    setup();
    assert!(math_layout(r"\frac{a}{b", PX, false).width > 0);
}

#[test]
fn split_top() {
    let p: Vec<String> = math_split_top(r"a = b + c \approx d").iter().map(|s| s.trim().to_string()).collect();
    assert_eq!(p, vec!["a".to_string(), "= b + c".to_string(), r"\approx d".to_string()]);
    let q: Vec<String> = math_split_top(r"\frac{a=b}{c} + d - e").iter().map(|s| s.trim().to_string()).collect();
    assert_eq!(q, vec![r"\frac{a=b}{c}".to_string(), "+ d".to_string(), "- e".to_string()]);
}

/// Writes the Thermodynamics formulas as PNGs into $GRIMOIRE_TEST_TMP (or /tmp) to look at.
#[test]
#[ignore]
fn dump_samples() {
    setup();
    let dir = std::env::var("GRIMOIRE_TEST_TMP").unwrap_or_else(|_| "/tmp".into());
    let samples = [
        r"C = m \cdot c",
        r"W = \frac{m \cdot c}{c_{\text{water}}}",
        r"c_{\text{water}} = 1\text{ cal}/(\text{g}\cdot^\circ\text{C})",
        r"c_p \approx 4.18\text{ kJ/(kg}\cdot\text{K)}",
        r"\Delta S = \int_{1}^{2} \frac{\delta Q}{T} \geq 0",
        r"\left(\frac{\partial U}{\partial T}\right)_V = C_v",
        r"\eta = 1 - \frac{T_C}{T_H}, \quad \sqrt{x^2+y^2}, \sum_{i=1}^{n} x_i",
        r"\begin{aligned} Q &= \Delta U + W \\ &= m c_v \Delta T + p \Delta V \end{aligned}",
    ];
    // a whole answer page, as the Ask job typesets one
    let md = "## 5. What is thermal capacity? What is 'water equivalent'?\n\n- **Thermal capacity (Heat capacity):** The amount of heat needed to raise the temperature of the entire object by 1\u{b0}C (or 1 K), calculated as $C = m \\cdot c$ (mass \u{d7} specific heat).\n- **Water equivalent ($W$):** The mass of water that absorbs or releases the exact same amount of heat: $W = \\frac{m \\cdot c}{c_{\\text{water}}}$.\n- **What the MCQ means:** In the **CGS system**, $c_{\\text{water}} = 1\\text{ cal}/(\\text{g}\\cdot^\\circ\\text{C})$, making $W = m \\cdot c$ numerically identical (in SI units $c_{\\text{water}} \\approx 4186\\text{ J}/(\\text{kg}\\cdot\\text{K})$).\n\nThe second law for a cycle:\n\n$$\\Delta S = \\int_{1}^{2} \\frac{\\delta Q}{T} \\geq 0, \\qquad \\eta = 1 - \\frac{T_C}{T_H}$$\n\n$$\\begin{aligned} Q &= \\Delta U + W \\\\ &= m c_v \\Delta T + p \\Delta V \\end{aligned}$$\n\nAnd $\\left(\\frac{\\partial U}{\\partial T}\\right)_V = C_v$ inline, with $\\sqrt{x^2+y^2}$.";
    let blocks = grimoire::ai_answers::parse_light_markdown(md);
    let pages = grimoire::ai_answers::typeset_pages(&blocks, 1860, 2480, 300.0);
    std::fs::write(format!("{dir}/answer-page.png"), grimoire::ai_answers::encode_png_gray(&pages[0], 1860, 2480)).unwrap();
    for (k, s) in samples.iter().enumerate() {
        for display in [false, true] {
            let b = math_layout(s, PX, display);
            let (w, h) = (b.width + 40, b.ascent + b.depth + 40);
            let mut c = Canvas::default();
            assert_eq!(canvas_init(&mut c, w, h), 0);
            math_draw(&mut c, &b, 20, 20 + b.ascent, 0);
            let png = grimoire::ai_answers::encode_png_gray(&c.px, w, h);
            std::fs::write(format!("{dir}/math-{k}-{}.png", if display { "d" } else { "i" }), png).unwrap();
        }
    }
}

#[test]
fn aligned_rel_keeps_its_space() {
    setup();
    let rows = math_layout(r"\begin{aligned} Q &= x \end{aligned}", PX, true);
    let line = math_layout(r"Q = x", PX, true);
    assert!(rows.width >= line.width - 2, "{} {}", rows.width, line.width);
}

// ---- finding math in text (Task 4) ----

#[test]
fn dollar_rule() {
    use Span::*;
    assert_eq!(math_spans("costs $5 and $10 now"), vec![Text("costs $5 and $10 now".into())]);
    assert_eq!(math_spans("as $C = m c$ (mass)"), vec![Text("as ".into()), Inline("C = m c".into()), Text(" (mass)".into())]);
    assert_eq!(math_spans(r"price \$5, $x$"), vec![Text("price $5, ".into()), Inline("x".into())]);
    assert_eq!(math_spans("$ x$"), vec![Text("$ x$".into())]);
    assert_eq!(math_spans("US$"), vec![Text("US$".into())]);
    assert_eq!(math_spans(r"\(a^2\) and b"), vec![Inline("a^2".into()), Text(" and b".into())]);
    assert_eq!(math_spans("plain"), vec![Text("plain".into())]);
    assert_eq!(math_spans("between $3$4 and"), vec![Text("between $3$4 and".into())]);
}

// ---- final review fixes ----

/// A dollar amount before a real formula stays a dollar, and the formula stays a formula: math ends at the next `$`.
#[test]
fn price_then_formula() {
    use Span::*;
    assert_eq!(math_spans("costs $5 and $x$ holds"), vec![Text("costs $5 and ".into()), Inline("x".into()), Text(" holds".into())]);
    assert_eq!(math_spans(r"$5,000 and $\eta=0.3$"), vec![Text("$5,000 and ".into()), Inline(r"\eta=0.3".into())]);
    assert_eq!(math_spans("$5/hour vs $x$"), vec![Text("$5/hour vs ".into()), Inline("x".into())]);
    // a `$` inside braces does not end the formula
    assert_eq!(math_spans(r"so $\text{a $b} c$ ok"), vec![Text("so ".into()), Inline(r"\text{a $b} c".into()), Text(" ok".into())]);
}

/// Nesting without braces is held to the same limit: an error (the text stands), never a stack overflow.
#[test]
fn deep_nesting_without_braces_is_err() {
    // (a space after the last command: `\hatx` would be one command name)
    let hats = format!("{} x", "\\hat".repeat(10_000));
    assert!(parse_math(&hats).is_err());
    assert!(parse_math(&format!("{} x", "\\sqrt".repeat(10_000))).is_err());
    assert!(parse_math(&format!("x^{} y", "\\hat".repeat(10_000))).is_err());
    setup();
    let b = math_layout(&hats, PX, false);
    assert!(b.width > 0, "{:?} {:?}", math_plain(&hats), b);
    assert!(!math_plain(&hats).is_empty());
}
