//! Debug render modes of the canvas: x-ray outlines, isolate/hide, the paint-order stepper's
//! position, the clip in effect and the alpha heat map.
//!
//! [`ViewMode`] is the plain settings record the toolbar edits. [`RenderRequest`] is what one
//! bitmap needs (page, scale, which operators paint, which overlays); it is the cache key of
//! `crate::page_cache` and is turned into a [`RenderSpec`] on the render thread.

use std::collections::BTreeSet;
use std::time::Duration;

use egui::Key;
use pdfxray_core::{Document, NodeId, OpPosition, PageIx};
use pdfxray_render::xray::{
    ARTIFACT, HEAT_BLEND, HEAT_SOFT_MASK, INVISIBLE_TEXT, KIND_GLYPH, KIND_IMAGE, KIND_PATH, KIND_SHADING,
    OUTSIDE_CROP, TAG_PALETTE, TAGGED, UNTAGGED, UNTAGGED_TAG, WHITE_ON_WHITE,
};
use pdfxray_render::{
    ColorBy, ContentFilter, Emulation, RenderSpec, XrayOptions, alpha_heatmap_overlays, clip_overlays,
    ops_for_all, page_dimensions, page_transform, xray_overlays,
};

use crate::components::Icon;
use crate::selection::node_page;
use crate::state::AppState;
use crate::view::ScaleKey;

/// Whether an isolation keeps only its operators or removes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsolateMode {
    /// Only the node paints.
    Only,
    /// Everything but the node paints.
    Hide,
}

impl IsolateMode {
    /// Word for the chip and the status bar, e.g. `Isolated`.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Only => "Isolated",
            Self::Hide => "Hidden",
        }
    }
}

/// The selected nodes isolated or hidden on one page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Isolation {
    /// Keep or remove [`Self::ops`].
    pub mode: IsolateMode,
    /// The nodes the user chose: the selection on its primary's page.
    pub nodes: Vec<NodeId>,
    /// Display name of the node, or `4 elements` for several.
    pub title: String,
    /// Page the operators belong to; filters are per page.
    pub page: PageIx,
    /// The operators that make up the node.
    pub ops: BTreeSet<u32>,
}

/// How several selected nodes are named together: `4 elements`.
pub fn elements_text(count: usize) -> String {
    format!("{count} elements")
}

/// Opacity of the x-ray outlines in the page bitmap (50 %); the hovered and the selected item
/// are drawn over it at full strength by the canvas.
pub const XRAY_ALPHA: u8 = 128;

/// What the tag overlay of the canvas shows (see `center::canvas::tag_overlay`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TagShow {
    /// A box for every structure element on the page (`⇧T`).
    pub all_boxes: bool,
    /// A chip naming each element by its box (`L`), with or without the boxes.
    pub labels: bool,
    /// Numbered badges and the path through the elements (`R`).
    pub reading_order: bool,
    /// Draw the containers (Sect, Div) as thin neutral boxes around their children.
    pub nesting: bool,
    /// Include artifacts.
    pub artifacts: bool,
}

impl Default for TagShow {
    fn default() -> Self {
        Self {
            all_boxes: false,
            labels: false,
            reading_order: false,
            nesting: true,
            artifacts: true,
        }
    }
}

/// Where the reading order comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OrderSource {
    /// The logical order of the structure tree.
    #[default]
    Structure,
    /// The order the content is painted in.
    Paint,
    /// What a screen reader announces, for the reader the Speech tab models.
    Speech,
}

impl OrderSource {
    /// Every source, in menu order.
    pub const ALL: [Self; 3] = [Self::Structure, Self::Paint, Self::Speech];

    /// Text of the option.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Structure => "Structure tree",
            Self::Paint => "Paint order",
            Self::Speech => "Speech",
        }
    }

    /// The words of the reading-order header: `from structure tree`.
    pub const fn from_text(self) -> &'static str {
        match self {
            Self::Structure => "from structure tree",
            Self::Paint => "from paint order",
            Self::Speech => "from speech order",
        }
    }
}

