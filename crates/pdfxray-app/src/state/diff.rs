//! A comparison: the open document (A) against a second one (B).
//!
//! [`AppState::diff`] holds the session while there is one; "diff mode" is `diff.is_some()`. The
//! open document stays [`AppState::document`], the A side, and every panel that is not about the
//! comparison keeps reading it. B is a second [`LoadedDocument`] here, beside the pairing of the
//! two, which [`pdfxray_core::diff::pair`] computes on a thread of its own: the app computes
//! nothing about either file, it shows the pairing.
//!
//! The pairing is invalidated whenever either side is read again (a drop, ⌘R) and recomputed in
//! the background; until it is back the canvas says so and the Changes list waits.
//!
//! Only what is about a comparison knows about sides: the selection ([`SelectionState::side`]),
//! the drawer's hit stack ([`HitStack::side`]) and the breadcrumb ([`AppState::path_on`]). A
//! [`NodeId`] has no side: nothing but `page:` and `box:` ids mean the same thing in two
//! versions of a file, so a pair always names both.
//!
//! [`SelectionState::side`]: super::SelectionState::side
//! [`HitStack::side`]: super::HitStack::side

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use pdfxray_core::diff::{Method, Pair, Pairing, Rung, Side, Status};
use pdfxray_core::{Badge, Document, NodeId, OpPosition, PageIx, Severity, TagBox, TreeNode};
use pdfxray_render::annotate::{ChangeShow, status_rgba};
use pdfxray_render::composite::{Fit, Mode};
use pdfxray_render::score::{VisualScore, percent};

use super::{AppState, LoadedDocument};
use crate::components::{Annotation, Tone};
use crate::diff_frames::DiffFrames;
use crate::stepper::Stepping;
use crate::tree_view::{Decor, TreeModel};

/// Pages per side above which a comparison warns that it will be slow and large. It never
/// refuses: a debugger shows what it is asked to (plan decision 23).
pub const PAGE_BUDGET: usize = 300;

/// How often the UI looks at the pairing thread while it runs.
const POLL: Duration = Duration::from_millis(30);

/// The badge code of a pair that was matched on weak evidence (see [`low_confidence`]).
pub const LOW_CONFIDENCE: &str = "pair-low-confidence";

/// Where the pairing is.
enum PairingState {
    /// The thread is pairing; the receiver gets its answer.
    Running {
        started: Instant,
        done: Receiver<Result<Pairing, String>>,
    },
    /// The pairing of the two sides as they are now.
    Ready(Arc<Pairing>),
    /// The thread failed; the reason.
    Failed(String),
}

/// What a row of the Changes list stands for. Rows are `group:N` nodes, `N` an index into
/// the session's rows (`DiffSession::rows`, private): a row is not a node of either document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeRow {
    /// A page pair, by its index in [`Pairing::pages`].
    Page(usize),
    /// A pair, by its index in [`Pairing::pairs`].
    Pair(usize),
    /// What changed outside the structure tree on a page pair (artifacts, untagged content),
    /// collapsed to one row.
    Residue(usize),
    /// The elements that are on no page.
    Unplaced,
}

/// Where a comparison's page pairs come from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PagePairing {
    /// The pages the pairing matched by what they hold; a page the other file has nothing like is
    /// shown alone.
    #[default]
    Matched,
    /// Page n of A with page n of B, whatever they hold: two files that share nothing are still
    /// shown side by side, overlaid and masked.
    ByNumber,
}

/// A comparison of the open document (A) with `b`.
pub struct DiffSession {
    /// The B side.
    pub b: LoadedDocument,
    pairing: PairingState,
    /// How the two pages are shown; enters side by side.
    pub mode: Mode,
    /// What to do when the pages differ in size or `/Rotate`: refuse until the user opts into
    /// scaling B to A.
    pub fit: Fit,
    /// Overlaid, the side whose reading order is drawn and whose content a click picks.
    pub active: Side,
    /// Which sides the paint-order stepper's buttons, keys and play move.
    pub stepping: Stepping,
    /// B's paint-order step ([`AppState::step_of`]); A's is the view's. `None` until the
    /// stepper runs while B is open.
    pub(crate) b_step: Option<OpPosition>,
    /// The Changes list shows unchanged pairs too.
    pub show_unchanged: bool,
    /// Where the page pairs come from. Two files that share no page are compared by number
    /// unless the user picks otherwise.
    pub page_pairing: PagePairing,
    /// The user picked [`Self::page_pairing`]: it is no longer chosen for them.
    page_pairing_chosen: bool,
    /// The page pair on the canvas: an index into [`Self::page_list`].
    pub page: usize,
    /// The selected pair, an index into [`Pairing::pairs`].
    selected: Option<usize>,
    /// The page pair holding the selection, an index into [`Pairing::pages`]: the row the
    /// Changes list rings when no row of a pair does (content outside every pair, an untagged
    /// page, an unchanged pair's element).
    holding: Option<usize>,
    /// The selection [`DiffSession::selected`] was read from.
    synced: Option<(Side, NodeId)>,
    /// What the canvas outlines: changed elements, and with ⇧T the unchanged ones too; `L`
    /// names them, `N`… adds the containers. Its own, not the View menu's: entering a
    /// comparison does not change how A alone is shown.
    pub show: ChangeShow,
    /// The canvas numbers the reading order (`R`): both sides side by side, the active side
    /// overlaid.
    pub order: bool,
    rows: Vec<ChangeRow>,
    tree: Option<TreeModel>,
    /// The pair of each element of either side, built on first use.
    index: Option<HashMap<(Side, NodeId), usize>>,
    /// B's tag boxes per page, read once.
    b_boxes: HashMap<PageIx, Arc<[TagBox]>>,
    /// The composite pictures of the canvas.
    pub(crate) frames: DiffFrames,
}

impl std::fmt::Debug for DiffSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiffSession")
            .field("b", &self.b.path)
            .field("mode", &self.mode)
            .field("page", &self.page)
            .field("selected", &self.selected)
            .finish_non_exhaustive()
    }
}

impl DiffSession {
    /// A session comparing `a` with `b`, pairing in the background.
    fn new(a: &Arc<Document>, b: LoadedDocument) -> Self {
        let pairing = start_pairing(a, &b.doc);
        Self {
            b,
            pairing,
            mode: Mode::SideBySide,
            fit: Fit::Refuse,
            active: Side::B,
            stepping: Stepping::default(),
            b_step: None,
            show_unchanged: false,
            page_pairing: PagePairing::default(),
            page_pairing_chosen: false,
            page: 0,
            selected: None,
            holding: None,
            synced: None,
            show: ChangeShow {
                unchanged: false,
                labels: true,
                nesting: false,
            },
            order: false,
            rows: Vec::new(),
            tree: None,
            index: None,
            b_boxes: HashMap::new(),
            frames: DiffFrames::default(),
        }
    }

