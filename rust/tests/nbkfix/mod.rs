// nbkfix: Kindle notebooks made here as the Scribe writes them (rust/src/nbk.rs reads them): a SQLite database of
// Ion fragments in Amazon's fingerprint wrapping, its pages, stories and strokes, its symbol table and reading
// order, and the template pages that hold each layout's drawing. test_nbk_memory.rs measures the import of large
// ones and changes small ones where the reader's guards look; test_nbk_layouts.rs reads and imports their layouts.
// Nothing here is taken from a real notebook: every value is made by the code below.
#![allow(dead_code)]

// ---- a notebook as the Scribe writes one ----

/// Amazon Ion's binary values, as nbk.rs reads them.
pub mod ion {
    /// Ion's VarUInt: seven bits a byte, the last byte's high bit set.
    pub fn var_uint(out: &mut Vec<u8>, v: u64) {
        let mut groups = Vec::new();
        let mut v = v;
        loop {
            groups.push((v & 0x7F) as u8);
            v >>= 7;
            if v == 0 {
                break;
            }
        }
        groups[0] |= 0x80;
        out.extend(groups.iter().rev());
    }

    fn typed(t: u8, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(body.len() + 6);
        if body.len() < 14 {
            out.push(t << 4 | body.len() as u8);
        } else {
            out.push(t << 4 | 14);
            var_uint(&mut out, body.len() as u64);
        }
        out.extend_from_slice(body);
        out
    }

    fn magnitude(v: u64) -> Vec<u8> {
        let b = v.to_be_bytes();
        b[b.iter().take_while(|&&x| x == 0).count()..].to_vec()
    }

    pub fn int(v: u64) -> Vec<u8> {
        typed(2, &magnitude(v))
    }
    pub fn float(v: f64) -> Vec<u8> {
        typed(4, &v.to_be_bytes())
    }
    pub fn symbol(id: u32) -> Vec<u8> {
        typed(7, &magnitude(id as u64))
    }
    pub fn string(s: &str) -> Vec<u8> {
        typed(8, s.as_bytes())
    }
    pub fn blob(b: &[u8]) -> Vec<u8> {
        typed(10, b)
    }
    pub fn list(items: &[Vec<u8>]) -> Vec<u8> {
        typed(11, &items.concat())
    }
    pub fn structure(fields: &[(u32, Vec<u8>)]) -> Vec<u8> {
        let mut body = Vec::new();
        for (id, v) in fields {
            var_uint(&mut body, *id as u64);
            body.extend_from_slice(v);
        }
        typed(13, &body)
    }
    /// A fragment's blob: the version marker, then its value annotated with its type.
    pub fn fragment(ftype: u32, value: &[u8]) -> Vec<u8> {
        let mut anns = Vec::new();
        var_uint(&mut anns, ftype as u64);
        let mut body = Vec::new();
        var_uint(&mut body, anns.len() as u64);
        body.extend(anns);
        body.extend_from_slice(value);
        let mut out = vec![0xE0, 0x01, 0x00, 0xEA];
        out.extend(typed(14, &body));
        out
    }
}

/// A SQLite database of 4 KiB pages: table B-trees with their overflow pages, and the schema on page 1.
pub mod sqlite {
    pub const PAGE: usize = 4096;

    /// SQLite's varint (below 2^56 here): seven bits a byte, the high bit set on all but the last.
    pub fn varint(out: &mut Vec<u8>, v: u64) {
        assert!(v < 1 << 56);
        let mut groups = Vec::new();
        let mut v = v;
        loop {
            groups.push((v & 0x7F) as u8);
            v >>= 7;
            if v == 0 {
                break;
            }
        }
        for (i, g) in groups.iter().rev().enumerate() {
            out.push(if i + 1 < groups.len() { g | 0x80 } else { *g });
        }
    }