/// Everything the View menu sets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewMode {
    /// Outline every painted item.
    pub xray: bool,
    /// What the x-ray colours encode.
    pub color_by: ColorBy,
    /// What the tag overlay of the x-ray shows.
    pub show: TagShow,
    /// Where the reading order of the tag overlay comes from.
    pub order_from: OrderSource,
    /// Also outline items that cannot be seen.
    pub invisible: bool,
    /// The current isolate or hide, if any.
    pub isolation: Option<Isolation>,
    /// Whether the paint-order stepper is on.
    pub stepper: bool,
    /// The last operator that paints while the stepper is on, anywhere in the document: the
    /// stepper walks the paint order of every page, one after the other.
    pub step: OpPosition,
    /// Show the clip in effect for the selected operator.
    pub clip: bool,
    /// Tint items that are not plain opaque.
    pub heatmap: bool,
    /// The stepper moves over operators that paint nothing (graphics state, marked content ...)
    /// instead of stopping at each.
    pub skip_state_only: bool,
    /// The canvas scrolls to what the stepper paints when it moves (on by default).
    pub follow_step: bool,
    /// The canvas outlines what the stepper has not painted yet (on by default).
    pub unpainted: bool,
    /// The stepper is playing: it advances by itself.
    pub playing: bool,
    /// Time since the stepper last advanced while playing.
    pub(crate) play_carry: Duration,
}

impl Default for ViewMode {
    fn default() -> Self {
        Self {
            xray: false,
            color_by: ColorBy::default(),
            show: TagShow::default(),
            order_from: OrderSource::default(),
            invisible: false,
            isolation: None,
            stepper: false,
            step: OpPosition::default(),
            clip: false,
            heatmap: false,
            skip_state_only: false,
            follow_step: true,
            unpainted: true,
            playing: false,
            play_carry: Duration::ZERO,
        }
    }
}

impl ViewMode {
    /// True when `mode` is applied to a node on `page`.
    pub fn isolates(&self, mode: IsolateMode, page: PageIx) -> bool {
        self.isolation
            .as_ref()
            .is_some_and(|i| i.mode == mode && i.page == page)
    }

    /// The operators that may paint on `page`: the isolation and the stepper combined.
    pub fn content_filter(&self, doc: &Document, page: PageIx) -> ContentFilter {
        let isolation = self.isolation.as_ref().filter(|i| i.page == page);
        // The stepper cuts the page it is on; the others are painted whole.
        let step = (self.stepper && page == self.step.page).then_some(self.step.ix);
        match (isolation, step) {
            (None, None) => ContentFilter::All,
            (None, Some(last)) => ContentFilter::UpTo(last),
            (Some(i), None) => match i.mode {
                IsolateMode::Only => ContentFilter::Only(i.ops.clone()),
                IsolateMode::Hide => ContentFilter::Hide(i.ops.clone()),
            },
            (Some(i), Some(last)) => ContentFilter::Only(match i.mode {
                IsolateMode::Only => i.ops.iter().copied().filter(|ix| *ix <= last).collect(),
                IsolateMode::Hide => doc
                    .captured(page)
                    .into_iter()
                    .flat_map(|c| c.ops.iter().map(|o| o.ix))
                    .filter(|ix| *ix <= last && !i.ops.contains(ix))
                    .collect(),
            }),
        }
    }
}

/// Text of the colour-by selector.
pub const fn color_title(by: ColorBy) -> &'static str {
    match by {
        ColorBy::Kind => "Kind",
        ColorBy::Tag => "Tag",
        ColorBy::TagRole => "Tag role",
        ColorBy::Artifact => "Artifact",
    }
}

/// The colourings, in selector order.
pub const COLOR_MODES: [ColorBy; 3] = [ColorBy::Kind, ColorBy::TagRole, ColorBy::Artifact];

/// A render mode: one toggle, one key. The page-wide ones are in the View menu; isolate and hide
/// act on the selection and sit on the toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewTool {
    /// Outline every painted item.
    Xray,
    /// Paint only the selected node.
    Isolate,
    /// Paint everything but the selected node.
    Hide,
    /// Paint the page one operator at a time.
    PaintOrder,
    /// Outline the clip in effect.
    Clip,
    /// Tint items that are not plain opaque.
    Alpha,
}

impl ViewTool {
    /// Every mode, in menu order.
    pub const ALL: [Self; 6] = [
        Self::Xray,
        Self::Isolate,
        Self::Hide,
        Self::PaintOrder,
        Self::Clip,
        Self::Alpha,
    ];