    /// Pairs the two sides again: one of them was read again.
    fn restart(&mut self, a: &Arc<Document>) {
        self.pairing = start_pairing(a, &self.b.doc);
        self.selected = None;
        self.holding = None;
        self.synced = None;
        self.rows.clear();
        self.tree = None;
        self.index = None;
        self.b_boxes.clear();
        self.frames.clear();
    }

    /// Number of composite pictures asked of the drawing thread so far.
    pub fn pictures_drawn(&self) -> usize {
        self.frames.renders()
    }

    /// True while the drawing thread has not answered the latest picture.
    pub fn is_drawing(&self) -> bool {
        self.frames.is_pending()
    }

    /// Digest ([`crate::pixel_digest`]) of the composite last shown, with the page pair and mode
    /// it shows.
    pub fn shown_picture(
        &self,
    ) -> Option<(
        Option<PageIx>,
        Option<PageIx>,
        pdfxray_render::composite::Mode,
        u64,
    )> {
        self.frames
            .shown()
            .map(|(key, digest)| (key.a, key.b, key.mode, digest))
    }

    /// The tag boxes of page `page` of B.
    pub(crate) fn b_boxes(&mut self, page: PageIx) -> Arc<[TagBox]> {
        let doc = &self.b.doc;
        Arc::clone(
            self.b_boxes
                .entry(page)
                .or_insert_with(|| doc.tag_boxes(page).into()),
        )
    }

    /// The index in [`Pairing::pairs`] of the pair holding element `id` of `side`.
    pub fn pair_of(&mut self, side: Side, id: &NodeId) -> Option<usize> {
        let pairing = Arc::clone(self.pairing()?);
        let index = self.index.get_or_insert_with(|| {
            let mut index = HashMap::new();
            for (at, pair) in pairing.pairs.iter().enumerate() {
                if let Some(a) = &pair.a {
                    index.insert((Side::A, a.clone()), at);
                }
                if let Some(b) = &pair.b {
                    index.insert((Side::B, b.clone()), at);
                }
            }
            index
        });
        index.get(&(side, id.clone())).copied()
    }

    /// The pairing, once it is done.
    pub fn pairing(&self) -> Option<&Arc<Pairing>> {
        match &self.pairing {
            PairingState::Ready(pairing) => Some(pairing),
            PairingState::Running { .. } | PairingState::Failed(_) => None,
        }
    }

    /// True while the pairing thread runs.
    pub fn is_pairing(&self) -> bool {
        matches!(self.pairing, PairingState::Running { .. })
    }

    /// How long the pairing has been running, while it runs.
    pub fn pairing_for(&self) -> Option<Duration> {
        match &self.pairing {
            PairingState::Running { started, .. } => Some(started.elapsed()),
            PairingState::Ready(_) | PairingState::Failed(_) => None,
        }
    }

    /// Why the pairing failed, if it did.
    pub fn pairing_error(&self) -> Option<&str> {
        match &self.pairing {
            PairingState::Failed(why) => Some(why),
            PairingState::Running { .. } | PairingState::Ready(_) => None,
        }
    }

    /// Shows the page pair that holds page `page` of `side`, when there is one.
    pub fn show_page_of(&mut self, side: Side, page: PageIx) {
        let found = self.page_list().iter().position(|(a, b)| match side {
            Side::A => *a == Some(page),
            Side::B => *b == Some(page),
        });
        if let Some(index) = found {
            self.page = index;
        }
    }

    /// The page pairs the canvas steps through, A's page and B's, as [`Self::page_pairing`]
    /// says: the pairing's matches, or page n of each file together. Empty while pairing.
    pub fn page_list(&self) -> Vec<(Option<PageIx>, Option<PageIx>)> {
        let Some(pairing) = self.pairing() else {
            return Vec::new();
        };
        match self.page_pairing {
            PagePairing::Matched => pairing.pages.iter().map(|m| (m.a, m.b)).collect(),
            PagePairing::ByNumber => {
                // Every page of either file is in some match: the counts are the highest + 1.
                let count = |side: fn(&pdfxray_core::diff::PageMatch) -> Option<PageIx>| {
                    pairing
                        .pages
                        .iter()
                        .filter_map(side)
                        .max()
                        .map_or(0, |last| last + 1)
                };
                let (a, b) = (count(|m| m.a), count(|m| m.b));
                (0..a.max(b))
                    .map(|n| ((n < a).then_some(n), (n < b).then_some(n)))
                    .collect()
            }
        }
    }

    /// Takes page pairs from `pairing` from now on, the user's choice, keeping the page of A (or
    /// B) on the canvas.
    pub fn set_page_pairing(&mut self, pairing: PagePairing) {
        self.page_pairing_chosen = true;
        if self.page_pairing == pairing {
            return;
        }
        let shown = self.pages();
        self.page_pairing = pairing;
        self.page = shown
            .and_then(|(a, b)| position_of(&self.page_list(), a, b))
            .unwrap_or(0);
    }

    /// Where page pair `matched` of [`Pairing::pages`] is in [`Self::page_list`]: itself when
    /// pages are matched, the pair by number holding its page of A (or B) otherwise.
    fn list_index_of(&self, matched: usize) -> Option<usize> {
        if self.page_pairing == PagePairing::Matched {
            return Some(matched);
        }
        let m = self.pairing()?.pages.get(matched)?;
        position_of(&self.page_list(), m.a, m.b)
    }

    /// The selected pair.
    pub fn selected(&self) -> Option<&Pair> {
        self.pairing()?.pairs.get(self.selected?)
    }

    /// Index of the selected pair in [`Pairing::pairs`].
    pub fn selected_index(&self) -> Option<usize> {
        self.selected
    }

    /// Index in [`Pairing::pages`] of the page pair holding the selection.
    pub fn holding_page(&self) -> Option<usize> {
        self.holding
    }

    /// The pages of A and B on the canvas: either may be missing (a page only one side has, or
    /// past the last page of the shorter file by number).
    pub fn pages(&self) -> Option<(Option<PageIx>, Option<PageIx>)> {
        self.page_list().get(self.page).copied()
    }

    /// What the Changes row `id` stands for.
    pub fn row(&self, id: &NodeId) -> Option<ChangeRow> {
        match id {
            NodeId::Group(n) => self.rows.get(usize::try_from(*n).ok()?).copied(),
            _ => None,
        }
    }

    /// The row id of `target`, when the list has one.
    pub fn row_id(&self, target: ChangeRow) -> Option<NodeId> {
        let at = self.rows.iter().position(|r| *r == target)?;
        Some(NodeId::Group(u32::try_from(at).ok()?))
    }

