//! The base document every pair mutates, and the knobs ([`Edit`]) that mutate it.
//!
//! A three-page tagged report: a title, headings, paragraphs, two figures with `/Alt` and a
//! Layout `/BBox`, a table of four visually and textually identical rows, and a page-number
//! footer artifact on every page. It is modelled once, as a tree of labelled elements over
//! integer-coordinate ink, and rendered into an [`ObjectGraph`] so that numbering, content
//! encoding and every mutation are independent choices.

use std::collections::BTreeMap;

use crate::graph::{Numbering, ObjectGraph};
use crate::writer::{PdfVersion, WriterError};

/// Page width and height in points.
pub(super) const PAGE: (i32, i32) = (300, 400);
/// Footer origin before any offset.
const FOOTER_AT: (i32, i32) = (135, 20);
/// Gray level of figure fills.
const FIGURE_GRAY: &str = "0.25";

/// A filled rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Fill {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

const fn fill(x: i32, y: i32, w: i32, h: i32) -> Fill {
    Fill { x, y, w, h }
}

/// The ink of one leaf element.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ink {
    /// One line of Helvetica.
    Text {
        size: i32,
        x: i32,
        y: i32,
        text: &'static str,
    },
    /// Gray filled rectangles.
    Figure(Vec<Fill>),
}

/// A structure element of the model.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Node {
    label: String,
    role: &'static str,
    alt: Option<&'static str>,
    /// Page key (0, 1, 2 for the base pages; [`INSERTED_PAGE`] for the inserted one).
    page: usize,
    kids: Kids,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kids {
    Ink(Ink),
    Elems(Vec<Node>),
}

/// Page key of the page `insert-page` adds.
pub(super) const INSERTED_PAGE: usize = 3;

fn text(
    label: &str,
    role: &'static str,
    page: usize,
    size: i32,
    (x, y): (i32, i32),
    text: &'static str,
) -> Node {
    Node {
        label: label.to_owned(),
        role,
        alt: None,
        page,
        kids: Kids::Ink(Ink::Text { size, x, y, text }),
    }
}

fn figure(label: &str, page: usize, alt: &'static str, fills: Vec<Fill>) -> Node {
    Node {
        label: label.to_owned(),
        role: "Figure",
        alt: Some(alt),
        page,
        kids: Kids::Ink(Ink::Figure(fills)),
    }
}

/// Text of every identical table row: label cell, value cell.
pub(super) const ROW_TEXT: [&str; 2] = ["Balanced", "Yes"];
/// Baselines of the four table rows.
const ROW_Y: [i32; 4] = [290, 270, 250, 230];

/// The base document's elements below `Document`, in `/K` order (which is also paint order).
fn base_tree() -> Vec<Node> {
    let rows = ROW_Y
        .iter()
        .enumerate()
        .map(|(i, &y)| Node {
            label: format!("el.row{i}"),
            role: "TR",
            alt: None,
            page: 2,
            kids: Kids::Elems(vec![
                text(&format!("el.row{i}.label"), "TD", 2, 11, (30, y), ROW_TEXT[0]),
                text(&format!("el.row{i}.value"), "TD", 2, 11, (150, y), ROW_TEXT[1]),
            ]),
        })
        .collect();
    vec![
        text("el.title", "H1", 0, 20, (30, 350), "Quarterly report"),
        text(
            "el.intro",
            "P",
            0,
            11,
            (30, 320),
            "This report covers the third quarter.",
        ),
        text("el.background", "H2", 0, 14, (30, 290), "Background"),
        text(
            "el.growth",
            "P",
            0,
            11,
            (30, 266),
            "Revenue grew in every region.",
        ),
        figure(
            "el.chart",
            0,
            "Bar chart of revenue by region",
            vec![
                fill(30, 148, 120, 1),
                fill(40, 150, 25, 60),
                fill(80, 150, 25, 80),
                fill(120, 150, 25, 45),
            ],
        ),
        text("el.method", "H2", 1, 14, (30, 350), "Method"),
        text(
            "el.compare",
            "P",
            1,
            11,
            (30, 326),
            "We compared invoices against the ledger.",
        ),
        text(
            "el.audit",
            "P",
            1,
            11,
            (30, 306),
            "Each region was audited twice.",
        ),
        figure(
            "el.flow",
            1,
            "Flow diagram of the audit",
            vec![
                fill(30, 200, 60, 40),
                fill(90, 219, 30, 2),
                fill(120, 200, 60, 40),
            ],
        ),
        text("el.results", "H2", 2, 14, (30, 350), "Results"),
        text("el.balanced", "P", 2, 11, (30, 326), "All regions balanced."),
        Node {
            label: "el.table".to_owned(),
            role: "Table",
            alt: None,
            page: 2,
            kids: Kids::Elems(rows),
        },
    ]
}