    /// The modes that change how the whole page is painted, in View menu order.
    pub const PAGE: [Self; 4] = [Self::Xray, Self::PaintOrder, Self::Clip, Self::Alpha];

    /// The modes that act on the selection, in toolbar order.
    pub const SELECTION: [Self; 2] = [Self::Isolate, Self::Hide];

    /// Name in the menu and on the View button while it is on.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Xray => "X-ray",
            Self::Isolate => "Isolate",
            Self::Hide => "Hide",
            Self::PaintOrder => "Paint order",
            Self::Clip => "Clip",
            Self::Alpha => "Alpha",
        }
    }

    /// Icon in the menu.
    pub const fn icon(self) -> Icon {
        match self {
            Self::Xray => Icon::Xray,
            Self::Isolate => Icon::Isolate,
            Self::Hide => Icon::Hide,
            Self::PaintOrder => Icon::PaintOrder,
            Self::Clip => Icon::Clip,
            Self::Alpha => Icon::Alpha,
        }
    }

    /// The key that toggles it.
    pub const fn key(self) -> Key {
        match self {
            Self::Xray => Key::X,
            Self::Isolate => Key::I,
            Self::Hide => Key::H,
            Self::PaintOrder => Key::P,
            Self::Clip => Key::C,
            Self::Alpha => Key::A,
        }
    }

    /// What it does, in a sentence.
    pub const fn hint(self) -> &'static str {
        match self {
            Self::Xray => "Outline every painted item: glyphs, paths, images, shadings",
            Self::Isolate => "Paint only the selected node’s content",
            Self::Hide => "Paint everything except the selected node’s content",
            Self::PaintOrder => "Paint the page one operator at a time",
            Self::Clip => "Outline the clip in effect for the selected operator",
            Self::Alpha => "Tint items with a soft mask, a blend mode or alpha below 1",
        }
    }

    /// Whether the mode is on.
    pub fn active(self, state: &AppState) -> bool {
        let view = &state.canvas.view;
        match self {
            Self::Xray => view.xray,
            Self::Isolate => view.isolates(IsolateMode::Only, state.canvas.page),
            Self::Hide => view.isolates(IsolateMode::Hide, state.canvas.page),
            Self::PaintOrder => view.stepper,
            Self::Clip => view.clip,
            Self::Alpha => view.heatmap,
        }
    }

    /// Whether the mode can be turned on: isolate and hide need a selection with content, the
    /// stepper needs a document with operators. A mode that is on can always be turned off.
    pub fn available(self, state: &AppState) -> bool {
        self.active(state)
            || match self {
                Self::Isolate | Self::Hide => state.can_isolate(),
                Self::PaintOrder => state.op_total() > 0,
                Self::Xray | Self::Clip | Self::Alpha => true,
            }
    }

    /// Turns the mode on or off.
    pub fn toggle(self, state: &mut AppState) {
        match self {
            Self::Xray => state.canvas.view.xray = !state.canvas.view.xray,
            Self::Isolate => state.toggle_isolation(IsolateMode::Only),
            Self::Hide => state.toggle_isolation(IsolateMode::Hide),
            Self::PaintOrder => state.set_stepper(!state.canvas.view.stepper),
            Self::Clip => state.canvas.view.clip = !state.canvas.view.clip,
            Self::Alpha => state.canvas.view.heatmap = !state.canvas.view.heatmap,
        }
    }
}

/// What the pixels of a bitmap are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pixels {
    /// The canvas's: its zoom on this display, in sixteenths of a pixel per point.
    Canvas(ScaleKey),
    /// The device pixels of an emulated screen, rounded as its viewer rounds. The canvas zoom
    /// magnifies them; it does not change them.
    Emulated(Emulation),
}

impl Pixels {
    /// Whether they are an emulated screen's: shown crisp when magnified, so each one can be seen.
    pub const fn emulated(self) -> bool {
        matches!(self, Self::Emulated(_))
    }

