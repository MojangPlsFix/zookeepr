//! Stable element ids (ui/TEST-PLAN.md §2.6): `ui_id(element, "panel.tree.row:w_login")`.
//!
//! Every element an acceptance criterion names is wrapped once. With the `ui-test` feature the wrapper is a
//! thin [`Element`] that records `(id, bounds, paint order, visibility, keyboard focus)` into the [`UiIds`] global
//! during prepaint; without it, `ui_id` returns the element unchanged and records nothing. A focusable control is
//! wrapped with [`ui_focus_id`], which also records whether it holds keyboard focus (the keyboard walk reads it,
//! AC-A11Y-04). Every chrome icon is wrapped with [`ui_icon`], which records the painted asset path and its
//! bounds beside the ids (icons repeat, so they are not ids).

use gpui::{IntoElement, SharedString};

/// Wraps `element` so the UI harness can find it by `id`. Ids follow `<region>.<part>[.<sub>…][:<key>]`.
#[cfg(not(feature = "ui-test"))]
pub fn ui_id<E: IntoElement>(element: E, id: impl Into<SharedString>) -> impl IntoElement {
    let _ = id;
    element
}

/// Wraps `element` so the UI harness can find it by `id`. Ids follow `<region>.<part>[.<sub>…][:<key>]`.
#[cfg(feature = "ui-test")]
pub fn ui_id<E: IntoElement>(element: E, id: impl Into<SharedString>) -> impl IntoElement {
    recording::Tracked::new(element, id.into())
}

/// Wraps the icon `element` (`ui::icons`) so the UI harness sees which asset `path` was painted where.
#[cfg(not(feature = "ui-test"))]
pub fn ui_icon<E: IntoElement>(element: E, path: impl Into<SharedString>) -> impl IntoElement {
    let _ = path;
    element
}

/// Wraps the icon `element` (`ui::icons`) so the UI harness sees which asset `path` was painted where.
#[cfg(feature = "ui-test")]
pub fn ui_icon<E: IntoElement>(element: E, path: impl Into<SharedString>) -> impl IntoElement {
    recording::Tracked {
        icon: true,
        ..recording::Tracked::new(element, path.into())
    }
}

/// [`ui_id`] for a focus stop: `focused` says whether it holds keyboard focus now (its own handle, or the cursor
/// row of a focused list).
#[cfg(not(feature = "ui-test"))]
pub fn ui_focus_id<E: IntoElement>(element: E, id: impl Into<SharedString>, focused: bool) -> impl IntoElement {
    let _ = (id, focused);
    element
}

/// [`ui_id`] for a focus stop: `focused` says whether it holds keyboard focus now (its own handle, or the cursor
/// row of a focused list).
#[cfg(feature = "ui-test")]
pub fn ui_focus_id<E: IntoElement>(element: E, id: impl Into<SharedString>, focused: bool) -> impl IntoElement {
    recording::Tracked {
        focused,
        ..recording::Tracked::new(element, id.into())
    }
}

/// Records `bounds` under `id` for an element that paints a part of its own, such as a scrollbar's thumb (no
/// element of its own to wrap); nothing without the `ui-test` feature.
#[cfg(not(feature = "ui-test"))]
pub fn record(_: &mut gpui::App, _: &gpui::Window, _: String, _: gpui::Bounds<gpui::Pixels>) {}

/// Records `bounds` under `id` for an element that paints a part of its own, such as a scrollbar's thumb (no
/// element of its own to wrap); nothing without the `ui-test` feature.
#[cfg(feature = "ui-test")]
pub fn record(cx: &mut gpui::App, window: &gpui::Window, id: String, bounds: gpui::Bounds<gpui::Pixels>) {
    let seen = bounds.intersect(&window.content_mask().bounds);
    let ids = cx.default_global::<UiIds>();
    let order = ids.records.len();
    ids.records.push(UiIdRecord {
        id: id.into(),
        bounds,
        seen,
        order,
        visible: !bounds.is_empty() && !seen.is_empty(),
        focused: false,
        click: false,
        disabled: false,
    });
}

#[cfg(feature = "ui-test")]
pub use recording::{UiIconRecord, UiIdRecord, UiIds};

#[cfg(feature = "ui-test")]
mod recording {
    use std::panic::Location;

    use gpui::{
        AccessibleAction, AnyElement, App, Bounds, Element, ElementId, Global, GlobalElementId, InspectorElementId,
        IntoElement, LayoutId, Pixels, SharedString, Window,
    };

