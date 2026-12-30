use anyhow::Result;
use gpui_util::collections::FxHashMap;
use windows::Win32::UI::{
    Input::KeyboardAndMouse::{
        GetKeyboardLayoutNameW, MAPVK_VK_TO_CHAR, MAPVK_VK_TO_VSC, MAPVK_VSC_TO_VK, MapVirtualKeyW,
        ToUnicode,
        VIRTUAL_KEY, VK_0, VK_1, VK_2, VK_3, VK_4, VK_5, VK_6, VK_7, VK_8, VK_9, VK_ABNT_C1,
        VK_CONTROL, VK_MENU, VK_OEM_1, VK_OEM_2, VK_OEM_3, VK_OEM_4, VK_OEM_5, VK_OEM_6, VK_OEM_7,
        VK_OEM_8, VK_OEM_102, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS, VK_SHIFT,
    },
    WindowsAndMessaging::KL_NAMELENGTH,
};

use gpui::{
    KeybindingKeystroke, Keystroke, Modifiers, PlatformKeyboardLayout, PlatformKeyboardMapper,
};

pub(crate) struct WindowsKeyboardLayout {
    id: String,
    name: String,
}

pub(crate) struct WindowsKeyboardMapper {
    key_to_vkey: FxHashMap<String, (u16, bool)>,
    vkey_to_key: FxHashMap<u16, String>,
    vkey_to_shifted: FxHashMap<u16, String>,
}

impl PlatformKeyboardLayout for WindowsKeyboardLayout {
    fn id(&self) -> &str {
        &self.id
    }

    fn name(&self) -> &str {
        &self.name
    }
}

impl PlatformKeyboardMapper for WindowsKeyboardMapper {
    fn map_key_equivalent(
        &self,
        mut keystroke: Keystroke,
        use_key_equivalents: bool,
    ) -> KeybindingKeystroke {
        let Some((vkey, shifted_key)) = self.get_vkey_from_key(&keystroke.key, use_key_equivalents)
        else {
            return KeybindingKeystroke::from_keystroke(keystroke);
        };
        if shifted_key && keystroke.modifiers.shift {
            log::warn!(
                "Keystroke '{}' has both shift and a shifted key, this is likely a bug",
                keystroke.key
            );
        }

        let shift = shifted_key || keystroke.modifiers.shift;
        keystroke.modifiers.shift = false;

        let Some(key) = self.vkey_to_key.get(&vkey).cloned() else {
            log::error!(
                "Failed to map key equivalent '{:?}' to a valid key",
                keystroke
            );
            return KeybindingKeystroke::from_keystroke(keystroke);
        };

        keystroke.key = if shift {
            let Some(shifted_key) = self.vkey_to_shifted.get(&vkey).cloned() else {
                log::error!(
                    "Failed to map keystroke {:?} with virtual key '{:?}' to a shifted key",
                    keystroke,
                    vkey
                );
                return KeybindingKeystroke::from_keystroke(keystroke);
            };
            shifted_key
        } else {
            key.clone()
        };

        let modifiers = Modifiers {
            shift,
            ..keystroke.modifiers
        };

        KeybindingKeystroke::new(keystroke, modifiers, key)
    }

    fn get_key_equivalents(&self) -> Option<&FxHashMap<char, char>> {
        None
    }
}

impl WindowsKeyboardLayout {
    pub(crate) fn new() -> Result<Self> {
        let mut buffer = [0u16; KL_NAMELENGTH as usize]; // KL_NAMELENGTH includes the null terminator
        unsafe { GetKeyboardLayoutNameW(&mut buffer)? };
        let id = String::from_utf16_lossy(&buffer[..buffer.len() - 1]); // Remove the null terminator
        let entry = windows_registry::LOCAL_MACHINE.open(format!(
            "System\\CurrentControlSet\\Control\\Keyboard Layouts\\{id}"
        ))?;
        let name = entry.get_string("Layout Text")?;
        Ok(Self { id, name })
    }

    pub(crate) fn unknown() -> Self {
        Self {
            id: "unknown".to_string(),
            name: "unknown".to_string(),
        }
    }
}

