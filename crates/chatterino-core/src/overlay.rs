//! The overlay window's rules that don't depend on the UI
//! (`OverlayWindow`, `WindowManager::toggleAllOverlayInertia`).

/// `Knowledge::Activation`: the user opened the overlay at least once.
pub const KNOWLEDGE_ACTIVATION: i32 = 1 << 0;

/// `hasKnowledge(Knowledge::Activation)`.
pub fn knows_activation(level: i32) -> bool {
    level & KNOWLEDGE_ACTIVATION != 0
}

/// `acquireKnowledge(Knowledge::Activation)`: the new knowledge level.
pub fn acquire_activation(level: i32) -> i32 {
    level | KNOWLEDGE_ACTIVATION
}

/// `WindowManager::toggleAllOverlayInertia`: if any overlay is
/// interactive, all become click-through; otherwise all become
/// interactive. Returns the new state for every overlay.
pub fn toggle_all_inertia(inert: &[bool]) -> bool {
    inert.iter().any(|i| !i)
}

/// What a `toggleOverlayInertia` hotkey pressed in a split does
/// (`Split::addShortcuts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InertiaTarget {
    /// `this`: the split's overlay, if it has one.
    This,
    /// `thisOrAll`: the split's overlay, or all of them if it has none.
    ThisOrAll,
    /// `all`.
    All,
}

impl InertiaTarget {
    /// `None` for a missing or unknown argument (C++ does nothing).
    pub fn from_arg(arg: Option<&str>) -> Option<Self> {
        match arg? {
            "this" => Some(Self::This),
            "thisOrAll" => Some(Self::ThisOrAll),
            "all" => Some(Self::All),
            _ => None,
        }
    }
}

/// `toggleIntertiaShortcut`: the hotkey text to show and whether it
/// toggles all overlays. `lookup` gives the key sequence of the
/// `toggleOverlayInertia` split hotkey with these arguments (`None`: any).
pub fn inertia_shortcut(lookup: &dyn Fn(Option<&[&str]>) -> String) -> (String, bool) {
    let seq = lookup(Some(&["this"]));
    if !seq.is_empty() {
        return (seq, false);
    }
    let seq = lookup(Some(&["thisOrAll"]));
    if !seq.is_empty() {
        return (seq, false);
    }
    (lookup(None), true)
}

/// `OverlayWindow::triggerFirstActivation`'s message, with Windows'
/// "drag on any edge" wording. Paragraphs are separated by blank lines.
pub fn welcome_text(shortcut: &str) -> String {
    let mut text = String::from(
        "Hey! It looks like this is the first time you're using the overlay. \
         You can move the overlay by dragging it with your mouse. \
         To resize the window, drag on any edge.\n\n\
         By default, the overlay is interactive. ",
    );
    if shortcut.is_empty() {
        text.push_str(
            "To toggle the click-through mode, add a hotkey for \"Toggle overlay \
             click-through\" in the split category to press while any Chatterino \
             window is focused.",
        );
    } else {
        text.push_str(&format!(
            "To toggle the click-through mode, press {shortcut} (customizable in the \
             settings) while any Chatterino window is focused."
        ));
    }
    text.push_str(
        "\n\nThis is still an early version and some features are missing. \
         Please provide feedback on GitHub.",
    );
    text
}

/// Where a press at `pos` in a `width`×`height` overlay goes
/// (`OverlayWindow::handleNCHITTEST`): an edge or corner resizes, the
/// close button is a button, anything else moves the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Move,
    Close,
    Resize {
        left: bool,
        right: bool,
        top: bool,
        bottom: bool,
    },
}

/// The resize border, in device independent pixels.
pub const BORDER: f32 = 8.0;
/// The close button's size (`setScaleIndependentSize(46, 30)`).
pub const CLOSE_BUTTON: (f32, f32) = (46.0, 30.0);

/// `handleNCHITTEST`. `close_visible`: the close button shows (the user
/// is interacting).
pub fn hit_test(x: f32, y: f32, width: f32, height: f32, close_visible: bool) -> Hit {
    let left = x < BORDER;
    let right = x >= width - BORDER;
    let top = y < BORDER;
    let bottom = y >= height - BORDER;
    if left || right || top || bottom {
        return Hit::Resize {
            left,
            right,
            top,
            bottom,
        };
    }
    if close_visible && x >= width - CLOSE_BUTTON.0 && y < CLOSE_BUTTON.1 {
        return Hit::Close;
    }
    Hit::Move
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knowledge_flags() {
        assert!(!knows_activation(0));
        assert_eq!(acquire_activation(0), 1);
        assert!(knows_activation(acquire_activation(4)));
    }

    #[test]
    fn toggle_all_makes_all_inert_if_any_is_interactive() {
        assert!(toggle_all_inertia(&[true, false]));
        assert!(toggle_all_inertia(&[false]));
        assert!(!toggle_all_inertia(&[true, true]));
        assert!(!toggle_all_inertia(&[]));
    }

    #[test]
    fn inertia_targets() {
        assert_eq!(
            InertiaTarget::from_arg(Some("this")),
            Some(InertiaTarget::This)
        );
        assert_eq!(
            InertiaTarget::from_arg(Some("thisOrAll")),
            Some(InertiaTarget::ThisOrAll)
        );
        assert_eq!(
            InertiaTarget::from_arg(Some("all")),
            Some(InertiaTarget::All)
        );
        assert_eq!(InertiaTarget::from_arg(None), None);
        assert_eq!(InertiaTarget::from_arg(Some("x")), None);
    }

    #[test]
    fn shortcut_prefers_this() {
        let lookup = |args: Option<&[&str]>| match args {
            Some(["thisOrAll"]) => "Ctrl+T".to_owned(),
            None => "Ctrl+Shift+U".to_owned(),
            _ => String::new(),
        };
        assert_eq!(inertia_shortcut(&lookup), ("Ctrl+T".to_owned(), false));
        let all = |args: Option<&[&str]>| {
            if args.is_none() {
                "Ctrl+Shift+U".to_owned()
            } else {
                String::new()
            }
        };
        assert_eq!(inertia_shortcut(&all), ("Ctrl+Shift+U".to_owned(), true));
    }

    #[test]
    fn welcome_mentions_the_shortcut() {
        assert!(welcome_text("Ctrl+Shift+U").contains("press Ctrl+Shift+U"));
        assert!(welcome_text("").contains("add a hotkey"));
    }

    #[test]
    fn hit_test_edges_close_and_move() {
        let (w, h) = (300.0, 500.0);
        assert_eq!(
            hit_test(2.0, 2.0, w, h, false),
            Hit::Resize {
                left: true,
                right: false,
                top: true,
                bottom: false
            }
        );
        assert_eq!(
            hit_test(150.0, 495.0, w, h, false),
            Hit::Resize {
                left: false,
                right: false,
                top: false,
                bottom: true
            }
        );
        assert_eq!(hit_test(280.0, 15.0, w, h, true), Hit::Close);
        assert_eq!(hit_test(280.0, 15.0, w, h, false), Hit::Move);
        assert_eq!(hit_test(150.0, 250.0, w, h, true), Hit::Move);
    }
}
