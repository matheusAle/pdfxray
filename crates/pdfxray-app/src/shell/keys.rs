//! Global shortcuts (the keyboard table of the design).
//!
//! The menu commands' keys, from `MenuCommand::shortcut`: ⌘N new window · ⌘O open · ⌥⌘O compare
//! with · ⌘R reload · ⌘W close window · ⇧⌘V validate · ⌘= ⌘- ⌘0 ⌘9 zoom (the macOS menu bar has
//! these, so there the window leaves them to it; ⌘Q is egui's own quit shortcut, or the menu's) ·
//! ⌘+ zoom in, on every platform · ⌘F navigator filter · ⌘1 to ⌘5 drawer tabs · ⌘[ and ⌘] object history (previous and
//! next finding on the Validation entry) · 1 to 6 the toolbar's Pick menu (layer mode) · X I H P C
//! A the View menu's modes · ⇧T L R its tag overlay options · M B tools · ⌘A selects all of the
//! Pick target on the page · `[` and `]` step through a multi-selection · Esc: popover, then the
//! marquee being drawn, then the measured line, then the tag roles focus, then every selected node
//! but the primary, then the selection.

use egui::{Context, Key, Modifiers, Popup, Ui};

use crate::center::pick;
use crate::commands::MenuCommand;
use crate::modes::ViewTool;
use crate::shortcuts;
use crate::state::{AppState, DrawerTab, RailItem};
use crate::states::Screen;

/// ⌘1 to ⌘5 pick the first to fifth tab of the drawer.
const DRAWER_KEYS: [Key; 5] = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5];

/// Applies this frame's shortcuts to `state`.
pub(super) fn handle(ui: &Ui, state: &mut AppState) {
    let ctx = ui.ctx();
    window_keys(ctx, state);
    // ⌘+ on every platform: the menu bar has no item for it, so it never runs twice.
    if ctx.input_mut(|i| i.consume_shortcut(&shortcuts::ZOOM_IN_PLUS)) {
        MenuCommand::ZoomIn.apply(state, ctx);
    }
    // The rest belongs to the workspace: the drop zone, the opening card and the encrypted file's
    // explainer have no canvas to act on.
    if state.screen() != Screen::Workspace {
        return;
    }
    crate::stepper::tick(ctx, state);
    command_keys(ctx, state);
    if ctx.text_edit_focused() {
        return;
    }
    plain_keys(ctx, state);
}

/// The keys of the menu bar's commands. With a native menu bar the system gives them to its items,
/// which reach the same commands; handling them here as well would run each command twice.
fn window_keys(ctx: &Context, state: &mut AppState) {
    if state.native_menu {
        return;
    }
    for command in WINDOW_COMMANDS {
        // Ctrl+Shift+V pastes plain text on Linux: a field being typed in keeps it.
        if command == MenuCommand::Validate && ctx.text_edit_focused() {
            continue;
        }
        let Some(shortcut) = command.shortcut() else {
            continue;
        };
        if ctx.input_mut(|i| i.consume_shortcut(&shortcut)) {
            command.apply(state, ctx);
        }
    }
}

/// The menu commands with a key, most modifiers first: a shortcut ignores an extra Shift or Alt,
/// so ⌘O checked first would take ⌥⌘O.
const WINDOW_COMMANDS: [MenuCommand; 10] = [
    MenuCommand::CompareWith,
    MenuCommand::Validate,
    MenuCommand::NewWindow,
    MenuCommand::Open,
    MenuCommand::Reload,
    MenuCommand::CloseWindow,
    MenuCommand::ZoomIn,
    MenuCommand::ZoomOut,
    MenuCommand::ActualSize,
    MenuCommand::FitPage,
];