    /// The Changes list, built from the pairing on first use and again when its filter changes.
    /// A page pair's row takes its visual score as soon as the canvas has drawn it.
    pub fn tree(&mut self) -> Option<&mut TreeModel> {
        let pairing = Arc::clone(self.pairing()?);
        if self.tree.is_none() {
            let (rows, roots) = change_tree(&pairing, self.show_unchanged);
            self.rows = rows;
            let rows = self.rows.clone();
            let scores = self.frames.scores();
            self.tree = Some(TreeModel::with_decor(roots, |node| {
                decor(&pairing, &rows, scores, node)
            }));
            // Every score so far is in the rows just built.
            drop(self.frames.take_scored());
        }
        let updates: Vec<_> = self
            .frames
            .take_scored()
            .into_iter()
            .filter_map(|(a, b)| {
                let page = pairing
                    .pages
                    .iter()
                    .position(|m| (m.a, m.b) == (Some(a), Some(b)))?;
                Some((
                    self.row_id(ChangeRow::Page(page))?,
                    visual_decor(self.frames.score(a, b)?),
                ))
            })
            .collect();
        let tree = self.tree.as_mut()?;
        for (id, (right, hover)) in updates {
            tree.set_right(&id, right, hover);
        }
        Some(tree)
    }

    /// The visual score of the page pair at `page` in [`Pairing::pages`], once the canvas has
    /// drawn it on one grid.
    pub fn visual_score(&self, page: usize) -> Option<&VisualScore> {
        let m = self.pairing()?.pages.get(page)?;
        self.frames.score(m.a?, m.b?)
    }

    /// Shows or hides the unchanged pairs in the Changes list.
    pub fn set_show_unchanged(&mut self, show: bool) {
        if self.show_unchanged != show {
            self.show_unchanged = show;
            self.tree = None;
        }
    }

    /// The page pair holding `pair`: A's page when it has one, else B's.
    fn page_of(pairing: &Pairing, pair: &Pair) -> Option<usize> {
        pairing
            .pages
            .iter()
            .position(|m| pair.page_a.is_some() && m.a == pair.page_a)
            .or_else(|| {
                pairing
                    .pages
                    .iter()
                    .position(|m| pair.page_b.is_some() && m.b == pair.page_b)
            })
    }

    /// Selects pair `index` and brings its page pair onto the canvas.
    fn select_pair(&mut self, index: usize) {
        let Some(pairing) = self.pairing().cloned() else {
            return;
        };
        let Some(pair) = pairing.pairs.get(index) else {
            return;
        };
        self.selected = Some(index);
        self.holding = Self::page_of(&pairing, pair);
        if let Some(page) = self.holding.and_then(|h| self.list_index_of(h)) {
            self.page = page;
        }
    }

    /// Reads the selected pair off the selection `(side, id)`, when it changed: the canvas
    /// follows the selection wherever it was made (the Changes list, a tree of A, the canvas).
    /// A node in no pair still sits on a page of its side (`a` is A's document; B's is the
    /// session's): the page pair holding that page is what the Changes list rings.
    fn sync(&mut self, side: Side, id: Option<&NodeId>, a: Option<&Document>) {
        // Read once the pairing is there: a selection made while it runs is read then.
        if self.pairing().is_none() {
            return;
        }
        let now = id.map(|id| (side, id.clone()));
        if now == self.synced {
            return;
        }
        self.synced.clone_from(&now);
        let Some((side, id)) = now else {
            return;
        };
        if let Some(target) = self.row(&id) {
            match target {
                ChangeRow::Pair(index) => self.select_pair(index),
                ChangeRow::Page(page) | ChangeRow::Residue(page) => {
                    self.selected = None;
                    self.holding = Some(page);
                    if let Some(shown) = self.list_index_of(page) {
                        self.page = shown;
                    }
                }
                ChangeRow::Unplaced => (self.selected, self.holding) = (None, None),
            }
            return;
        }
        if let Some(index) = self.pair_of(side, &id) {
            self.select_pair(index);
            return;
        }
        self.selected = None;
        let doc = match side {
            Side::A => a,
            Side::B => Some(&*self.b.doc),
        };
        let on = doc.and_then(|d| d.bbox(&id)).map(|(page, _)| page);
        self.holding = on.and_then(|on| {
            self.pairing()?.pages.iter().position(|m| match side {
                Side::A => m.a == Some(on),
                Side::B => m.b == Some(on),
            })
        });
        if let Some(page) = self.holding.and_then(|h| self.list_index_of(h)) {
            self.page = page;
        }
    }
}

/// Starts pairing `a` with `b` on a thread of its own.
fn start_pairing(a: &Arc<Document>, b: &Arc<Document>) -> PairingState {
    let (a, b) = (Arc::clone(a), Arc::clone(b));
    let (sender, done) = channel();
    let work = move || {
        let result = catch_unwind(AssertUnwindSafe(|| pdfxray_core::diff::pair(&a, &b)))
            .map_err(|_| "the pairing crashed".to_owned());
        sender.send(result).ok();
    };
    match std::thread::Builder::new()
        .name("pdfxray-pair".to_owned())
        .spawn(work)
    {
        Ok(_) => PairingState::Running {
            started: Instant::now(),
            done,
        },
        Err(error) => PairingState::Failed(format!("cannot start the pairing thread: {error}")),
    }
}

/// The page pair of the first change: a pair that is not the same, or a page whose painted
/// content outside the tags differs, whichever comes first in A's page order.
/// What the status bar says when two files share no page and are compared by number.
pub const UNRELATED_NOTE: &str =
    "The two files share no page: their pages are compared by number, page 1 with page 1";

/// Whether no page of A corresponds to a page of B: two unrelated files.
fn shares_no_page(pairing: &Pairing) -> bool {
    !pairing.pages.iter().any(|m| m.a.is_some() && m.b.is_some())
}

fn first_change(pairing: &Pairing) -> Option<usize> {
    let pair = pairing
        .pairs
        .iter()
        .filter(|p| p.status != Status::Same)
        .find_map(|p| DiffSession::page_of(pairing, p));
    let residue = pairing
        .pages
        .iter()
        .position(|m| m.residue.only_a + m.residue.only_b > 0 || m.a.is_none() || m.b.is_none());
    match (pair, residue) {
        (Some(p), Some(r)) => Some(p.min(r)),
        (p, r) => p.or(r),
    }
}

/// True when `pair` rests on weak evidence: matched by the bounded alignment of an anchorless
/// gap, on geometry alone, or on a degraded page. It must not look like a certain pair.
pub fn low_confidence(pair: &Pair) -> bool {
    let c = &pair.confidence;
    c.method == Some(Method::Bounded) || c.rung == Some(Rung::Geometry) || c.degraded_a || c.degraded_b
}

