//! What can be done with a node, wherever it is shown: the canvas selection bar, right-click
//! menus on tree rows, the canvas and inspector values all list [`Action::for_node`] and run
//! [`run`], so the same node offers the same actions everywhere. A selection of several nodes has
//! its own, smaller set on the action bar: [`SelectionAction`], run by [`run_on_selection`].

use std::ops::Range;

use egui::Context;
use pdfxray_core::numeric::usize_from_u32;
use pdfxray_core::{NodeId, ObjRef};

use crate::components::Icon;
use crate::modes::IsolateMode;
use crate::state::{AppState, RailItem};

/// Something to do with a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Paint only the node's content.
    Isolate,
    /// Paint everything except the node's content.
    Hide,
    /// Turn the paint-order stepper on at the node's first painting operator.
    PaintOrder,
    /// Select the node in the navigator that lists it.
    ShowInTree,
    /// Open the object behind the node in the object view.
    Object,
    /// The object's bytes as they are in the file.
    RawBytes,
    /// The raw view with the stream's data marked.
    StreamBytes,
    /// Write the image behind the node to a PNG file.
    SaveImage,
    /// Copy the node's id (`struct:14:0`).
    CopyId,
    /// Copy everything the inspector shows about the node, as JSON.
    CopyJson,
}

impl Action {
    /// Every action, in menu order.
    pub const ALL: [Self; 10] = [
        Self::Isolate,
        Self::Hide,
        Self::PaintOrder,
        Self::ShowInTree,
        Self::Object,
        Self::RawBytes,
        Self::StreamBytes,
        Self::SaveImage,
        Self::CopyId,
        Self::CopyJson,
    ];

    /// Name in menus and the accessible name of buttons.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Isolate => "Isolate",
            Self::Hide => "Hide",
            Self::PaintOrder => "Go to paint order",
            Self::ShowInTree => "Show in tree",
            Self::Object => "Object",
            Self::RawBytes => "Raw bytes",
            Self::StreamBytes => "Stream bytes",
            Self::SaveImage => "Save image…",
            Self::CopyId => "Copy id",
            Self::CopyJson => "Copy JSON",
        }
    }

    /// The name on the selection bar, where room is short: `Paint order` for
    /// [`Self::PaintOrder`], else [`Self::label`].
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::PaintOrder => "Paint order",
            _ => self.label(),
        }
    }

    /// Icon in menus and on the selection bar.
    pub const fn icon(self) -> Icon {
        match self {
            Self::Isolate => Icon::Isolate,
            Self::Hide => Icon::Hide,
            Self::PaintOrder => Icon::PaintOrder,
            Self::ShowInTree => Icon::Tags,
            Self::Object => Icon::Braces,
            Self::RawBytes | Self::StreamBytes => Icon::Bytes,
            Self::SaveImage => Icon::Download,
            Self::CopyId | Self::CopyJson => Icon::Copy,
        }
    }

    /// The key that does the same, shown as a keycap.
    pub const fn shortcut(self) -> Option<&'static str> {
        match self {
            Self::Isolate => Some("I"),
            Self::Hide => Some("H"),
            _ => None,
        }
    }

    /// The actions that make sense for `id`, in menu order.
    pub fn for_node(state: &AppState, id: &NodeId) -> Vec<Self> {
        Self::ALL
            .into_iter()
            .filter(|action| match action {
                Self::Isolate | Self::Hide => paints(id),
                // Hidden where it would do nothing: no painting operator, or the stepper is
                // already there.
                Self::PaintOrder => {
                    let view = &state.canvas.view;
                    paints(id)
                        && state
                            .paint_order_start(id)
                            .is_some_and(|at| !(view.stepper && at == view.step))
                }
                Self::ShowInTree => tree_of(id).is_some(),
                Self::Object | Self::RawBytes => object_of(state, id).is_some(),
                Self::StreamBytes => stream_range(state, id).is_some(),
                Self::SaveImage => state.image_object(id).is_some(),
                Self::CopyId => true,
                Self::CopyJson => has_props(state, id),
            })
            .collect()
    }
}

/// Something to do with a multi-selection, on the action bar while two or more nodes are
/// selected. The object and breadcrumb actions are for one node only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionAction {
    /// Paint only the selected nodes' content.
    Isolate,
    /// Paint everything except the selected nodes' content.
    Hide,
    /// Show the tree that lists the primary, with every selected row expanded and highlighted.
    ShowInTree,
    /// Copy every selected node's id, one per line.
    CopyIds,
    /// Forget the selection.
    Clear,
}

impl SelectionAction {
    /// The actions of the bar, in order.
    pub const ALL: [Self; 5] = [
        Self::Isolate,
        Self::Hide,
        Self::ShowInTree,
        Self::CopyIds,
        Self::Clear,
    ];

