//! android-activity input events -> GPUI platform input.

use crate::window::WindowState;
use android_activity::input::{InputEvent, KeyAction, Keycode, MotionAction};
use gpui::{
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, PlatformInput, TouchEvent, TouchId, TouchPhase,
    point, px,
};

pub(crate) fn handle(window: &WindowState, ev: &InputEvent) -> bool {
    match ev {
        InputEvent::MotionEvent(m) => {
            let scale = window.scale();
            let phase = match m.action() {
                MotionAction::Down | MotionAction::PointerDown => TouchPhase::Started,
                MotionAction::Up | MotionAction::PointerUp => TouchPhase::Ended,
                MotionAction::Move => TouchPhase::Moved,
                MotionAction::Cancel => TouchPhase::Cancelled,
                _ => return false,
            };
            let single = matches!(phase, TouchPhase::Started | TouchPhase::Ended);
            let changed = m.pointer_index();
            for (i, p) in m.pointers().enumerate() {
                if single && i != changed {
                    continue;
                }
                let position = point(px(p.x() / scale), px(p.y() / scale));
                window.touch_pos.set(position);
                window.dispatch_input(PlatformInput::Touch(TouchEvent {
                    id: TouchId(p.pointer_id() as u64),
                    phase,
                    position,
                    predicted_position: None,
                    force: Some(p.pressure().clamp(0.0, 1.0)),
                }));
            }
            true
        }
        InputEvent::KeyEvent(k) => {
            let code = k.key_code();
            if code == Keycode::Back {
                return (k.action() == KeyAction::Up
                    && (crate::bridge::invoke_back_handler() || window.handle_back()))
                    || crate::bridge::is_back_enabled()
                    || window.back_enabled();
            }
            let Some((key, ch)) = key_for(code) else { return false };
            let modifiers = Modifiers {
                shift: k.meta_state().shift_on(),
                alt: k.meta_state().alt_on(),
                control: k.meta_state().ctrl_on(),
                ..Default::default()
            };
            let keystroke = Keystroke { modifiers, key: key.into(), key_char: ch.map(Into::into) };
            let input = match k.action() {
                KeyAction::Down => PlatformInput::KeyDown(KeyDownEvent {
                    keystroke,
                    is_held: k.repeat_count() > 0,
                    prefer_character_input: false,
                }),
                KeyAction::Up => PlatformInput::KeyUp(KeyUpEvent { keystroke }),
                _ => return false,
            };
            !window.dispatch_input(input).propagate
        }
        InputEvent::TextEvent(state) => {
            window.ime_text_changed(state);
            true
        }
        _ => false,
    }
}

fn key_for(code: Keycode) -> Option<(&'static str, Option<&'static str>)> {
    use Keycode::*;
    const L: [&str; 26] = [
        "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r",
        "s", "t", "u", "v", "w", "x", "y", "z",
    ];
    const D: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
    let n = u32::from(code);
    // Android keycodes: A=29..Z=54, 0=7..9=16 (ndk repr is the raw value).
    if (29..=54).contains(&n) {
        let s = L[(n - 29) as usize];
        return Some((s, Some(s)));
    }
    if (7..=16).contains(&n) {
        let s = D[(n - 7) as usize];
        return Some((s, Some(s)));
    }
    Some(match code {
        Enter | NumpadEnter => ("enter", None),
        Del => ("backspace", None),
        ForwardDel => ("delete", None),
        Tab => ("tab", None),
        Space => ("space", Some(" ")),
        Period => (".", Some(".")),
        Comma => (",", Some(",")),
        Slash => ("/", Some("/")),
        Minus => ("-", Some("-")),
        Equals => ("=", Some("=")),
        Semicolon => (";", Some(";")),
        Apostrophe => ("'", Some("'")),
        LeftBracket => ("[", Some("[")),
        RightBracket => ("]", Some("]")),
        Backslash => ("\\", Some("\\")),
        Grave => ("`", Some("`")),
        Escape => ("escape", None),
        DpadUp => ("up", None),
        DpadDown => ("down", None),
        DpadLeft => ("left", None),
        DpadRight => ("right", None),
        MoveHome => ("home", None),
        MoveEnd => ("end", None),
        PageUp => ("pageup", None),
        PageDown => ("pagedown", None),
        _ => return None,
    })
}