/// `status` in words.
pub const fn status_word(status: Status) -> &'static str {
    pdfxray_render::annotate::status_name(status)
}

/// The colour of `status`, as the canvas draws it.
pub fn status_color(status: Status) -> egui::Color32 {
    let [r, g, b, a] = status_rgba(status);
    egui::Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// `Page 3`, `Page 3 → 4`, `Page 5, only in B`: how a page pair is named.
pub fn page_pair_label(a: Option<PageIx>, b: Option<PageIx>) -> String {
    match (a, b) {
        (Some(a), Some(b)) if a == b => format!("Page {}", a + 1),
        (Some(a), Some(b)) => format!("Page {} → {}", a + 1, b + 1),
        (Some(a), None) => format!("Page {}, only in A", a + 1),
        (None, Some(b)) => format!("Page {}, only in B", b + 1),
        (None, None) => "No page".to_owned(),
    }
}

/// The rows of the Changes list and their trees: a root per page pair with a change (every one
/// while unchanged pairs show), its changed pairs, and one row for what changed outside the
/// structure tree; the pairs on no page last.
fn change_tree(pairing: &Pairing, show_unchanged: bool) -> (Vec<ChangeRow>, Vec<TreeNode>) {
    let mut rows = Vec::new();
    let id = |rows: &mut Vec<ChangeRow>, row| {
        rows.push(row);
        NodeId::Group(u32::try_from(rows.len() - 1).unwrap_or(u32::MAX))
    };
    let shown = |p: &Pair| show_unchanged || p.status != Status::Same;
    let mut per_page: Vec<Vec<usize>> = vec![Vec::new(); pairing.pages.len()];
    let mut unplaced = Vec::new();
    for (index, pair) in pairing.pairs.iter().enumerate().filter(|(_, p)| shown(p)) {
        match DiffSession::page_of(pairing, pair) {
            Some(page) => per_page[page].push(index),
            None => unplaced.push(index),
        }
    }
    let mut roots = Vec::new();
    for (page, m) in pairing.pages.iter().enumerate() {
        let residue = m.residue.only_a + m.residue.only_b > 0;
        let one_sided = m.a.is_none() || m.b.is_none();
        if per_page[page].is_empty() && !residue && !one_sided && !show_unchanged {
            continue;
        }
        let mut node = TreeNode::leaf(id(&mut rows, ChangeRow::Page(page)), page_pair_label(m.a, m.b));
        if residue {
            let residue_id = id(&mut rows, ChangeRow::Residue(page));
            node.children.push(TreeNode::leaf(residue_id, "Artifacts"));
        }
        for &index in &per_page[page] {
            node.children.push(pair_node(
                id(&mut rows, ChangeRow::Pair(index)),
                &pairing.pairs[index],
            ));
        }
        roots.push(node);
    }
    if !unplaced.is_empty() {
        let mut node = TreeNode::leaf(id(&mut rows, ChangeRow::Unplaced), "Not on a page");
        for index in unplaced {
            node.children.push(pair_node(
                id(&mut rows, ChangeRow::Pair(index)),
                &pairing.pairs[index],
            ));
        }
        roots.push(node);
    }
    (rows, roots)
}

fn pair_node(id: NodeId, pair: &Pair) -> TreeNode {
    let mut node = TreeNode::leaf(id, pair.role.clone());
    if !pair.text.is_empty() {
        node = node.with_detail(pair.text.clone());
    }
    if low_confidence(pair) {
        node.badges.push(Badge {
            code: LOW_CONFIDENCE.to_owned(),
            severity: Severity::Warning,
        });
    }
    node
}

/// What a page pair's row shows of its visual score: the share of pixels that differ at the
/// right end, toned like a change when it exceeds, and the score in words as the tooltip.
fn visual_decor(score: &VisualScore) -> (Vec<Annotation>, Option<String>) {
    let tone = if score.exceeds() {
        Tone::Kind(status_color(Status::Modified))
    } else {
        Tone::Neutral
    };
    let mut hover = format!("Visual score: {}", score.summary());
    if let Some(aa) = score.anti_aliasing() {
        hover.push_str("; ");
        hover.push_str(&aa);
    }
    hover.push_str(
        ". Measured where the canvas drew the page pair; the residue (artifacts) is counted \
         apart.",
    );
    (
        vec![Annotation::Toned(
            format!("visual {}", percent(score.ratio())),
            tone,
        )],
        Some(hover),
    )
}

/// How a row of the Changes list is drawn: a pair's dot and tag in its status colour, a page's
/// count of changes and its visual score once there is one, the residue's counts.
fn decor(
    pairing: &Pairing,
    rows: &[ChangeRow],
    scores: &HashMap<(PageIx, PageIx), VisualScore>,
    node: &TreeNode,
) -> Decor {
    let row = match &node.id {
        NodeId::Group(n) => usize::try_from(*n).ok().and_then(|n| rows.get(n)),
        _ => None,
    };
    match row {
        Some(ChangeRow::Pair(index)) => {
            let pair = &pairing.pairs[*index];
            let color = status_color(pair.status);
            Decor {
                dot: Some(color),
                right: vec![Annotation::Toned(
                    status_word(pair.status).to_owned(),
                    Tone::Kind(color),
                )],
                hover_text: Some(pair_summary(pair)),
                search: status_word(pair.status).to_owned(),
                ..Decor::default()
            }
        }
        Some(ChangeRow::Page(page)) => {
            let changes = pairing
                .pairs
                .iter()
                .filter(|p| p.status != Status::Same && DiffSession::page_of(pairing, p) == Some(*page))
                .count();
            let m = &pairing.pages[*page];
            let score = m.a.zip(m.b).and_then(|key| scores.get(&key));
            let (right, hover_text) = score.map(visual_decor).unwrap_or_default();
            Decor {
                detail: Some(match changes {
                    0 => "no changes".to_owned(),
                    1 => "1 change".to_owned(),
                    n => format!("{n} changes"),
                }),
                right,
                hover_text,
                ..Decor::default()
            }
        }
        Some(ChangeRow::Residue(page)) => {
            let r = pairing.pages[*page].residue;
            Decor {
                detail: Some(format!("{} only in A · {} only in B", r.only_a, r.only_b)),
                dot: Some(status_color(Status::Modified)),
                right: vec![Annotation::Toned(
                    "changed".to_owned(),
                    Tone::Kind(status_color(Status::Modified)),
                )],
                hover_text: Some(
                    "Painted content outside the structure tree differs: artifacts or untagged \
                     content. Not paired element by element yet."
                        .to_owned(),
                ),
                ..Decor::default()
            }
        }
        Some(ChangeRow::Unplaced) | None => Decor::default(),
    }
}

/// One line on what changed in `pair`: its status and the fields that changed.
pub fn pair_summary(pair: &Pair) -> String {
    let fields: Vec<String> = pair
        .changed
        .iter()
        .map(|c| format!("{:?}", c.field).to_lowercase())
        .collect();
    let mut text = format!("{} {}", status_word(pair.status), pair.role);
    if !fields.is_empty() {
        text.push_str(": ");
        text.push_str(&fields.join(", "));
    }
    if pair.reordered {
        text.push_str(" · reordered");
    }
    if low_confidence(pair) {
        text.push_str(" · low confidence");
    }
    text
}

/// Where a file to compare is going.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Target {
    /// It becomes the open document; a comparison ends.
    #[default]
    Document,
    /// It becomes (or replaces) B.
    CompareB,
    /// It replaces A and the comparison goes on.
    ReplaceA,
}

