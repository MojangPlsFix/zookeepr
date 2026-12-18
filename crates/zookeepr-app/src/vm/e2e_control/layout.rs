//! The keyboard layout an E2E run stands in for (`ZOOKEEPR_TEST_KEYBOARD_LAYOUT`, testing/E2E.md §2.6, E2E-34).

/// The variable naming the keyboard layout of an E2E run (testing/E2E.md §2.6, E2E-34): `de` makes the app match
/// its chords as the German layout delivers them and answers `press` requests; unset or `us` leaves the platform's
/// keyboard, which a headless window does not have (its keyboard mapper is the US one).
pub const KEYBOARD_LAYOUT: &str = "ZOOKEEPR_TEST_KEYBOARD_LAYOUT";

/// A keyboard layout the E2E app can stand in for. GPUI offers no way to type on a layout in a headless window,
/// so the keystrokes a layout delivers are the platform mappers' pinned ones (`vendor/gpui_platform_*`
/// `PATCHES.md`, M1.U11), by the same rule for the keys they do not pin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// German QWERTZ.
    De,
}

/// What one key press delivers to the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// A keystroke in GPUI syntax, down and up (`ctrl-!`, `@`, `e->€`).
    Key(String),
    /// Windows AltGr: Ctrl+Alt down with `prefer_character_input`, left to the platform, which then commits `text`
    /// as a key press that types it.
    AltGr { down: String, text: String },
}

/// [`KEYBOARD_LAYOUT`]'s value: none when unset, empty or `us`.
pub fn keyboard_layout(value: Option<&str>) -> Result<Option<Layout>, String> {
    match value.map(str::trim).unwrap_or_default() {
        "" | "us" => Ok(None),
        "de" => Ok(Some(Layout::De)),
        other => Err(format!("{KEYBOARD_LAYOUT}={other}: the E2E app supports us|de")),
    }
}

