//! A changed picture on the page of the changes (`ui-spec [metrics.compare]`): what it was beside what it is, or above it
//! where there is no room, each with its size. Only those in sight are asked for.

use std::sync::Arc;

use super::*;
use crate::svg::Fit;
use crate::ui::animation::{self, Moving};
use crate::ui::files::hub::Hub;
use crate::ui::files::pictures::Want;
use crate::ui::markdown::{GROUND, Shown};
use crate::vm::files::block::Block;
use crate::vm::files::compare::{Of, sides};

/// Old and new stand beside each other from this width on.
pub(super) const BESIDE_MIN: f32 = 520.0;
/// A picture is drawn no higher.
pub(super) const HIGH_MAX: f32 = 320.0;
/// The room of one that is still to come.
pub(super) const WAITING: f32 = 96.0;
/// The most a core sends of a picture.
const SENT_MAX: u64 = 6 << 20;
const LOADING: &str = "Loading…";
const TOO_LARGE: &str = "Too large to show";

/// One side of a changed picture.
struct Half {
    of: Of,
    old: bool,
    label: &'static str,
    shown: Shown,
    bytes: u64,
    /// The room there is for it, and the size it is drawn in.
    room: f32,
    drawn: (f32, f32),
}

impl Half {
    /// What it takes below its caption.
    fn height(&self) -> f32 {
        match &self.shown {
            Shown::Ready { ground, .. } => self.drawn.1 + if *ground { 2.0 * GROUND_PADDING } else { 0.0 },
            Shown::Waiting => WAITING,
            Shown::Missing => look::NOTE,
        }
    }
}

const GROUND_PADDING: f32 = crate::ui::markdown::look::GROUND;

/// `size` within `room` px of width and [`HIGH_MAX`] of height, never larger than it is.
fn fitted((width, height): (f32, f32), room: f32) -> (f32, f32) {
    let part = (room / width).min(HIGH_MAX / height).min(1.0);
    ((width * part).max(1.0), (height * part).max(1.0))
}

fn halves(hub: &Hub, block: &Block, width: f32) -> Vec<Half> {
    let files = hub.files();
    let (Some(change), Key::File(id)) = (&block.change, &block.key) else {
        return Vec::new();
    };
    let (old, new) = sides(change);
    let room = if width >= BESIDE_MIN {
        (width - 3.0 * look::PADDING) / 2.0
    } else {
        width - 2.0 * look::PADDING
    };
    let half = |old_side: bool| {
        let of = files.version_of(id, old_side);
        let shown = hub.shown_picture(&of);
        let drawn = match &shown {
            Shown::Ready { size, ground, .. } => {
                let around = if *ground { 2.0 * GROUND_PADDING } else { 0.0 };
                fitted(*size, (room - around).max(1.0))
            }
            _ => (0.0, 0.0),
        };
        Half {
            bytes: hub.picture_bytes(&of),
            of,
            old: old_side,
            label: match (old_side, old && new) {
                (true, true) => "Before",
                (false, true) => "After",
                (true, false) => "Deleted",
                (false, false) => "Added",
            },
            shown,
            room: room.max(1.0),
            drawn,
        }
    };
    old.then(|| half(true))
        .into_iter()
        .chain(new.then(|| half(false)))
        .collect()
}

/// The height of the row of `halves`, with `caption` px above each picture.
fn height(halves: &[Half], beside: bool, caption: f32) -> f32 {
    let each = halves.iter().map(|half| caption + half.height());
    let inner = if beside {
        each.fold(0.0, f32::max)
    } else {
        each.sum::<f32>() + halves.len().saturating_sub(1) as f32 * look::PADDING
    };
    (inner + 2.0 * look::PADDING).ceil()
}

impl FilesPage {
    /// Gives the rows of pictures in sight their heights and asks for what of them is not here, in the frame that draws
    /// them.
    pub(super) fn measure_compared(&self, width: f32, window: &Window, cx: &mut Context<Self>) {
        let hub = self.hub.read(cx);
        let files = hub.files();
        let Some(view) = files.view().filter(|_| files.page() == Some(&Page::Changes)) else {
            return;
        };
        let (beside, caption) = (width >= BESIDE_MIN, view.metrics().note);
        let heights: Vec<(Key, f32)> = view
            .pictures_in_sight()
            .map(|(block, _)| (block.key.clone(), height(&halves(hub, block, width), beside, caption)))
            .collect();
        held(&self.hub, cx, |hub, cx| {
            hub.lay_out(cx, |view| view.measure_pictures(&heights));
        });
        let device = window.scale_factor();
        let pixels = |length: f32| (length * device).round().max(1.0) as u32;
        let hub = self.hub.read(cx);
        let want = |half: Half| {
            let want = match half.shown {
                Shown::Ready { .. } => Want::Width(pixels(half.drawn.0)),
                _ => Want::Own(Fit {
                    least: 0.0,
                    scale: device,
                    width: pixels(half.room),
                    height: pixels(HIGH_MAX),
                }),
            };
            (half.of, want)
        };
        let wanted = hub.files().view().map_or(Vec::new(), |view| {
            view.pictures_in_sight()
                .flat_map(|(block, _)| halves(hub, block, width).into_iter().map(want))
                .collect()
        });
        held(&self.hub, cx, |hub, cx| hub.want_pictures(wanted, cx));
    }