    /// One tracked element in the frame being prepainted.
    #[derive(Clone, Debug, PartialEq)]
    pub struct UiIdRecord {
        pub id: SharedString,
        /// Logical bounds.
        pub bounds: Bounds<Pixels>,
        /// The part of them inside the current content mask: where a pointer can reach it.
        pub seen: Bounds<Pixels>,
        /// Prepaint order within the frame (parents before children, earlier siblings first).
        pub order: usize,
        /// False when the bounds are empty or entirely outside the current content mask.
        pub visible: bool,
        /// The element holds keyboard focus ([`super::ui_focus_id`]).
        pub focused: bool,
        /// The wrapped element itself has a click listener.
        pub click: bool,
        /// A screen reader hears that it is disabled.
        pub disabled: bool,
    }

    /// One painted icon ([`super::ui_icon`]): its asset path (`icons/<key>.svg`, `glyph/<hex>.svg`).
    #[derive(Clone, Debug, PartialEq)]
    pub struct UiIconRecord {
        pub path: SharedString,
        /// Logical bounds.
        pub bounds: Bounds<Pixels>,
        /// False when the bounds are empty or entirely outside the current content mask.
        pub visible: bool,
    }

    /// The ids and icons recorded since the last [`UiIds::clear`]. The harness clears it right before each draw
    /// it captures, so it holds exactly one frame.
    #[derive(Default)]
    pub struct UiIds {
        pub records: Vec<UiIdRecord>,
        pub icons: Vec<UiIconRecord>,
    }

    impl Global for UiIds {}

    impl UiIds {
        pub fn clear(cx: &mut App) {
            let ids = cx.default_global::<UiIds>();
            ids.records.clear();
            ids.icons.clear();
        }

        pub fn take(cx: &mut App) -> Vec<UiIdRecord> {
            std::mem::take(&mut cx.default_global::<UiIds>().records)
        }

        pub fn take_icons(cx: &mut App) -> Vec<UiIconRecord> {
            std::mem::take(&mut cx.default_global::<UiIds>().icons)
        }
    }

    pub struct Tracked {
        pub id: SharedString,
        pub focused: bool,
        /// `id` is an icon's asset path ([`super::ui_icon`]).
        pub icon: bool,
        pub click: bool,
        pub disabled: bool,
        pub child: AnyElement,
    }

    impl Tracked {
        pub fn new<E: IntoElement>(element: E, id: SharedString) -> Self {
            let element = element.into_element();
            // Asked before the type is erased: GPUI adds `Click` for every element with a click listener, with or
            // without a role.
            let mut node = Default::default();
            element.write_a11y_info(&mut node);
            Self {
                id,
                focused: false,
                icon: false,
                click: node.supports_action(AccessibleAction::Click),
                disabled: node.is_disabled(),
                child: element.into_any_element(),
            }
        }
    }

    impl Element for Tracked {
        type RequestLayoutState = ();
        type PrepaintState = ();

        fn id(&self) -> Option<ElementId> {
            None
        }

        fn source_location(&self) -> Option<&'static Location<'static>> {
            None
        }

        fn request_layout(
            &mut self,
            _id: Option<&GlobalElementId>,
            _inspector_id: Option<&InspectorElementId>,
            window: &mut Window,
            cx: &mut App,
        ) -> (LayoutId, ()) {
            (self.child.request_layout(window, cx), ())
        }

        fn prepaint(
            &mut self,
            _id: Option<&GlobalElementId>,
            _inspector_id: Option<&InspectorElementId>,
            bounds: Bounds<Pixels>,
            _request_layout: &mut (),
            window: &mut Window,
            cx: &mut App,
        ) {
            let seen = bounds.intersect(&window.content_mask().bounds);
            let visible = !bounds.is_empty() && !seen.is_empty();
            let ids = cx.default_global::<UiIds>();
            if self.icon {
                ids.icons.push(UiIconRecord {
                    path: self.id.clone(),
                    bounds,
                    visible,
                });
            } else {
                let order = ids.records.len();
                ids.records.push(UiIdRecord {
                    id: self.id.clone(),
                    bounds,
                    seen,
                    order,
                    visible,
                    focused: self.focused,
                    click: self.click,
                    disabled: self.disabled,
                });
            }
            self.child.prepaint(window, cx);
        }

        fn paint(
            &mut self,
            _id: Option<&GlobalElementId>,
            _inspector_id: Option<&InspectorElementId>,
            _bounds: Bounds<Pixels>,
            _request_layout: &mut (),
            _prepaint: &mut (),
            window: &mut Window,
            cx: &mut App,
        ) {
            self.child.paint(window, cx);
        }
    }
}