    pub enum Col<'a> {
        Text(&'a str),
        Blob(&'a [u8]),
        Int(i64),
    }

    pub fn record(cols: &[Col]) -> Vec<u8> {
        let mut types = Vec::new();
        let mut body = Vec::new();
        for c in cols {
            match c {
                Col::Text(s) => {
                    varint(&mut types, 13 + 2 * s.len() as u64);
                    body.extend_from_slice(s.as_bytes());
                }
                Col::Blob(b) => {
                    varint(&mut types, 12 + 2 * b.len() as u64);
                    body.extend_from_slice(b);
                }
                Col::Int(0) => types.push(8),
                Col::Int(1) => types.push(9),
                Col::Int(v) => {
                    types.push(4);
                    body.extend_from_slice(&(*v as i32).to_be_bytes());
                }
            }
        }
        // (the header's length counts its own varint)
        let mut len = types.len() + 1;
        if len >= 128 {
            len += 1;
        }
        let mut out = Vec::new();
        varint(&mut out, len as u64);
        out.extend(types);
        out.extend(body);
        out
    }

    pub struct Db {
        pages: Vec<Vec<u8>>,
        schema: Vec<Vec<u8>>,
    }

    impl Db {
        pub fn new() -> Db {
            Db { pages: vec![vec![0; PAGE]], schema: Vec::new() }
        }

        fn alloc(&mut self) -> u32 {
            self.pages.push(vec![0; PAGE]);
            self.pages.len() as u32
        }

        fn leaf(&mut self, cells: &[Vec<u8>]) -> u32 {
            let n = self.alloc();
            let pg = &mut self.pages[n as usize - 1];
            write_cells(pg, 0, 0x0D, cells);
            n
        }

        /// An interior page over `children` (page, last rowid): the last is its right-most child.
        fn interior(&mut self, children: &[(u32, u64)]) -> (u32, u64) {
            let (last, key) = *children.last().unwrap();
            let cells: Vec<Vec<u8>> = children[..children.len() - 1]
                .iter()
                .map(|&(child, key)| {
                    let mut c = child.to_be_bytes().to_vec();
                    varint(&mut c, key);
                    c
                })
                .collect();
            let n = self.alloc();
            let pg = &mut self.pages[n as usize - 1];
            write_cells(pg, 0, 0x05, &cells);
            pg[8..12].copy_from_slice(&last.to_be_bytes());
            (n, key)
        }

        /// A table of these rows (rowids 1, 2, ...), listed in the schema; its root page.
        pub fn table(&mut self, name: &str, sql: &str, rows: &[Vec<u8>]) -> u32 {
            let usable = PAGE;
            let max_local = usable - 35;
            let min_local = (usable - 12) * 32 / 255 - 23;
            let mut leaves: Vec<(u32, u64)> = Vec::new();
            let mut cells: Vec<Vec<u8>> = Vec::new();
            let mut used = 8;
            for (i, p) in rows.iter().enumerate() {
                let rowid = i as u64 + 1;
                let mut cell = Vec::new();
                varint(&mut cell, p.len() as u64);
                varint(&mut cell, rowid);
                if p.len() <= max_local {
                    cell.extend_from_slice(p);
                } else {
                    let k = min_local + (p.len() - min_local) % (usable - 4);
                    let local = if k <= max_local { k } else { min_local };
                    cell.extend_from_slice(&p[..local]);
                    // the rest on overflow pages: each the next one's number (0 on the last), then usable-4 bytes
                    let chunks: Vec<&[u8]> = p[local..].chunks(usable - 4).collect();
                    let first = self.pages.len() as u32 + 1;
                    for (j, ch) in chunks.iter().enumerate() {
                        let n = self.alloc();
                        let next = if j + 1 < chunks.len() { n + 1 } else { 0 };
                        let pg = &mut self.pages[n as usize - 1];
                        pg[..4].copy_from_slice(&next.to_be_bytes());
                        pg[4..4 + ch.len()].copy_from_slice(ch);
                    }
                    cell.extend_from_slice(&first.to_be_bytes());
                }
                if used + 2 + cell.len() > usable && !cells.is_empty() {
                    let n = self.leaf(&cells);
                    leaves.push((n, rowid - 1));
                    cells.clear();
                    used = 8;
                }
                used += 2 + cell.len();
                cells.push(cell);
            }
            let n = self.leaf(&cells);
            leaves.push((n, rows.len() as u64));
            let mut level = leaves;
            while level.len() > 1 {
                let mut up = Vec::new();
                let mut group: Vec<(u32, u64)> = Vec::new();
                let mut used = 12;
                for &(child, key) in &level {
                    let size = 2 + 4 + 9;
                    if used + size > usable {
                        up.push(self.interior(&group));
                        group.clear();
                        used = 12;
                    }
                    used += size;
                    group.push((child, key));
                }
                up.push(self.interior(&group));
                level = up;
            }
            let root = level[0].0;
            self.schema.push(record(&[Col::Text("table"), Col::Text(name), Col::Text(name), Col::Int(root as i64), Col::Text(sql)]));
            root
        }

        /// The file: page 1 (the header and the schema) and the rest.
        pub fn bytes(mut self) -> Vec<u8> {
            let npages = self.pages.len() as u32;
            let schema = std::mem::take(&mut self.schema);
            let cells: Vec<Vec<u8>> = schema
                .iter()
                .enumerate()
                .map(|(i, rec)| {
                    let mut c = Vec::new();
                    varint(&mut c, rec.len() as u64);
                    varint(&mut c, i as u64 + 1);
                    c.extend_from_slice(rec);
                    c
                })
                .collect();
            let p1 = &mut self.pages[0];
            p1[..16].copy_from_slice(b"SQLite format 3\0");
            p1[16..18].copy_from_slice(&(PAGE as u16).to_be_bytes());
            p1[18] = 1;
            p1[19] = 1;
            p1[21] = 64;
            p1[22] = 32;
            p1[23] = 32;
            p1[24..28].copy_from_slice(&1u32.to_be_bytes()); // change counter
            p1[28..32].copy_from_slice(&npages.to_be_bytes());
            p1[40..44].copy_from_slice(&1u32.to_be_bytes()); // schema cookie
            p1[44..48].copy_from_slice(&4u32.to_be_bytes()); // schema format
            p1[56..60].copy_from_slice(&1u32.to_be_bytes()); // UTF-8
            p1[92..96].copy_from_slice(&1u32.to_be_bytes()); // valid for change 1
            p1[96..100].copy_from_slice(&3_045_001u32.to_be_bytes());
            write_cells(p1, 100, 0x0D, &cells);
            self.pages.concat()
        }
    }

    /// A B-tree page's header at `hdr`, its cell pointers after it and its cells at the page's end.
    fn write_cells(pg: &mut [u8], hdr: usize, kind: u8, cells: &[Vec<u8>]) {
        pg[hdr] = kind;
        pg[hdr + 3..hdr + 5].copy_from_slice(&(cells.len() as u16).to_be_bytes());
        let ptrs = hdr + if kind == 0x05 { 12 } else { 8 };
        let mut top = PAGE;
        for (i, c) in cells.iter().enumerate() {
            top -= c.len();
            pg[top..top + c.len()].copy_from_slice(c);
            pg[ptrs + 2 * i..ptrs + 2 * i + 2].copy_from_slice(&(top as u16).to_be_bytes());
        }
        assert!(ptrs + 2 * cells.len() <= top, "the cells fit their page");
        pg[hdr + 5..hdr + 7].copy_from_slice(&(top as u16).to_be_bytes());
    }
}

/// Amazon's fingerprint records: one at 1 KiB, then one before every 1 MiB of the database.
pub fn fingerprint(db: &[u8]) -> Vec<u8> {
    let mut out = db[..1024].to_vec();
    for chunk in db[1024..].chunks(1 << 20) {
        let mut rec = vec![0u8; 1024];
        rec[..4].copy_from_slice(&[0xFA, 0x50, 0x0A, 0x5F]);
        out.extend(rec);
        out.extend_from_slice(chunk);
    }
    out
}

/// Amazon's delta-of-delta point array (nbk.rs decode_values) for these values.
pub fn point_array(values: &[i64]) -> Vec<u8> {
    let mut nibbles = Vec::with_capacity(values.len());
    let mut operands = Vec::new();
    let (mut prev, mut change) = (0i64, 0i64);
    for (i, &v) in values.iter().enumerate() {
        let inc = if i == 0 {
            v
        } else {
            let d = v - prev;
            let inc = d - change;
            change = d;
            inc
        };
        prev = v;
        let m = inc.unsigned_abs();
        let mut nib = if m <= 3 {
            4 | m as u8
        } else if m < 1 << 8 {
            operands.push(m as u8);
            1
        } else if m < 1 << 16 {
            operands.extend_from_slice(&(m as u16).to_le_bytes());
            2
        } else {
            assert!(m < 1 << 24);
            operands.extend_from_slice(&(m as u32).to_le_bytes()[..3]);
            3
        };
        if inc < 0 {
            nib |= 8;
        }
        nibbles.push(nib);
    }
    let mut out = vec![1, 1];
    out.extend_from_slice(&(values.len() as u32).to_le_bytes());
    for pair in nibbles.chunks(2) {
        out.push(pair[0] << 4 | pair.get(1).copied().unwrap_or(0));
    }
    out.extend(operands);
    out
}

pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub fn below(&mut self, n: u64) -> i64 {
        (self.next() % n) as i64
    }
    /// A step of a hand's path: mostly a byte's worth, sometimes nothing to speak of, now and then a jump.
    pub fn step(&mut self) -> i64 {
        match self.below(10) {
            0 | 1 => self.below(7) - 3,
            9 => self.below(2000) - 1000,
            _ => self.below(400) - 200,
        }
    }
}

