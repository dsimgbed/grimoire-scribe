//! Ask: formulas on answer pages (fork: Ask). Gemini writes math as LaTeX; this reads the small subset answers use
//! (fractions, scripts, roots, big operators, Greek, operators and relations, `\text`, delimiters, `aligned`),
//! lays it out in two dimensions in the spirit of TeX, and draws it: symbols and italic letters in STIX Two Math
//! (ai_mathfont.rs), upright text in the answer's body face (font.rs). `math_plain` is the same formula as one line
//! of text, for places that want words; `math_spans` finds the math in an answer's text.
//! Design: docs/superpowers/specs/2026-12-24-ask-formulas-and-answers-at-end-design.md (workspace), section 4.

/// One piece of a parsed formula.
#[derive(Debug, Clone, PartialEq)]
pub enum MathNode {
    Ord(char),
    Op(char),
    Bin(char),
    Rel(char),
    Open(char),
    Close(char),
    Punct(char),
    /// upright text: `\text`, `\mathrm`, `\operatorname`, named functions
    Text(String),
    Bold(Vec<MathNode>),
    Group(Vec<MathNode>),
    Scripts { base: Box<MathNode>, sup: Option<Vec<MathNode>>, sub: Option<Vec<MathNode>> },
    Frac(Vec<MathNode>, Vec<MathNode>),
    Sqrt { index: Option<Vec<MathNode>>, body: Vec<MathNode> },
    /// ∫ ∑ ∏ …; `limits`: its scripts go above and below in display style
    BigOp { sym: char, limits: bool },
    /// `\lim`, `\max`, `\min`: upright, limits below in display style
    LimOp(String),
    Accent { mark: char, body: Vec<MathNode> },
    /// `\left`…`\right`; `'\0'` for `.` (no delimiter)
    Delim { open: char, close: char, body: Vec<MathNode> },
    /// a space in em
    Space(f32),
    /// `aligned`/`align`/`align*`: rows of `&` cells
    Rows(Vec<Vec<Vec<MathNode>>>),
}

// ---- parsing ----

/// What ended a list of nodes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Stop {
    End,
    Brace,
    Amp,
    Row,
    Right,
    EndEnv,
}

/// What a symbol command is, by its class.
fn symbol(name: &str) -> Option<MathNode> {
    use MathNode::*;
    let ord = |c| Some(Ord(c));
    let bin = |c| Some(Bin(c));
    let rel = |c| Some(Rel(c));
    match name {
        "alpha" => ord('α'), "beta" => ord('β'), "gamma" => ord('γ'), "delta" => ord('δ'), "epsilon" => ord('ϵ'),
        "varepsilon" => ord('ε'), "zeta" => ord('ζ'), "eta" => ord('η'), "theta" => ord('θ'), "vartheta" => ord('ϑ'),
        "iota" => ord('ι'), "kappa" => ord('κ'), "lambda" => ord('λ'), "mu" => ord('μ'), "nu" => ord('ν'), "xi" => ord('ξ'),
        "pi" => ord('π'), "varpi" => ord('ϖ'), "rho" => ord('ρ'), "varrho" => ord('ϱ'), "sigma" => ord('σ'),
        "varsigma" => ord('ς'), "tau" => ord('τ'), "upsilon" => ord('υ'), "phi" => ord('ϕ'), "varphi" => ord('φ'),
        "chi" => ord('χ'), "psi" => ord('ψ'), "omega" => ord('ω'),
        "Gamma" => ord('Γ'), "Delta" => ord('Δ'), "Theta" => ord('Θ'), "Lambda" => ord('Λ'), "Xi" => ord('Ξ'),
        "Pi" => ord('Π'), "Sigma" => ord('Σ'), "Upsilon" => ord('Υ'), "Phi" => ord('Φ'), "Psi" => ord('Ψ'), "Omega" => ord('Ω'),
        "infty" => ord('∞'), "partial" => ord('∂'), "nabla" => ord('∇'), "hbar" => ord('ℏ'), "ell" => ord('ℓ'),
        "prime" => ord('′'), "degree" => ord('°'), "angle" => ord('∠'), "emptyset" => ord('∅'), "varnothing" => ord('∅'),
        "forall" => ord('∀'), "exists" => ord('∃'), "neg" => ord('¬'), "lnot" => ord('¬'), "ldots" => ord('…'),
        "dots" => ord('…'), "cdots" => ord('⋯'), "vdots" => ord('⋮'), "ddots" => ord('⋱'), "Re" => ord('ℜ'), "Im" => ord('ℑ'),
        "aleph" => ord('ℵ'), "triangle" => ord('△'), "checkmark" => ord('✓'),
        "%" => ord('%'), "$" => ord('$'), "#" => ord('#'), "&" => ord('&'), "_" => ord('_'), "|" => ord('‖'),
        "cdot" => bin('·'), "times" => bin('×'), "div" => bin('÷'), "pm" => bin('±'), "mp" => bin('∓'), "ast" => bin('∗'),
        "star" => bin('⋆'), "circ" => bin('∘'), "bullet" => bin('∙'), "oplus" => bin('⊕'), "otimes" => bin('⊗'),
        "cup" => bin('∪'), "cap" => bin('∩'), "wedge" => bin('∧'), "land" => bin('∧'), "vee" => bin('∨'), "lor" => bin('∨'),
        "setminus" => bin('∖'),
        "approx" => rel('≈'), "sim" => rel('∼'), "simeq" => rel('≃'), "cong" => rel('≅'), "equiv" => rel('≡'),
        "neq" | "ne" => rel('≠'), "le" | "leq" => rel('≤'), "ge" | "geq" => rel('≥'), "leqslant" => rel('⩽'),
        "geqslant" => rel('⩾'), "ll" => rel('≪'), "gg" => rel('≫'), "propto" => rel('∝'), "to" | "rightarrow" => rel('→'),
        "leftarrow" | "gets" => rel('←'), "Rightarrow" => rel('⇒'), "Leftarrow" => rel('⇐'), "Leftrightarrow" => rel('⇔'),
        "leftrightarrow" => rel('↔'), "iff" => rel('⟺'), "implies" => rel('⟹'), "mapsto" => rel('↦'),
        "longrightarrow" => rel('⟶'), "longleftarrow" => rel('⟵'), "uparrow" => rel('↑'), "downarrow" => rel('↓'),
        "rightleftharpoons" => rel('⇌'), "in" => rel('∈'), "notin" => rel('∉'), "ni" => rel('∋'), "subset" => rel('⊂'),
        "supset" => rel('⊃'), "subseteq" => rel('⊆'), "supseteq" => rel('⊇'), "perp" => rel('⊥'), "parallel" => rel('∥'),
        "mid" => rel('∣'), "doteq" => rel('≐'), "coloneqq" => rel('≔'), "triangleq" => rel('≜'),
        "langle" => Some(Open('⟨')), "lbrace" | "{" => Some(Open('{')), "lfloor" => Some(Open('⌊')), "lceil" => Some(Open('⌈')),
        "rangle" => Some(Close('⟩')), "rbrace" | "}" => Some(Close('}')), "rfloor" => Some(Close('⌋')), "rceil" => Some(Close('⌉')),
        _ => None,
    }
}