    /// The pictures of `block`, `y` below the view's top in a view `width` px wide, fitted as they were measured.
    pub(super) fn compared(&self, block: &Block, y: f32, width: f32, caption: f32, cx: &Context<Self>) -> AnyElement {
        let zoom = UiZoom::get(cx);
        let key = ui_key(&block.key);
        let laid = width + self.hold;
        let beside = laid >= BESIDE_MIN;
        let halves = halves(self.hub.read(cx), block, laid);
        let high = height(&halves, beside, caption);
        let halves = halves.into_iter().map(|half| {
            let size = match &half.shown {
                Shown::Ready { size: (w, h), .. } => Some(format!("{} × {}", w.round(), h.round())),
                _ => None,
            };
            let told: Vec<String> = size
                .into_iter()
                .chain((half.bytes > 0).then(|| crate::vm::files::reply::size(half.bytes)))
                .collect();
            let side = if half.old { "old" } else { "new" };
            let label = div()
                .h(px(caption))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(look::CODE_PADDING))
                .text_size(px(zoom.scaled(look::SMALL_TEXT)))
                .child(half.label)
                .child(div().text_color(theme::MUTED).child(told.join(" · ")));
            let line = |text: &'static str| {
                let line = div()
                    .h(px(half.height()))
                    .text_size(px(zoom.scaled(look::SMALL_TEXT)))
                    .text_color(theme::MUTED)
                    .child(text);
                line.into_any_element()
            };
            let picture = match &half.shown {
                Shown::Ready {
                    image, ground, moving, ..
                } => {
                    let (w, h) = half.drawn;
                    let picture = match moving {
                        Some(file) => {
                            let moving = Moving {
                                file: Arc::clone(file),
                                still: Arc::clone(image),
                            };
                            animation::element(moving).w(px(w)).h(px(h)).into_any_element()
                        }
                        None => img(Arc::clone(image)).w(px(w)).h(px(h)).into_any_element(),
                    };
                    let picture = ui_id(picture, format!("page.compare.picture.{side}:{key}"));
                    let frame = div().flex_none().when(*ground, |d| {
                        d.p(px(GROUND_PADDING)).bg(GROUND).rounded(px(theme::RADIUS_MAX))
                    });
                    div().flex().child(frame.child(picture)).into_any_element()
                }
                Shown::Waiting => line(LOADING),
                Shown::Missing if half.bytes > SENT_MAX => line(TOO_LARGE),
                Shown::Missing => line(CANNOT_SHOW),
            };
            let half = div()
                .flex()
                .flex_col()
                .when(beside, |d| d.flex_1().min_w_0())
                .child(label)
                .child(picture);
            ui_id(half, format!("page.compare.{side}:{key}"))
        });
        let row = div()
            .absolute()
            .top(px(y))
            .left_0()
            .w(px(width))
            .h(px(high))
            .p(px(look::PADDING))
            .flex()
            .when(!beside, |d| d.flex_col())
            .gap(px(look::PADDING))
            .overflow_hidden()
            .text_color(theme::FG)
            .children(halves);
        ui_id(row, format!("page.compare:{key}")).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_fitted_and_never_blown_up() {
        assert_eq!(fitted((40.0, 20.0), 500.0), (40.0, 20.0));
        assert_eq!(fitted((1000.0, 500.0), 500.0), (500.0, 250.0));
        assert_eq!(fitted((100.0, 1000.0), 500.0), (32.0, HIGH_MAX));
    }

    #[test]
    fn the_lengths_are_those_of_the_spec() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let spec: toml::Table = std::fs::read_to_string(path).expect("ui-spec").parse().expect("TOML");
        let table = spec["metrics"]["compare"].as_table().expect("a table");
        let lengths = [
            ("beside_min", BESIDE_MIN),
            ("height_max", HIGH_MAX),
            ("waiting", WAITING),
        ];
        assert_eq!(table.len(), lengths.len());
        for (key, ours) in lengths {
            assert_eq!(table[key].as_integer(), Some(ours as i64), "{key}");
        }
    }
}