impl WindowsKeyboardMapper {
    pub(crate) fn new() -> Self {
        let mut key_to_vkey = FxHashMap::default();
        let mut vkey_to_key = FxHashMap::default();
        let mut vkey_to_shifted = FxHashMap::default();
        for vkey in CANDIDATE_VKEYS {
            if let Some(key) = get_key_from_vkey(*vkey) {
                key_to_vkey.insert(key.clone(), (vkey.0, false));
                vkey_to_key.insert(vkey.0, key);
            }
            let scan_code = unsafe { MapVirtualKeyW(vkey.0 as u32, MAPVK_VK_TO_VSC) };
            if scan_code == 0 {
                continue;
            }
            if let Some(shifted_key) = get_shifted_key(*vkey, scan_code) {
                key_to_vkey.insert(shifted_key.clone(), (vkey.0, true));
                vkey_to_shifted.insert(vkey.0, shifted_key);
            }
        }
        Self {
            key_to_vkey,
            vkey_to_key,
            vkey_to_shifted,
        }
    }

    fn get_vkey_from_key(&self, key: &str, use_key_equivalents: bool) -> Option<(u16, bool)> {
        if use_key_equivalents {
            // zookeepr patch: the key at the US key's place on the active layout, which may have
            // another virtual-key code (German has `VK_OEM_PLUS` where US has `VK_OEM_6`); a
            // letter there (French `M` at the US `;`) is not mapped.
            get_vkey_from_key_with_us_layout(key)
                .and_then(|(vkey, shifted)| Some((vkey_at_us_position(vkey)?, shifted)))
                .filter(|(vkey, _)| self.vkey_to_key.contains_key(vkey))
        } else {
            self.key_to_vkey.get(key).cloned()
        }
    }
}

pub(crate) fn get_keystroke_key(
    vkey: VIRTUAL_KEY,
    scan_code: u32,
    modifiers: &mut Modifiers,
) -> Option<String> {
    if modifiers.shift && need_to_convert_to_shifted_key(vkey) {
        get_shifted_key(vkey, scan_code).inspect(|_| {
            modifiers.shift = false;
        })
    } else {
        get_key_from_vkey(vkey)
    }
}

fn get_key_from_vkey(vkey: VIRTUAL_KEY) -> Option<String> {
    let key_data = unsafe { MapVirtualKeyW(vkey.0 as u32, MAPVK_VK_TO_CHAR) };
    if key_data == 0 {
        return None;
    }

    // The high word contains dead key flag, the low word contains the character
    let key = char::from_u32(key_data & 0xFFFF)?;

    Some(key.to_ascii_lowercase().to_string())
}

#[inline]
fn need_to_convert_to_shifted_key(vkey: VIRTUAL_KEY) -> bool {
    matches!(
        vkey,
        VK_OEM_3
            | VK_OEM_MINUS
            | VK_OEM_PLUS
            | VK_OEM_4
            | VK_OEM_5
            | VK_OEM_6
            | VK_OEM_1
            | VK_OEM_7
            | VK_OEM_COMMA
            | VK_OEM_PERIOD
            | VK_OEM_2
            | VK_OEM_102
            | VK_OEM_8
            | VK_ABNT_C1
            | VK_0
            | VK_1
            | VK_2
            | VK_3
            | VK_4
            | VK_5
            | VK_6
            | VK_7
            | VK_8
            | VK_9
    )
}

fn get_shifted_key(vkey: VIRTUAL_KEY, scan_code: u32) -> Option<String> {
    generate_key_char(vkey, scan_code, false, true, false)
}

pub(crate) fn generate_key_char(
    vkey: VIRTUAL_KEY,
    scan_code: u32,
    control: bool,
    shift: bool,
    alt: bool,
) -> Option<String> {
    let mut state = [0; 256];
    if control {
        state[VK_CONTROL.0 as usize] = 0x80;
    }
    if shift {
        state[VK_SHIFT.0 as usize] = 0x80;
    }
    if alt {
        state[VK_MENU.0 as usize] = 0x80;
    }

    let mut buffer = [0; 8];
    let len = unsafe { ToUnicode(vkey.0 as u32, scan_code, Some(&state), &mut buffer, 0x5) };

    match len {
        len if len > 0 => String::from_utf16(&buffer[..len as usize])
            .ok()
            .filter(|candidate| {
                !candidate.is_empty() && !candidate.chars().next().unwrap().is_control()
            }),
        len if len < 0 => String::from_utf16(&buffer[..(-len as usize)]).ok(),
        _ => None,
    }
}