    /// The text and accessible name of the button.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Isolate => "Isolate",
            Self::Hide => "Hide",
            Self::ShowInTree => "Show in tree",
            Self::CopyIds => "Copy ids",
            Self::Clear => "Clear selection (Esc)",
        }
    }

    /// The icon of the button.
    pub const fn icon(self) -> Icon {
        match self {
            Self::Isolate => Icon::Isolate,
            Self::Hide => Icon::Hide,
            Self::ShowInTree => Icon::Tags,
            Self::CopyIds => Icon::Copy,
            Self::Clear => Icon::Close,
        }
    }

    /// What the action does, for its tooltip.
    pub const fn detail(self) -> &'static str {
        match self {
            Self::Isolate => "Paint only the selected nodes' content",
            Self::Hide => "Paint everything except the selected nodes' content",
            Self::ShowInTree => "Expand and highlight every selected row in the tree",
            Self::CopyIds => "Copy the ids of the selected nodes, one per line",
            Self::Clear => "Clear the selection",
        }
    }

    /// The key that does the same.
    pub const fn shortcut(self) -> Option<&'static str> {
        match self {
            Self::Isolate => Some("I"),
            Self::Hide => Some("H"),
            Self::Clear => Some("Esc"),
            Self::ShowInTree | Self::CopyIds => None,
        }
    }
}

