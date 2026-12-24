//! `pdfxray diff`: the pairing of two documents as JSON, narrowed to a scope and a page.

use std::borrow::Cow;

use clap::ValueEnum;
use pdfxray_core::PageIx;
use pdfxray_core::diff::{
    Anchor, DiagnosticsDiff, FindingChange, FindingsDiff, Note, Offset, PageMatch, Pair, Pairing, Sides,
    Status, Summary, ValidationDiff,
};
use pdfxray_render::score::PageScore;
use serde::Serialize;

use crate::visual::{ScoreView, Settings};

/// The visual layer of a pairing (`--visual`): how it was measured, and the score of the page
/// pairs in scope, each naming its pages.
#[derive(Debug, Clone)]
pub(crate) struct Scores {
    /// How.
    pub(crate) settings: Settings,
    /// The scores; a page pair without one here was not scored.
    pub(crate) pages: Vec<PageScore>,
}

impl Scores {
    fn of(&self, m: &PageMatch) -> Option<&PageScore> {
        self.pages.iter().find(|s| (s.a, s.b) == (m.a, m.b))
    }
}

/// The visual score of a page pair as JSON: the score, or why there is none.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum PageVisual {
    /// Both pages drawn and compared.
    Scored(ScoreView),
    /// They could not be drawn on one grid.
    Refused {
        /// Why.
        refused: String,
    },
}

/// `--scope` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopeArg {
    /// Structure element pairs, the page residue and the diagnostics fixed and introduced.
    All,
    /// Structure element pairs and the page correspondence.
    Tags,
    /// The residue of each page pair: painted content outside the structure tree.
    Ink,
}

/// What to show of a pairing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DiffView {
    /// Which part of the comparison.
    pub(crate) scope: ScopeArg,
    /// Only page `N` of A (and what it corresponds to in B).
    pub(crate) page: Option<PageIx>,
    /// Keep the pairs and pages that did not change.
    pub(crate) include_unchanged: bool,
}

/// The JSON `pdfxray diff` prints.
#[derive(Debug, Serialize)]
pub(crate) struct DiffOutput<'a> {
    /// True when nothing in scope changed: the exit status is then 0.
    pub(crate) identical: bool,
    /// The scope shown.
    pub(crate) scope: ScopeArg,
    /// The page of A shown, when narrowed to one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) page: Option<PageIx>,
    /// Pairs by status, in scope.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) summary: Option<Summary>,
    /// The two documents.
    pub(crate) sides: &'a Sides,
    /// The global offset of B relative to A.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) offset: Option<&'a Offset>,
    /// Residual translation that still counts as not moved, points.
    pub(crate) tolerance: f64,
    /// What limited the comparison.
    #[serde(skip_serializing_if = "<[Note]>::is_empty")]
    pub(crate) notes: &'a [Note],
    /// Element pairs (`all`, `tags`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) pairs: Option<Vec<&'a Pair>>,
    /// Page pairs.
    pub(crate) pages: Vec<PageView<'a>>,
    /// Diagnostics fixed and introduced (`all`); narrowed to the page with `--page`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) diagnostics: Option<Cow<'a, DiagnosticsDiff>>,
    /// How the page pairs were scored visually (`--visual`); each page pair carries its score.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) visual: Option<Settings>,
}

/// A page pair as shown under a scope: the residue only where it is in scope.
#[derive(Debug, Serialize)]
pub(crate) struct PageView<'a> {
    /// Page of A.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) a: Option<PageIx>,
    /// Page of B.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) b: Option<PageIx>,
    /// Element pairs between the two pages.
    pub(crate) pairs: usize,
    /// Content outside the structure tree (`all`, `ink`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) residue: Option<&'a pdfxray_core::diff::Residue>,
    /// The visual score (`--visual`), beside the residue: they answer different questions. Absent
    /// for a page only one side has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) visual: Option<PageVisual>,
}

/// The visual score of `m` in `scores`, as JSON.
fn page_visual(scores: Option<&Scores>, m: &PageMatch) -> Option<PageVisual> {
    match scores?.of(m)?.visual.as_ref()? {
        Ok(v) => Some(PageVisual::Scored(ScoreView::from(v))),
        Err(why) => Some(PageVisual::Refused {
            refused: why.to_string(),
        }),
    }
}

/// True when a page pair changed in what `scope` looks at.
fn page_changed(m: &PageMatch, scope: ScopeArg) -> bool {
    let unpaired = m.a.is_none() || m.b.is_none();
    let renumbered = m.a != m.b;
    let residue = m.residue.only_a > 0 || m.residue.only_b > 0;
    match scope {
        ScopeArg::All => unpaired || renumbered || residue,
        ScopeArg::Tags => unpaired || renumbered,
        ScopeArg::Ink => unpaired || residue,
    }
}