/// The elements of the page `insert-page` adds.
fn inserted_tree() -> Vec<Node> {
    vec![
        text(
            "el.note-heading",
            "H2",
            INSERTED_PAGE,
            14,
            (30, 350),
            "Interim note",
        ),
        text(
            "el.note",
            "P",
            INSERTED_PAGE,
            11,
            (30, 326),
            "This page was added after review.",
        ),
    ]
}

/// How the page-number footer reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Footer {
    /// `Page 3`.
    #[default]
    Word,
    /// `- 3 -`.
    Dashes,
}

impl Footer {
    pub(super) fn text(self, page_index: usize) -> String {
        let n = page_index + 1;
        match self {
            Self::Word => format!("Page {n}"),
            Self::Dashes => format!("- {n} -"),
        }
    }
}

/// How objects are numbered and ordered in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Numbers<'a> {
    /// `1, 2, 3...` in declaration order, written in declaration order.
    #[default]
    Sequential,
    /// The numbers of the given side for every label it has; new labels get fresh numbers after
    /// the largest one. Written in declaration order.
    Stable(&'a Numbering),
    /// Every object gets `SCRAMBLE_BASE - 3 * i` (declaration index `i`): reversed, sparse, none
    /// equal to its sequential number. Written in label order, unlike either numbering.
    Scrambled,
}

/// First number of [`Numbers::Scrambled`].
const SCRAMBLE_BASE: u32 = 200;

/// The mutation knobs. [`Edit::default`] is the base document.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Edit<'a> {
    /// Translation applied to every coordinate of the page content.
    pub(super) offset: (i32, i32),
    /// One element's ink moved by `(dx, dy)`.
    pub(super) moved: Option<(&'a str, (i32, i32))>,
    /// Two children of `Document` swapped in `/K`.
    pub(super) swap: Option<(&'a str, &'a str)>,
    /// `/Alt` dropped from this element.
    pub(super) drop_alt: Option<&'a str>,
    /// `/S` of this element replaced.
    pub(super) retag: Option<(&'a str, &'static str)>,
    /// The note page inserted at this page index.
    pub(super) insert_page_at: Option<usize>,
    /// Footer wording.
    pub(super) footer: Footer,
    /// This table row removed (no reflow).
    pub(super) remove_row: Option<usize>,
    /// Content streams rewritten into an equivalent but different encoding.
    pub(super) rewrite_content: bool,
    /// Numbering and byte order.
    pub(super) numbers: Numbers<'a>,
    /// No structure tree, no `/MarkInfo`, no marked content: the same ink, untagged.
    pub(super) untagged: bool,
    /// One leaf's text replaced (same position, same size).
    pub(super) retext: Option<(&'a str, &'static str)>,
}

/// What the generator knows about one element of a built side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ElemInfo {
    pub(super) role: String,
    pub(super) text: Option<String>,
    pub(super) alt: Option<String>,
    /// Page index (display order), for leaves.
    pub(super) page: Option<usize>,
    pub(super) parent: String,
    /// Child labels in `/K` order.
    pub(super) kids: Vec<String>,
}

/// What the generator knows about one page of a built side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PageInfo {
    pub(super) key: usize,
    pub(super) label: String,
    pub(super) footer: String,
    pub(super) streams: Vec<String>,
    pub(super) forms: Vec<String>,
    /// `(element label, MCID)` in paint order.
    pub(super) mcids: Vec<(String, i32)>,
    /// The text of every text leaf, in paint order (the footer is [`PageInfo::footer`]).
    pub(super) texts: Vec<String>,
}

/// A built document plus the generator's view of it.
#[derive(Debug, Clone)]
pub(super) struct Side {
    pub(super) pdf: Vec<u8>,
    pub(super) numbers: Numbering,
    /// Labels in declaration order.
    pub(super) labels: Vec<String>,
    /// Elements by label; `el.document` included.
    pub(super) elements: BTreeMap<String, ElemInfo>,
    /// Pages in display order.
    pub(super) pages: Vec<PageInfo>,
}

impl Side {
    pub(super) fn number(&self, label: &str) -> Option<u32> {
        self.numbers.get(label).copied()
    }
}

/// A leaf on a page, in paint order.
struct Leaf<'n> {
    label: &'n str,
    /// Content-stream tag: always the *base* role, retagging does not touch content.
    tag: &'static str,
    ink: Ink,
}