fn get_vkey_from_key_with_us_layout(key: &str) -> Option<(u16, bool)> {
    match key {
        // ` => VK_OEM_3
        "`" => Some((VK_OEM_3.0, false)),
        "~" => Some((VK_OEM_3.0, true)),
        "1" => Some((VK_1.0, false)),
        "!" => Some((VK_1.0, true)),
        "2" => Some((VK_2.0, false)),
        "@" => Some((VK_2.0, true)),
        "3" => Some((VK_3.0, false)),
        "#" => Some((VK_3.0, true)),
        "4" => Some((VK_4.0, false)),
        "$" => Some((VK_4.0, true)),
        "5" => Some((VK_5.0, false)),
        "%" => Some((VK_5.0, true)),
        "6" => Some((VK_6.0, false)),
        "^" => Some((VK_6.0, true)),
        "7" => Some((VK_7.0, false)),
        "&" => Some((VK_7.0, true)),
        "8" => Some((VK_8.0, false)),
        "*" => Some((VK_8.0, true)),
        "9" => Some((VK_9.0, false)),
        "(" => Some((VK_9.0, true)),
        "0" => Some((VK_0.0, false)),
        ")" => Some((VK_0.0, true)),
        "-" => Some((VK_OEM_MINUS.0, false)),
        "_" => Some((VK_OEM_MINUS.0, true)),
        "=" => Some((VK_OEM_PLUS.0, false)),
        "+" => Some((VK_OEM_PLUS.0, true)),
        "[" => Some((VK_OEM_4.0, false)),
        "{" => Some((VK_OEM_4.0, true)),
        "]" => Some((VK_OEM_6.0, false)),
        "}" => Some((VK_OEM_6.0, true)),
        "\\" => Some((VK_OEM_5.0, false)),
        "|" => Some((VK_OEM_5.0, true)),
        ";" => Some((VK_OEM_1.0, false)),
        ":" => Some((VK_OEM_1.0, true)),
        "'" => Some((VK_OEM_7.0, false)),
        "\"" => Some((VK_OEM_7.0, true)),
        "," => Some((VK_OEM_COMMA.0, false)),
        "<" => Some((VK_OEM_COMMA.0, true)),
        "." => Some((VK_OEM_PERIOD.0, false)),
        ">" => Some((VK_OEM_PERIOD.0, true)),
        "/" => Some((VK_OEM_2.0, false)),
        "?" => Some((VK_OEM_2.0, true)),
        _ => None,
    }
}

/// zookeepr patch: the US keyboard's scan code of each virtual key `get_vkey_from_key_with_us_layout`
/// returns.
const US_SCAN_CODES: [(VIRTUAL_KEY, u32); 21] = [
    (VK_OEM_3, 0x29),
    (VK_1, 0x02),
    (VK_2, 0x03),
    (VK_3, 0x04),
    (VK_4, 0x05),
    (VK_5, 0x06),
    (VK_6, 0x07),
    (VK_7, 0x08),
    (VK_8, 0x09),
    (VK_9, 0x0A),
    (VK_0, 0x0B),
    (VK_OEM_MINUS, 0x0C),
    (VK_OEM_PLUS, 0x0D),
    (VK_OEM_4, 0x1A),
    (VK_OEM_6, 0x1B),
    (VK_OEM_5, 0x2B),
    (VK_OEM_1, 0x27),
    (VK_OEM_7, 0x28),
    (VK_OEM_COMMA, 0x33),
    (VK_OEM_PERIOD, 0x34),
    (VK_OEM_2, 0x35),
];

