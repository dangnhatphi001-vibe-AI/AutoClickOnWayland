pub mod evdev_monitor;
pub mod uinput_mouse;

use evdev::KeyCode;

pub fn is_modifier_key(code: u16) -> bool {
    matches!(
        KeyCode::new(code),
        KeyCode::KEY_LEFTCTRL
            | KeyCode::KEY_RIGHTCTRL
            | KeyCode::KEY_LEFTALT
            | KeyCode::KEY_RIGHTALT
            | KeyCode::KEY_LEFTSHIFT
            | KeyCode::KEY_RIGHTSHIFT
            | KeyCode::KEY_LEFTMETA
            | KeyCode::KEY_RIGHTMETA
    )
}

pub fn keycode_to_label(code: u16) -> String {
    let key = KeyCode::new(code);
    match key {
        KeyCode::KEY_ESC => "Esc".into(),
        KeyCode::KEY_TAB => "Tab".into(),
        KeyCode::KEY_CAPSLOCK => "CapsLock".into(),
        KeyCode::KEY_SPACE => "Space".into(),
        KeyCode::KEY_ENTER => "Enter".into(),
        KeyCode::KEY_BACKSPACE => "Backspace".into(),
        KeyCode::KEY_INSERT => "Insert".into(),
        KeyCode::KEY_DELETE => "Delete".into(),
        KeyCode::KEY_HOME => "Home".into(),
        KeyCode::KEY_END => "End".into(),
        KeyCode::KEY_PAGEUP => "PageUp".into(),
        KeyCode::KEY_PAGEDOWN => "PageDown".into(),
        KeyCode::KEY_UP => "Up".into(),
        KeyCode::KEY_DOWN => "Down".into(),
        KeyCode::KEY_LEFT => "Left".into(),
        KeyCode::KEY_RIGHT => "Right".into(),
        KeyCode::KEY_PAUSE => "Pause".into(),
        KeyCode::KEY_SCROLLLOCK => "ScrollLock".into(),
        KeyCode::KEY_SYSRQ => "PrintScreen".into(),
        KeyCode::KEY_MINUS => "-".into(),
        KeyCode::KEY_EQUAL => "=".into(),
        KeyCode::KEY_LEFTBRACE => "[".into(),
        KeyCode::KEY_RIGHTBRACE => "]".into(),
        KeyCode::KEY_BACKSLASH => "\\".into(),
        KeyCode::KEY_SEMICOLON => ";".into(),
        KeyCode::KEY_APOSTROPHE => "'".into(),
        KeyCode::KEY_GRAVE => "`".into(),
        KeyCode::KEY_COMMA => ",".into(),
        KeyCode::KEY_DOT => ".".into(),
        KeyCode::KEY_SLASH => "/".into(),

        KeyCode::KEY_F1 => "F1".into(),
        KeyCode::KEY_F2 => "F2".into(),
        KeyCode::KEY_F3 => "F3".into(),
        KeyCode::KEY_F4 => "F4".into(),
        KeyCode::KEY_F5 => "F5".into(),
        KeyCode::KEY_F6 => "F6".into(),
        KeyCode::KEY_F7 => "F7".into(),
        KeyCode::KEY_F8 => "F8".into(),
        KeyCode::KEY_F9 => "F9".into(),
        KeyCode::KEY_F10 => "F10".into(),
        KeyCode::KEY_F11 => "F11".into(),
        KeyCode::KEY_F12 => "F12".into(),
        KeyCode::KEY_F13 => "F13".into(),
        KeyCode::KEY_F14 => "F14".into(),
        KeyCode::KEY_F15 => "F15".into(),
        KeyCode::KEY_F16 => "F16".into(),
        KeyCode::KEY_F17 => "F17".into(),
        KeyCode::KEY_F18 => "F18".into(),
        KeyCode::KEY_F19 => "F19".into(),
        KeyCode::KEY_F20 => "F20".into(),
        KeyCode::KEY_F21 => "F21".into(),
        KeyCode::KEY_F22 => "F22".into(),
        KeyCode::KEY_F23 => "F23".into(),
        KeyCode::KEY_F24 => "F24".into(),

        KeyCode::KEY_0 => "0".into(),
        KeyCode::KEY_1 => "1".into(),
        KeyCode::KEY_2 => "2".into(),
        KeyCode::KEY_3 => "3".into(),
        KeyCode::KEY_4 => "4".into(),
        KeyCode::KEY_5 => "5".into(),
        KeyCode::KEY_6 => "6".into(),
        KeyCode::KEY_7 => "7".into(),
        KeyCode::KEY_8 => "8".into(),
        KeyCode::KEY_9 => "9".into(),

        KeyCode::KEY_A => "A".into(),
        KeyCode::KEY_B => "B".into(),
        KeyCode::KEY_C => "C".into(),
        KeyCode::KEY_D => "D".into(),
        KeyCode::KEY_E => "E".into(),
        KeyCode::KEY_F => "F".into(),
        KeyCode::KEY_G => "G".into(),
        KeyCode::KEY_H => "H".into(),
        KeyCode::KEY_I => "I".into(),
        KeyCode::KEY_J => "J".into(),
        KeyCode::KEY_K => "K".into(),
        KeyCode::KEY_L => "L".into(),
        KeyCode::KEY_M => "M".into(),
        KeyCode::KEY_N => "N".into(),
        KeyCode::KEY_O => "O".into(),
        KeyCode::KEY_P => "P".into(),
        KeyCode::KEY_Q => "Q".into(),
        KeyCode::KEY_R => "R".into(),
        KeyCode::KEY_S => "S".into(),
        KeyCode::KEY_T => "T".into(),
        KeyCode::KEY_U => "U".into(),
        KeyCode::KEY_V => "V".into(),
        KeyCode::KEY_W => "W".into(),
        KeyCode::KEY_X => "X".into(),
        KeyCode::KEY_Y => "Y".into(),
        KeyCode::KEY_Z => "Z".into(),

        KeyCode::KEY_KP0 => "Num0".into(),
        KeyCode::KEY_KP1 => "Num1".into(),
        KeyCode::KEY_KP2 => "Num2".into(),
        KeyCode::KEY_KP3 => "Num3".into(),
        KeyCode::KEY_KP4 => "Num4".into(),
        KeyCode::KEY_KP5 => "Num5".into(),
        KeyCode::KEY_KP6 => "Num6".into(),
        KeyCode::KEY_KP7 => "Num7".into(),
        KeyCode::KEY_KP8 => "Num8".into(),
        KeyCode::KEY_KP9 => "Num9".into(),
        KeyCode::KEY_KPDOT => "Num.".into(),
        KeyCode::KEY_KPENTER => "NumEnter".into(),
        KeyCode::KEY_KPPLUS => "Num+".into(),
        KeyCode::KEY_KPMINUS => "Num-".into(),
        KeyCode::KEY_KPASTERISK => "Num*".into(),
        KeyCode::KEY_KPSLASH => "Num/".into(),

        KeyCode::BTN_MIDDLE => "Mouse Middle".into(),
        KeyCode::BTN_SIDE => "Mouse Side".into(),
        KeyCode::BTN_EXTRA => "Mouse Extra".into(),
        KeyCode::BTN_FORWARD => "Mouse Forward".into(),
        KeyCode::BTN_BACK => "Mouse Back".into(),
        _ => {
            let raw = format!("{key:?}");
            if let Some(stripped) = raw.strip_prefix("KEY_") {
                stripped.to_string()
            } else {
                raw
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keycode_labels_are_readable() {
        assert_eq!(keycode_to_label(KeyCode::KEY_F6.code()), "F6");
        assert_eq!(keycode_to_label(KeyCode::KEY_F8.code()), "F8");
        assert_eq!(keycode_to_label(KeyCode::KEY_A.code()), "A");
        assert_eq!(keycode_to_label(KeyCode::BTN_SIDE.code()), "Mouse Side");
        assert!(is_modifier_key(KeyCode::KEY_LEFTCTRL.code()));
        assert!(!is_modifier_key(KeyCode::KEY_F6.code()));
    }
}