/// The ids of the selected nodes, one per line, in selection order.
pub fn selection_ids(state: &AppState) -> String {
    state
        .selection
        .nodes()
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Does `action` with the whole selection.
pub fn run_on_selection(state: &mut AppState, ctx: &Context, action: SelectionAction) {
    match action {
        SelectionAction::Isolate => state.toggle_isolation(IsolateMode::Only),
        SelectionAction::Hide => state.toggle_isolation(IsolateMode::Hide),
        SelectionAction::ShowInTree => {
            if let Some(rail) = state.selection.primary().and_then(tree_of) {
                state.set_rail(rail);
            }
        }
        SelectionAction::CopyIds => ctx.copy_text(selection_ids(state)),
        SelectionAction::Clear => state.clear_selection(),
    }
}

/// True for nodes whose content can be isolated or hidden on the canvas.
fn paints(id: &NodeId) -> bool {
    matches!(
        id,
        NodeId::StructElem(_)
            | NodeId::MarkedContent { .. }
            | NodeId::Artifact { .. }
            | NodeId::Op { .. }
            | NodeId::Glyph { .. }
    )
}

/// Can the inspector show `id`? Decided from the id and the sizes the app already holds, as the
/// actions of a node are listed every frame the action bar is up: building its properties is for
/// [`run`] to do when the user asks for the JSON.
fn has_props(state: &AppState, id: &NodeId) -> bool {
    let Some(loaded) = &state.document else {
        return false;
    };
    match id {
        NodeId::Page(page) | NodeId::PageBox { page, .. } => loaded.doc.page(*page).is_some(),
        NodeId::Diagnostic(ix) => usize_from_u32(*ix) < loaded.info.diagnostics.len(),
        NodeId::Group(_) => false,
        _ => true,
    }
}

/// Where the stream data of the object `id` sits in the file, when `id` is the object the
/// object view shows and that is a stream.
fn stream_range(state: &AppState, id: &NodeId) -> Option<Range<usize>> {
    let NodeId::Object(object) = id else {
        return None;
    };
    let facts = state.object_facts()?;
    if facts.object != Some(*object) {
        return None;
    }
    facts.stream.as_ref().map(|stream| stream.file_range.clone())
}

/// The navigator entry that lists `id`.
pub fn tree_of(id: &NodeId) -> Option<RailItem> {
    match id {
        NodeId::StructElem(_) | NodeId::MarkedContent { .. } => Some(RailItem::Tags),
        NodeId::Op { .. } | NodeId::Glyph { .. } => Some(RailItem::Content),
        NodeId::Artifact { .. } => Some(RailItem::Artifacts),
        NodeId::Page(_) | NodeId::PageBox { .. } => Some(RailItem::Pages),
        NodeId::Object(_) | NodeId::Trailer | NodeId::Revision(_) | NodeId::Resource { .. } => {
            Some(RailItem::Objects)
        }
        _ => None,
    }
}

/// The indirect object behind `id`: the element, page or object itself, or a resource's owner.
pub fn object_of(state: &AppState, id: &NodeId) -> Option<ObjRef> {
    let doc = &state.document.as_ref()?.doc;
    match id {
        NodeId::Object(r) | NodeId::StructElem(r) => Some(*r),
        NodeId::Page(page) | NodeId::PageBox { page, .. } => doc.page(*page)?.obj,
        NodeId::Resource { owner, .. } => Some(*owner),
        _ => None,
    }
}

/// Does `action` with `id`. Isolating and hiding select the node first, as they work on the
/// selection.
pub fn run(state: &mut AppState, ctx: &Context, id: &NodeId, action: Action) {
    match action {
        Action::Isolate | Action::Hide => {
            if state.selection.primary() != Some(id) {
                state.select(id.clone());
            }
            let mode = if action == Action::Isolate {
                IsolateMode::Only
            } else {
                IsolateMode::Hide
            };
            state.toggle_isolation(mode);
        }
        Action::PaintOrder => {
            state.go_to_paint_order(id);
        }
        Action::ShowInTree => {
            if let Some(rail) = tree_of(id) {
                state.set_rail(rail);
            }
            state.select(id.clone());
        }
        Action::Object | Action::RawBytes => {
            if let Some(object) = object_of(state, id) {
                state.select(NodeId::Object(object));
                state.set_rail(RailItem::Objects);
                if action == Action::RawBytes {
                    state.show_raw(None);
                }
            }
        }
        Action::StreamBytes => {
            if let Some(range) = stream_range(state, id) {
                state.show_bytes(range);
            }
        }
        Action::SaveImage => {
            if let Some(image) = state.image_object(id) {
                state.save_image(image);
            }
        }
        Action::CopyId => ctx.copy_text(id.to_string()),
        Action::CopyJson => {
            if let Some(json) = state
                .document
                .as_ref()
                .and_then(|loaded| loaded.doc.node(id))
                // Plain data with string keys: serialising it to a string cannot fail.
                .and_then(|props| serde_json::to_string_pretty(&props).ok())
            {
                ctx.copy_text(json);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn each_node_lists_the_tree_that_shows_it() {
        let elem = NodeId::StructElem(ObjRef::new(14, 0));
        assert_eq!(tree_of(&elem), Some(RailItem::Tags));
        assert_eq!(tree_of(&NodeId::Op { page: 0, ix: 3 }), Some(RailItem::Content));
        assert_eq!(
            tree_of(&NodeId::Artifact { page: 0, seq: 1 }),
            Some(RailItem::Artifacts)
        );
        assert_eq!(tree_of(&NodeId::Page(2)), Some(RailItem::Pages));
        assert_eq!(
            tree_of(&NodeId::Object(ObjRef::new(5, 0))),
            Some(RailItem::Objects)
        );
        // Smoke: a diagnostic lives in a drawer, not a tree.
        assert_eq!(tree_of(&NodeId::Diagnostic(0)), None);
    }

    #[test]
    fn only_content_can_be_isolated_and_every_action_has_a_label() {
        assert!(paints(&NodeId::Glyph {
            page: 0,
            op: 1,
            glyph: 0
        }));
        assert!(!paints(&NodeId::Page(0)));
        let labels: Vec<&str> = Action::ALL.iter().map(|a| a.label()).collect();
        assert_eq!(
            labels,
            [
                "Isolate",
                "Hide",
                "Go to paint order",
                "Show in tree",
                "Object",
                "Raw bytes",
                "Stream bytes",
                "Save image…",
                "Copy id",
                "Copy JSON"
            ]
        );
        // The selection bar's short name, and the menus' full one.
        assert_eq!(Action::PaintOrder.short_label(), "Paint order");
        assert_eq!(Action::Hide.short_label(), Action::Hide.label());
    }

    #[test]
    fn go_to_paint_order_is_offered_unless_the_stepper_is_already_there() {
        let mut state = AppState::default();
        crate::test_support::install_fixture(&mut state, "graphics-state");
        let op = |ix| NodeId::Op { page: 0, ix };
        let offers = |state: &AppState, ix| Action::for_node(state, &op(ix)).contains(&Action::PaintOrder);

        // The stepper is off and rests on op 0: going to op 0 still turns it on.
        let off = (state.canvas.view.step, offers(&state, 0), offers(&state, 3));
        // On, it stops at the last operator, 79.
        state.set_stepper(true);
        let on = (state.canvas.view.step, offers(&state, 79), offers(&state, 3));

        assert_eq!(off, (pdfxray_core::OpPosition::new(0, 0), true, true));
        assert_eq!(on, (pdfxray_core::OpPosition::new(0, 79), false, true));
        // Smoke: the whole list of an operator the stepper is not on.
        assert_eq!(
            Action::for_node(&state, &op(3)),
            [
                Action::Isolate,
                Action::Hide,
                Action::PaintOrder,
                Action::ShowInTree,
                Action::CopyId,
                Action::CopyJson
            ]
        );
    }

    #[test]
    fn copy_json_is_offered_for_the_diagnostics_the_file_has_and_no_further() {
        let mut state = AppState::default();
        crate::test_support::install_fixture(&mut state, "broken-xref-offsets");
        let count = state.document.as_ref().unwrap().info.diagnostics.len();
        let last = u32::try_from(count).unwrap() - 1;
        let copies_json = |ix| Action::for_node(&state, &NodeId::Diagnostic(ix)).contains(&Action::CopyJson);

        assert!(count > 0, "the fixture reports what is broken");
        assert_eq!((copies_json(last), copies_json(last + 1)), (true, false));
        // Smoke: the one past the end still has its id to copy.
        assert_eq!(
            Action::for_node(&state, &NodeId::Diagnostic(last + 1)),
            [Action::CopyId]
        );
    }
}