/// What a page must read as, hashed (FNV-1a) the same way for what was written and what was read.
pub struct Digest(pub u64);
impl Digest {
    pub fn new() -> Digest {
        Digest(14695981039346656037)
    }
    pub fn add(&mut self, b: &[u8]) {
        for &x in b {
            self.0 = (self.0 ^ x as u64).wrapping_mul(1099511628211);
        }
    }
    pub fn page(&mut self, w: f64, h: f64, strokes: usize) {
        self.add(&w.to_bits().to_le_bytes());
        self.add(&h.to_bits().to_le_bytes());
        self.add(&(strokes as u64).to_le_bytes());
    }
    pub fn stroke(&mut self, s: &grimoire::nbk::NbkStroke) {
        self.add(&s.thickness.to_bits().to_le_bytes());
        self.add(&s.brush.to_le_bytes());
        self.add(&(s.points.len() as u64).to_le_bytes());
        for &(x, y) in &s.points {
            self.add(&x.to_bits().to_le_bytes());
            self.add(&y.to_bits().to_le_bytes());
        }
        self.add(&(s.pressure.len() as u64).to_le_bytes());
        for p in &s.pressure {
            self.add(&p.to_bits().to_le_bytes());
        }
    }
}

pub fn digest_of(nb: &grimoire::nbk::NbkNotebook) -> u64 {
    let mut d = Digest::new();
    for p in &nb.pages {
        d.page(p.canvas_w, p.canvas_h, p.strokes.len());
        for s in &p.strokes {
            d.stroke(s);
        }
    }
    d.0
}