/// Builds one side.
pub(super) fn build(edit: &Edit<'_>) -> Result<Side, WriterError> {
    let mut tree = base_tree();
    let mut order: Vec<usize> = vec![0, 1, 2];
    if let Some(at) = edit.insert_page_at {
        order.insert(at, INSERTED_PAGE);
        let index_of = |key: usize| order.iter().position(|&k| k == key).unwrap_or(usize::MAX);
        let before = tree
            .iter()
            .position(|n| index_of(n.page) > at)
            .unwrap_or(tree.len());
        tree.splice(before..before, inserted_tree());
    }
    if let Some(row) = edit.remove_row {
        for node in &mut tree {
            if let Kids::Elems(kids) = &mut node.kids {
                kids.retain(|k| k.label != format!("el.row{row}"));
            }
        }
    }
    let page_index = |key: usize| order.iter().position(|&k| k == key);

    // Paint order is the base tree order: swapping `/K` must not move ink.
    let mut leaves: BTreeMap<usize, Vec<Leaf<'_>>> = BTreeMap::new();
    collect_leaves(&tree, &mut leaves);
    for leaf in leaves.values_mut().flatten() {
        let (mx, my) = match edit.moved {
            Some((label, delta)) if label == leaf.label => delta,
            _ => (0, 0),
        };
        leaf.ink = translate(&leaf.ink, (edit.offset.0 + mx, edit.offset.1 + my));
        if let (Some((label, to)), Ink::Text { text, .. }) = (edit.retext, &mut leaf.ink)
            && label == leaf.label
        {
            *text = to;
        }
    }

    let mut g = ObjectGraph::new();
    g.object(
        "catalog",
        if edit.untagged {
            "<< /Type /Catalog /Pages @pages /Lang (en-US) >>"
        } else {
            "<< /Type /Catalog /Pages @pages /StructTreeRoot @struct.root /MarkInfo << /Marked true >> /Lang (en-US) >>"
        },
    );
    let kids: Vec<String> = order.iter().map(|k| format!("@page.{k}")).collect();
    g.object(
        "pages",
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            order.len()
        ),
    );
    g.object(
        "font.helv",
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    );

    let mut pages = Vec::new();
    let mut mcid_of: BTreeMap<String, (usize, i32)> = BTreeMap::new();
    for (index, &key) in order.iter().enumerate() {
        let page_leaves = leaves.remove(&key).unwrap_or_default();
        let count = i32::try_from(page_leaves.len()).unwrap_or(i32::MAX);
        let mcids: Vec<(String, i32)> = page_leaves
            .iter()
            .zip(0..)
            .map(|(leaf, i)| {
                let m = if edit.rewrite_content { count - 1 - i } else { i };
                (leaf.label.to_owned(), m)
            })
            .collect();
        for (label, m) in &mcids {
            mcid_of.insert(label.clone(), (key, *m));
        }
        let footer = edit.footer.text(index);
        let at = (FOOTER_AT.0 + edit.offset.0, FOOTER_AT.1 + edit.offset.1);
        let texts = page_leaves
            .iter()
            .filter_map(|leaf| match leaf.ink {
                Ink::Text { text, .. } => Some(text.to_owned()),
                Ink::Figure(_) => None,
            })
            .collect();
        let (streams, forms) = if edit.rewrite_content {
            rewritten_content(&mut g, key, &page_leaves, &mcids, &footer, at)
        } else {
            let marks = (!edit.untagged).then_some(mcids.as_slice());
            let data = plain_content(&page_leaves, marks, &footer, at);
            let label = format!("content.{key}");
            g.stream(label.clone(), "", data.into_bytes());
            (vec![label], Vec::new())
        };
        let contents = match streams.as_slice() {
            [one] => format!("@{one}"),
            many => format!(
                "[{}]",
                many.iter().map(|s| format!("@{s}")).collect::<Vec<_>>().join(" ")
            ),
        };
        let xobjects = if forms.is_empty() {
            String::new()
        } else {
            let entries: Vec<String> = forms
                .iter()
                .enumerate()
                .map(|(i, f)| format!("/Fx{i} @{f}"))
                .collect();
            format!(" /XObject << {} >>", entries.join(" "))
        };
        let label = format!("page.{key}");
        let tagging = if edit.untagged {
            String::new()
        } else {
            format!(" /StructParents {key} /Tabs /S")
        };
        g.object(
            label.clone(),
            format!(
                "<< /Type /Page /Parent @pages /MediaBox [0 0 {} {}]{tagging} /Resources << /Font << /F1 @font.helv >>{xobjects} >> /Contents {contents} >>",
                PAGE.0, PAGE.1
            ),
        );
        pages.push(PageInfo {
            key,
            label,
            footer,
            streams,
            forms,
            mcids: if edit.untagged { Vec::new() } else { mcids },
            texts,
        });
    }
    if edit.untagged {
        return finish(&g, edit.numbers, BTreeMap::new(), pages);
    }

    // Structure tree.
    let mut elements = BTreeMap::new();
    let mut top: Vec<String> = tree.iter().map(|n| n.label.clone()).collect();
    if let Some((x, y)) = edit.swap {
        let (i, j) = (top.iter().position(|l| l == x), top.iter().position(|l| l == y));
        if let (Some(i), Some(j)) = (i, j) {
            top.swap(i, j);
        }
    }
    g.object(
        "struct.root",
        format!(
            "<< /Type /StructTreeRoot /K @el.document /ParentTree @parent-tree /ParentTreeNextKey {} >>",
            order.iter().max().map_or(0, |m| m + 1)
        ),
    );
    g.object(
        "el.document",
        format!(
            "<< /Type /StructElem /S /Document /P @struct.root /K [{}] >>",
            refs(&top)
        ),
    );
    elements.insert(
        "el.document".to_owned(),
        ElemInfo {
            role: "Document".to_owned(),
            text: None,
            alt: None,
            page: None,
            parent: "struct.root".to_owned(),
            kids: top.clone(),
        },
    );
    let by_label: BTreeMap<&str, &Node> = tree.iter().map(|n| (n.label.as_str(), n)).collect();
    for label in &top {
        if let Some(node) = by_label.get(label.as_str()) {
            emit_element(&mut g, &mut elements, node, "el.document", edit, &mcid_of, &|k| {
                page_index(k)
            });
        }
    }

    // Parent tree: per page key, owners indexed by MCID.
    let mut nums = Vec::new();
    let mut keys: Vec<&PageInfo> = pages.iter().collect();
    keys.sort_by_key(|p| p.key);
    for page in keys {
        let mut owners = page.mcids.clone();
        owners.sort_by_key(|(_, m)| *m);
        let arr: Vec<String> = owners.iter().map(|(l, _)| format!("@{l}")).collect();
        nums.push(format!("{} [{}]", page.key, arr.join(" ")));
    }
    g.object("parent-tree", format!("<< /Nums [{}] >>", nums.join(" ")));
    finish(&g, edit.numbers, elements, pages)
}