impl AppState {
    /// True while a comparison is open.
    pub fn in_diff(&self) -> bool {
        self.diff.is_some()
    }

    /// The document of `side`: A is the open document, B the comparison's.
    pub fn doc_of(&self, side: Side) -> Option<&Arc<Document>> {
        match side {
            Side::A => self.document.as_ref().map(|l| &l.doc),
            Side::B => self.diff.as_ref().map(|d| &d.b.doc),
        }
    }

    /// Compares the open document with the file at `path` (Compare With…, ⌥-drop, the
    /// `--compare` argument). Opens it in the background; while A is still opening it waits for
    /// A. Without a document there is nothing to compare with.
    pub fn compare_with(&mut self, path: &Path) {
        if self.document.is_none() {
            if self.opening.job().is_some() {
                self.pending_compare = Some(path.to_path_buf());
            } else {
                "Open a document first: Compare With… compares it with another file"
                    .clone_into(&mut self.status);
            }
            return;
        }
        self.start_open_into(path, Target::CompareB);
    }

    /// Asks for a file to compare the open document with (File › Compare With…).
    pub fn request_compare(&mut self) {
        if let Some(path) = (self.picker)() {
            self.compare_with(&path);
        }
    }

    /// Reads the side being iterated again from disk (⌘R): B in a comparison, which is paired
    /// again; the open document otherwise. Nothing watches files: this is the way to see a
    /// change made elsewhere.
    pub fn reload(&mut self) {
        if let Some(diff) = &self.diff {
            let path = diff.b.path.clone();
            self.start_open_into(&path, Target::CompareB);
        } else if let Some(loaded) = &self.document {
            let path = loaded.path.clone();
            self.open_path(&path);
        }
    }

    /// Ends the comparison: A stays open, and a stepper that is on goes on with A alone.
    pub fn end_diff(&mut self) {
        self.diff = None;
        self.drawer.hit_stack = None;
        if self.nav.rail == super::RailItem::Changes {
            self.set_rail(super::RailItem::Tags);
        }
        if self.selection.side() == Side::B {
            self.selection = super::SelectionState::default();
            self.select(NodeId::Document);
        }
    }

    /// Takes in B, read from `path`: a new comparison, or B replaced in the one open (its
    /// settings stay).
    pub(crate) fn install_b(&mut self, doc: Document, path: &Path, opened_in: Duration) {
        let Some(a) = self.document.as_ref().map(|l| Arc::clone(&l.doc)) else {
            return;
        };
        let loaded = LoadedDocument::new(doc, path, opened_in);
        let pages = loaded.info.page_count.max(a.page_count());
        if let Some(diff) = &mut self.diff {
            diff.b = loaded;
            diff.restart(&a);
        } else {
            self.diff = Some(DiffSession::new(&a, loaded));
            self.set_rail(super::RailItem::Changes);
        }
        self.start_b_step();
        self.drawer.hit_stack = None;
        if self.selection.side() == Side::B {
            self.selection = super::SelectionState::default();
        }
        self.status = if pages > PAGE_BUDGET {
            format!(
                "Comparing {pages}-page documents: above {PAGE_BUDGET} pages a comparison takes a \
                 lot of memory and time"
            )
        } else {
            super::READY.to_owned()
        };
    }

    /// A was read again while a comparison is open: pair it with B again.
    pub(crate) fn restart_diff(&mut self) {
        if let (Some(diff), Some(a)) = (&mut self.diff, &self.document) {
            diff.restart(&a.doc);
        }
    }

    /// Takes in the pairing when its thread is done; keeps the selected pair in line with the
    /// selection. Called once per frame.
    pub(crate) fn poll_diff(&mut self, ctx: &egui::Context) {
        let side = self.selection.side();
        let primary = self.selection.primary().cloned();
        let a = self.document.as_ref().map(|l| Arc::clone(&l.doc));
        let Some(diff) = &mut self.diff else {
            return;
        };
        if let PairingState::Running { done, .. } = &diff.pairing {
            match done.try_recv() {
                Ok(Ok(pairing)) => {
                    // Two files that share no page are compared page by page, by number, so
                    // they can still be overlaid: unless the user picked how.
                    let unrelated = shares_no_page(&pairing);
                    let first = first_change(&pairing);
                    diff.pairing = PairingState::Ready(Arc::new(pairing));
                    if !diff.page_pairing_chosen {
                        diff.page_pairing = if unrelated {
                            PagePairing::ByNumber
                        } else {
                            PagePairing::Matched
                        };
                    }
                    // The canvas opens on the first page pair with a change.
                    diff.page = match diff.page_pairing {
                        PagePairing::ByNumber => 0,
                        PagePairing::Matched => first.unwrap_or(0),
                    };
                    if unrelated && diff.page_pairing == PagePairing::ByNumber {
                        UNRELATED_NOTE.clone_into(&mut self.status);
                    }
                }
                Ok(Err(why)) => diff.pairing = PairingState::Failed(why),
                Err(TryRecvError::Empty) => ctx.request_repaint_after(POLL),
                Err(TryRecvError::Disconnected) => {
                    diff.pairing = PairingState::Failed("the pairing thread stopped unexpectedly".to_owned());
                }
            }
        }
        diff.sync(side, primary.as_ref(), a.as_deref());
    }

    /// Selects `id` of `side` alone: a click on that side of the canvas, or its hit stack.
    pub fn select_in(&mut self, side: Side, id: NodeId) {
        if side == Side::A {
            self.select_on_canvas(id);
        } else {
            // B's nodes are not A's objects: they stay out of A's object history.
            self.selection.set_one_on(Side::B, id);
        }
    }

    /// Selects the row `target` of the Changes list.
    pub fn select_change(&mut self, target: ChangeRow) {
        if let Some(id) = self.diff.as_ref().and_then(|d| d.row_id(target)) {
            self.selection.set_one_on(Side::A, id);
        }
    }