pub fn strokes_of(rng: &mut Rng, n: usize) -> (Vec<Vec<u8>>, Vec<grimoire::nbk::NbkStroke>) {
    (0..n).map(|_| stroke(rng)).unzip()
}

/// What the notebook made must read as.
pub struct Expect {
    pub pages: usize,
    pub strokes_by_page: Vec<usize>,
    pub points: usize,
    pub digest: u64,
    /// each page's layout, by its template id (None: plain)
    pub layouts: Vec<Option<&'static str>>,
}

/// How big a notebook to make, and whether its pages are on layouts.
pub struct Plan {
    pub pages: usize,
    pub stories_per_page: usize,
    pub strokes_per_story: usize,
    pub layouts: bool,
}

// symbols: Ion's own, YJ_symbols' as `$<id>` up to 860, and the notebook's from 861 on
pub const S_NAME: u32 = 4;
pub const S_VERSION: u32 = 5;
pub const S_IMPORTS: u32 = 6;
pub const S_SYMBOLS: u32 = 7;
pub const S_MAX_ID: u32 = 8;
pub const S_SYMTAB: u32 = 3;
pub const LOCAL: [&str; 14] = [
    "nmdl.canvas_width",
    "nmdl.canvas_height",
    "nmdl.type",
    "nmdl.stroke",
    "nmdl.thickness",
    "nmdl.brush_type",
    "nmdl.stroke_bounds",
    "nmdl.stroke_points",
    "nmdl.num_points",
    "nmdl.position_x",
    "nmdl.position_y",
    "nmdl.pressure",
    "nmdl.template_type",
    "nmdl.template_id",
];
pub fn local(name: &str) -> u32 {
    861 + LOCAL.iter().position(|n| *n == name).unwrap() as u32
}

/// A hand's path along one axis: n positions, each step's change of speed from Rng::step.
pub fn path(rng: &mut Rng, n: usize) -> Vec<i64> {
    let (mut v, mut d) = (rng.below(2000), rng.below(60) - 30);
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(v);
        d = (d + rng.step()).clamp(-3000, 3000);
        v += d;
    }
    out
}

