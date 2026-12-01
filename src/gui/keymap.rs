//! The player's keyboard as a pure mapping from one egui event to an action.
//! `+` and `-` come from text events (on a Turkish Q keyboard `+` is
//! Shift+4, which is no `Plus` key) and from Ctrl+= / Ctrl+-.

use eframe::egui::{Event, Key, Modifiers};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    TogglePause,
    /// Seconds, negative = back.
    Seek(i32),
    /// Volume points.
    Volume(i32),
    ToggleMute,
    ToggleFullscreen,
    ToggleSubs,
    /// Subtitle size steps (+1 bigger).
    SubSize(i32),
    /// Subtitle height steps (+1 higher).
    SubHeight(i32),
    /// Esc: one layer back (popover, then the launcher).
    Back,
}

/// What `e` does in the player, if anything. Callers skip this while a text
/// field has the keyboard.
pub fn action(e: &Event) -> Option<Action> {
    match e {
        Event::Text(t) => match t.as_str() {
            "+" => Some(Action::SubSize(1)),
            "-" | "\u{2212}" => Some(Action::SubSize(-1)),
            _ => None,
        },
        Event::Key {
            key,
            pressed: true,
            repeat,
            modifiers,
            ..
        } => key_action(*key, *repeat, *modifiers),
        _ => None,
    }
}

fn key_action(key: Key, repeat: bool, m: Modifiers) -> Option<Action> {
    if m.ctrl || m.command || m.alt || m.mac_cmd {
        return match key {
            Key::Equals | Key::Plus if !m.alt => Some(Action::SubSize(1)),
            Key::Minus if !m.alt => Some(Action::SubSize(-1)),
            _ => None,
        };
    }
    // Held keys repeat only where repeating makes sense.
    let toggle = |a: Action| (!repeat).then_some(a);
    match key {
        Key::Space | Key::K if !m.shift => toggle(Action::TogglePause),
        Key::ArrowLeft if !m.shift => Some(Action::Seek(-5)),
        Key::ArrowRight if !m.shift => Some(Action::Seek(5)),
        Key::J if !m.shift => Some(Action::Seek(-10)),
        Key::L if !m.shift => Some(Action::Seek(10)),
        Key::ArrowUp if m.shift => Some(Action::SubHeight(1)),
        Key::ArrowDown if m.shift => Some(Action::SubHeight(-1)),
        Key::ArrowUp => Some(Action::Volume(5)),
        Key::ArrowDown => Some(Action::Volume(-5)),
        Key::M if !m.shift => toggle(Action::ToggleMute),
        Key::F if !m.shift => toggle(Action::ToggleFullscreen),
        Key::C if !m.shift => toggle(Action::ToggleSubs),
        Key::Escape => toggle(Action::Back),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn key_plus_from_text_event() {
        // Turkish Q: Shift+4 arrives as text "+", with no `Plus` key at all.
        assert_eq!(action(&Event::Text("+".into())), Some(Action::SubSize(1)));
        assert_eq!(action(&Event::Text("-".into())), Some(Action::SubSize(-1)));
        assert_eq!(
            action(&Event::Text("\u{2212}".into())),
            Some(Action::SubSize(-1))
        );
        assert_eq!(action(&Event::Text("a".into())), None);
        // The key event itself must not fire a second time.
        assert_eq!(action(&key(Key::Plus, Modifiers::NONE)), None);
        assert_eq!(action(&key(Key::Minus, Modifiers::NONE)), None);
    }

    #[test]
    fn ctrl_equals_and_minus_resize() {
        assert_eq!(
            action(&key(Key::Equals, Modifiers::CTRL)),
            Some(Action::SubSize(1))
        );
        assert_eq!(
            action(&key(Key::Minus, Modifiers::CTRL)),
            Some(Action::SubSize(-1))
        );
        assert_eq!(action(&key(Key::V, Modifiers::CTRL)), None);
    }

    #[test]
    fn the_listed_keys() {
        let n = Modifiers::NONE;
        let s = Modifiers::SHIFT;
        let cases = [
            (Key::Space, n, Action::TogglePause),
            (Key::K, n, Action::TogglePause),
            (Key::ArrowLeft, n, Action::Seek(-5)),
            (Key::ArrowRight, n, Action::Seek(5)),
            (Key::J, n, Action::Seek(-10)),
            (Key::L, n, Action::Seek(10)),
            (Key::ArrowUp, n, Action::Volume(5)),
            (Key::ArrowDown, n, Action::Volume(-5)),
            (Key::M, n, Action::ToggleMute),
            (Key::F, n, Action::ToggleFullscreen),
            (Key::C, n, Action::ToggleSubs),
            (Key::ArrowUp, s, Action::SubHeight(1)),
            (Key::ArrowDown, s, Action::SubHeight(-1)),
            (Key::Escape, n, Action::Back),
        ];
        for (k, m, a) in cases {
            assert_eq!(action(&key(k, m)), Some(a), "{k:?}");
        }
    }

    #[test]
    fn releases_and_held_toggles_do_nothing() {
        let up = Event::Key {
            key: Key::Space,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        assert_eq!(action(&up), None);
        let held = Event::Key {
            key: Key::Space,
            physical_key: None,
            pressed: true,
            repeat: true,
            modifiers: Modifiers::NONE,
        };
        assert_eq!(action(&held), None);
        // Seeking may repeat while the key is held.
        let held_seek = Event::Key {
            key: Key::ArrowRight,
            physical_key: None,
            pressed: true,
            repeat: true,
            modifiers: Modifiers::NONE,
        };
        assert_eq!(action(&held_seek), Some(Action::Seek(5)));
    }
}
