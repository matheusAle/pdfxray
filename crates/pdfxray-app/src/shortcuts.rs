//! The keyboard shortcuts the UI names: one definition for the key a command takes and the text
//! shown for it, written the platform's way (`⌘O` on macOS, `Ctrl+O` elsewhere).
//!
//! egui's `COMMAND` modifier is ⌘ on macOS and Ctrl elsewhere, so one shortcut serves both; only
//! its label differs. egui's own formatting is not used: it names keys (`Ctrl+Minus`,
//! `Ctrl+OpenBracket`) where pdfxray shows the character.

use egui::os::OperatingSystem;
use egui::{Key, KeyboardShortcut, Modifiers};

/// File › New Window.
pub const NEW_WINDOW: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::N);
/// File › Open….
pub const OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
/// File › Compare With….
pub const COMPARE_WITH: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::ALT), Key::O);
/// File › Reload.
pub const RELOAD: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::R);
/// File › Close Window.
pub const CLOSE_WINDOW: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::W);
/// File › Validate.
pub const VALIDATE: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::V);
/// View › Zoom In.
pub const ZOOM_IN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Equals);
/// Zoom In on the key with `+` printed on it (Shift and `=` on a US keyboard). The window takes
/// it on every platform: the menu has no item for it, so it never runs twice.
pub const ZOOM_IN_PLUS: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Plus);
/// View › Zoom Out.
pub const ZOOM_OUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Minus);
/// View › Actual Size.
pub const ACTUAL_SIZE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num0);
/// View › Fit Page.
pub const FIT_PAGE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num9);
/// Back in the object history, or the previous finding on the Validation entry.
pub const BACK: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::OpenBracket);
/// Forward in the object history, or the next finding on the Validation entry.
pub const FORWARD: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::CloseBracket);
/// The value menu's Copy value.
pub const COPY_VALUE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::C);
/// The value menu's Copy key and value.
pub const COPY_KEY_AND_VALUE: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::C);
/// The value menu's Follow link.
pub const FOLLOW_LINK: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::Enter);
/// The View menu's All tag boxes (the unchanged elements in a comparison).
pub const ALL_BOXES: KeyboardShortcut = KeyboardShortcut::new(Modifiers::SHIFT, Key::T);

/// The text of `shortcut` on the platform pdfxray was built for. Not `Context::os`: the test
/// harness reports Linux everywhere, and the labels follow the build like the rest of the UI.
pub fn text(shortcut: KeyboardShortcut) -> String {
    label(shortcut, OperatingSystem::from_target_os())
}

/// The text of `shortcut` on `os`: macOS glyphs in Apple's order (`⇧⌘C`) on macOS, `Ctrl+Shift+C`
/// elsewhere.
fn label(shortcut: KeyboardShortcut, os: OperatingSystem) -> String {
    let Modifiers {
        alt,
        ctrl,
        shift,
        mac_cmd,
        command,
    } = shortcut.modifiers;
    let mac = os == OperatingSystem::Mac;
    let key = key_text(shortcut.logical_key, mac);
    if mac {
        let parts = [(ctrl, "⌃"), (alt, "⌥"), (shift, "⇧"), (command || mac_cmd, "⌘")];
        let mut text: String = parts
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, glyph)| *glyph)
            .collect();
        text.push_str(key);
        text
    } else {
        let parts = [(ctrl || command, "Ctrl"), (alt, "Alt"), (shift, "Shift")];
        let mut words: Vec<&str> = parts
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, word)| *word)
            .collect();
        words.push(key);
        words.join("+")
    }
}

/// The character on the key, as the labels show it.
fn key_text(key: Key, mac: bool) -> &'static str {
    match key {
        // The hyphen, not egui's minus sign: the labels have always shown it.
        Key::Minus => "-",
        Key::Equals => "=",
        Key::Plus => "+",
        Key::OpenBracket => "[",
        Key::CloseBracket => "]",
        Key::Enter if mac => "↩",
        Key::Enter => "Enter",
        other => other.symbol_or_name(),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const EVERY: [KeyboardShortcut; 18] = [
        NEW_WINDOW,
        OPEN,
        COMPARE_WITH,
        RELOAD,
        CLOSE_WINDOW,
        VALIDATE,
        ZOOM_IN,
        ZOOM_IN_PLUS,
        ZOOM_OUT,
        ACTUAL_SIZE,
        FIT_PAGE,
        BACK,
        FORWARD,
        COPY_VALUE,
        COPY_KEY_AND_VALUE,
        FOLLOW_LINK,
        ALL_BOXES,
        KeyboardShortcut::new(Modifiers::CTRL, Key::Tab),
    ];

    fn labels(os: OperatingSystem) -> Vec<String> {
        EVERY.iter().map(|&shortcut| label(shortcut, os)).collect()
    }

    #[test]
    fn macos_labels_are_glyphs_in_apple_order() {
        assert_eq!(
            labels(OperatingSystem::Mac),
            [
                "⌘N", "⌘O", "⌥⌘O", "⌘R", "⌘W", "⇧⌘V", "⌘=", "⌘+", "⌘-", "⌘0", "⌘9", "⌘[", "⌘]", "⌘C", "⇧⌘C",
                "↩", "⇧T", "⌃Tab",
            ]
        );
    }

    #[test]
    fn the_text_is_written_for_the_platform_of_the_build() {
        let expected = if cfg!(target_os = "macos") {
            ["⌘O", "⇧⌘V", "⇧T"]
        } else {
            ["Ctrl+O", "Ctrl+Shift+V", "Shift+T"]
        };
        assert_eq!([OPEN, VALIDATE, ALL_BOXES].map(text), expected);
        // Smoke: it is the label of the build's own OS.
        assert_eq!(text(OPEN), label(OPEN, OperatingSystem::from_target_os()));
    }

    #[test]
    fn other_labels_spell_the_modifiers_out_ctrl_first() {
        let expected = [
            "Ctrl+N",
            "Ctrl+O",
            "Ctrl+Alt+O",
            "Ctrl+R",
            "Ctrl+W",
            "Ctrl+Shift+V",
            "Ctrl+=",
            "Ctrl++",
            "Ctrl+-",
            "Ctrl+0",
            "Ctrl+9",
            "Ctrl+[",
            "Ctrl+]",
            "Ctrl+C",
            "Ctrl+Shift+C",
            "Enter",
            "Shift+T",
            "Ctrl+Tab",
        ];
        assert_eq!(labels(OperatingSystem::Nix), expected);
        // Windows reads the same as Linux.
        assert_eq!(labels(OperatingSystem::Windows), expected);
    }
}