fn big_op(name: &str) -> Option<MathNode> {
    let (sym, limits) = match name {
        "int" => ('∫', false),
        "iint" => ('∬', false),
        "iiint" => ('∭', false),
        "oint" => ('∮', false),
        "sum" => ('∑', true),
        "prod" => ('∏', true),
        "coprod" => ('∐', true),
        "bigcup" => ('⋃', true),
        "bigcap" => ('⋂', true),
        _ => return None,
    };
    Some(MathNode::BigOp { sym, limits })
}

fn space_em(name: &str) -> Option<f32> {
    Some(match name {
        "," | "thinspace" => 0.167,
        ":" | ">" | "medspace" => 0.222,
        ";" | "thickspace" => 0.278,
        "!" | "negthinspace" => -0.167,
        " " => 0.333,
        "enspace" => 0.5,
        "quad" => 1.0,
        "qquad" => 2.0,
        _ => return None,
    })
}

fn accent_mark(name: &str) -> Option<char> {
    Some(match name {
        "bar" | "overline" => '¯',
        "hat" | "widehat" => 'ˆ',
        "vec" | "overrightarrow" => '→',
        "dot" => '˙',
        "ddot" => '¨',
        "tilde" | "widetilde" => '˜',
        _ => return None,
    })
}

const FUNCTIONS: &[&str] = &[
    "ln", "log", "lg", "exp", "sin", "cos", "tan", "sec", "csc", "cot", "sinh", "cosh", "tanh", "coth", "arcsin", "arccos",
    "arctan", "det", "dim", "ker", "deg", "gcd", "arg", "Pr",
];
const LIMIT_OPS: &[&str] = &["lim", "max", "min", "sup", "inf", "limsup", "liminf", "argmax", "argmin"];
/// Commands that change nothing here (style switches, `\limits`): skipped.
const IGNORED: &[&str] = &["limits", "nolimits", "displaystyle", "textstyle", "scriptstyle", "scriptscriptstyle", "nonumber", "notag", "left.", "big", "Big", "bigg", "Bigg", "bigl", "bigr", "Bigl", "Bigr", "biggl", "biggr"];
/// Environments whose body is rows of `&` cells.
const ROW_ENVS: &[&str] = &["aligned", "align", "align*", "alignedat", "gathered", "gather", "gather*", "split", "equation", "equation*", "eqnarray", "eqnarray*", "cases", "matrix", "pmatrix", "bmatrix", "array"];

/// Nesting deeper than this is no formula an answer writes: an error, so the text stands as it is.
const DEPTH_MAX: u32 = 32;