/// zookeepr patch: the active layout's virtual key at the place `us_vkey` has on a US keyboard.
fn vkey_at_us_position(us_vkey: u16) -> Option<u16> {
    let (_, scan_code) = US_SCAN_CODES.iter().find(|(vkey, _)| vkey.0 == us_vkey)?;
    let vkey = unsafe { MapVirtualKeyW(*scan_code, MAPVK_VSC_TO_VK) };
    u16::try_from(vkey).ok().filter(|vkey| *vkey != 0)
}

const CANDIDATE_VKEYS: &[VIRTUAL_KEY] = &[
    VK_OEM_3,
    VK_OEM_MINUS,
    VK_OEM_PLUS,
    VK_OEM_4,
    VK_OEM_5,
    VK_OEM_6,
    VK_OEM_1,
    VK_OEM_7,
    VK_OEM_COMMA,
    VK_OEM_PERIOD,
    VK_OEM_2,
    VK_OEM_102,
    VK_OEM_8,
    VK_ABNT_C1,
    VK_0,
    VK_1,
    VK_2,
    VK_3,
    VK_4,
    VK_5,
    VK_6,
    VK_7,
    VK_8,
    VK_9,
];

#[cfg(test)]
mod tests {
    use crate::WindowsKeyboardMapper;
    use gpui::{Keystroke, Modifiers, PlatformKeyboardMapper};

    #[test]
    fn test_keyboard_mapper() {
        let mapper = WindowsKeyboardMapper::new();

        // Normal case
        let keystroke = Keystroke {
            modifiers: Modifiers::control(),
            key: "a".to_string(),
            key_char: None,
        };
        let mapped = mapper.map_key_equivalent(keystroke.clone(), true);
        assert_eq!(*mapped.inner(), keystroke);
        assert_eq!(mapped.key(), "a");
        assert_eq!(*mapped.modifiers(), Modifiers::control());

        // Shifted case, ctrl-$
        let keystroke = Keystroke {
            modifiers: Modifiers::control(),
            key: "$".to_string(),
            key_char: None,
        };
        let mapped = mapper.map_key_equivalent(keystroke.clone(), true);
        assert_eq!(*mapped.inner(), keystroke);
        assert_eq!(mapped.key(), "4");
        assert_eq!(*mapped.modifiers(), Modifiers::control_shift());

        // Shifted case, but shift is true
        let keystroke = Keystroke {
            modifiers: Modifiers::control_shift(),
            key: "$".to_string(),
            key_char: None,
        };
        let mapped = mapper.map_key_equivalent(keystroke, true);
        assert_eq!(mapped.inner().modifiers, Modifiers::control());
        assert_eq!(mapped.key(), "4");
        assert_eq!(*mapped.modifiers(), Modifiers::control_shift());

        // Windows style
        let keystroke = Keystroke {
            modifiers: Modifiers::control_shift(),
            key: "4".to_string(),
            key_char: None,
        };
        let mapped = mapper.map_key_equivalent(keystroke, true);
        assert_eq!(mapped.inner().modifiers, Modifiers::control());
        assert_eq!(mapped.inner().key, "$");
        assert_eq!(mapped.key(), "4");
        assert_eq!(*mapped.modifiers(), Modifiers::control_shift());
    }

    /// zookeepr patch: `klid` active on this thread while the guard lives.
    struct ActiveLayout(windows::Win32::UI::Input::KeyboardAndMouse::HKL);

    impl ActiveLayout {
        fn load(klid: &str) -> ActiveLayout {
            use windows::Win32::UI::Input::KeyboardAndMouse::{
                GetKeyboardLayout, KLF_ACTIVATE, LoadKeyboardLayoutW,
            };
            let previous = unsafe { GetKeyboardLayout(0) };
            let klid: Vec<u16> = klid.encode_utf16().chain([0]).collect();
            unsafe { LoadKeyboardLayoutW(windows::core::PCWSTR(klid.as_ptr()), KLF_ACTIVATE) }
                .expect("load the layout");
            ActiveLayout(previous)
        }
    }

    impl Drop for ActiveLayout {
        fn drop(&mut self) {
            use windows::Win32::UI::Input::KeyboardAndMouse::{
                ActivateKeyboardLayout, ACTIVATE_KEYBOARD_LAYOUT_FLAGS,
            };
            let _ = unsafe { ActivateKeyboardLayout(self.0, ACTIVATE_KEYBOARD_LAYOUT_FLAGS(0)) };
        }
    }