    /// The path of the B or A node `id`, root first, for the breadcrumb.
    pub fn path_on(&self, side: Side, id: &NodeId) -> Vec<NodeId> {
        match (side, self.doc_of(side)) {
            (Side::A, _) => self.path_to(id),
            (Side::B, Some(doc)) => doc.breadcrumb(id),
            (Side::B, None) => vec![id.clone()],
        }
    }

    /// The file to compare with once A has opened (the `--compare` argument).
    pub(crate) fn take_pending_compare(&mut self) -> Option<PathBuf> {
        self.pending_compare.take()
    }
}

/// Where in `list` the page pair holding page `a` of A is, or, when no pair holds it, the one
/// holding page `b` of B. A's page wins even when B's comes first in the list.
fn position_of(
    list: &[(Option<PageIx>, Option<PageIx>)],
    a: Option<PageIx>,
    b: Option<PageIx>,
) -> Option<usize> {
    let of_a = a.and_then(|_| list.iter().position(|(la, _)| *la == a));
    of_a.or_else(|| b.and_then(|_| list.iter().position(|(_, lb)| *lb == b)))
}

#[cfg(test)]
mod tests {
    use pdfxray_core::diff::{Confidence, Field, FieldChange, PageMatch, PairKind, Residue, SideInfo, Sides};
    use pdfxray_fixtures::{PdfVersion, PdfWriter, Trailer};
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::test_support::{fixture, install_fixture};

    fn pair(status: Status, page: Option<PageIx>, method: Option<Method>) -> Pair {
        Pair {
            kind: PairKind::Element,
            status,
            a: page.map(|_| NodeId::Document),
            b: None,
            role: "P".to_owned(),
            text: "hello".to_owned(),
            page_a: page,
            page_b: page,
            bbox_a: None,
            bbox_b: None,
            delta: None,
            reordered: false,
            changed: Vec::new(),
            rows: Vec::new(),
            confidence: Confidence {
                rung: None,
                method,
                unicode_a: None,
                unicode_b: None,
                degraded_a: false,
                degraded_b: false,
            },
        }
    }

    fn pairing(pairs: Vec<Pair>, pages: Vec<PageMatch>) -> Pairing {
        let side = || SideInfo {
            name: String::new(),
            pages: 2,
            elements: 0,
            structure_only: false,
            degraded_pages: Vec::new(),
        };
        Pairing {
            pairs,
            pages,
            offset: None,
            tolerance: 1.0,
            sides: Sides { a: side(), b: side() },
            notes: Vec::new(),
            diagnostics: pdfxray_core::diff::DiagnosticsDiff::default(),
        }
    }

    fn page(a: Option<PageIx>, b: Option<PageIx>, residue: Residue) -> PageMatch {
        PageMatch {
            a,
            b,
            pairs: 1,
            residue,
        }
    }

    #[test]
    fn the_changes_list_hides_same_pairs_and_unchanged_pages_and_collapses_artifacts() {
        let changed_ink = Residue {
            a: 3,
            b: 4,
            only_a: 1,
            only_b: 2,
        };
        let p = pairing(
            vec![
                pair(Status::Same, Some(0), None),
                pair(Status::Same, Some(1), None),
                pair(Status::Modified, Some(1), Some(Method::Bounded)),
            ],
            vec![
                page(Some(0), Some(0), Residue::default()),
                page(Some(1), Some(1), changed_ink),
            ],
        );

        let (rows, roots) = change_tree(&p, false);

        let labels: Vec<&str> = roots.iter().map(|n| n.label.as_str()).collect();
        assert_eq!(labels, ["Page 2"]);
        assert_eq!(
            rows,
            [ChangeRow::Page(1), ChangeRow::Residue(1), ChangeRow::Pair(2)]
        );
        let children: Vec<&str> = roots[0].children.iter().map(|n| n.label.as_str()).collect();
        assert_eq!(children, ["Artifacts", "P"]);
        assert_eq!(roots[0].children[1].badges[0].code, LOW_CONFIDENCE);
        // smoke: showing unchanged pairs brings the first page and both same pairs back
        let (all_rows, all_roots) = change_tree(&p, true);
        assert_eq!(all_roots.len(), 2);
        assert_eq!(all_rows.len(), 6);
    }

    #[test]
    fn the_canvas_opens_on_the_first_page_pair_with_a_change() {
        let changed_ink = Residue {
            a: 1,
            b: 1,
            only_a: 1,
            only_b: 1,
        };
        let pages = || {
            vec![
                page(Some(0), Some(0), Residue::default()),
                page(Some(1), Some(1), Residue::default()),
                page(Some(2), Some(2), changed_ink),
            ]
        };
        let modified_on_2 = pairing(
            vec![
                pair(Status::Same, Some(0), None),
                pair(Status::Modified, Some(1), None),
            ],
            pages(),
        );
        let only_ink = pairing(vec![pair(Status::Same, Some(0), None)], pages());

        assert_eq!(first_change(&modified_on_2), Some(1));
        assert_eq!(first_change(&only_ink), Some(2));
        // smoke: nothing changed, nowhere to go
        let same = pairing(
            vec![pair(Status::Same, Some(0), None)],
            vec![page(Some(0), Some(0), Residue::default())],
        );
        assert_eq!(first_change(&same), None);
    }

    #[test]
    fn page_pairs_are_named_by_both_sides() {
        assert_eq!(page_pair_label(Some(2), Some(2)), "Page 3");
        assert_eq!(page_pair_label(Some(2), Some(3)), "Page 3 → 4");
        assert_eq!(page_pair_label(Some(4), None), "Page 5, only in A");
        // smoke: a page only B has
        assert_eq!(page_pair_label(None, Some(0)), "Page 1, only in B");
    }

    #[test]
    fn weak_evidence_reads_as_low_confidence() {
        assert!(low_confidence(&pair(
            Status::Same,
            Some(0),
            Some(Method::Bounded)
        )));
        let mut degraded = pair(Status::Modified, Some(0), Some(Method::Anchor));
        degraded.confidence.degraded_b = true;
        assert!(low_confidence(&degraded));
        // smoke: an anchored pair is not
        assert!(!low_confidence(&pair(
            Status::Modified,
            Some(0),
            Some(Method::Anchor)
        )));
    }

    /// A comparison of two one-page files whose pairing is `pages` and `pairs`, as if the
    /// pairing thread had answered with them.
    fn session(pairs: Vec<Pair>, pages: Vec<PageMatch>) -> DiffSession {
        let a = Arc::new(fixture("minimal-one-page"));
        let b = LoadedDocument::new(fixture("minimal-one-page"), Path::new("b.pdf"), Duration::ZERO);
        let mut session = DiffSession::new(&a, b);
        session.pairing = PairingState::Ready(Arc::new(pairing(pairs, pages)));
        session
    }

