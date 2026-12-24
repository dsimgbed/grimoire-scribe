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
                match symbol(&name).or_else(|| big_op(&name)) {
                    Some(MathNode::Ord(c) | MathNode::Bin(c) | MathNode::Rel(c) | MathNode::Open(c) | MathNode::Close(c) | MathNode::BigOp { sym: c, .. }) => out.push(c),
                    _ => {}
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
