use gpui::{PlatformKeyboardLayout, SharedString};

#[derive(Clone)]
pub(crate) struct LinuxKeyboardLayout {
    name: SharedString,
}

impl PlatformKeyboardLayout for LinuxKeyboardLayout {
    fn id(&self) -> &str {
        &self.name
    }

    fn name(&self) -> &str {
        &self.name
    }
}

impl LinuxKeyboardLayout {
    pub(crate) fn new(name: SharedString) -> Self {
        Self { name }
    }
}

// zookeepr patch: a keyboard mapper for the active xkb layout. With `use_key_equivalents`, a
// keystroke written for the US layout's digit and punctuation keys becomes the keystroke the key
// at the same place delivers on the active layout, computed by the same conversion key events use
// (German `ctrl-shift-1` is `ctrl-!`, `ctrl-shift-3` is `ctrl-shift-section`, `ctrl-shift-]` is
// `ctrl-*`).
#[cfg(any(feature = "wayland", feature = "x11"))]
pub(crate) use mapper::LinuxKeyboardMapper;

#[cfg(any(feature = "wayland", feature = "x11"))]
mod mapper {
    use gpui::{KeybindingKeystroke, Keystroke, Modifiers, PlatformKeyboardMapper};
    use gpui_util::collections::FxHashMap;
    use xkbcommon::xkb;

    /// The US layout's digit and punctuation keys: xkb keycode, unshifted and shifted character.
    const US_KEYS: [(u32, char, char); 21] = [
        (49, '`', '~'),
        (10, '1', '!'),
        (11, '2', '@'),
        (12, '3', '#'),
        (13, '4', '$'),
        (14, '5', '%'),
        (15, '6', '^'),
        (16, '7', '&'),
        (17, '8', '*'),
        (18, '9', '('),
        (19, '0', ')'),
        (20, '-', '_'),
        (21, '=', '+'),
        (34, '[', '{'),
        (35, ']', '}'),
        (51, '\\', '|'),
        (47, ';', ':'),
        (48, '\'', '"'),
        (59, ',', '<'),
        (60, '.', '>'),
        (61, '/', '?'),
    ];

    pub(crate) struct LinuxKeyboardMapper {
        keymap: xkb::Keymap,
        layout: xkb::LayoutIndex,
    }

    impl LinuxKeyboardMapper {
        /// The mapper for `state`'s keymap and effective layout.
        pub(crate) fn new(state: &xkb::State) -> Self {
            Self {
                keymap: state.get_keymap(),
                layout: state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE),
            }
        }

        fn mod_mask(&self, modifiers: Modifiers) -> xkb::ModMask {
            [
                (modifiers.shift, xkb::MOD_NAME_SHIFT),
                (modifiers.control, xkb::MOD_NAME_CTRL),
                (modifiers.alt, xkb::MOD_NAME_ALT),
            ]
            .into_iter()
            .filter(|(on, _)| *on)
            .map(|(_, name)| self.keymap.mod_get_index(name))
            .filter(|index| *index < xkb::ModMask::BITS)
            .fold(0, |mask, index| mask | 1 << index)
        }
    }

    impl PlatformKeyboardMapper for LinuxKeyboardMapper {
        fn map_key_equivalent(
            &self,
            keystroke: Keystroke,
            use_key_equivalents: bool,
        ) -> KeybindingKeystroke {
            let mut chars = keystroke.key.chars();
            let position = match (chars.next(), chars.next()) {
                (Some(c), None) if use_key_equivalents => {
                    US_KEYS.iter().find_map(|&(code, base, shifted)| {
                        (c == base || c == shifted).then_some((code, c == shifted))
                    })
                }
                _ => None,
            };
            let Some((code, shifted)) = position else {
                return KeybindingKeystroke::from_keystroke(keystroke);
            };
            let modifiers = Modifiers {
                shift: keystroke.modifiers.shift || shifted,
                ..keystroke.modifiers
            };
            let mut state = xkb::State::new(&self.keymap);
            state.update_mask(self.mod_mask(modifiers), 0, 0, 0, 0, self.layout);
            KeybindingKeystroke::from_keystroke(super::super::keystroke_from_xkb(
                &state,
                modifiers,
                code.into(),
            ))
        }

        fn get_key_equivalents(&self) -> Option<&FxHashMap<char, char>> {
            None
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn mapper(layout: &str, variant: &str) -> LinuxKeyboardMapper {
            let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
            let keymap = xkb::Keymap::new_from_names(
                &context,
                "",
                "pc105",
                layout,
                variant,
                None,
                xkb::COMPILE_NO_FLAGS,
            )
            .expect("test keymap should compile");
            LinuxKeyboardMapper::new(&xkb::State::new(&keymap))
        }

        /// The keystroke `binding` (US layout) arrives as on `mapper`'s layout.
        fn arrives(mapper: &LinuxKeyboardMapper, binding: &'static str) -> String {
            let keystroke = Keystroke::parse(binding).expect("binding");
            mapper
                .map_key_equivalent(keystroke, true)
                .inner()
                .unparse(gpui::OperatingSystem::Linux)
        }

        #[test]
        fn key_equivalents_follow_the_key_position() {
            let us = mapper("us", "");
            let de = mapper("de", "");
            let fr = mapper("fr", "");
            for (binding, us_key, de_key, fr_key) in [
                ("ctrl-shift-1", "ctrl-!", "ctrl-!", "ctrl-1"),
                ("ctrl-shift-2", "ctrl-@", "ctrl-\"", "ctrl-2"),
                ("ctrl-shift-3", "ctrl-#", "ctrl-shift-section", "ctrl-3"),
                ("ctrl-shift-4", "ctrl-$", "ctrl-$", "ctrl-4"),
                ("ctrl-shift-5", "ctrl-%", "ctrl-%", "ctrl-5"),
                ("ctrl-shift-0", "ctrl-)", "ctrl-=", "ctrl-0"),
                ("ctrl-shift-[", "ctrl-{", "ctrl-{", "ctrl-{"),
                ("ctrl-shift-]", "ctrl-}", "ctrl-*", "ctrl-}"),
                ("ctrl-0", "ctrl-0", "ctrl-0", "ctrl-agrave"),
                ("ctrl-=", "ctrl-=", "ctrl-dead_acute", "ctrl-="),
            ] {
                assert_eq!(arrives(&us, binding), us_key, "us {binding}");
                assert_eq!(arrives(&de, binding), de_key, "de {binding}");
                assert_eq!(arrives(&fr, binding), fr_key, "fr {binding}");
            }
        }

        #[test]
        fn other_keystrokes_and_plain_mapping_are_unchanged() {
            let de = mapper("de", "");
            for binding in ["ctrl-shift-z", "ctrl-tab", "ctrl-shift-up", "ctrl-shift-f5"] {
                assert_eq!(arrives(&de, binding), binding);
            }
            let keystroke = Keystroke::parse("ctrl-shift-1").expect("binding");
            let plain = de.map_key_equivalent(keystroke.clone(), false);
            assert_eq!(*plain.inner(), keystroke);
        }
    }
}