    /// The spec of `page` of `doc` drawn on these pixels: its scale, and the viewer whose
    /// rounding draws it with Acrobat's preferences.
    fn spec(self, doc: &Document, page: PageIx) -> RenderSpec {
        match self {
            Self::Canvas(key) => RenderSpec::new(key.scale()),
            Self::Emulated(emulation) => {
                // A page that cannot be measured cannot be drawn either: the render says why.
                let scale = page_dimensions(doc, page).map_or(1.0, |size| emulation.scale_for(size));
                RenderSpec {
                    viewer: emulation.viewer,
                    acrobat: emulation.acrobat,
                    ..RenderSpec::new(scale)
                }
            }
        }
    }
}

/// One bitmap to render. Two requests that are equal produce the same pixels, so it is the key
/// of the bitmap cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderRequest {
    /// Page to draw.
    pub page: PageIx,
    /// Which pixels: the canvas's or an emulated screen's.
    pub pixels: Pixels,
    /// Which operators paint.
    pub content: ContentFilter,
    /// X-ray outlines, if on.
    pub xray: Option<XrayOptions>,
    /// Operator whose clip is outlined.
    pub clip_op: Option<u32>,
    /// Whether the alpha heat map is drawn.
    pub heatmap: bool,
}

impl RenderRequest {
    /// The render specification: overlays are x-ray first, then the heat map, then the clip.
    /// A page that cannot be drawn gets none; the render reports why.
    pub fn spec(&self, doc: &Document) -> RenderSpec {
        let base = self.pixels.spec(doc, self.page);
        let scale = base.scale;
        let mut overlays = Vec::new();
        if let Ok(to_pixel) = page_transform(doc, self.page, scale) {
            if let Some(options) = self.xray {
                overlays.extend(xray_overlays(doc, self.page, options, &to_pixel));
            }
            if self.heatmap {
                overlays.extend(alpha_heatmap_overlays(doc, self.page, &to_pixel));
            }
            if let Some(op) = self.clip_op {
                overlays.extend(clip_overlays(doc, self.page, op, &to_pixel));
            }
        }
        RenderSpec {
            overlays,
            content: self.content.clone(),
            ..base
        }
    }
}

/// One line of a legend: a name and the colours it is drawn in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegendEntry {
    /// What the colour means.
    pub label: &'static str,
    /// Straight RGBA colours; more than one when the meaning has a palette.
    pub colors: Vec<[u8; 4]>,
}

impl LegendEntry {
    fn one(label: &'static str, color: [u8; 4]) -> Self {
        Self {
            label,
            colors: vec![color],
        }
    }
}

/// The legend of the x-ray colouring `by`, plus the hidden-item colours when `invisible`.
pub fn legend_entries(by: ColorBy, invisible: bool) -> Vec<LegendEntry> {
    let mut entries = match by {
        ColorBy::Kind => vec![
            LegendEntry::one("Glyph", KIND_GLYPH),
            LegendEntry::one("Path", KIND_PATH),
            LegendEntry::one("Image", KIND_IMAGE),
            LegendEntry::one("Shading", KIND_SHADING),
        ],
        // The Tag roles card, in the user's role colours, is the legend of this one.
        ColorBy::TagRole => Vec::new(),
        ColorBy::Tag => vec![
            LegendEntry::one("No tag", UNTAGGED_TAG),
            LegendEntry {
                label: "Tag name",
                colors: TAG_PALETTE.to_vec(),
            },
        ],
        ColorBy::Artifact => vec![
            LegendEntry::one("Artifact", ARTIFACT),
            LegendEntry::one("Tagged", TAGGED),
            LegendEntry::one("Untagged", UNTAGGED),
        ],
    };
    if invisible {
        entries.extend([
            LegendEntry::one("Outside crop box", OUTSIDE_CROP),
            LegendEntry::one("Invisible text", INVISIBLE_TEXT),
            LegendEntry::one("White on white", WHITE_ON_WHITE),
        ]);
    }
    entries
}

/// The legend of the alpha heat map.
pub fn heatmap_legend() -> Vec<LegendEntry> {
    let opaque = |rgb: [u8; 3]| [rgb[0], rgb[1], rgb[2], 255];
    vec![
        LegendEntry::one("Soft mask", opaque(HEAT_SOFT_MASK)),
        LegendEntry::one("Blend mode", opaque(HEAT_BLEND)),
        LegendEntry {
            label: "Alpha below 1",
            colors: vec![[255, 200, 0, 255], [255, 0, 0, 255]],
        },
    ]
}