/// Narrows `pairing` to what `view` asks for, with the visual `scores` of its page pairs when
/// there are any. A page pair whose ink differs at all is listed even when nothing else
/// changed on it; it does not make the documents differ (`identical`, and the exit status, come
/// from the pairing).
pub(crate) fn narrow<'a>(pairing: &'a Pairing, view: DiffView, scores: Option<&Scores>) -> DiffOutput<'a> {
    let partner = view
        .page
        .and_then(|n| pairing.pages.iter().find(|m| m.a == Some(n)).and_then(|m| m.b));
    let on_page = |x: &Pair| match view.page {
        None => true,
        Some(n) => x.page_a == Some(n) || (x.a.is_none() && partner.is_some() && x.page_b == partner),
    };
    let in_scope_pages: Vec<&PageMatch> = pairing
        .pages
        .iter()
        .filter(|m| view.page.is_none_or(|n| m.a == Some(n)))
        .collect();
    let with_pairs = view.scope != ScopeArg::Ink;
    let scoped_pairs: Vec<&Pair> = if with_pairs {
        pairing.pairs.iter().filter(|x| on_page(x)).collect()
    } else {
        Vec::new()
    };
    let mut summary = Summary::default();
    for x in &scoped_pairs {
        *match x.status {
            Status::Same => &mut summary.same,
            Status::Modified => &mut summary.modified,
            Status::Moved => &mut summary.moved,
            Status::Added => &mut summary.added,
            Status::Removed => &mut summary.removed,
        } += 1;
    }
    let diagnostics = (view.scope == ScopeArg::All).then(|| match view.page {
        None => Cow::Borrowed(&pairing.diagnostics),
        Some(_) => Cow::Owned(on_page_only(pairing, &on_page, |a, b| {
            view.page
                .is_some_and(|n| a == Some(n) || (a.is_none() && partner.is_some() && b == partner))
        })),
    });
    let identical = summary.is_unchanged()
        && pairing.offset.is_none()
        && !in_scope_pages.iter().any(|m| page_changed(m, view.scope))
        && diagnostics.as_deref().is_none_or(DiagnosticsDiff::is_unchanged);
    let pairs = with_pairs.then(|| {
        scoped_pairs
            .into_iter()
            .filter(|x| view.include_unchanged || x.status != Status::Same)
            .collect()
    });
    let looks_changed = |m: &PageMatch| {
        scores
            .and_then(|s| s.of(m))
            .and_then(|s| s.visual.as_ref())
            .is_some_and(|v| v.as_ref().is_ok_and(pdfxray_render::score::VisualScore::differs))
    };
    let pages = in_scope_pages
        .into_iter()
        .filter(|m| view.include_unchanged || page_changed(m, view.scope) || looks_changed(m))
        .map(|m| PageView {
            a: m.a,
            b: m.b,
            pairs: m.pairs,
            residue: (view.scope != ScopeArg::Tags).then_some(&m.residue),
            visual: page_visual(scores, m),
        })
        .collect();
    DiffOutput {
        identical,
        scope: view.scope,
        page: view.page,
        summary: with_pairs.then_some(summary),
        sides: &pairing.sides,
        offset: pairing.offset.as_ref(),
        tolerance: pairing.tolerance,
        notes: &pairing.notes,
        pairs,
        pages,
        diagnostics,
        visual: scores.map(|s| s.settings),
    }
}

/// The diagnostics of `pairing` whose anchor is on the page asked for: an element pair that
/// `on_page` keeps, or a page pair `page_pair` keeps. Document-wide findings are on no page.
fn on_page_only(
    pairing: &Pairing,
    on_page: &dyn Fn(&Pair) -> bool,
    page_pair: impl Fn(Option<PageIx>, Option<PageIx>) -> bool,
) -> DiagnosticsDiff {
    let keep = |c: &&FindingChange| match &c.on {
        Anchor::Element { pair, .. } => pairing.pairs.get(*pair).is_some_and(on_page),
        Anchor::Page { a, b } => page_pair(*a, *b),
        Anchor::Document => false,
    };
    let narrow = |f: &FindingsDiff| FindingsDiff {
        fixed: f.fixed.iter().filter(keep).cloned().collect(),
        introduced: f.introduced.iter().filter(keep).cloned().collect(),
        unchanged: f.unchanged,
    };
    DiagnosticsDiff {
        core: narrow(&pairing.diagnostics.core),
        validation: match &pairing.diagnostics.validation {
            ValidationDiff::Compared(f) => ValidationDiff::Compared(narrow(f)),
            other => other.clone(),
        },
    }
}