impl Layout {
    /// How `written`, a US `Ctrl+Shift+<digit or punctuation key>` (`ctrl-shift-7`), arrives: the key's character
    /// with Shift dropped (GPUI reports the character a key types and drops Shift from a symbol). Pinned by the
    /// mappers: `1 2 3 4 5 ] 0`; Linux names `§` `section` and keeps Shift. By the same rule: `6 7 8 9`. `None`
    /// leaves the chord as written (keys with no pin).
    pub fn arrival(self, written: &str, windows: bool) -> Option<&'static str> {
        let Layout::De = self;
        Some(match written {
            "ctrl-shift-1" => "ctrl-!",
            "ctrl-shift-2" => "ctrl-\"",
            "ctrl-shift-3" if windows => "ctrl-§",
            "ctrl-shift-3" => "ctrl-shift-section->§",
            "ctrl-shift-4" => "ctrl-$",
            "ctrl-shift-5" => "ctrl-%",
            "ctrl-shift-6" => "ctrl-&",
            "ctrl-shift-7" => "ctrl-/",
            "ctrl-shift-8" => "ctrl-(",
            "ctrl-shift-9" => "ctrl-)",
            "ctrl-shift-0" => "ctrl-=",
            "ctrl-shift-]" => "ctrl-*",
            // The `Ü` key. Windows reports the character; Linux's mapper has no ASCII for `ü`, so GPUI falls back
            // to the key's US guess (`{`, Shift dropped) and keeps `Ü` as the typed text.
            "ctrl-shift-[" if windows => "ctrl-Ü",
            "ctrl-shift-[" => "ctrl-{->Ü",
            _ => return None,
        })
    }

    /// The key presses `keys` (space-separated) make on this layout, as what the platform delivers (`windows`:
    /// the Windows form, else Linux's).
    ///
    /// Each names a key by the US key at its place, with the modifiers `ctrl`, `alt`, `shift` or `altgr` before it:
    /// - `altgr-<key>`: the AltGr character of the key (`q` types `@`, `e` `€`, `7` `{`, `8` `[`, `9` `]`,
    ///   `0` `}`, `-` `\`, `]` `~`). Windows reports Ctrl+Alt and leaves the character to the platform; Linux
    ///   reports the character.
    /// - `ctrl-shift-<digit or punctuation>`: [`Layout::arrival`].
    /// - `ctrl-<key>`: the character the key types (`]` is the German `+`, `/` its `-`; `y` and `z` swap).
    pub fn press(self, keys: &str, windows: bool) -> Result<Vec<Delivery>, String> {
        keys.split_whitespace()
            .map(|chord| self.press_one(chord, windows))
            .collect()
    }

    fn press_one(self, chord: &str, windows: bool) -> Result<Delivery, String> {
        let (mut ctrl, mut alt, mut shift, mut altgr) = (false, false, false, false);
        let mut key = chord;
        loop {
            let (flag, rest) = match key {
                _ if key.starts_with("ctrl-") => (&mut ctrl, &key[5..]),
                _ if key.starts_with("alt-") => (&mut alt, &key[4..]),
                _ if key.starts_with("shift-") => (&mut shift, &key[6..]),
                _ if key.starts_with("altgr-") => (&mut altgr, &key[6..]),
                _ => break,
            };
            if rest.is_empty() {
                break;
            }
            *flag = true;
            key = rest;
        }
        let mut chars = key.chars();
        let (Some(us), None) = (chars.next(), chars.next()) else {
            return Err(format!("press {chord:?}: {key:?} is not one US key"));
        };
        let typed = unshifted(us);
        if altgr {
            if ctrl || alt || shift {
                return Err(format!("press {chord:?}: altgr takes no other modifier"));
            }
            let text = match us {
                'q' => '@',
                'e' => '€',
                '7' => '{',
                '8' => '[',
                '9' => ']',
                '0' => '}',
                '-' => '\\',
                ']' => '~',
                _ => return Err(format!("press {chord:?}: no AltGr character is modelled on {us:?}")),
            };
            let stroke = if text.is_ascii_punctuation() {
                text.to_string()
            } else {
                format!("{typed}->{text}")
            };
            return Ok(if windows {
                Delivery::AltGr {
                    down: format!("ctrl-alt-{typed}->{text}"),
                    text: stroke,
                }
            } else {
                Delivery::Key(stroke)
            });
        }
        if shift && !us.is_alphabetic() {
            if alt || !ctrl {
                return Err(format!(
                    "press {chord:?}: only ctrl-shift-<key> is modelled on a symbol key"
                ));
            }
            let written = format!("ctrl-shift-{us}");
            return Ok(Delivery::Key(
                self.arrival(&written, windows).map_or(written, str::to_owned),
            ));
        }
        if !shift && !us.is_alphanumeric() && !matches!(us, ']' | '/') {
            return Err(format!("press {chord:?}: {us:?} is not modelled"));
        }
        let mut mods = String::new();
        for (on, name) in [(ctrl, "ctrl-"), (alt, "alt-"), (shift, "shift-")] {
            if on {
                mods.push_str(name);
            }
        }
        Ok(Delivery::Key(format!("{mods}{typed}")))
    }
}