fn command_keys(ctx: &Context, state: &mut AppState) {
    if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
        state.nav.focus_filter = true;
    }
    for (index, key) in DRAWER_KEYS.into_iter().enumerate() {
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, key))
            && let Some(&tab) = DrawerTab::for_rail(state.nav.rail, state.canvas.view.stepper).get(index)
        {
            state.drawer.show_tab(tab);
        }
    }
    // The same two keys walk the object history, or the findings on the Validation entry.
    let findings = state.nav.rail == RailItem::Validation;
    if ctx.input_mut(|i| i.consume_shortcut(&shortcuts::BACK)) {
        if findings {
            state.step_finding(-1);
        } else {
            state.history_back();
        }
    }
    if ctx.input_mut(|i| i.consume_shortcut(&shortcuts::FORWARD)) {
        if findings {
            state.step_finding(1);
        } else {
            state.history_forward();
        }
    }
}

fn plain_keys(ctx: &Context, state: &mut AppState) {
    let pressed = |key: Key| ctx.input(|i| i.key_pressed(key) && i.modifiers.is_none());
    for (mode, key, _) in pick::MODES {
        if pressed(key) && pick::available(mode) {
            state.canvas.layer_mode = mode;
        }
    }
    for tool in ViewTool::ALL {
        if pressed(tool.key()) {
            tool.toggle(state);
        }
    }
    // The tag overlay of the X-ray: ⇧T all tag boxes, L labels, R reading order. In a
    // comparison the same keys act on its canvas: ⇧T the unchanged elements too.
    let all_boxes = ctx.input(|i| {
        i.key_pressed(shortcuts::ALL_BOXES.logical_key) && i.modifiers == shortcuts::ALL_BOXES.modifiers
    });
    if let Some(diff) = &mut state.diff {
        diff.show.unchanged ^= all_boxes;
        diff.show.labels ^= pressed(Key::L);
        diff.order ^= pressed(Key::R);
    } else {
        state.canvas.view.show.all_boxes ^= all_boxes;
        state.canvas.view.show.labels ^= pressed(Key::L);
        state.canvas.view.show.reading_order ^= pressed(Key::R);
    }
    if pressed(Key::M) {
        state.canvas.measure.toggle();
    }
    if pressed(Key::B) {
        state.canvas.show_boxes = !state.canvas.show_boxes;
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A)) {
        state.select_all();
    }
    // Step through a multi-selection the inspector stepped into.
    if pressed(Key::OpenBracket) {
        state.step_selection(false);
    }
    if pressed(Key::CloseBracket) {
        state.step_selection(true);
    }
    crate::stepper::keys(ctx, state);
    if pressed(Key::Escape) {
        escape(ctx, state);
    }
}

/// Esc closes the innermost thing: an open popover (egui closes it itself), the marquee being
/// drawn, the measured line, the tag roles focus (every role shows again), every selected node
/// but the primary, the selection.
fn escape(ctx: &Context, state: &mut AppState) {
    if Popup::is_any_open(ctx) {
        return;
    }
    if state.canvas.marquee.take().is_some() {
        return;
    }
    if state.canvas.measure.line().is_some() {
        state.canvas.measure.clear();
    } else if state.shown_roles().is_some() {
        state.show_all_roles();
    } else if !state.keep_primary() {
        state.clear_selection();
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// How many modifiers `modifiers` holds; `COMMAND` counts once.
    fn modifier_count(modifiers: Modifiers) -> usize {
        [
            modifiers.alt,
            modifiers.shift,
            modifiers.ctrl || modifiers.command || modifiers.mac_cmd,
        ]
        .into_iter()
        .filter(|&on| on)
        .count()
    }

    #[test]
    fn the_window_checks_every_menu_key_with_the_most_modifiers_first() {
        let counts: Vec<usize> = WINDOW_COMMANDS
            .iter()
            .map(|command| command.shortcut().map_or(0, |s| modifier_count(s.modifiers)))
            .collect();
        assert_eq!(counts, [2, 2, 1, 1, 1, 1, 1, 1, 1, 1]);
        // Smoke: every menu command with a key is in the list, and none without one.
        let keyed: Vec<MenuCommand> = MenuCommand::FIXED
            .into_iter()
            .filter(|command| command.shortcut().is_some())
            .collect();
        let mut listed = WINDOW_COMMANDS.to_vec();
        listed.sort_by_key(|command| MenuCommand::FIXED.iter().position(|c| c == command));
        assert_eq!(listed, keyed);
    }
}