/// One stroke: its fragment value, and what nbk.rs reads of it.
pub fn stroke(rng: &mut Rng) -> (Vec<u8>, grimoire::nbk::NbkStroke) {
    let n = 120 + rng.below(160) as usize;
    let (bx, by) = (rng.below(12000), rng.below(18000));
    let xs = path(rng, n);
    let ys = path(rng, n);
    let mut p = 1500 + rng.below(1500);
    let pressure: Vec<i64> = (0..n)
        .map(|_| {
            p = (p + rng.below(41) - 20).clamp(0, 4095);
            p
        })
        .collect();
    let brush = [0, 1, 5, 6, 7, 9][rng.below(6) as usize];
    // (a thickness is an int or a float in the Scribe's files)
    let (thick_ion, thickness) = if rng.below(2) == 0 { (ion::int(24), 24.0) } else { (ion::float(23.625), 23.625) };
    let value = ion::structure(&[
        (local("nmdl.type"), ion::symbol(local("nmdl.stroke"))),
        (local("nmdl.thickness"), thick_ion),
        (local("nmdl.brush_type"), ion::int(brush as u64)),
        (local("nmdl.stroke_bounds"), ion::list(&[ion::int(bx as u64), ion::int(by as u64), ion::int(4000), ion::int(4000)])),
        (
            local("nmdl.stroke_points"),
            ion::structure(&[
                (local("nmdl.num_points"), ion::int(n as u64)),
                (local("nmdl.position_x"), ion::blob(&point_array(&xs))),
                (local("nmdl.position_y"), ion::blob(&point_array(&ys))),
                (local("nmdl.pressure"), ion::blob(&point_array(&pressure))),
            ]),
        ),
    ]);
    let read = grimoire::nbk::NbkStroke {
        points: xs.iter().zip(&ys).map(|(&x, &y)| (x as f64 + bx as f64, y as f64 + by as f64)).collect(),
        pressure: pressure.iter().map(|&p| (p as f64 as f32 / 4096.0).clamp(0.0, 1.0)).collect(),
        thickness,
        brush,
    };
    (value, read)
}

/// A story fragment's value: its name and its strokes (and, when given, an entry naming another story).
pub fn story(name: &str, strokes: &[Vec<u8>], also: Option<&str>) -> Vec<u8> {
    let mut items = strokes.to_vec();
    if let Some(other) = also {
        items.push(ion::structure(&[(176, ion::string(other))]));
    }
    ion::structure(&[(176, ion::string(name)), (146, ion::list(&items))])
}

pub fn page_value(content: &[Vec<u8>]) -> Vec<u8> {
    page_on(content, None)
}

/// A page's value on the layout of template id `layout` (`nmdl.template_id`; None names none).
pub fn page_on(content: &[Vec<u8>], layout: Option<&str>) -> Vec<u8> {
    let mut fields = vec![(local("nmdl.canvas_width"), ion::int(15624)), (local("nmdl.canvas_height"), ion::int(20832))];
    if let Some(t) = layout {
        fields.push((local("nmdl.template_id"), ion::string(t)));
    }
    fields.push((141, ion::list(content)));
    ion::structure(&fields)
}

/// The symbol table's fragment: YJ_symbols, then the notebook's own (LOCAL).
pub fn symtab() -> Vec<u8> {
    ion::fragment(
        S_SYMTAB,
        &ion::structure(&[
            (S_IMPORTS, ion::list(&[ion::structure(&[(S_NAME, ion::string("YJ_symbols")), (S_VERSION, ion::int(10)), (S_MAX_ID, ion::int(851))])])),
            (S_SYMBOLS, ion::list(&LOCAL.iter().map(|s| ion::string(s)).collect::<Vec<_>>())),
        ]),
    )
}

/// A fragments table's row.
pub fn row(id: &str, blob: &[u8]) -> Vec<u8> {
    sqlite::record(&[sqlite::Col::Text(id), sqlite::Col::Text("blob"), sqlite::Col::Blob(blob)])
}

/// The metadata fragment: the notebook's reading order, and its templates.
pub fn metadata(order: Vec<Vec<u8>>, templates: Vec<Vec<u8>>) -> Vec<u8> {
    metadata_on(order, templates, None)
}

/// The same, naming the notebook's own layout (the template a page that names none is on).
pub fn metadata_on(order: Vec<Vec<u8>>, templates: Vec<Vec<u8>>, layout: Option<&str>) -> Vec<u8> {
    let collections = ion::list(&[
        ion::structure(&[(178, ion::string("note_template_collection")), (170, ion::list(&templates))]),
        ion::structure(&[(178, ion::symbol(351)), (170, ion::list(&order))]),
    ]);
    let mut fields = Vec::new();
    if let Some(t) = layout {
        fields.push((local("nmdl.template_id"), ion::string(t)));
    }
    fields.push((169, collections));
    ion::fragment(538, &ion::structure(&fields))
}