    /// zookeepr patch: the keystroke `binding` (US layout) arrives as on the active layout.
    fn arrives(mapper: &WindowsKeyboardMapper, binding: &'static str) -> (String, Modifiers) {
        let mapped = mapper.map_key_equivalent(Keystroke::parse(binding).expect("binding"), true);
        (mapped.inner().key.clone(), mapped.inner().modifiers)
    }

    /// zookeepr patch: a US keystroke maps to the key at its place (German, French).
    #[test]
    fn key_equivalents_follow_the_key_position() {
        let ctrl = Modifiers::control();
        for (klid, binding, key, modifiers) in [
            ("00000409", "ctrl-shift-1", "!", ctrl),
            ("00000409", "ctrl-shift-]", "}", ctrl),
            ("00000407", "ctrl-shift-1", "!", ctrl),
            ("00000407", "ctrl-shift-2", "\"", ctrl),
            ("00000407", "ctrl-shift-3", "§", ctrl),
            ("00000407", "ctrl-shift-5", "%", ctrl),
            ("00000407", "ctrl-shift-0", "=", ctrl),
            ("00000407", "ctrl-shift-]", "*", ctrl),
            ("00000407", "ctrl-shift-[", "Ü", ctrl),
            ("00000407", "ctrl-0", "0", ctrl),
            ("00000407", "ctrl-shift-z", "z", Modifiers::control_shift()),
            ("0000040C", "ctrl-shift-1", "1", ctrl),
            ("0000040C", "ctrl-shift-0", "0", ctrl),
            ("0000040C", "ctrl-shift-;", ";", Modifiers::control_shift()),
        ] {
            let _layout = ActiveLayout::load(klid);
            let mapper = WindowsKeyboardMapper::new();
            assert_eq!(
                arrives(&mapper, binding),
                (key.to_string(), modifiers),
                "{klid} {binding}"
            );
        }
    }

    /// zookeepr patch: a program that types for the user, as the clipboard history does, may leave
    /// the scan code out.
    #[test]
    fn a_key_without_a_scan_code_is_its_letter() {
        use super::get_keystroke_key;
        use windows::Win32::UI::Input::KeyboardAndMouse::VK_V;
        let mut modifiers = Modifiers::control();
        let key = get_keystroke_key(VK_V, 0, &mut modifiers);
        assert_eq!((key.as_deref(), modifiers), (Some("v"), Modifiers::control()));
    }

    /// zookeepr patch: the keystrokes German keys deliver: Shift on a digit is dropped for the
    /// symbol, and the numpad's `+` and `-` are the characters.
    #[test]
    fn german_keys_arrive_as_their_characters() {
        use super::get_keystroke_key;
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            MAPVK_VK_TO_VSC, MapVirtualKeyW, VIRTUAL_KEY, VK_0, VK_3, VK_ADD, VK_OEM_MINUS,
            VK_OEM_PLUS, VK_SUBTRACT,
        };
        let _layout = ActiveLayout::load("00000407");
        let key = |vkey: VIRTUAL_KEY, mut modifiers: Modifiers| {
            let scan_code = unsafe { MapVirtualKeyW(vkey.0 as u32, MAPVK_VK_TO_VSC) };
            (get_keystroke_key(vkey, scan_code, &mut modifiers), modifiers)
        };
        let ctrl = Modifiers::control();
        let some = |s: &str| Some(s.to_string());
        assert_eq!(key(VK_3, Modifiers::control_shift()), (some("§"), ctrl));
        assert_eq!(key(VK_0, Modifiers::control_shift()), (some("="), ctrl));
        assert_eq!(key(VK_0, ctrl), (some("0"), ctrl));
        assert_eq!(key(VK_OEM_PLUS, ctrl), (some("+"), ctrl));
        assert_eq!(key(VK_OEM_MINUS, ctrl), (some("-"), ctrl));
        assert_eq!(key(VK_ADD, ctrl), (some("+"), ctrl));
        assert_eq!(key(VK_SUBTRACT, ctrl), (some("-"), ctrl));
    }
}