#[cfg(test)]
mod tests {
    use pdfxray_core::diff::{Confidence, PairKind, Residue, SideInfo, TOLERANCE};
    use pdfxray_core::{Document, NodeId, ObjRef};
    use pretty_assertions::assert_eq;

    use super::*;

    /// The pairing of the committed comparison pair `name`.
    fn pairing(name: &str) -> Pairing {
        let (a, b) = pdfxray_fixtures::pairs::pair(name);
        let open = |p: &std::path::Path| Document::open(p).unwrap_or_else(|e| panic!("{e}"));
        pdfxray_core::diff::pair(&open(&a), &open(&b))
    }

    fn view(scope: ScopeArg, page: Option<PageIx>) -> DiffView {
        DiffView {
            scope,
            page,
            include_unchanged: false,
        }
    }

    fn codes(out: &DiffOutput<'_>) -> Option<Vec<String>> {
        out.diagnostics
            .as_deref()
            .map(|d| d.core.introduced.iter().map(|c| c.code.clone()).collect())
    }

    /// The listed element pairs, by text.
    fn texts(out: &DiffOutput<'_>) -> Option<Vec<String>> {
        out.pairs
            .as_ref()
            .map(|v| v.iter().map(|x| x.text.clone()).collect())
    }

    /// The listed page pairs, with the residue each shows.
    fn page_pairs(out: &DiffOutput<'_>) -> Vec<(Option<PageIx>, Option<PageIx>, Option<Residue>)> {
        out.pages.iter().map(|m| (m.a, m.b, m.residue.copied())).collect()
    }