    /// A pair of `status` on page `a` of A and `b` of B, holding no node of either side.
    fn pair_on(status: Status, a: Option<PageIx>, b: Option<PageIx>) -> Pair {
        Pair {
            a: None,
            page_a: a,
            page_b: b,
            ..pair(status, None, None)
        }
    }

    fn matched(a: Option<PageIx>, b: Option<PageIx>) -> PageMatch {
        page(a, b, Residue::default())
    }

    /// A file of `count` empty pages.
    fn pages_pdf(count: usize) -> Document {
        let mut w = PdfWriter::new(PdfVersion::V1_7);
        let kids: Vec<String> = (0..count).map(|n| format!("{} 0 R", n + 3)).collect();
        w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
        w.object(
            2,
            format!(
                "<< /Type /Pages /Kids [{}] /Count {count} /MediaBox [0 0 100 100] >>",
                kids.join(" ")
            ),
        );
        for n in 0..count {
            w.object(u32::try_from(n + 3).unwrap(), "<< /Type /Page /Parent 2 0 R >>");
        }
        w.finish_table(&Trailer::new(1)).unwrap();
        Document::from_bytes("pages.pdf", w.into_output().unwrap().bytes).unwrap()
    }

    /// `struct-rich` open, compared with itself; the pairing thread's answer is `sender`'s.
    fn comparing() -> (AppState, std::sync::mpsc::Sender<Result<Pairing, String>>) {
        let mut state = AppState::default();
        install_fixture(&mut state, "struct-rich");
        state.install_b(fixture("struct-rich"), Path::new("b.pdf"), Duration::ZERO);
        let (sender, done) = channel();
        state.diff.as_mut().unwrap().pairing = PairingState::Running {
            started: Instant::now(),
            done,
        };
        (state, sender)
    }

    #[test]
    fn pages_by_number_run_to_the_longer_file_and_the_shorter_one_is_missing_past_its_end() {
        // A has one page, B three: B's last two pages are alone.
        let longer_b = session(
            Vec::new(),
            vec![
                matched(Some(0), Some(0)),
                matched(None, Some(1)),
                matched(None, Some(2)),
            ],
        );
        // A has two pages, B one.
        let longer_a = session(
            Vec::new(),
            vec![matched(Some(0), Some(0)), matched(Some(1), None)],
        );
        // B has no page at all.
        let empty_b = session(Vec::new(), vec![matched(Some(0), None)]);

        let by_number = |mut s: DiffSession| {
            s.page_pairing = PagePairing::ByNumber;
            s.page_list()
        };

        assert_eq!(
            by_number(longer_b),
            [(Some(0), Some(0)), (None, Some(1)), (None, Some(2))]
        );
        assert_eq!(by_number(longer_a), [(Some(0), Some(0)), (Some(1), None)]);
        assert_eq!(by_number(empty_b), [(Some(0), None)]);
        // Smoke: matched pages are the pairing's own list.
        let matched_list = session(
            Vec::new(),
            vec![matched(Some(1), Some(0)), matched(Some(0), None)],
        );
        assert_eq!(matched_list.page_list(), [(Some(1), Some(0)), (Some(0), None)]);
    }

    #[test]
    fn switching_to_pages_by_number_keeps_the_page_of_a_on_the_canvas() {
        // B has a new first page: matched, A's page 2 sits with B's page 3 at index 2. By
        // number, A's page 2 is the second pair.
        let mut s = session(
            Vec::new(),
            vec![
                matched(None, Some(0)),
                matched(Some(0), Some(1)),
                matched(Some(1), Some(2)),
            ],
        );
        s.page = 2;

        s.set_page_pairing(PagePairing::ByNumber);

        assert_eq!((s.page, s.pages()), (1, Some((Some(1), Some(1)))));
        // Smoke: picking what is already on changes nothing.
        s.set_page_pairing(PagePairing::ByNumber);
        assert_eq!(s.page, 1);
    }

    #[test]
    fn switching_back_to_matched_pages_keeps_the_page_of_a_on_the_canvas() {
        // B has a new first page. By number the canvas shows A's page 2 with B's page 2; matched,
        // A's page 2 is at index 2, beside B's page 3. Index 1 holds B's page 2, with A's page 1.
        let mut s = session(
            Vec::new(),
            vec![
                matched(None, Some(0)),
                matched(Some(0), Some(1)),
                matched(Some(1), Some(2)),
            ],
        );
        s.page_pairing = PagePairing::ByNumber;
        s.page = 1;

        s.set_page_pairing(PagePairing::Matched);

        assert_eq!((s.page, s.pages()), (2, Some((Some(1), Some(2)))));
        // Smoke: a page only B has is found by its page of B.
        s.page_pairing = PagePairing::ByNumber;
        s.page = 0;
        s.set_page_pairing(PagePairing::Matched);
        assert_eq!(s.pages(), Some((Some(0), Some(1))));
    }

    #[test]
    fn a_selected_pair_brings_its_page_pair_by_number_onto_the_canvas() {
        // B has a new first page; the pair is on A's page 1 and B's page 2, the second matched
        // page pair but the first by number.
        let mut s = session(
            vec![pair_on(Status::Modified, Some(0), Some(1))],
            vec![matched(None, Some(0)), matched(Some(0), Some(1))],
        );
        s.page_pairing = PagePairing::ByNumber;

        s.select_pair(0);

        assert_eq!(
            (s.selected_index(), s.holding_page(), s.page, s.pages()),
            (Some(0), Some(1), 0, Some((Some(0), Some(0))))
        );
        // Smoke: with matched pages the canvas shows the matched page pair itself.
        s.page_pairing = PagePairing::Matched;
        s.select_pair(0);
        assert_eq!((s.page, s.pages()), (1, Some((Some(0), Some(1)))));
    }

    #[test]
    fn a_pair_only_b_has_sits_on_the_page_pair_of_its_page_of_b() {
        let p = pairing(
            Vec::new(),
            vec![matched(Some(0), Some(0)), matched(None, Some(1))],
        );

        assert_eq!(
            DiffSession::page_of(&p, &pair_on(Status::Added, None, Some(1))),
            Some(1)
        );
        assert_eq!(
            DiffSession::page_of(&p, &pair_on(Status::Modified, Some(0), Some(1))),
            Some(0)
        );
        // Smoke: a pair on no page has no page pair.
        assert_eq!(
            DiffSession::page_of(&p, &pair_on(Status::Removed, None, None)),
            None
        );
    }

