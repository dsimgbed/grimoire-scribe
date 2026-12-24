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