struct Parser {
    s: Vec<char>,
    i: usize,
    depth: u32,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.i += 1;
        }
    }

    /// The name after a backslash (already taken): letters (and a trailing `*`), or one other character.
    fn command_name(&mut self) -> Option<String> {
        let c = self.peek()?;
        if c.is_ascii_alphabetic() {
            let start = self.i;
            while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
                self.i += 1;
            }
            Some(self.s[start..self.i].iter().collect())
        } else {
            self.i += 1;
            Some(c.to_string())
        }
    }

    /// `{…}` as raw text (nested braces kept balanced, backslashes before a symbol dropped): Err when unclosed.
    fn raw_group(&mut self) -> Result<String, ()> {
        self.skip_ws();
        if self.peek() != Some('{') {
            // a one-character argument
            return Ok(self.peek().map(|c| {
                self.i += 1;
                c.to_string()
            }).unwrap_or_default());
        }
        self.i += 1;
        let mut depth = 1;
        let mut out = String::new();
        while let Some(c) = self.peek() {
            self.i += 1;
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(out);
                    }
                }
                '\\' => {
                    if let Some(n) = self.peek() {
                        if !n.is_ascii_alphabetic() {
                            out.push(n);
                            self.i += 1;
                        }
                    }
                    continue;
                }
                _ => {}
            }
            if c != '{' && c != '}' {
                out.push(c);
            }
        }
        Err(())
    }

    /// One argument: a `{…}` group's nodes, or the one node after it.
    fn arg(&mut self) -> Result<Vec<MathNode>, ()> {
        // (an argument with no braces nests without a list: counted here too, so `\hat\hat…` hits the limit)
        self.depth += 1;
        if self.depth > DEPTH_MAX {
            return Err(());
        }
        let r = self.arg_inner();
        self.depth -= 1;
        r
    }

    fn arg_inner(&mut self) -> Result<Vec<MathNode>, ()> {
        self.skip_ws();
        match self.peek() {
            None => Err(()),
            Some('{') => {
                self.i += 1;
                let (v, stop) = self.list(&[Stop::Brace])?;
                if stop != Stop::Brace {
                    return Err(());
                }
                Ok(v)
            }
            Some(_) => {
                let mut out = Vec::new();
                match self.atom(&mut out, &[], false)? {
                    Some(_) => Err(()),
                    None => Ok(out),
                }
            }
        }
    }

    /// A delimiter after `\left` / `\right`: its character, `'\0'` for `.`.
    fn delimiter(&mut self) -> Result<char, ()> {
        self.skip_ws();
        let c = self.peek().ok_or(())?;
        self.i += 1;
        if c == '.' {
            return Ok('\0');
        }
        if c != '\\' {
            return Ok(c);
        }
        let name = self.command_name().ok_or(())?;
        Ok(match symbol(&name) {
            Some(MathNode::Open(c) | MathNode::Close(c) | MathNode::Ord(c) | MathNode::Rel(c)) => c,
            _ => match name.as_str() {
                "vert" => '|',
                "Vert" => '‖',
                _ => return Err(()),
            },
        })
    }

    /// Nodes up to the end or a stop in `stops` (which is taken). A stop that is not in `stops` is an error, except
    /// `&` and `\\` outside rows: the first is skipped, the second is a wide space.
    fn list(&mut self, stops: &[Stop]) -> Result<(Vec<MathNode>, Stop), ()> {
        self.depth += 1;
        if self.depth > DEPTH_MAX {
            return Err(());
        }
        let mut out: Vec<MathNode> = Vec::new();
        let result = loop {
            match self.atom(&mut out, stops, true)? {
                None => continue,
                Some(Stop::End) => break if stops.is_empty() { Stop::End } else { return Err(()) },
                Some(s) if stops.contains(&s) => break s,
                Some(Stop::Amp) => continue,
                Some(Stop::Row) => out.push(MathNode::Space(1.0)),
                Some(_) => return Err(()),
            }
        };
        self.depth -= 1;
        Ok((out, result))
    }

    /// Reads one atom onto `out` (with the scripts after it when `with_scripts`: not for a script's own
    /// one-token argument, so `x^2_i` gives the `_i` to `x`), or a stop.
    fn atom(&mut self, out: &mut Vec<MathNode>, stops: &[Stop], with_scripts: bool) -> Result<Option<Stop>, ()> {
        use MathNode::*;
        self.skip_ws();
        let Some(c) = self.peek() else { return Ok(Some(Stop::End)) };
        self.i += 1;
        let node = match c {
            '}' => return Ok(Some(Stop::Brace)),
            '&' => return Ok(Some(Stop::Amp)),
            '^' | '_' => {
                // a script with no base before it in this list
                self.i -= 1;
                self.scripts(out, Group(Vec::new()))?;
                return Ok(None);
            }
            '{' => {
                let (v, stop) = self.list(&[Stop::Brace])?;
                if stop != Stop::Brace {
                    return Err(());
                }
                Group(v)
            }
            '\\' => {
                let name = self.command_name().ok_or(())?;
                match self.command(&name, out, stops)? {
                    Cmd::Node(n) => n,
                    Cmd::Nodes(v) => {
                        if with_scripts && v.len() == 1 {
                            self.scripts(out, v.into_iter().next().unwrap_or(Group(Vec::new())))?;
                        } else {
                            out.extend(v);
                        }
                        return Ok(None);
                    }
                    Cmd::Stop(s) => return Ok(Some(s)),
                    Cmd::Nothing => return Ok(None),
                }
            }
            '+' => Bin('+'),
            '-' | '−' => Bin('−'),
            '*' => Bin('∗'),
            '=' | '<' | '>' | ':' => Rel(c),
            ',' | ';' => Punct(c),
            '(' | '[' => Open(c),
            ')' | ']' => Close(c),
            '~' => Space(0.333),
            '\'' => {
                // a prime on what came before
                let base = out.pop().unwrap_or(Group(Vec::new()));
                out.push(Scripts { base: Box::new(base), sup: Some(vec![Ord('′')]), sub: None });
                return Ok(None);
            }
            _ => Ord(c),
        };
        if with_scripts {
            self.scripts(out, node)?;
        } else {
            out.push(node);
        }
        Ok(None)
    }

    /// `node` and any `^`/`_` after it onto `out`. `^\circ` is a degree sign after the node, not a script.
    fn scripts(&mut self, out: &mut Vec<MathNode>, node: MathNode) -> Result<(), ()> {
        let (mut sup, mut sub): (Option<Vec<MathNode>>, Option<Vec<MathNode>>) = (None, None);
        let mut degree = false;
        loop {
            self.skip_ws();
            match self.peek() {
                Some('^') if sup.is_none() => {
                    self.i += 1;
                    let a = self.arg()?;
                    if a == [MathNode::Bin('∘')] {
                        degree = true;
                    } else {
                        sup = Some(a);
                    }
                }
                Some('_') if sub.is_none() => {
                    self.i += 1;
                    sub = Some(self.arg()?);
                }
                _ => break,
            }
        }
        let empty_base = node == MathNode::Group(Vec::new());
        if sup.is_some() || sub.is_some() {
            out.push(MathNode::Scripts { base: Box::new(node), sup, sub });
        } else if !(empty_base && degree) {
            out.push(node);
        }
        if degree {
            out.push(MathNode::Ord('°'));
        }
        Ok(())
    }

    fn command(&mut self, name: &str, out: &mut Vec<MathNode>, stops: &[Stop]) -> Result<Cmd, ()> {
        use MathNode::*;
        let _ = (out, stops);
        if name == "\\" {
            return Ok(Cmd::Stop(Stop::Row));
        }
        if let Some(em) = space_em(name) {
            return Ok(Cmd::Node(Space(em)));
        }
        if let Some(n) = symbol(name) {
            return Ok(Cmd::Node(n));
        }
        if let Some(n) = big_op(name) {
            return Ok(Cmd::Node(n));
        }
        if let Some(mark) = accent_mark(name) {
            return Ok(Cmd::Node(Accent { mark, body: self.arg()? }));
        }
        if FUNCTIONS.contains(&name) {
            return Ok(Cmd::Node(Text(name.to_string())));
        }
        if LIMIT_OPS.contains(&name) {
            return Ok(Cmd::Node(LimOp(name.to_string())));
        }
        if IGNORED.contains(&name) {
            return Ok(Cmd::Nothing);
        }
        Ok(match name {
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let num = self.arg()?;
                Cmd::Node(Frac(num, self.arg()?))
            }
            "binom" | "dbinom" | "tbinom" => {
                let top = self.arg()?;
                let bottom = self.arg()?;
                Cmd::Node(Delim { open: '(', close: ')', body: vec![Rows(vec![vec![top], vec![bottom]])] })
            }
            "sqrt" => {
                self.skip_ws();
                let index = if self.peek() == Some('[') {
                    self.i += 1;
                    let start = self.i;
                    while self.peek().is_some_and(|c| c != ']') {
                        self.i += 1;
                    }
                    if self.peek() != Some(']') {
                        return Err(());
                    }
                    let inner: String = self.s[start..self.i].iter().collect();
                    self.i += 1;
                    Some(parse_math(&inner)?)
                } else {
                    None
                };
                Cmd::Node(Sqrt { index, body: self.arg()? })
            }
            "text" | "textrm" | "mathrm" | "operatorname" | "textit" | "mbox" | "textnormal" | "mathrm*" | "textsf" | "texttt" | "mathsf" | "mathtt" => {
                let t = self.raw_group()?;
                // (\mathrm{d}x: an upright d, as text)
                Cmd::Node(Text(t))
            }
            "mathbf" | "textbf" | "boldsymbol" | "bm" | "pmb" => Cmd::Node(Bold(self.arg()?)),
            "left" => {
                let open = self.delimiter()?;
                let (body, stop) = self.list(&[Stop::Right])?;
                if stop != Stop::Right {
                    return Err(());
                }
                let close = self.delimiter()?;
                Cmd::Node(Delim { open, close, body })
            }
            "right" => Cmd::Stop(Stop::Right),
            "middle" => {
                let c = self.delimiter()?;
                Cmd::Node(Ord(c))
            }
            "begin" => {
                let env = self.raw_group()?;
                if env == "array" || env == "alignedat" {
                    // (the column spec)
                    let _ = self.raw_group()?;
                }
                if !ROW_ENVS.contains(&env.as_str()) {
                    // an environment this does not know: its body as nodes
                    let (body, stop) = self.list(&[Stop::EndEnv])?;
                    if stop != Stop::EndEnv {
                        return Err(());
                    }
                    let _ = self.raw_group()?;
                    return Ok(Cmd::Nodes(body));
                }
                let mut rows: Vec<Vec<Vec<MathNode>>> = Vec::new();
                let mut row: Vec<Vec<MathNode>> = Vec::new();
                loop {
                    let (cell, stop) = self.list(&[Stop::Amp, Stop::Row, Stop::EndEnv])?;
                    row.push(cell);
                    match stop {
                        Stop::Amp => {}
                        Stop::Row => rows.push(std::mem::take(&mut row)),
                        _ => break,
                    }
                }
                let _ = self.raw_group()?;
                if !(row.len() == 1 && row[0].is_empty()) {
                    rows.push(row);
                }
                let node = Rows(rows);
                if env == "cases" {
                    Cmd::Node(Delim { open: '{', close: '\0', body: vec![node] })
                } else if env == "pmatrix" {
                    Cmd::Node(Delim { open: '(', close: ')', body: vec![node] })
                } else if env == "bmatrix" {
                    Cmd::Node(Delim { open: '[', close: ']', body: vec![node] })
                } else {
                    Cmd::Node(node)
                }
            }
            "end" => Cmd::Stop(Stop::EndEnv),
            "mathit" | "mathcal" | "mathbb" | "mathscr" | "mathfrak" | "emph" | "underline" | "boxed" | "overbrace" | "underbrace" | "cancel" => Cmd::Nodes(self.arg()?),
            _ => {
                // a command this does not know: its argument, if it has one, stands
                self.skip_ws();
                if self.peek() == Some('{') {
                    Cmd::Nodes(self.arg()?)
                } else {
                    Cmd::Nothing
                }
            }
        })
    }
}