/// What the selection means for the render modes: the operators behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SelectedOps {
    /// The nodes the operators were computed for ([`AppState::view_targets`]).
    pub(crate) nodes: Vec<NodeId>,
    /// Page of the operators.
    pub(crate) page: PageIx,
    /// The operators; empty when the node has no content to isolate.
    pub(crate) ops: BTreeSet<u32>,
}

impl AppState {
    /// The node that isolate, hide and clip act on: the selection, or for a validation finding
    /// the node the finding points at.
    pub fn view_target(&self) -> Option<NodeId> {
        self.target_of(self.selection.primary()?)
    }

    /// The node isolate and hide act on for selected node `id`: itself, or for a validation
    /// finding the node the finding points at.
    pub(crate) fn target_of(&self, id: &NodeId) -> Option<NodeId> {
        let NodeId::Validation(index) = id else {
            return Some(id.clone());
        };
        let run = self.document.as_ref()?.doc.validation()?;
        run.findings.get(usize::try_from(*index).ok()?)?.target.clone()
    }

    /// The nodes isolate and hide act on: the [`Self::view_target`] of every selected node that
    /// is on the primary's page (filters are per page), in selection order.
    pub fn view_targets(&self) -> Vec<NodeId> {
        let Some(loaded) = &self.document else {
            return Vec::new();
        };
        let page_of = |node: &NodeId| node_page(node).or_else(|| loaded.doc.bbox(node).map(|(page, _)| page));
        let Some(page) = self.view_target().as_ref().and_then(page_of) else {
            return Vec::new();
        };
        self.selection
            .nodes()
            .iter()
            .filter_map(|id| self.target_of(id))
            .filter(|node| page_of(node) == Some(page))
            .collect()
    }

    /// Recomputes the operators behind [`Self::view_targets`] when the selection changed. Called
    /// once per frame; cheap while nothing changed.
    pub(crate) fn refresh_selection_ops(&mut self) {
        let targets = self.view_targets();
        let current = self.canvas.selected_ops.as_ref().map(|s| s.nodes.as_slice());
        if current.unwrap_or_default() == targets.as_slice() {
            return;
        }
        self.canvas.selected_ops = targets.first().cloned().and_then(|first| {
            let doc = &self.document.as_ref()?.doc;
            let page = node_page(&first).or_else(|| doc.bbox(&first).map(|(page, _)| page))?;
            let ops = ops_for_all(doc, &targets);
            Some(SelectedOps {
                nodes: targets,
                page,
                ops,
            })
        });
    }

    /// True when the selection has content to isolate or hide.
    pub fn can_isolate(&self) -> bool {
        self.canvas
            .selected_ops
            .as_ref()
            .is_some_and(|s| !s.ops.is_empty())
    }

    /// Isolates or hides the selection's content; does nothing when it has none.
    pub fn isolate_selection(&mut self, mode: IsolateMode) {
        self.refresh_selection_ops();
        let Some(selected) = self.canvas.selected_ops.clone().filter(|s| !s.ops.is_empty()) else {
            return;
        };
        let Some(loaded) = &self.document else {
            return;
        };
        let title = match selected.nodes.as_slice() {
            [node] => loaded
                .doc
                .node(node)
                .map_or_else(|| node.to_string(), |props| props.title),
            nodes => elements_text(nodes.len()),
        };
        self.go_to_page(selected.page);
        self.canvas.view.isolation = Some(Isolation {
            mode,
            nodes: selected.nodes,
            title,
            page: selected.page,
            ops: selected.ops,
        });
    }

    /// Toggles `mode`: turns it off when it is on for this page, otherwise applies it to the
    /// selection.
    pub fn toggle_isolation(&mut self, mode: IsolateMode) {
        if self.canvas.view.isolates(mode, self.canvas.page) {
            self.clear_isolation();
        } else {
            self.isolate_selection(mode);
        }
    }

    /// Shows all content again.
    pub fn clear_isolation(&mut self) {
        self.canvas.view.isolation = None;
    }