/// Numbers and writes `g`.
fn finish(
    g: &ObjectGraph,
    numbers: Numbers<'_>,
    elements: BTreeMap<String, ElemInfo>,
    pages: Vec<PageInfo>,
) -> Result<Side, WriterError> {
    let labels: Vec<String> = g.labels().map(str::to_owned).collect();
    let (numbers, write_order) = numbering(&labels, numbers);
    let order_refs: Vec<&str> = write_order.iter().map(String::as_str).collect();
    let out = g.write(PdfVersion::V1_7, &numbers, &order_refs, "catalog")?;
    Ok(Side {
        pdf: out.bytes,
        numbers,
        labels,
        elements,
        pages,
    })
}

fn refs(labels: &[String]) -> String {
    labels
        .iter()
        .map(|l| format!("@{l}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn numbering(labels: &[String], numbers: Numbers<'_>) -> (Numbering, Vec<String>) {
    match numbers {
        Numbers::Sequential => (labels.iter().cloned().zip(1..).collect(), labels.to_vec()),
        Numbers::Stable(base) => {
            let mut next = base.values().max().copied().unwrap_or(0) + 1;
            let mut map = Numbering::new();
            for label in labels {
                let n = base.get(label).copied().unwrap_or_else(|| {
                    next += 1;
                    next - 1
                });
                map.insert(label.clone(), n);
            }
            (map, labels.to_vec())
        }
        Numbers::Scrambled => {
            let map = labels
                .iter()
                .cloned()
                .zip((0..).map(|i: u32| SCRAMBLE_BASE - 3 * i))
                .collect();
            let mut order = labels.to_vec();
            order.sort();
            (map, order)
        }
    }
}

fn collect_leaves<'n>(nodes: &'n [Node], out: &mut BTreeMap<usize, Vec<Leaf<'n>>>) {
    for node in nodes {
        match &node.kids {
            Kids::Ink(ink) => out.entry(node.page).or_default().push(Leaf {
                label: &node.label,
                tag: node.role,
                ink: ink.clone(),
            }),
            Kids::Elems(kids) => collect_leaves(kids, out),
        }
    }
}

fn translate(ink: &Ink, (dx, dy): (i32, i32)) -> Ink {
    match ink {
        Ink::Text { size, x, y, text } => Ink::Text {
            size: *size,
            x: x + dx,
            y: y + dy,
            text,
        },
        Ink::Figure(fills) => Ink::Figure(fills.iter().map(|f| fill(f.x + dx, f.y + dy, f.w, f.h)).collect()),
    }
}

/// Union of the fills: `[x0 y0 x1 y1]`.
fn bounds(fills: &[Fill]) -> [i32; 4] {
    let x0 = fills.iter().map(|f| f.x).min().unwrap_or(0);
    let y0 = fills.iter().map(|f| f.y).min().unwrap_or(0);
    let x1 = fills.iter().map(|f| f.x + f.w).max().unwrap_or(0);
    let y1 = fills.iter().map(|f| f.y + f.h).max().unwrap_or(0);
    [x0, y0, x1, y1]
}

fn emit_element(
    g: &mut ObjectGraph,
    elements: &mut BTreeMap<String, ElemInfo>,
    node: &Node,
    parent: &str,
    edit: &Edit<'_>,
    mcid_of: &BTreeMap<String, (usize, i32)>,
    page_index: &dyn Fn(usize) -> Option<usize>,
) {
    let role = match edit.retag {
        Some((label, to)) if label == node.label => to,
        _ => node.role,
    };
    let alt = node.alt.filter(|_| edit.drop_alt != Some(node.label.as_str()));
    let mut dict = format!("<< /Type /StructElem /S /{role} /P @{parent}");
    let (kids, text, page) = match &node.kids {
        Kids::Ink(ink) => {
            let (key, mcid) = mcid_of.get(&node.label).copied().unwrap_or((node.page, -1));
            dict.push_str(" /Pg @page.");
            dict.push_str(&key.to_string());
            dict.push_str(" /K ");
            dict.push_str(&mcid.to_string());
            let text = match ink {
                Ink::Text { text, .. } => Some((*text).to_owned()),
                Ink::Figure(_) => None,
            };
            (Vec::new(), text, page_index(key))
        }
        Kids::Elems(kids) => {
            let labels: Vec<String> = kids.iter().map(|k| k.label.clone()).collect();
            dict.push_str(" /K [");
            dict.push_str(&refs(&labels));
            dict.push(']');
            (labels, None, None)
        }
    };
    if let Some(alt) = alt {
        dict.push_str(" /Alt (");
        dict.push_str(alt);
        dict.push(')');
    }
    if let Kids::Ink(Ink::Figure(fills)) = &node.kids {
        let moved = match edit.moved {
            Some((label, d)) if label == node.label => d,
            _ => (0, 0),
        };
        let shifted: Vec<Fill> = fills
            .iter()
            .map(|f| {
                fill(
                    f.x + edit.offset.0 + moved.0,
                    f.y + edit.offset.1 + moved.1,
                    f.w,
                    f.h,
                )
            })
            .collect();
        let [x0, y0, x1, y1] = bounds(&shifted);
        let bbox = format!(" /A << /O /Layout /BBox [{x0} {y0} {x1} {y1}] >>");
        dict.push_str(&bbox);
    }
    dict.push_str(" >>");
    g.object(node.label.clone(), dict);
    elements.insert(
        node.label.clone(),
        ElemInfo {
            role: role.to_owned(),
            text,
            alt: alt.map(str::to_owned),
            page,
            parent: parent.to_owned(),
            kids,
        },
    );
    if let Kids::Elems(kids) = &node.kids {
        for kid in kids {
            emit_element(g, elements, kid, &node.label, edit, mcid_of, page_index);
        }
    }
}

const FOOTER_BDC: &str = "/Artifact << /Type /Pagination /Subtype /Footer >> BDC";

/// One stream, one `BT`/`ET` or `q`/`Q` per element, absolute `Td`, `re f` fills. With `mcids`
/// each element is marked with its MCID and the footer as an artifact; without, nothing is
/// marked.
fn plain_content(
    leaves: &[Leaf<'_>],
    mcids: Option<&[(String, i32)]>,
    footer: &str,
    (fx, fy): (i32, i32),
) -> String {
    let mark = |open: String, body: String| match mcids {
        Some(_) => format!("{open} {body} EMC"),
        None => body,
    };
    let mut lines = Vec::new();
    for (i, leaf) in leaves.iter().enumerate() {
        let tag = leaf.tag;
        let mcid = mcids.and_then(|m| m.get(i)).map_or(-1, |(_, m)| *m);
        let body = match &leaf.ink {
            Ink::Text { size, x, y, text } => format!("BT /F1 {size} Tf {x} {y} Td ({text}) Tj ET"),
            Ink::Figure(fills) => {
                let rects: Vec<String> = fills
                    .iter()
                    .map(|f| format!("{} {} {} {} re f", f.x, f.y, f.w, f.h))
                    .collect();
                format!("q {FIGURE_GRAY} g {} Q", rects.join(" "))
            }
        };
        lines.push(mark(format!("/{tag} << /MCID {mcid} >> BDC"), body));
    }
    lines.push(mark(
        FOOTER_BDC.to_owned(),
        format!("BT /F1 9 Tf {fx} {fy} Td ({footer}) Tj ET"),
    ));
    lines.join("\n")
}

/// Origin shift of the `q ... cm` wrapping every run of text in [`rewritten_content`].
const TEXT_RUN_SHIFT: (i32, i32) = (10, 5);
/// Number of content streams a rewritten page is split into.
const SPLIT_INTO: usize = 3;

/// Equivalent content, encoded differently: consecutive text elements share one `BT`/`ET` under a
/// shifted `cm` and move with relative `Td`; every other string is split across a `TJ` array;
/// figures are painted by form `XObject`s (one placed with `cm`, the next with `/Matrix`) built from
/// `m`/`l`/`h` paths; the footer is reached with two `Td`; the result is split into
/// [`SPLIT_INTO`] streams at token boundaries inside operations, the later ones Flate-compressed.
/// Returns the stream and form labels it added to `g`.
fn rewritten_content(
    graph: &mut ObjectGraph,
    key: usize,
    leaves: &[Leaf<'_>],
    mcids: &[(String, i32)],
    footer: &str,
    (fx, fy): (i32, i32),
) -> (Vec<String>, Vec<String>) {
    let mut ops: Vec<String> = Vec::new();
    let mut forms = Vec::new();
    let mut in_text: Option<(i32, i32)> = None; // current line start, in shifted space
    let (sx, sy) = TEXT_RUN_SHIFT;
    for (i, (leaf, (_, mcid))) in leaves.iter().zip(mcids).enumerate() {
        let tag = leaf.tag;
        match &leaf.ink {
            Ink::Text { size, x, y, text } => {
                let (tx, ty) = (x - sx, y - sy);
                let (dx, dy) = if let Some((lx, ly)) = in_text {
                    (tx - lx, ty - ly)
                } else {
                    ops.push(format!("q 1 0 0 1 {sx} {sy} cm BT"));
                    (tx, ty)
                };
                in_text = Some((tx, ty));
                let show = if i % 2 == 0 {
                    let mid = text.len() / 2;
                    format!("[({}) ({})] TJ", &text[..mid], &text[mid..])
                } else {
                    format!("({text}) Tj")
                };
                ops.push(format!(
                    "/{tag} << /MCID {mcid} >> BDC /F1 {size} Tf {dx} {dy} Td {show} EMC"
                ));
            }
            Ink::Figure(fills) => {
                if in_text.take().is_some() {
                    ops.push("ET Q".to_owned());
                }
                let [x0, y0, x1, y1] = bounds(fills);
                let paths: Vec<String> = fills
                    .iter()
                    .map(|f| {
                        let (left, bottom) = (f.x - x0, f.y - y0);
                        let (right, top) = (left + f.w, bottom + f.h);
                        format!("{left} {bottom} m {right} {bottom} l {right} {top} l {left} {top} l h f")
                    })
                    .collect();
                let name = format!("Fx{}", forms.len());
                let label = format!("form.{key}.{}", forms.len());
                let by_matrix = (key + forms.len()) % 2 == 1;
                let matrix = if by_matrix {
                    format!(" /Matrix [1 0 0 1 {x0} {y0}]")
                } else {
                    String::new()
                };
                graph.stream(
                    label.clone(),
                    format!(
                        "/Type /XObject /Subtype /Form /BBox [-1 -1 {} {}]{matrix} /Resources << >>",
                        x1 - x0 + 1,
                        y1 - y0 + 1
                    ),
                    format!("{FIGURE_GRAY} g\n{}", paths.join("\n")).into_bytes(),
                );
                forms.push(label);
                ops.push(if by_matrix {
                    format!("/{tag} << /MCID {mcid} >> BDC /{name} Do EMC")
                } else {
                    format!("/{tag} << /MCID {mcid} >> BDC q 1 0 0 1 {x0} {y0} cm /{name} Do Q EMC")
                });
            }
        }
    }
    if in_text.take().is_some() {
        ops.push("ET Q".to_owned());
    }
    ops.push(format!(
        "{FOOTER_BDC} BT /F1 9 Tf {fx} {} Td 0 -11 Td ({footer}) Tj ET EMC",
        fy + 11
    ));
    let content = ops.join("\n");

    let parts = split_at_tokens(&content, SPLIT_INTO);
    let mut streams = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let label = format!("content.{key}.{i}");
        if i == 0 {
            graph.stream(label.clone(), "", part.as_bytes().to_vec());
        } else {
            graph.stream(
                label.clone(),
                "/Filter /FlateDecode",
                crate::deflate::zlib(part.as_bytes()),
            );
        }
        streams.push(label);
    }
    (streams, forms)
}

/// Splits `content` into `n` parts at spaces outside string literals, near equal lengths. The
/// separating space is dropped: consecutive `/Contents` streams are separated by whitespace anyway.
pub(super) fn split_at_tokens(content: &str, n: usize) -> Vec<String> {
    let mut boundaries = Vec::new();
    let mut depth = 0u32;
    for (i, c) in content.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ' ' if depth == 0 => boundaries.push(i),
            _ => {}
        }
    }
    let mut cuts = Vec::new();
    for k in 1..n {
        let target = content.len() * k / n;
        if let Some(&cut) = boundaries
            .iter()
            .find(|&&b| b >= target && cuts.last().is_none_or(|&l| b > l))
        {
            cuts.push(cut);
        }
    }
    let mut parts = Vec::new();
    let mut start = 0;
    for cut in cuts {
        parts.push(content[start..cut].to_owned());
        start = cut + 1;
    }
    parts.push(content[start..].to_owned());
    parts
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::deflate::zlib;

    /// The body of the object labelled `label` in `side`'s file, between `N 0 obj\n` and
    /// `\nendobj`.
    fn object_text(side: &Side, label: &str) -> String {
        let number = side.number(label).unwrap();
        let pdf: String = side.pdf.iter().map(|&b| char::from(b)).collect();
        let header = format!("\n{number} 0 obj\n");
        let start = pdf.find(&header).unwrap() + header.len();
        let end = start + pdf[start..].find("\nendobj\n").unwrap();
        pdf[start..end].to_owned()
    }

    /// The data of the unfiltered stream labelled `label`, one operation per line.
    fn stream_lines(side: &Side, label: &str) -> Vec<String> {
        let body = object_text(side, label);
        let start = body.find(">>\nstream\n").unwrap() + ">>\nstream\n".len();
        let end = body.rfind("\nendstream").unwrap();
        body[start..end].lines().map(str::to_owned).collect()
    }

    #[test]
    fn a_moved_figure_moves_its_ink_and_its_layout_box_by_offset_plus_delta() {
        // Every coordinate is offset by (2, -2), and the chart on page 0 is moved by a further
        // (5, 7). Its fills span [30 148 150 230], so ink and /BBox move by (7, 5) to
        // [37 153 157 235]; the other page 0 elements move by the offset only.
        let side = build(&Edit {
            offset: (2, -2),
            moved: Some(("el.chart", (5, 7))),
            ..Edit::default()
        })
        .unwrap();

        assert_eq!(
            stream_lines(&side, "content.0"),
            [
                "/H1 << /MCID 0 >> BDC BT /F1 20 Tf 32 348 Td (Quarterly report) Tj ET EMC",
                "/P << /MCID 1 >> BDC BT /F1 11 Tf 32 318 Td (This report covers the third quarter.) Tj ET EMC",
                "/H2 << /MCID 2 >> BDC BT /F1 14 Tf 32 288 Td (Background) Tj ET EMC",
                "/P << /MCID 3 >> BDC BT /F1 11 Tf 32 264 Td (Revenue grew in every region.) Tj ET EMC",
                "/Figure << /MCID 4 >> BDC q 0.25 g 37 153 120 1 re f 47 155 25 60 re f 87 155 25 80 re f \
                 127 155 25 45 re f Q EMC",
                "/Artifact << /Type /Pagination /Subtype /Footer >> BDC BT /F1 9 Tf 137 18 Td (Page 1) Tj ET EMC",
            ]
        );
        let n = |label: &str| side.number(label).unwrap();
        assert_eq!(
            object_text(&side, "el.chart"),
            format!(
                "<< /Type /StructElem /S /Figure /P {} 0 R /Pg {} 0 R /K 4 /Alt (Bar chart of revenue by region) \
                 /A << /O /Layout /BBox [37 153 157 235] >> >>",
                n("el.document"),
                n("page.0")
            )
        );
        // Smoke: the flow diagram on page 1, not moved, spans [30 200 180 240] and shifts by the
        // offset alone.
        assert_eq!(
            object_text(&side, "el.flow"),
            format!(
                "<< /Type /StructElem /S /Figure /P {} 0 R /Pg {} 0 R /K 3 /Alt (Flow diagram of the audit) \
                 /A << /O /Layout /BBox [32 198 182 238] >> >>",
                n("el.document"),
                n("page.1")
            )
        );
    }

    #[test]
    fn stable_numbering_keeps_the_base_numbers_and_continues_after_the_largest() {
        // Base numbers `a` 7 and `c` 2; `b` and `d` are new, so they get 8 and 9.
        let base = Numbering::from([("a".to_owned(), 7), ("c".to_owned(), 2)]);
        let labels = ["a", "b", "c", "d"].map(str::to_owned);

        let (numbers, order) = numbering(&labels, Numbers::Stable(&base));

        let want = Numbering::from([
            ("a".to_owned(), 7),
            ("b".to_owned(), 8),
            ("c".to_owned(), 2),
            ("d".to_owned(), 9),
        ]);
        assert_eq!(numbers, want);
        assert_eq!(order, labels);
        // An empty base has no largest number: the fresh numbers start at 1, as sequential ones do.
        let empty = Numbering::new();
        let (from_empty, _) = numbering(&labels[..2], Numbers::Stable(&empty));
        assert_eq!(
            from_empty,
            Numbering::from([("a".to_owned(), 1), ("b".to_owned(), 2)])
        );
        // Smoke: exactly the sequential numbering of the same labels.
        assert_eq!(from_empty, numbering(&labels[..2], Numbers::Sequential).0);
    }

    /// The footer operation of [`rewritten_content`] for footer text `Page 1` or `Page 2` at
    /// (135, 20): moved up 11 points, then back down with a second `Td`.
    fn rewritten_footer(page: u32) -> String {
        format!(
            "/Artifact << /Type /Pagination /Subtype /Footer >> BDC BT /F1 9 Tf 135 31 Td 0 -11 Td \
             (Page {page}) Tj ET EMC"
        )
    }

    /// The graph [`rewritten_content`] should add for page `key`: `forms` (dictionary, data) as
    /// `form.<key>.<i>`, then `parts` as `content.<key>.<i>`, all but the first Flate-compressed.
    fn rewritten_graph(key: usize, forms: &[(&str, &str)], parts: &[String]) -> ObjectGraph {
        let mut g = ObjectGraph::new();
        for (i, (dict, data)) in forms.iter().enumerate() {
            g.stream(format!("form.{key}.{i}"), *dict, data.as_bytes().to_vec());
        }
        for (i, part) in parts.iter().enumerate() {
            if i == 0 {
                g.stream(format!("content.{key}.{i}"), "", part.as_bytes().to_vec());
            } else {
                g.stream(
                    format!("content.{key}.{i}"),
                    "/Filter /FlateDecode",
                    zlib(part.as_bytes()),
                );
            }
        }
        g
    }

    #[test]
    fn two_figures_on_one_rewritten_page_alternate_cm_and_matrix() {
        // Page key 0 holds two figures: `el.a` fills [10 20 40 60], `el.b` fills [50 60 60 65].
        // The first form (0 + 0, even) is placed with `cm`, the second (0 + 1, odd) by `/Matrix`.
        let leaves = [
            Leaf {
                label: "el.a",
                tag: "Figure",
                ink: Ink::Figure(vec![fill(10, 20, 30, 40)]),
            },
            Leaf {
                label: "el.b",
                tag: "Figure",
                ink: Ink::Figure(vec![fill(50, 60, 10, 5)]),
            },
        ];
        let mcids = [("el.a".to_owned(), 0), ("el.b".to_owned(), 1)];
        let mut g = ObjectGraph::new();

        let labels = rewritten_content(&mut g, 0, &leaves, &mcids, "Page 1", (135, 20));

        assert_eq!(
            labels,
            (
                vec![
                    "content.0.0".to_owned(),
                    "content.0.1".to_owned(),
                    "content.0.2".to_owned()
                ],
                vec!["form.0.0".to_owned(), "form.0.1".to_owned()],
            )
        );
        let ops = format!(
            "/Figure << /MCID 0 >> BDC q 1 0 0 1 10 20 cm /Fx0 Do Q EMC\n\
             /Figure << /MCID 1 >> BDC /Fx1 Do EMC\n{}",
            rewritten_footer(1)
        );
        let parts = [
            "/Figure << /MCID 0 >> BDC q 1 0 0 1 10 20 cm /Fx0 Do Q EMC\n/Figure <<",
            "/MCID 1 >> BDC /Fx1 Do EMC\n/Artifact << /Type /Pagination /Subtype",
            "/Footer >> BDC BT /F1 9 Tf 135 31 Td 0 -11 Td (Page 1) Tj ET EMC",
        ]
        .map(str::to_owned);
        // The three streams are the operations cut at two spaces.
        assert_eq!(parts.join(" "), ops);
        let want = rewritten_graph(
            0,
            &[
                (
                    "/Type /XObject /Subtype /Form /BBox [-1 -1 31 41] /Resources << >>",
                    "0.25 g\n0 0 m 30 0 l 30 40 l 0 40 l h f",
                ),
                (
                    "/Type /XObject /Subtype /Form /BBox [-1 -1 11 6] /Matrix [1 0 0 1 50 60] /Resources << >>",
                    "0.25 g\n0 0 m 10 0 l 10 5 l 0 5 l h f",
                ),
            ],
            &parts,
        );
        assert_eq!(g, want);

        // Smoke: on page key 1 the first figure is already odd (1 + 0), so it uses `/Matrix`.
        let mut odd = ObjectGraph::new();
        rewritten_content(&mut odd, 1, &leaves[..1], &mcids[..1], "Page 2", (135, 20));
        let odd_parts = [
            "/Figure << /MCID 0 >> BDC /Fx0 Do EMC\n/Artifact",
            "<< /Type /Pagination /Subtype /Footer >> BDC BT",
            "/F1 9 Tf 135 31 Td 0 -11 Td (Page 2) Tj ET EMC",
        ]
        .map(str::to_owned);
        assert_eq!(
            odd_parts.join(" "),
            format!("/Figure << /MCID 0 >> BDC /Fx0 Do EMC\n{}", rewritten_footer(2))
        );
        assert_eq!(
            odd,
            rewritten_graph(
                1,
                &[(
                    "/Type /XObject /Subtype /Form /BBox [-1 -1 31 41] /Matrix [1 0 0 1 10 20] /Resources << >>",
                    "0.25 g\n0 0 m 30 0 l 30 40 l 0 40 l h f",
                )],
                &odd_parts,
            )
        );
    }

    #[test]
    fn a_long_token_never_yields_the_same_cut_twice() {
        // "aaaaaaaaaa b c" is 14 bytes with spaces at 10 and 12. The cut targets for three parts
        // are 4 and 9: both land on the space at 10, so the second cut takes the next one, 12.
        assert_eq!(split_at_tokens("aaaaaaaaaa b c", 3), ["aaaaaaaaaa", "b", "c"]);
        // Spaces inside a string literal are not token boundaries.
        assert_eq!(split_at_tokens("(a b c d) Tj x", 3), ["(a b c d)", "Tj", "x"]);
        // Smoke: the only space is the first cut, so there is no second cut and only two parts.
        assert_eq!(split_at_tokens("aaaaaaaaaaaa b", 3), ["aaaaaaaaaaaa", "b"]);
    }
}