/// What the key at the US key `us`'s place types unshifted on the German layout.
fn unshifted(us: char) -> char {
    match us {
        'y' => 'z',
        'z' => 'y',
        ']' => '+',
        '/' => '-',
        '-' => 'ß',
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_layout_hook_values() {
        assert_eq!(keyboard_layout(None), Ok(None));
        assert_eq!(keyboard_layout(Some(" ")), Ok(None));
        assert_eq!(keyboard_layout(Some("us")), Ok(None));
        assert_eq!(keyboard_layout(Some("de")), Ok(Some(Layout::De)));
        assert!(keyboard_layout(Some("fr")).is_err_and(|e| e.contains("us|de")));
    }

    fn key(s: &str) -> Delivery {
        Delivery::Key(s.into())
    }

    #[test]
    fn german_symbol_chords_arrive_as_the_vendored_mappers_pin_them() {
        // The `vendor/gpui_platform_*` tests: `Ctrl+Shift+1…5`, `0` and `]`, Linux names `§` `section`.
        for (press, windows, linux) in [
            ("ctrl-shift-1", "ctrl-!", "ctrl-!"),
            ("ctrl-shift-2", "ctrl-\"", "ctrl-\""),
            ("ctrl-shift-3", "ctrl-§", "ctrl-shift-section->§"),
            ("ctrl-shift-4", "ctrl-$", "ctrl-$"),
            ("ctrl-shift-5", "ctrl-%", "ctrl-%"),
            ("ctrl-shift-0", "ctrl-=", "ctrl-="),
            ("ctrl-shift-]", "ctrl-*", "ctrl-*"),
            ("ctrl-shift-[", "ctrl-Ü", "ctrl-{->Ü"),
            // The same rule for the keys the mappers do not pin.
            ("ctrl-shift-6", "ctrl-&", "ctrl-&"),
            ("ctrl-shift-7", "ctrl-/", "ctrl-/"),
            ("ctrl-shift-8", "ctrl-(", "ctrl-("),
            ("ctrl-shift-9", "ctrl-)", "ctrl-)"),
        ] {
            assert_eq!(Layout::De.press(press, true), Ok(vec![key(windows)]), "windows {press}");
            assert_eq!(Layout::De.press(press, false), Ok(vec![key(linux)]), "linux {press}");
            assert_eq!(Layout::De.arrival(press, true), Some(windows));
        }
        // Keys no mapper pins stay as written.
        assert_eq!(Layout::De.arrival("ctrl-shift-;", true), None);
        assert_eq!(Layout::De.press("ctrl-shift-;", true), Ok(vec![key("ctrl-shift-;")]));
    }

    #[test]
    fn german_letters_and_zoom_keys_arrive_by_character() {
        for (press, arrives) in [
            ("ctrl-]", "ctrl-+"),
            ("ctrl-/", "ctrl--"),
            ("ctrl-0", "ctrl-0"),
            ("ctrl-shift-y", "ctrl-shift-z"),
            ("ctrl-shift-z", "ctrl-shift-y"),
            ("ctrl-shift-t", "ctrl-shift-t"),
            ("alt-1", "alt-1"),
        ] {
            assert_eq!(Layout::De.press(press, false), Ok(vec![key(arrives)]), "{press}");
        }
        assert_eq!(
            Layout::De.press("ctrl-shift-y ctrl-]", true),
            Ok(vec![key("ctrl-shift-z"), key("ctrl-+")])
        );
    }

    #[test]
    fn german_altgr_is_text_on_both_platforms() {
        for (press, windows_key, text, stroke) in [
            ("altgr-q", "ctrl-alt-q->@", "@", "@"),
            ("altgr-e", "ctrl-alt-e->€", "€", "e->€"),
            ("altgr-7", "ctrl-alt-7->{", "{", "{"),
            ("altgr-8", "ctrl-alt-8->[", "[", "["),
            ("altgr-9", "ctrl-alt-9->]", "]", "]"),
            ("altgr-0", "ctrl-alt-0->}", "}", "}"),
            ("altgr--", "ctrl-alt-ß->\\", "\\", "\\"),
            ("altgr-]", "ctrl-alt-+->~", "~", "~"),
        ] {
            assert_eq!(
                Layout::De.press(press, true),
                Ok(vec![Delivery::AltGr {
                    down: windows_key.into(),
                    text: stroke.into()
                }]),
                "windows {press}"
            );
            assert_eq!(
                Layout::De.press(press, false),
                Ok(vec![key(stroke)]),
                "linux {press} types {text}"
            );
        }
    }

    #[test]
    fn unmodelled_presses_are_refused() {
        for bad in [
            "altgr-w",
            "ctrl-altgr-q",
            "altgr-shift-q",
            "ctrl-qq",
            "ctrl-",
            "ctrl-;",
            "shift-7",
            "ctrl-alt-shift-7",
        ] {
            assert!(Layout::De.press(bad, true).is_err(), "{bad}");
        }
        assert_eq!(Layout::De.press("  ", true), Ok(vec![]));
    }
}