    /// The operator whose clip the Clip toggle shows: the selected operator, or the operator of
    /// the selected glyph, when it is on the page shown.
    pub fn clip_op(&self) -> Option<u32> {
        match self.selection.primary()? {
            NodeId::Op { page, ix } if *page == self.canvas.page => Some(*ix),
            NodeId::Glyph { page, op, .. } if *page == self.canvas.page => Some(*op),
            _ => None,
        }
    }

    /// What the canvas needs rendered for `page` at `scale`, or `None` without a document. On an
    /// emulated screen the pixels are that screen's, whatever `scale` is.
    pub fn render_request(&self, page: PageIx, scale: ScaleKey) -> Option<RenderRequest> {
        let doc = &self.document.as_ref()?.doc;
        let view = &self.canvas.view;
        Some(RenderRequest {
            page,
            pixels: self.emulation().map_or(Pixels::Canvas(scale), Pixels::Emulated),
            content: view.content_filter(doc, page),
            xray: view.xray.then_some(XrayOptions {
                color_by: view.color_by,
                include_invisible: view.invisible,
                alpha: XRAY_ALPHA,
            }),
            // The clip belongs to the selection, which is on the current page.
            clip_op: if view.clip && page == self.canvas.page {
                self.clip_op()
            } else {
                None
            },
            heatmap: view.heatmap,
        })
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::test_support::fixture;

    fn isolation(mode: IsolateMode, ops: &[u32]) -> Isolation {
        Isolation {
            mode,
            nodes: vec![NodeId::Op { page: 0, ix: 3 }],
            title: "Op".to_owned(),
            page: 0,
            ops: ops.iter().copied().collect(),
        }
    }

    #[test]
    fn the_filter_combines_isolation_and_stepper() {
        let doc = fixture("graphics-state");
        let mut view = ViewMode::default();
        assert_eq!(view.content_filter(&doc, 0), ContentFilter::All);

        view.stepper = true;
        view.step = OpPosition::new(0, 4);
        assert_eq!(view.content_filter(&doc, 0), ContentFilter::UpTo(4));
        // The stepper cuts only the page it is on; the page below is painted whole.
        assert_eq!(view.content_filter(&doc, 1), ContentFilter::All);
        view.step = OpPosition::new(1, 2);
        assert_eq!(view.content_filter(&doc, 1), ContentFilter::UpTo(2));
        assert_eq!(
            view.content_filter(&doc, 0),
            ContentFilter::All,
            "pages before it are whole"
        );
        view.step = OpPosition::new(0, 4);

        view.stepper = false;
        view.isolation = Some(isolation(IsolateMode::Hide, &[2, 3]));
        assert_eq!(
            view.content_filter(&doc, 0),
            ContentFilter::Hide([2, 3].into_iter().collect())
        );
        // Filters are per page.
        assert_eq!(view.content_filter(&doc, 1), ContentFilter::All);

        // Both: hide keeps everything up to the step except the hidden ones.
        view.stepper = true;
        assert_eq!(
            view.content_filter(&doc, 0),
            ContentFilter::Only([0, 1, 4].into_iter().collect())
        );
        view.isolation = Some(isolation(IsolateMode::Only, &[2, 3, 9]));
        assert_eq!(
            view.content_filter(&doc, 0),
            ContentFilter::Only([2, 3].into_iter().collect())
        );
    }

    #[test]
    fn isolating_under_the_stepper_keeps_the_operator_it_stopped_at() {
        let doc = fixture("graphics-state");
        let mut view = ViewMode {
            stepper: true,
            step: OpPosition::new(0, 4),
            ..ViewMode::default()
        };
        // The isolated operators include the stepper's own, 4.
        view.isolation = Some(isolation(IsolateMode::Only, &[2, 4, 9]));

        assert_eq!(
            view.content_filter(&doc, 0),
            ContentFilter::Only([2, 4].into_iter().collect())
        );
        // Smoke: a step before 4 leaves it out.
        view.step = OpPosition::new(0, 3);
        assert_eq!(
            view.content_filter(&doc, 0),
            ContentFilter::Only([2].into_iter().collect())
        );
    }

    #[test]
    fn the_heat_map_legend_shows_the_colours_the_renderer_tints_with() {
        let opaque = |[r, g, b]: [u8; 3]| [r, g, b, 255];

        assert_eq!(
            heatmap_legend(),
            [
                LegendEntry::one("Soft mask", opaque(HEAT_SOFT_MASK)),
                LegendEntry::one("Blend mode", opaque(HEAT_BLEND)),
                // From alpha just under 1 (amber) to alpha 0 (red), as the tint ramps.
                LegendEntry {
                    label: "Alpha below 1",
                    colors: vec![[255, 200, 0, 255], [255, 0, 0, 255]],
                },
            ]
        );
        // Smoke: the soft mask's colour is the renderer's blue, channel for channel.
        assert_eq!(heatmap_legend()[0].colors, [[30, 60, 220, 255]]);
    }

    /// A one-page file whose content is one operator, `n`, which paints nothing.
    fn one_operator_file() -> Document {
        use pdfxray_fixtures::writer::{PdfVersion, PdfWriter, Trailer};
        let mut w = PdfWriter::new(PdfVersion::V1_7);
        w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
        w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
        w.object(
            3,
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R >>",
        );
        w.stream(4, "", b"n");
        w.finish_table(&Trailer::new(1)).unwrap();
        Document::from_bytes("one-op.pdf", w.into_output().unwrap().bytes).unwrap()
    }

    #[test]
    fn paint_order_needs_a_document_with_at_least_one_operator() {
        let mut state = AppState::default();
        // No document: nothing to step through.
        let without = (state.op_total(), ViewTool::PaintOrder.available(&state));
        state.install(
            one_operator_file(),
            std::path::Path::new("one-op.pdf"),
            Duration::ZERO,
            false,
        );
        let with_one = (state.op_total(), ViewTool::PaintOrder.available(&state));

        assert_eq!(without, (0, false));
        assert_eq!(with_one, (1, true));
        // Smoke: the stepper's last position is that one operator, and none without a document.
        assert_eq!(state.last_step_index_of(pdfxray_core::diff::Side::A), Some(0));
        assert_eq!(
            AppState::default().last_step_index_of(pdfxray_core::diff::Side::A),
            None
        );
    }

    #[test]
    fn legends_list_the_palette_of_their_mode() {
        let labels = |by, invisible| {
            legend_entries(by, invisible)
                .into_iter()
                .map(|e| e.label)
                .collect::<Vec<_>>()
        };

        assert_eq!(
            labels(ColorBy::Kind, false),
            ["Glyph", "Path", "Image", "Shading"]
        );
        assert_eq!(labels(ColorBy::Tag, false), ["No tag", "Tag name"]);
        assert_eq!(
            labels(ColorBy::Artifact, false),
            ["Artifact", "Tagged", "Untagged"]
        );
        assert_eq!(
            labels(ColorBy::Artifact, true),
            [
                "Artifact",
                "Tagged",
                "Untagged",
                "Outside crop box",
                "Invisible text",
                "White on white"
            ]
        );
        // Smoke: the tag legend carries the whole palette.
        assert_eq!(
            legend_entries(ColorBy::Tag, false)[1].colors.len(),
            TAG_PALETTE.len()
        );
    }

    #[test]
    fn the_request_spec_orders_overlays_and_keeps_the_filter() {
        let doc = fixture("graphics-state");
        let request = RenderRequest {
            page: 0,
            pixels: Pixels::Canvas(crate::view::render_scale(
                1.0,
                1.0,
                egui::vec2(612.0, 792.0),
                8192,
            )),
            content: ContentFilter::UpTo(10),
            xray: Some(XrayOptions::default()),
            clip_op: Some(59),
            heatmap: false,
        };

        let spec = request.spec(&doc);

        assert_eq!(spec.content, ContentFilter::UpTo(10));
        assert!((spec.scale - 1.0).abs() < f32::EPSILON);
        let at = page_transform(&doc, 0, spec.scale).unwrap();
        let expected =
            xray_overlays(&doc, 0, XrayOptions::default(), &at).len() + clip_overlays(&doc, 0, 59, &at).len();
        assert_eq!(spec.overlays.len(), expected);
        // Smoke: the clip is the last overlay and the page really has one at op 59.
        assert_eq!(spec.overlays.last(), clip_overlays(&doc, 0, 59, &at).first());
        assert_eq!(clip_overlays(&doc, 0, 59, &at).len(), 1);
    }
}