/// A Kindle notebook's `nbk`, as the Scribe writes one, and what it must read as. Each page names its stories
/// (`$176`), its last story names one more (found by the name it carries, not its id), every fifth page has a
/// stroke of its own in its content, and the symbol table sits among the fragments. Besides the pages in the
/// notebook's reading order: two template pages and a page in no order, each with ink, not read; and the deltas
/// table replaces the first page's first story and deletes the second page's. With `layouts`, the notebook holds
/// two layouts (RULED and DOTS, template pages in its template collection) and its pages are on them in turn: a
/// page in three names none and is on the notebook's own (RULED, its metadata's).
pub fn notebook(plan: &Plan, seed: u64) -> (Vec<u8>, Expect) {
    let mut rng = Rng(seed);
    let mut rows: Vec<Vec<u8>> = Vec::new();
    let symtab = symtab();
    let mut expect = Expect { pages: plan.pages, strokes_by_page: Vec::new(), points: 0, digest: 0, layouts: Vec::new() };
    let mut digest = Digest::new();
    let mut replaced_story: Option<Vec<u8>> = None;
    let mut order = Vec::new();
    for i in 0..plan.pages {
        let pid = format!("page-{i}");
        let mut content = Vec::new();
        let mut read: Vec<grimoire::nbk::NbkStroke> = Vec::new();
        if i % 5 == 0 {
            let (v, r) = stroke(&mut rng);
            content.push(v);
            read.push(r);
        }
        for k in 0..plan.stories_per_page {
            let name = format!("story-{i}-{k}");
            let last = k + 1 == plan.stories_per_page;
            let (values, strokes) = strokes_of(&mut rng, plan.strokes_per_story);
            let extra = format!("extra-{i}");
            rows.push(row(&name, &ion::fragment(259, &story(&name, &values, last.then_some(extra.as_str())))));
            if (i, k) == (0, 0) {
                rows.push(row("$ion_symbol_table", &symtab));
            }
            content.push(ion::structure(&[(176, ion::string(&name))]));
            if (i, k) == (0, 0) {
                // the delta's version is what reads
                let (values, strokes) = strokes_of(&mut rng, plan.strokes_per_story / 2 + 1);
                replaced_story = Some(ion::fragment(259, &story(&name, &values, last.then_some(extra.as_str()))));
                read.extend(strokes);
            } else if (i, k) != (1, 0) {
                read.extend(strokes);
            }
            if last {
                let (values, strokes) = strokes_of(&mut rng, 3);
                rows.push(row(&format!("x-{i}"), &ion::fragment(259, &story(&extra, &values, None))));
                if (i, k) != (1, 0) {
                    read.extend(strokes);
                }
            }
        }
        // (on layouts: a page in three names none and is on the notebook's own)
        let named = [None, Some(DOTS), Some(RULED)][i % 3].filter(|_| plan.layouts);
        rows.push(row(&pid, &ion::fragment(260, &page_on(&content, named))));
        expect.layouts.push(if plan.layouts { named.or(Some(RULED)) } else { None });
        order.push(ion::string(&pid));
        digest.page(15624.0, 20832.0, read.len());
        for s in &read {
            digest.stroke(s);
            expect.points += s.points.len();
        }
        expect.strokes_by_page.push(read.len());
    }
    // pages that are not the notebook's: two templates and one in no order, each with ink of its own
    let mut templates = Vec::new();
    for id in ["tpl-0", "tpl-1", "loose"] {
        let (values, _) = strokes_of(&mut rng, 4);
        rows.push(row(&format!("s-{id}"), &ion::fragment(259, &story(&format!("s-{id}"), &values, None))));
        rows.push(row(id, &ion::fragment(260, &page_value(&[ion::structure(&[(176, ion::string(&format!("s-{id}")))])]))));
        if id != "loose" {
            templates.push(ion::string(id));
        }
    }
    if plan.layouts {
        for (id, kind, graphic) in [(RULED, "ruled_1860x2480", kvg::ruled()), (DOTS, "dots_1860x2480", kvg::dots())] {
            for (rid, ftype, v) in layout_rows(id, kind, graphic) {
                rows.push(row(&rid, &ion::fragment(ftype, &v)));
            }
            templates.push(ion::string(id));
        }
    }
    rows.push(row("metadata", &metadata_on(order, templates, plan.layouts.then_some(RULED))));
    let delta = |id: &str, blob: &[u8], deleted: i64| {
        sqlite::record(&[sqlite::Col::Text(id), sqlite::Col::Text("blob"), sqlite::Col::Blob(blob), sqlite::Col::Int(deleted)])
    };
    let deltas = vec![delta("story-0-0", &replaced_story.unwrap(), 0), delta("story-1-0", &[], 1)];
    let mut db = sqlite::Db::new();
    db.table("fragments", "CREATE TABLE fragments(id char(40), payload_type char(10), payload_value blob)", &rows);
    db.table(
        "local_delta_fragments",
        "CREATE TABLE local_delta_fragments(id char(40), payload_type char(10), payload_value blob, deleted smallint)",
        &deltas,
    );
    drop(rows);
    expect.digest = digest.0;
    (fingerprint(&db.bytes()), expect)
}