    #[test]
    fn a_page_only_one_side_has_or_one_stray_mark_is_a_change() {
        let one_mark = Residue {
            a: 1,
            b: 0,
            only_a: 1,
            only_b: 0,
        };
        let same = || pair_on(Status::Same, Some(0), Some(0));
        let new_page = pairing(
            vec![same()],
            vec![matched(Some(0), Some(0)), matched(None, Some(1))],
        );
        let stray_mark = pairing(
            vec![same()],
            vec![matched(Some(0), Some(0)), page(Some(1), Some(1), one_mark)],
        );

        assert_eq!(first_change(&new_page), Some(1));
        assert_eq!(first_change(&stray_mark), Some(1));
        let (rows, roots) = change_tree(&new_page, false);
        assert_eq!(rows, [ChangeRow::Page(1)]);
        assert_eq!(roots[0].label, "Page 2, only in B");
        let (rows, roots) = change_tree(&stray_mark, false);
        assert_eq!(rows, [ChangeRow::Page(1), ChangeRow::Residue(1)]);
        let children: Vec<&str> = roots[0].children.iter().map(|n| n.label.as_str()).collect();
        assert_eq!(children, ["Artifacts"]);
        // Smoke: two identical pages have no change and no row.
        let unchanged = pairing(vec![same()], vec![matched(Some(0), Some(0))]);
        assert_eq!(first_change(&unchanged), None);
        assert_eq!(change_tree(&unchanged, false).0, []);
    }

    #[test]
    fn geometry_alone_or_a_degraded_page_of_a_is_low_confidence() {
        let mut geometry = pair(Status::Same, Some(0), Some(Method::Anchor));
        geometry.confidence.rung = Some(Rung::Geometry);
        let mut degraded_a = pair(Status::Same, Some(0), Some(Method::Anchor));
        degraded_a.confidence.degraded_a = true;

        assert_eq!(
            [low_confidence(&geometry), low_confidence(&degraded_a)],
            [true, true]
        );
        // Smoke: the same role and text is evidence enough.
        let mut text = pair(Status::Same, Some(0), Some(Method::Anchor));
        text.confidence.rung = Some(Rung::RoleText);
        assert!(!low_confidence(&text));
    }

    #[test]
    fn the_summary_of_a_pair_names_the_fields_that_changed_only_when_some_did() {
        let mut changed = pair(Status::Modified, Some(0), Some(Method::Anchor));
        changed.changed = vec![
            FieldChange {
                field: Field::Alt,
                a: None,
                b: Some("A cat".to_owned()),
            },
            FieldChange {
                field: Field::Lang,
                a: Some("en".to_owned()),
                b: Some("fr".to_owned()),
            },
        ];
        let moved = pair(Status::Moved, Some(0), Some(Method::Anchor));

        assert_eq!(pair_summary(&changed), "modified P: alt, lang");
        assert_eq!(pair_summary(&moved), "moved P");
        // Smoke: a reordered pair found on weak evidence says both.
        let mut weak = pair(Status::Modified, Some(0), Some(Method::Bounded));
        weak.reordered = true;
        assert_eq!(pair_summary(&weak), "modified P · reordered · low confidence");
    }

    #[test]
    fn a_new_comparison_outlines_the_changes_with_their_names_and_nothing_else() {
        let (state, _sender) = comparing();

        let diff = state.diff.as_ref().unwrap();

        assert_eq!(
            diff.show,
            ChangeShow {
                unchanged: false,
                labels: true,
                nesting: false,
            }
        );
        // Smoke: it enters side by side, B active, without the reading order.
        assert_eq!(
            (diff.mode, diff.active, diff.order),
            (Mode::SideBySide, Side::B, false)
        );
    }

    #[test]
    fn ending_a_comparison_keeps_a_selection_of_a_and_drops_one_of_b() {
        let (mut state, _sender) = comparing();
        let element = NodeId::StructElem(pdfxray_core::ObjRef::new(12, 0));
        state.select(element.clone());

        state.end_diff();

        assert_eq!(
            (state.in_diff(), state.selection.side(), state.selection.nodes()),
            (false, Side::A, [element.clone()].as_slice())
        );
        // Smoke: a node of B does not survive the comparison; A's document is selected instead.
        let (mut state, _sender) = comparing();
        state.select_in(Side::B, element);
        state.end_diff();
        assert_eq!(
            (state.selection.side(), state.selection.nodes()),
            (Side::A, [NodeId::Document].as_slice())
        );
    }

    #[test]
    fn a_comparison_warns_above_the_page_budget_and_not_at_it() {
        let mut state = AppState::default();
        install_fixture(&mut state, "minimal-one-page");

        state.install_b(pages_pdf(PAGE_BUDGET), Path::new("b.pdf"), Duration::ZERO);

        assert_eq!(state.status, super::super::READY);
        // Smoke: one page more and the status bar warns.
        state.install_b(pages_pdf(PAGE_BUDGET + 1), Path::new("b.pdf"), Duration::ZERO);
        assert_eq!(
            state.status,
            "Comparing 301-page documents: above 300 pages a comparison takes a lot of memory and \
             time"
        );
    }

    #[test]
    fn two_files_without_a_change_open_on_their_first_page_pair() {
        let (mut state, sender) = comparing();
        state.clear_selection();
        state.diff.as_mut().unwrap().page = 1;
        // Two pages each, paired, nothing changed.
        sender
            .send(Ok(pairing(
                vec![pair_on(Status::Same, Some(1), Some(1))],
                vec![matched(Some(0), Some(0)), matched(Some(1), Some(1))],
            )))
            .unwrap();

        state.poll_diff(&egui::Context::default());

        let diff = state.diff.as_ref().unwrap();
        assert_eq!(
            (diff.page_pairing, diff.page, diff.pages()),
            (PagePairing::Matched, 0, Some((Some(0), Some(0))))
        );
        // Smoke: they are related, so the status bar does not say otherwise.
        assert_eq!(state.status, super::super::READY);
    }

    #[test]
    fn page_pairs_the_user_picked_while_pairing_stay_when_the_pairing_arrives() {
        // Two related files that differ on their second page.
        let related = || {
            pairing(
                vec![pair_on(Status::Modified, Some(1), Some(1))],
                vec![matched(Some(0), Some(0)), matched(Some(1), Some(1))],
            )
        };
        let (mut state, sender) = comparing();
        state.clear_selection();
        state
            .diff
            .as_mut()
            .unwrap()
            .set_page_pairing(PagePairing::ByNumber);
        sender.send(Ok(related())).unwrap();

        state.poll_diff(&egui::Context::default());

        let diff = state.diff.as_ref().unwrap();
        assert_eq!((diff.page_pairing, diff.page), (PagePairing::ByNumber, 0));
        assert_eq!(state.status, super::super::READY);
        // Smoke: left to choose, related files are matched and open on the page that changed.
        let (mut state, sender) = comparing();
        state.clear_selection();
        sender.send(Ok(related())).unwrap();
        state.poll_diff(&egui::Context::default());
        let diff = state.diff.as_ref().unwrap();
        assert_eq!((diff.page_pairing, diff.page), (PagePairing::Matched, 1));
    }
}