enum Cmd {
    Node(MathNode),
    Nodes(Vec<MathNode>),
    Stop(Stop),
    Nothing,
}

/// Parses a formula (the LaTeX between `$`s, without them). Err for one this cannot read (an unclosed brace, a
/// stray `}` or `\right`, nesting past `DEPTH_MAX`): the caller then shows `math_plain`'s text.
#[allow(clippy::result_unit_err)] // (one way to fail: the caller shows the text instead)
pub fn parse_math(src: &str) -> Result<Vec<MathNode>, ()> {
    let mut p = Parser { s: src.chars().collect(), i: 0, depth: 0 };
    let (v, _) = p.list(&[])?;
    Ok(v)
}

// ---- as one line of text ----

fn is_text(n: Option<&MathNode>) -> bool {
    matches!(n, Some(MathNode::Text(_)))
}

fn plain_wrapped(v: &[MathNode]) -> String {
    let n = v.iter().filter(|n| !matches!(n, MathNode::Space(_))).count();
    let s = plain_of(v);
    if n > 1 { format!("({s})") } else { s }
}

fn plain_of(v: &[MathNode]) -> String {
    use MathNode::*;
    let mut out = String::new();
    for (k, node) in v.iter().enumerate() {
        let (prev, next) = (if k > 0 { v.get(k - 1) } else { None }, v.get(k + 1));
        match node {
            Ord(c) | Op(c) | Open(c) | Close(c) => out.push(*c),
            Bin(c) | Rel(c) => {
                let tight = is_text(prev) || is_text(next) || (matches!(node, Bin(_)) && (prev.is_none() || matches!(prev, Some(Bin(_) | Rel(_) | Open(_) | Punct(_)))));
                if tight {
                    out.push(*c);
                } else {
                    out.push(' ');
                    out.push(*c);
                    out.push(' ');
                }
            }
            Punct(c) => {
                out.push(*c);
                out.push(' ');
            }
            Text(t) => out.push_str(t),
            Bold(b) | Group(b) => out.push_str(&plain_of(b)),
            Scripts { base, sup, sub } => {
                out.push_str(&plain_of(std::slice::from_ref(base)));
                if let Some(s) = sub {
                    out.push('_');
                    out.push_str(&plain_wrapped(s));
                }
                if let Some(s) = sup {
                    if s.as_slice() == [Ord('′')] {
                        out.push('′');
                    } else {
                        out.push('^');
                        out.push_str(&plain_wrapped(s));
                    }
                }
            }
            Frac(a, b) => {
                out.push_str(&plain_wrapped(a));
                out.push('/');
                out.push_str(&plain_wrapped(b));
            }
            Sqrt { index, body } => {
                if let Some(i) = index {
                    out.push_str(&plain_of(i));
                }
                out.push('√');
                out.push_str(&plain_wrapped(body));
            }
            BigOp { sym, .. } => out.push(*sym),
            LimOp(n) => out.push_str(n),
            Accent { body, .. } => out.push_str(&plain_of(body)),
            Delim { open, close, body } => {
                if *open != '\0' {
                    out.push(*open);
                }
                out.push_str(&plain_of(body));
                if *close != '\0' {
                    out.push(*close);
                }
            }
            Space(em) => {
                if *em >= 0.5 && !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            Rows(rows) => {
                let r: Vec<String> = rows.iter().map(|row| row.iter().map(|c| plain_of(c)).collect::<Vec<_>>().join("")).collect();
                out.push_str(&r.join("; "));
            }
        }
    }
    out.trim().to_string()
}

/// The source of a formula this cannot parse, made readable: symbol commands as their symbols, every other
/// command name and every brace removed.
fn plain_fallback(src: &str) -> String {
    let s: Vec<char> = src.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            '{' | '}' => i += 1,
            '\\' => {
                i += 1;
                let start = i;
                while i < s.len() && s[i].is_ascii_alphabetic() {
                    i += 1;
                }
                if i == start && i < s.len() {
                    i += 1;
                }
                let name: String = s[start..i].iter().collect();
                if let Some(MathNode::Ord(c) | MathNode::Bin(c) | MathNode::Rel(c) | MathNode::Open(c) | MathNode::Close(c) | MathNode::BigOp { sym: c, .. }) = symbol(&name).or_else(|| big_op(&name)) {
                    out.push(c);
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The formula as one line of text: `W = (m · c)/c_water`. A formula `parse_math` cannot read comes out as its
/// source with the commands and braces taken out.
pub fn math_plain(src: &str) -> String {
    match parse_math(src) {
        Ok(v) => plain_of(&v),
        Err(()) => plain_fallback(src),
    }
}

// ---- layout ----

use crate::ai_mathfont::{math_advance, math_axis, math_draw_char, math_has, math_ink_box};
use crate::canvas::{canvas_fill, Canvas};
use crate::font::{font_ascent, font_descent, font_draw, font_measure, FontFace};
use crate::util::Rect;

/// One thing a laid-out formula draws, placed from the box's origin (its left edge on the baseline); `y` grows
/// downwards, so a raised piece has a negative `y`.
#[derive(Debug, Clone, PartialEq)]
enum Draw {
    /// a character of the math face, its baseline at `y`
    Glyph { ch: char, px: f32, x: i32, y: i32 },
    /// upright text in the body face, its baseline at `y`
    Text { s: String, px: f32, bold: bool, x: i32, y: i32 },
    /// a filled rectangle (fraction bars, the root's bar, an overline), its top at `y`
    Rule { x: i32, y: i32, w: i32, h: i32 },
}

/// A laid-out formula: its size around the baseline, and what it draws.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MathBox {
    pub width: i32,
    /// above the baseline
    pub ascent: i32,
    /// below the baseline
    pub depth: i32,
    items: Vec<Draw>,
}

impl MathBox {
    /// `other` placed with its origin at (`dx`, `dy`) of this box (the box grows to hold it).
    fn put(&mut self, other: MathBox, dx: i32, dy: i32) {
        self.ascent = self.ascent.max(other.ascent - dy);
        self.depth = self.depth.max(other.depth + dy);
        self.width = self.width.max(dx + other.width);
        for d in other.items {
            self.items.push(match d {
                Draw::Glyph { ch, px, x, y } => Draw::Glyph { ch, px, x: x + dx, y: y + dy },
                Draw::Text { s, px, bold, x, y } => Draw::Text { s, px, bold, x: x + dx, y: y + dy },
                Draw::Rule { x, y, w, h } => Draw::Rule { x: x + dx, y: y + dy, w, h },
            });
        }
    }

    fn rule(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.items.push(Draw::Rule { x, y, w, h });
        self.ascent = self.ascent.max(-y);
        self.depth = self.depth.max(y + h);
        self.width = self.width.max(x + w);
    }
}

/// How a piece is set: the size of the formula's text, the script level (0 text, 1 script, 2 scriptscript),
/// display or inline, cramped (under a bar: superscripts sit lower), and bold.
#[derive(Clone, Copy)]
struct Style {
    base_px: f32,
    level: u8,
    display: bool,
    cramped: bool,
    bold: bool,
}

impl Style {
    fn px(self) -> f32 {
        let k = [1.0, 0.7, 0.55][self.level.min(2) as usize];
        (self.base_px * k).max(crate::fontcheck::FONT_PX_MIN)
    }
    fn script(self) -> Style {
        Style { level: (self.level + 1).min(2), display: false, ..self }
    }
    fn cramped(self) -> Style {
        Style { cramped: true, ..self }
    }
    /// a fraction's parts: text style under display, a script level down otherwise
    fn frac_part(self) -> Style {
        if self.display { Style { display: false, ..self } } else { self.script() }
    }
}

/// The class TeX spaces by.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Class {
    Ord,
    Op,
    Bin,
    Rel,
    Open,
    Close,
    Punct,
    None,
}

fn class_of(n: &MathNode) -> Class {
    use MathNode::*;
    match n {
        Op(_) | BigOp { .. } | LimOp(_) => Class::Op,
        Bin(_) => Class::Bin,
        Rel(_) => Class::Rel,
        Open(_) => Class::Open,
        Close(_) => Class::Close,
        Punct(_) => Class::Punct,
        Space(_) => Class::None,
        Scripts { base, .. } => class_of(base),
        _ => Class::Ord,
    }
}

/// The space between two classes in mu (18 to the em): TeX's table; in script styles only the thin spaces
/// around operators.
fn space_mu(l: Class, r: Class, script: bool) -> i32 {
    use Class::*;
    let (mu, always) = match (l, r) {
        (Ord, Op) | (Op, Ord) | (Op, Op) | (Close, Op) => (3, true),
        (Ord, Bin) | (Bin, Ord) | (Bin, Op) | (Bin, Open) | (Close, Bin) => (4, false),
        (Ord, Rel) | (Rel, Ord) | (Rel, Op) | (Rel, Open) | (Close, Rel) | (Op, Rel) => (5, false),
        (Punct, Ord) | (Punct, Op) | (Punct, Rel) | (Punct, Open) | (Punct, Close) | (Punct, Punct) => (3, false),
        _ => (0, false),
    };
    if script && !always { 0 } else { mu }
}

/// The classes of a list, a binary operator with nothing to bind on its left or right turned into an ordinary
/// one (the minus of `-x`, the plus of `(+)`), as TeX does.
fn classes(v: &[MathNode]) -> Vec<Class> {
    let mut out: Vec<Class> = Vec::with_capacity(v.len());
    let mut last = Class::None;
    for n in v {
        let mut c = class_of(n);
        if c == Class::None {
            out.push(c);
            continue;
        }
        if c == Class::Bin && matches!(last, Class::None | Class::Bin | Class::Op | Class::Rel | Class::Open | Class::Punct) {
            c = Class::Ord;
        }
        if matches!(c, Class::Rel | Class::Close | Class::Punct) && last == Class::Bin {
            // (the binary operator before it had nothing on its right)
            if let Some(k) = out.iter().rposition(|&x| x != Class::None) {
                out[k] = Class::Ord;
            }
        }
        out.push(c);
        last = c;
    }
    if last == Class::Bin {
        if let Some(k) = out.iter().rposition(|&x| x != Class::None) {
            out[k] = Class::Ord;
        }
    }
    out
}

/// The math face's styled letter for `c`: italic Latin and lower-case Greek as TeX sets variables, bold upright
/// under `\mathbf`; anything else as it is.
fn styled(c: char, bold: bool) -> char {
    let shift = |base: u32, from: char| char::from_u32(base + (c as u32 - from as u32)).unwrap_or(c);
    match c {
        'a'..='z' if bold => shift(0x1D41A, 'a'),
        'A'..='Z' if bold => shift(0x1D400, 'A'),
        'h' => '\u{210E}',
        'a'..='z' => shift(0x1D44E, 'a'),
        'A'..='Z' => shift(0x1D434, 'A'),
        '\u{3b1}'..='\u{3c9}' if !bold => shift(0x1D6FC, '\u{3b1}'),
        _ => c,
    }
}

/// One character of the math face (or, when the face lacks it, the body face's).
fn glyph_box(ch: char, px: f32) -> MathBox {
    if !math_has(ch) {
        return text_box(&ch.to_string(), px, false);
    }
    let (asc, dep) = math_ink_box(ch, px);
    MathBox { width: math_advance(ch, px), ascent: asc, depth: dep, items: vec![Draw::Glyph { ch, px, x: 0, y: 0 }] }
}

fn text_box(s: &str, px: f32, bold: bool) -> MathBox {
    let f = if bold { FontFace::Bold } else { FontFace::Regular };
    MathBox { width: font_measure(f, px, s), ascent: font_ascent(f, px) * 3 / 4, depth: font_descent(f, px) / 2, items: vec![Draw::Text { s: s.to_string(), px, bold, x: 0, y: 0 }] }
}

/// A character at a size that makes its ink at least `h` tall (never smaller than `px`, never past the largest
/// size the rasterizer takes), its ink centred on the math axis.
fn tall_glyph(ch: char, px: f32, h: i32) -> MathBox {
    let (a, d) = math_ink_box(ch, px);
    let ink = (a + d).max(1);
    let gpx = (px * (h as f32 / ink as f32).max(1.0)).min(crate::fontcheck::FONT_PX_MAX);
    let mut b = glyph_box(ch, gpx);
    let (ga, gd) = math_ink_box(ch, gpx);
    let axis = math_axis(px);
    // (the ink's middle on the axis)
    let y = (ga - gd) / 2 - axis;
    let mut out = MathBox::default();
    b.ascent = ga;
    b.depth = gd;
    out.put(b, 0, y);
    out
}

fn layout_list(v: &[MathNode], st: Style) -> MathBox {
    let px = st.px();
    let mu = px / 18.0;
    let cls = classes(v);
    let mut out = MathBox::default();
    let mut x = 0;
    let mut last = Class::None;
    for (n, &c) in v.iter().zip(&cls) {
        if let MathNode::Space(em) = n {
            x += (em * px).round() as i32;
            continue;
        }
        if last != Class::None {
            x += (space_mu(last, c, st.level > 0) as f32 * mu).round() as i32;
        }
        let b = layout_node(n, st);
        let w = b.width;
        out.put(b, x, 0);
        x += w;
        last = c;
    }
    out.width = out.width.max(x);
    out
}

fn layout_node(n: &MathNode, st: Style) -> MathBox {
    use MathNode::*;
    let px = st.px();
    match n {
        Ord(c) | Bin(c) | Rel(c) | Open(c) | Close(c) | Punct(c) | Op(c) => glyph_box(styled(*c, st.bold), px),
        Text(t) => text_box(t, px, st.bold),
        LimOp(t) => text_box(t, px, st.bold),
        Bold(v) => layout_list(v, Style { bold: true, ..st }),
        Group(v) => layout_list(v, st),
        Space(em) => MathBox { width: (em * px).round() as i32, ..MathBox::default() },
        BigOp { sym, .. } => {
            let k = if st.display { if *sym == '∫' || *sym == '∬' || *sym == '∭' || *sym == '∮' { 2.0 } else { 1.45 } } else { 1.1 };
            let (a, d) = math_ink_box(*sym, px);
            tall_glyph(*sym, px, ((a + d) as f32 * k) as i32)
        }
        Scripts { base, sup, sub } => layout_scripts(base, sup.as_deref(), sub.as_deref(), st),
        Frac(a, b) => layout_frac(a, b, st),
        Sqrt { index, body } => layout_sqrt(index.as_deref(), body, st),
        Accent { mark, body } => layout_accent(*mark, body, st),
        Delim { open, close, body } => layout_delim(*open, *close, body, st),
        Rows(rows) => layout_rows(rows, st),
    }
}

fn layout_scripts(base: &MathNode, sup: Option<&[MathNode]>, sub: Option<&[MathNode]>, st: Style) -> MathBox {
    let px = st.px();
    let b = layout_node(base, st);
    let ss = st.script();
    let sup_b = sup.map(|v| layout_list(v, ss));
    let sub_b = sub.map(|v| layout_list(v, ss.cramped()));
    let limits = st.display && matches!(base, MathNode::BigOp { limits: true, .. } | MathNode::LimOp(_));
    let mut out = MathBox::default();
    if limits {
        // above and below, centred
        let w = b.width.max(sup_b.as_ref().map_or(0, |s| s.width)).max(sub_b.as_ref().map_or(0, |s| s.width));
        let gap = (px * 0.12) as i32;
        let (bw, ba, bd) = (b.width, b.ascent, b.depth);
        out.put(b, (w - bw) / 2, 0);
        if let Some(s) = sup_b {
            let y = -(ba + gap + s.depth);
            let sw = s.width;
            out.put(s, (w - sw) / 2, y);
        }
        if let Some(s) = sub_b {
            let y = bd + gap + s.ascent;
            let sw = s.width;
            out.put(s, (w - sw) / 2, y);
        }
        out.width = w;
        return out;
    }
    let (bw, ba, bd) = (b.width, b.ascent, b.depth);
    out.put(b, 0, 0);
    let mut up = 0;
    if let Some(s) = &sup_b {
        let k = if st.cramped { 0.33 } else { 0.42 };
        up = ((k * px) as i32).max(ba - s.ascent / 2).max(s.depth + (px * 0.25) as i32);
    }
    let mut down = 0;
    if let Some(s) = &sub_b {
        down = ((px * if sup_b.is_some() { 0.25 } else { 0.2 }) as i32).max(bd - s.ascent / 2);
        if let Some(p) = &sup_b {
            // a little room between the superscript's bottom and the subscript's top
            let room = (up - p.depth) - (s.ascent - down);
            let need = (px * 0.1) as i32;
            if room < need {
                down += need - room;
            }
        }
    }
    let x = bw + (px * 0.03) as i32;
    if let Some(s) = sup_b {
        out.put(s, x, -up);
    }
    if let Some(s) = sub_b {
        out.put(s, x, down);
    }
    out
}

fn rule_t(px: f32) -> i32 {
    ((px * 0.05).round() as i32).max(1)
}

fn layout_frac(a: &[MathNode], b: &[MathNode], st: Style) -> MathBox {
    let px = st.px();
    let part = st.frac_part();
    let num = layout_list(a, part);
    let den = layout_list(b, part.cramped());
    let t = rule_t(px);
    let axis = math_axis(px);
    let gap = (px * if st.display { 0.16 } else { 0.1 }) as i32;
    let pad = (px * 0.1) as i32;
    let w = num.width.max(den.width) + 2 * pad;
    let mut out = MathBox::default();
    let up = axis + t / 2 + gap + num.depth;
    let down = den.ascent + gap + t - t / 2 - axis;
    let (nw, dw) = (num.width, den.width);
    out.put(num, (w - nw) / 2, -up);
    out.put(den, (w - dw) / 2, down);
    out.rule(pad / 2, -axis - t / 2, w - pad, t);
    out.width = w;
    out
}

fn layout_sqrt(index: Option<&[MathNode]>, body: &[MathNode], st: Style) -> MathBox {
    let px = st.px();
    let b = layout_list(body, st.cramped());
    let t = rule_t(px);
    let gap = (px * 0.12) as i32;
    let top = b.ascent.max((px * 0.45) as i32) + gap + t;
    let need = top + b.depth.max(0);
    let (a0, d0) = math_ink_box('√', px);
    let gpx = (px * (need as f32 / (a0 + d0).max(1) as f32).max(1.0)).min(crate::fontcheck::FONT_PX_MAX);
    let (ga, gd) = math_ink_box('√', gpx);
    let mut root = glyph_box('√', gpx);
    root.ascent = ga;
    root.depth = gd;
    let mut out = MathBox::default();
    let mut x0 = 0;
    if let Some(ix) = index {
        let ib = layout_list(ix, st.script().script());
        let iw = ib.width;
        let y = -(top * 6 / 10);
        out.put(ib, 0, y);
        x0 = (iw - (root.width * 4 / 10)).max(0);
    }
    // (the root's ink top at the bar's top)
    let rw = root.width;
    out.put(root, x0, ga - top);
    let bx = x0 + rw;
    let bw = b.width;
    out.put(b, bx + (px * 0.05) as i32, 0);
    out.rule(bx - 1, -top, bw + (px * 0.1) as i32 + 1, t);
    out
}

fn layout_accent(mark: char, body: &[MathNode], st: Style) -> MathBox {
    let px = st.px();
    let b = layout_list(body, st.cramped());
    let (bw, ba) = (b.width, b.ascent.max((px * 0.45) as i32));
    let mut out = MathBox::default();
    out.put(b, 0, 0);
    let gap = (px * 0.06) as i32;
    if mark == '¯' {
        out.rule(0, -(ba + gap + rule_t(px)), bw, rule_t(px));
        return out;
    }
    let (ch, k) = match mark {
        '→' => ('→', 0.7),
        'ˆ' => ('^', 0.9),
        '˜' => ('~', 0.9),
        '˙' => ('.', 1.0),
        '¨' => ('¨', 1.0),
        c => (c, 0.8),
    };
    let g = glyph_box(ch, px * k);
    let (gw, gd) = (g.width, g.depth);
    out.put(g, (bw - gw) / 2, -(ba + gap + gd));
    out
}

fn layout_delim(open: char, close: char, body: &[MathNode], st: Style) -> MathBox {
    let px = st.px();
    let b = layout_list(body, st);
    let axis = math_axis(px);
    // (TeX: tall enough to cover the body on both sides of the axis)
    let h = ((b.ascent - axis).max(b.depth + axis) * 2).max(0) + (px * 0.1) as i32;
    let mut out = MathBox::default();
    let mut x = 0;
    if open != '\0' {
        let g = tall_glyph(open, px, h);
        x = g.width;
        out.put(g, 0, 0);
    }
    let bw = b.width;
    out.put(b, x, 0);
    x += bw;
    if close != '\0' {
        let g = tall_glyph(close, px, h);
        let gw = g.width;
        out.put(g, x, 0);
        x += gw;
    }
    out.width = x;
    out
}

fn layout_rows(rows: &[Vec<Vec<MathNode>>], st: Style) -> MathBox {
    let px = st.px();
    // (a cell after an `&` goes on from the one before it: an empty ordinary atom first gives `&=` its space, as `{}=` in TeX)
    let cells: Vec<Vec<MathBox>> = rows
        .iter()
        .map(|r| {
            r.iter()
                .enumerate()
                .map(|(k, c)| {
                    if k % 2 == 1 {
                        let mut v = vec![MathNode::Group(Vec::new())];
                        v.extend(c.iter().cloned());
                        layout_list(&v, st)
                    } else {
                        layout_list(c, st)
                    }
                })
                .collect()
        })
        .collect();
    let ncol = cells.iter().map(Vec::len).max().unwrap_or(0);
    let mut colw = vec![0; ncol];
    for r in &cells {
        for (k, c) in r.iter().enumerate() {
            colw[k] = colw[k].max(c.width);
        }
    }
    let colgap = (px * 0.3) as i32;
    let rowgap = (px * 0.3) as i32;
    let mut stack = MathBox::default();
    let mut y = 0;
    let mut prev_depth: Option<i32> = None;
    for r in cells {
        let asc = r.iter().map(|c| c.ascent).max().unwrap_or(0).max((px * 0.7) as i32);
        let dep = r.iter().map(|c| c.depth).max().unwrap_or(0).max((px * 0.25) as i32);
        if let Some(pd) = prev_depth {
            y += pd + rowgap + asc;
        }
        let mut x = 0;
        for (k, c) in r.into_iter().enumerate() {
            // aligned: right, left, right, left …
            let cw = c.width;
            let dx = if k % 2 == 0 { colw[k] - cw } else { 0 };
            stack.put(c, x + dx, y);
            x += colw[k] + if k % 2 == 1 { colgap * 3 } else { 0 };
        }
        prev_depth = Some(dep);
    }
    // centred on the axis
    let total = stack.ascent + stack.depth;
    let axis = math_axis(px);
    let shift = -(axis + total / 2) + stack.ascent;
    let mut out = MathBox::default();
    let _ = colgap;
    out.put(stack, 0, shift);
    out
}

/// The formula `src` laid out at `px` (the answer text's size), display (on its own line) or inline. One that
/// does not parse is its `math_plain` text. Measures text in the font family in force (`ai_answers` sets it).
pub fn math_layout(src: &str, px: f32, display: bool) -> MathBox {
    let st = Style { base_px: px, level: 0, display, cramped: false, bold: false };
    match parse_math(src) {
        Ok(v) => layout_list(&v, st),
        Err(()) => text_box(&math_plain(src), px, false),
    }
}

/// Draws `b` with its origin at (`x`, `baseline`), as `gray` ink.
pub fn math_draw(c: &mut Canvas, b: &MathBox, x: i32, baseline: i32, gray: u8) {
    for d in &b.items {
        match d {
            Draw::Glyph { ch, px, x: dx, y } => math_draw_char(c, *ch, *px, x + dx, baseline + y, gray),
            Draw::Text { s, px, bold, x: dx, y } => {
                font_draw(c, if *bold { FontFace::Bold } else { FontFace::Regular }, *px, x + dx, baseline + y, s, gray);
            }
            Draw::Rule { x: dx, y, w, h } => canvas_fill(c, Rect { x: x + dx, y: baseline + y, w: *w, h: *h }, gray),
        }
    }
}

// ---- breaking a formula that is too wide ----

const REL_COMMANDS: &[&str] = &[
    "approx", "sim", "simeq", "cong", "equiv", "neq", "ne", "le", "leq", "ge", "geq", "leqslant", "geqslant", "ll", "gg", "propto",
    "to", "rightarrow", "leftarrow", "Rightarrow", "Leftarrow", "Leftrightarrow", "leftrightarrow", "iff", "implies", "longrightarrow",
];
const BIN_COMMANDS: &[&str] = &["cdot", "times", "pm", "mp", "div"];

/// `src` cut before each top-level relation (`=`, `<`, `\approx` …), or, with none, before each top-level `+`,
/// `-` and binary command; the operator starts the next piece. Never inside braces, `\left…\right` or an
/// environment. One piece when there is nowhere to cut.
pub fn math_split_top(src: &str) -> Vec<String> {
    let cuts = |rel: bool| -> Vec<usize> {
        let s = src.as_bytes();
        let (mut depth, mut i) = (0i32, 0usize);
        let mut out = Vec::new();
        let mut seen_atom = false;
        while i < s.len() {
            match s[i] {
                b'{' => depth += 1,
                b'}' => depth -= 1,
                b'\\' => {
                    let start = i;
                    i += 1;
                    let ns = i;
                    while i < s.len() && s[i].is_ascii_alphabetic() {
                        i += 1;
                    }
                    if i == ns {
                        i += 1;
                        continue;
                    }
                    let name = &src[ns..i];
                    match name {
                        "left" | "begin" => depth += 1,
                        "right" | "end" => depth -= 1,
                        _ if depth == 0 && seen_atom && rel && REL_COMMANDS.contains(&name) => out.push(start),
                        _ if depth == 0 && seen_atom && !rel && BIN_COMMANDS.contains(&name) => out.push(start),
                        _ => {}
                    }
                    seen_atom = true;
                    continue;
                }
                b'=' | b'<' | b'>' if rel && depth == 0 && seen_atom => out.push(i),
                b'+' | b'-' if !rel && depth == 0 && seen_atom => out.push(i),
                c if !c.is_ascii_whitespace() => {}
                _ => {
                    i += 1;
                    continue;
                }
            }
            seen_atom = true;
            i += 1;
        }
        out
    };
    let mut at = cuts(true);
    if at.is_empty() {
        at = cuts(false);
    }
    let mut out = Vec::new();
    let mut last = 0;
    for c in at {
        if c > last {
            out.push(src[last..c].to_string());
            last = c;
        }
    }
    out.push(src[last..].to_string());
    out
}

// ---- finding math in text ----

/// A piece of an answer's text: words, or an inline formula's LaTeX (without its `$`s).
#[derive(Debug, Clone, PartialEq)]
pub enum Span {
    Text(String),
    Inline(String),
}

fn push_text(out: &mut Vec<Span>, t: &str) {
    if t.is_empty() {
        return;
    }
    if let Some(Span::Text(last)) = out.last_mut() {
        last.push_str(t);
    } else {
        out.push(Span::Text(t.to_string()));
    }
}

/// Where the `$` opening at `open` (a byte index) closes: math ends at the next unescaped `$` outside braces, which
/// closes it only by the Pandoc rule (the opening `$` has a non-space after it, the closing one a non-space before it
/// and no digit after it). None: the opening `$` is a dollar sign ("$5 and $x$": the `$5` is money, `$x$` math).
fn dollar_close(s: &str, open: usize) -> Option<usize> {
    let first = s[open + 1..].chars().next()?;
    if first.is_whitespace() || first == '$' {
        return None;
    }
    let b = s.as_bytes();
    let (mut depth, mut j) = (0i32, open + 1);
    while j < b.len() {
        match b[j] {
            // (an escaped character, `\$` among them; never a `$` that closes)
            b'\\' => {
                j += 2;
                continue;
            }
            b'{' => depth += 1,
            b'}' => depth -= 1,
            b'$' if depth <= 0 => {
                let before = s[..j].chars().next_back();
                let after = s[j + 1..].chars().next();
                let ok = j > open + 1 && !before.is_some_and(char::is_whitespace) && !after.is_some_and(|c| c.is_ascii_digit());
                return ok.then_some(j);
            }
            _ => {}
        }
        j += 1;
    }
    None
}

/// The inline formulas of `s` as byte ranges: (start, LaTeX start, LaTeX end, end), the delimiters between start and
/// end. `$…$` by `dollar_close`, `\(…\)` with something in it; with `display`, `$$…$$` too. `\$` is skipped (a dollar).
pub fn math_ranges(s: &str, display: bool) -> Vec<(usize, usize, usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        if rest.starts_with("\\$") {
            i += 2;
        } else if let Some(after) = rest.strip_prefix("\\(") {
            match after.find("\\)") {
                Some(k) if !after[..k].trim().is_empty() => {
                    out.push((i, i + 2, i + 2 + k, i + 2 + k + 2));
                    i += 2 + k + 2;
                }
                _ => i += 2,
            }
        } else if let Some(after) = rest.strip_prefix("$$") {
            match after.find("$$").filter(|_| display) {
                Some(k) if !after[..k].trim().is_empty() => {
                    out.push((i, i + 2, i + 2 + k, i + 2 + k + 2));
                    i += 2 + k + 2;
                }
                _ => i += 2,
            }
        } else if rest.starts_with('$') {
            match dollar_close(s, i) {
                Some(close) => {
                    out.push((i, i + 1, close, close + 1));
                    i = close + 1;
                }
                None => i += 1,
            }
        } else {
            i += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    out
}

/// An answer's text cut into words and inline formulas (`math_ranges`); in the words `\$` is a dollar sign.
pub fn math_spans(s: &str) -> Vec<Span> {
    let mut out = Vec::new();
    let mut at = 0;
    for (a, b, c, d) in math_ranges(s, false) {
        push_text(&mut out, &s[at..a].replace("\\$", "$"));
        out.push(Span::Inline(s[b..c].to_string()));
        at = d;
    }
    push_text(&mut out, &s[at..].replace("\\$", "$"));
    out
}