pub fn tmp_root(name: &str) -> std::path::PathBuf {
    let dir = std::env::var("GRIMOIRE_TEST_TMP").map(std::path::PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
    let root = dir.join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    root
}

/// A small notebook: these fragments (id, type, value) in this order, then the symbol table and the reading
/// order `pages`. Its database, before the fingerprint records, and the fragments table's root page.
pub fn small_notebook(frags: &[(&str, u32, Vec<u8>)], pages: &[&str]) -> (Vec<u8>, u32) {
    small_notebook_on(frags, pages, &[], None)
}

/// The same with a template collection (`templates`, template page ids) and the notebook's own layout.
pub fn small_notebook_on(frags: &[(&str, u32, Vec<u8>)], pages: &[&str], templates: &[&str], layout: Option<&str>) -> (Vec<u8>, u32) {
    let mut rows: Vec<Vec<u8>> = frags.iter().map(|(id, ftype, v)| row(id, &ion::fragment(*ftype, v))).collect();
    rows.push(row("$ion_symbol_table", &symtab()));
    let ids = |l: &[&str]| l.iter().map(|p| ion::string(p)).collect::<Vec<_>>();
    rows.push(row("metadata", &metadata_on(ids(pages), ids(templates), layout)));
    let mut db = sqlite::Db::new();
    let root = db.table("fragments", "CREATE TABLE fragments(id char(40), payload_type char(10), payload_value blob)", &rows);
    (db.bytes(), root)
}

/// A content entry or story child naming the story `name`.
pub fn names(name: &str) -> Vec<u8> {
    ion::structure(&[(176, ion::string(name))])
}

/// Page n (from 1) of a database.
pub fn page_mut(db: &mut [u8], n: u32) -> &mut [u8] {
    let at = (n as usize - 1) * sqlite::PAGE;
    &mut db[at..at + sqlite::PAGE]
}

pub fn be16(b: &[u8], at: usize) -> usize {
    u16::from_be_bytes([b[at], b[at + 1]]) as usize
}

// ---- layouts: template pages and their drawings ----

/// The template ids of the generator's two layouts.
pub const RULED: &str = "lay-ruled";
pub const DOTS: &str = "lay-dots";

/// A template page (a layout) of id `id` and type name `kind`, whose content names one story, `<id>-s`, that
/// holds `graphic`: its fragments (id, type, value).
pub fn layout_rows(id: &str, kind: &str, graphic: Vec<u8>) -> Vec<(String, u32, Vec<u8>)> {
    let sid = format!("{id}-s");
    let entry = ion::structure(&[(598, ion::string(&format!("{id}-c"))), (176, ion::string(&sid)), (159, ion::symbol(269))]);
    let page = ion::structure(&[(local("nmdl.template_type"), ion::string(kind)), (174, ion::string(id)), (141, ion::list(&[entry]))]);
    let story = ion::structure(&[(176, ion::string(&sid)), (146, ion::list(&[graphic]))]);
    vec![(id.to_string(), 260, page), (sid, 259, story)]
}

/// A layout's drawing as a template's story holds it: a vector graphic (`$272`) of shapes (`$273`, paths).
pub mod kvg {
    use super::ion;

    /// The gray of a layout's lines, and black (ARGB).
    pub const GRAY: u32 = 0xFF88_8888;
    pub const BLACK: u32 = 0xFF00_0000;
    /// RULED: lines across the page, the first at RULE_TOP and then every RULE_STEP pixels, RULE_WIDTH wide, and
    /// a margin line down the page at MARGIN_X.
    pub const RULE_TOP: f64 = 133.5;
    pub const RULE_STEP: f64 = 111.0;
    pub const RULE_LINES: usize = 21;
    pub const RULE_WIDTH: f64 = 4.0;
    pub const MARGIN_X: f64 = 270.5;
    /// DOTS: a dot of DOT_R every DOT_STEP pixels both ways, the first at (DOT_STEP / 2, DOT_STEP / 2).
    pub const DOT_STEP: f64 = 105.0;
    pub const DOT_R: f64 = 6.0;

    /// A path's number: an int when it is a whole one, a float else (the Scribe writes both).
    pub fn num(v: f64) -> Vec<u8> {
        if v >= 0.0 && v.fract() == 0.0 && v < 1e15 {
            ion::int(v as u64)
        } else {
            ion::float(v)
        }
    }

    /// A path: instructions (0 move to x y, 1 line to x y, 2 quadratic, 3 cubic, 4 close) and their numbers.
    pub fn path(items: &[f64]) -> Vec<u8> {
        ion::list(&items.iter().map(|&v| num(v)).collect::<Vec<_>>())
    }

    pub fn line(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<u8> {
        path(&[0.0, x0, y0, 1.0, x1, y1])
    }

    /// A circle of radius r around (cx, cy): four cubic arcs, closed.
    pub fn circle(cx: f64, cy: f64, r: f64) -> Vec<u8> {
        let k = 0.552_284_75 * r;
        #[rustfmt::skip]
        let p = [
            0.0, cx + r, cy,
            3.0, cx + r, cy + k, cx + k, cy + r, cx, cy + r,
            3.0, cx - k, cy + r, cx - r, cy + k, cx - r, cy,
            3.0, cx - r, cy - k, cx - k, cy - r, cx, cy - r,
            3.0, cx + k, cy - r, cx + r, cy - k, cx + r, cy,
            4.0,
        ];
        path(&p)
    }

    /// A shape: a path stroked in `colour`, `width` pixels wide.
    pub fn stroked(path: Vec<u8>, colour: u32, width: f64) -> Vec<u8> {
        ion::structure(&[(249, path), (75, ion::int(colour as u64)), (76, ion::float(width)), (159, ion::symbol(273))])
    }

    /// A shape: a path filled in `colour`.
    pub fn filled(path: Vec<u8>, colour: u32) -> Vec<u8> {
        ion::structure(&[(249, path), (70, ion::int(colour as u64)), (159, ion::symbol(273))])
    }

    /// A shape: a path stroked in dashes (lengths in turn: dash, gap, ...), round capped.
    pub fn dashed(path: Vec<u8>, colour: u32, width: f64, dashes: &[f64]) -> Vec<u8> {
        let d = ion::list(&dashes.iter().map(|&v| ion::float(v)).collect::<Vec<_>>());
        ion::structure(&[(249, path), (75, ion::int(colour as u64)), (76, ion::float(width)), (77, ion::symbol(533)), (531, d), (159, ion::symbol(273))])
    }

    /// A vector graphic of w x h pixels holding these shapes (its box twice over, as the Scribe writes it).
    pub fn graphic(w: f64, h: f64, shapes: &[Vec<u8>]) -> Vec<u8> {
        let px = |v: f64| ion::structure(&[(307, ion::float(v)), (306, ion::symbol(308))]);
        ion::structure(&[(598, ion::string("kvg")), (56, px(w)), (57, px(h)), (250, ion::list(shapes)), (66, num(w)), (67, num(h)), (159, ion::symbol(272))])
    }

    /// RULED's drawing.
    pub fn ruled() -> Vec<u8> {
        let mut shapes: Vec<Vec<u8>> = (0..RULE_LINES).map(|k| {
            let y = RULE_TOP + k as f64 * RULE_STEP;
            stroked(line(0.0, y, 1860.0, y), GRAY, RULE_WIDTH)
        }).collect();
        shapes.push(stroked(line(MARGIN_X, 0.0, MARGIN_X, 2480.0), GRAY, RULE_WIDTH));
        graphic(1860.0, 2480.0, &shapes)
    }

    /// GRID: lines both ways every GRID_STEP pixels, the first at GRID_STEP / 2, RULE_WIDTH wide.
    pub const GRID_STEP: f64 = 155.0;

    pub fn grid() -> Vec<u8> {
        let mut shapes = Vec::new();
        let mut at = GRID_STEP / 2.0;
        while at < 2480.0 {
            shapes.push(stroked(line(0.0, at, 1860.0, at), GRAY, RULE_WIDTH));
            if at < 1860.0 {
                shapes.push(stroked(line(at, 0.0, at, 2480.0), GRAY, RULE_WIDTH));
            }
            at += GRID_STEP;
        }
        graphic(1860.0, 2480.0, &shapes)
    }

    /// DOTS's drawing.
    pub fn dots() -> Vec<u8> {
        let mut shapes = Vec::new();
        let mut y = DOT_STEP / 2.0;
        while y < 2480.0 {
            let mut x = DOT_STEP / 2.0;
            while x < 1860.0 {
                shapes.push(filled(circle(x, y, DOT_R), GRAY));
                x += DOT_STEP;
            }
            y += DOT_STEP;
        }
        graphic(1860.0, 2480.0, &shapes)
    }
}
