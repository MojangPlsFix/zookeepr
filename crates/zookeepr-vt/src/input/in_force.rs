//! Which of a terminal's mouse modes are in force.

use super::*;
use crate::terminal::{Error, Terminal};

/// The mouse modes in force. Of the four that choose what is reported the one that was set last counts, and so with the four
/// that choose how, whichever else are still on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MouseInForce {
    pub(crate) events: Option<u16>,
    pub(crate) format: Option<u16>,
}

impl MouseEncoder {
    /// What `terminal` has in force. libghostty tells only through what is written for an event.
    pub(crate) fn in_force(terminal: &Terminal) -> Result<MouseInForce, Error> {
        let mut encoder = MouseEncoder::new()?;
        // The column that takes two bytes as UTF-8 and one in X10, in cells that no pixel is the number of.
        encoder.set_geometry(&MouseGeometry {
            screen_width: 2_000,
            screen_height: 100,
            cell_width: 10,
            cell_height: 10,
            padding_top: 0,
            padding_bottom: 0,
            padding_left: 0,
            padding_right: 0,
        })?;
        let mut written = |action, button: Option<MouseButton>, option, value: GhosttyMouseFormat| {
            encoder.set_from_terminal(terminal)?;
            encoder.set_option("ghostty_mouse_encoder_set", option, &value)?;
            encoder.set_any_button_pressed(button.is_some())?;
            encoder.reset()?;
            let mut out = Vec::new();
            let mods = Mods::NONE;
            let (x, y) = (1_505.0, 5.0);
            encoder.encode(
                &MouseEvent {
                    action,
                    button,
                    mods,
                    x,
                    y,
                },
                &mut out,
            )?;
            Ok::<_, Error>(out)
        };
        let left = Some(MouseButton::Left);
        let event = GhosttyMouseEncoderOption_GHOSTTY_MOUSE_ENCODER_OPT_EVENT;
        let any = GhosttyMouseTrackingMode_GHOSTTY_MOUSE_TRACKING_ANY;
        let press = written(MouseAction::Press, left, event, any)?;
        let format = match press.as_slice() {
            [0x1b, b'[', b'<', b'0', b';', b'1', b'5', b'1', b';', ..] => Some(1006),
            [0x1b, b'[', b'<', ..] => Some(1016),
            [0x1b, b'[', b'M', rest @ ..] if rest.len() > 3 => Some(1005),
            [0x1b, b'[', b'M', ..] => None,
            _ => Some(1015),
        };
        let option = GhosttyMouseEncoderOption_GHOSTTY_MOUSE_ENCODER_OPT_FORMAT;
        let sgr = GhosttyMouseFormat_GHOSTTY_MOUSE_FORMAT_SGR;
        let mut events = None;
        for (mode, action, button) in [
            (1003, MouseAction::Motion, None),
            (1002, MouseAction::Motion, left),
            (1000, MouseAction::Release, left),
            (9, MouseAction::Press, left),
        ] {
            if events.is_none() && !written(action, button, option, sgr)?.is_empty() {
                events = Some(mode);
            }
        }
        Ok(MouseInForce { events, format })
    }
}