    fn strings(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|&s| s.to_owned()).collect()
    }

    /// An element pair of the hand-built pairing, named by `text`. A side has the element when it
    /// has a page for it.
    fn element(text: &str, status: Status, page_a: Option<PageIx>, page_b: Option<PageIx>) -> Pair {
        let node = |page: Option<PageIx>| page.map(|_| NodeId::StructElem(ObjRef::new(1, 0)));
        Pair {
            kind: PairKind::Element,
            status,
            a: node(page_a),
            b: node(page_b),
            role: "P".to_owned(),
            text: text.to_owned(),
            page_a,
            page_b,
            bbox_a: None,
            bbox_b: None,
            delta: None,
            reordered: false,
            changed: Vec::new(),
            rows: Vec::new(),
            confidence: Confidence {
                rung: None,
                method: None,
                unicode_a: None,
                unicode_b: None,
                degraded_a: false,
                degraded_b: false,
            },
        }
    }

    /// A finding B introduced, named by its code.
    fn finding(code: &str, on: Anchor) -> FindingChange {
        FindingChange {
            code: code.to_owned(),
            severity: None,
            message: String::new(),
            on,
        }
    }

    fn side(name: &str, pages: usize) -> SideInfo {
        SideInfo {
            name: name.to_owned(),
            pages,
            elements: 0,
            structure_only: false,
            degraded_pages: Vec::new(),
        }
    }

    /// A pairing no fixture produces: elements that cross pages, and findings on pages and on the
    /// document. A has 4 pages, B has 3. A's page 1 and page 3 are gone from B, A's page 2 is
    /// B's page 1, and B's page 2 is new. No page paints anything outside the structure tree.
    ///
    /// | pair        | A page | B page |
    /// |-------------|--------|--------|
    /// | `kept`      | 0      | 0      |
    /// | `moved-up`  | 2      | 0      |
    /// | `dropped-0` | 0      | -      |
    /// | `dropped-2` | 2      | -      |
    /// | `added-1`   | -      | 1      |
    ///
    /// B introduces one finding on the document, one on each page pair, and one on `added-1`.
    fn crossings() -> Pairing {
        let page = |a: Option<PageIx>, b: Option<PageIx>| PageMatch {
            a,
            b,
            pairs: 0,
            residue: Residue::default(),
        };
        let on_page = |a, b| Anchor::Page { a, b };
        Pairing {
            pairs: vec![
                element("kept", Status::Same, Some(0), Some(0)),
                element("moved-up", Status::Moved, Some(2), Some(0)),
                element("dropped-0", Status::Removed, Some(0), None),
                element("dropped-2", Status::Removed, Some(2), None),
                element("added-1", Status::Added, None, Some(1)),
            ],
            pages: vec![
                page(Some(0), Some(0)),
                page(Some(1), None),
                page(Some(2), Some(1)),
                page(None, Some(2)),
                page(Some(3), None),
            ],
            offset: None,
            tolerance: TOLERANCE,
            sides: Sides {
                a: side("a.pdf", 4),
                b: side("b.pdf", 3),
            },
            notes: Vec::new(),
            diagnostics: DiagnosticsDiff {
                core: FindingsDiff {
                    fixed: Vec::new(),
                    introduced: vec![
                        finding("on-document", Anchor::Document),
                        finding("on-page-0", on_page(Some(0), Some(0))),
                        finding("on-page-1", on_page(Some(1), None)),
                        finding("on-page-2", on_page(Some(2), Some(1))),
                        finding("on-new-page", on_page(None, Some(2))),
                        finding("on-page-3", on_page(Some(3), None)),
                        finding(
                            "on-added-1",
                            Anchor::Element {
                                pair: 4,
                                a: None,
                                b: Some(NodeId::StructElem(ObjRef::new(1, 0))),
                            },
                        ),
                    ],
                    unchanged: 0,
                },
                validation: ValidationDiff::NotRun,
            },
        }
    }

    #[test]
    fn a_page_pair_changes_by_what_its_scope_looks_at() {
        // Paired pages paint six items outside the structure tree each; `only_a` and `only_b`
        // count the ones the other side lacks. The pages one side has alone are blank.
        let ink = |only_a, only_b| Residue {
            a: 6,
            b: 6,
            only_a,
            only_b,
        };
        let page = |a, b, residue| PageMatch {
            a,
            b,
            pairs: 2,
            residue,
        };
        let cases = [
            ("same page, same ink", page(Some(0), Some(0), ink(0, 0))),
            ("renumbered, same ink", page(Some(1), Some(2), ink(0, 0))),
            ("blank page only B has", page(None, Some(1), Residue::default())),
            ("blank page only A has", page(Some(1), None, Residue::default())),
            ("one item only A paints", page(Some(0), Some(0), ink(1, 0))),
            ("one item only B paints", page(Some(0), Some(0), ink(0, 1))),
        ];
        let scopes = [ScopeArg::All, ScopeArg::Tags, ScopeArg::Ink];
        let changed: Vec<(&str, [bool; 3])> = cases
            .iter()
            .map(|(name, m)| (*name, scopes.map(|s| page_changed(m, s))))
            .collect();
        // Columns: all, tags, ink.
        assert_eq!(
            changed,
            vec![
                ("same page, same ink", [false, false, false]),
                ("renumbered, same ink", [true, true, false]),
                ("blank page only B has", [true, true, true]),
                ("blank page only A has", [true, true, true]),
                ("one item only A paints", [true, false, true]),
                ("one item only B paints", [true, false, true]),
            ]
        );
        // Smoke: under `all` a page pair changed exactly when the core calls it changed.
        let core: Vec<(&str, bool)> = cases.iter().map(|(name, m)| (*name, !m.is_unchanged())).collect();
        let all: Vec<(&str, bool)> = changed.iter().map(|(name, c)| (*name, c[0])).collect();
        assert_eq!(all, core);
    }

    #[test]
    fn a_page_keeps_its_own_pairs_page_and_findings() {
        // See `crossings` for the layout. Each page of A is asked for in turn, every pair shown.
        let p = crossings();
        let on = |n| {
            let out = narrow(
                &p,
                DiffView {
                    scope: ScopeArg::All,
                    page: Some(n),
                    include_unchanged: true,
                },
                None,
            );
            let pages: Vec<_> = page_pairs(&out).into_iter().map(|(a, b, _)| (a, b)).collect();
            (texts(&out), pages, codes(&out))
        };
        assert_eq!(
            (0..4).map(on).collect::<Vec<_>>(),
            vec![
                // B's page 0 is page 0's partner, but `moved-up` belongs to A's page 2.
                (
                    Some(strings(&["kept", "dropped-0"])),
                    vec![(Some(0), Some(0))],
                    Some(strings(&["on-page-0"])),
                ),
                // Gone from B: no partner, so nothing B alone has comes along.
                (Some(vec![]), vec![(Some(1), None)], Some(strings(&["on-page-1"]))),
                // B's page 1 is the partner: what B added there comes along, with its finding.
                (
                    Some(strings(&["moved-up", "dropped-2", "added-1"])),
                    vec![(Some(2), Some(1))],
                    Some(strings(&["on-page-2", "on-added-1"])),
                ),
                (Some(vec![]), vec![(Some(3), None)], Some(strings(&["on-page-3"]))),
            ]
        );
        // Smoke: without a page every pair and every finding is shown, the document's included.
        let whole = narrow(
            &p,
            DiffView {
                scope: ScopeArg::All,
                page: None,
                include_unchanged: true,
            },
            None,
        );
        assert_eq!(
            texts(&whole),
            Some(strings(&[
                "kept",
                "moved-up",
                "dropped-0",
                "dropped-2",
                "added-1"
            ]))
        );
        assert_eq!(
            codes(&whole),
            Some(strings(&[
                "on-document",
                "on-page-0",
                "on-page-1",
                "on-page-2",
                "on-new-page",
                "on-page-3",
                "on-added-1",
            ]))
        );
    }

    #[test]
    fn tags_differ_on_a_changed_pair_alone_and_list_only_that_pair() {
        // drop-alt: B's figure on page 0 lost its /Alt; its 25 elements pair one to one on the
        // same pages, and no page paints anything different outside the structure tree.
        let p = pairing("drop-alt");
        let tags = narrow(&p, view(ScopeArg::Tags, None), None);
        assert!(!tags.identical, "a modified pair makes the tags differ");
        assert_eq!(
            tags.summary,
            Some(Summary {
                same: 24,
                modified: 1,
                ..Summary::default()
            })
        );
        let pairs: Option<Vec<(&str, Status)>> = tags
            .pairs
            .as_ref()
            .map(|v| v.iter().map(|x| (x.role.as_str(), x.status)).collect());
        assert_eq!(pairs, Some(vec![("Figure", Status::Modified)]));
        assert_eq!(page_pairs(&tags), vec![]);
        // Smoke: the ink alone did not change, so `ink` finds the files identical.
        let ink = narrow(&p, view(ScopeArg::Ink, None), None);
        assert!(ink.identical, "the ink of drop-alt is unchanged");
        assert_eq!((texts(&ink), page_pairs(&ink)), (None, vec![]));
    }

    #[test]
    fn each_scope_lists_the_page_pairs_it_sees_change() {
        // insert-page: B gains a page at index 1. A's pages 1 and 2 become B's 2 and 3, and the
        // footer's page number is the one item each side paints alone there. Every page paints
        // six items outside the structure tree; the inserted page's six are B's alone.
        let p = pairing("insert-page");
        let renumbered = Residue {
            a: 6,
            b: 6,
            only_a: 1,
            only_b: 1,
        };
        let inserted = Residue {
            a: 0,
            b: 6,
            only_a: 0,
            only_b: 6,
        };
        let listed = |scope| page_pairs(&narrow(&p, view(scope, None), None));
        let with_ink = vec![
            (None, Some(1), Some(inserted)),
            (Some(1), Some(2), Some(renumbered)),
            (Some(2), Some(3), Some(renumbered)),
        ];
        assert_eq!(listed(ScopeArg::All), with_ink);
        assert_eq!(listed(ScopeArg::Ink), with_ink);
        assert_eq!(
            listed(ScopeArg::Tags),
            vec![
                (None, Some(1), None),
                (Some(1), Some(2), None),
                (Some(2), Some(3), None)
            ]
        );
        // Smoke: asking for unchanged pages adds page 0, which changed in no way.
        let every = narrow(
            &p,
            DiffView {
                scope: ScopeArg::All,
                page: None,
                include_unchanged: true,
            },
            None,
        );
        let same = Residue {
            a: 6,
            b: 6,
            only_a: 0,
            only_b: 0,
        };
        let mut all_pages = vec![(Some(0), Some(0), Some(same))];
        all_pages.extend(with_ink);
        assert_eq!(page_pairs(&every), all_pages);
    }

    #[test]
    fn diagnostics_follow_the_scope_and_the_page() {
        let p = pairing("drop-alt");
        // The figure that lost its /Alt is on page 0.
        let whole = narrow(&p, view(ScopeArg::All, None), None);
        assert_eq!(codes(&whole), Some(vec!["figure-alt-missing".to_owned()]));
        assert!(!whole.identical);
        assert_eq!(
            codes(&narrow(&p, view(ScopeArg::All, Some(0)), None)),
            Some(vec!["figure-alt-missing".to_owned()])
        );
        // Page 1 has neither a changed pair nor a changed diagnostic: identical.
        let page1 = narrow(&p, view(ScopeArg::All, Some(1)), None);
        assert_eq!(codes(&page1), Some(vec![]));
        assert!(page1.identical);
        // Only `all` carries diagnostics.
        assert_eq!(codes(&narrow(&p, view(ScopeArg::Tags, None), None)), None);
        assert_eq!(codes(&narrow(&p, view(ScopeArg::Ink, None), None)), None);
        // Smoke: the typed change is there too, so the finding rides a real pair.
        assert_eq!(whole.summary.map(|s| s.modified), Some(1));
    }
}
