//! Stable element ids (ui/TEST-PLAN.md §2.6): `ui_id(element, "panel.tree.row:w_login")`.
//!
//! Every element an acceptance criterion names is wrapped once. With the `ui-test` feature the wrapper is a
//! thin [`Element`] that records `(id, bounds, paint order, visibility, keyboard focus)` into the [`UiIds`] global
//! during prepaint; without it, `ui_id` returns the element unchanged and records nothing. A focusable control is
//! wrapped with [`ui_focus_id`], which also records whether it holds keyboard focus (the keyboard walk reads it,
//! AC-A11Y-04).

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
    recording::Tracked {
        id: id.into(),
        focused: false,
        child: element.into_any_element(),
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
        id: id.into(),
        focused,
        child: element.into_any_element(),
    }
}

#[cfg(feature = "ui-test")]
pub use recording::{UiIdRecord, UiIds};

#[cfg(feature = "ui-test")]
mod recording {
    use std::panic::Location;

    use gpui::{
        AnyElement, App, Bounds, Element, ElementId, Global, GlobalElementId, InspectorElementId, LayoutId, Pixels,
        SharedString, Window,
    };

    /// One tracked element in the frame being prepainted.
    #[derive(Clone, Debug, PartialEq)]
    pub struct UiIdRecord {
        pub id: SharedString,
        /// Logical bounds.
        pub bounds: Bounds<Pixels>,
        /// Prepaint order within the frame (parents before children, earlier siblings first).
        pub order: usize,
        /// False when the bounds are empty or entirely outside the current content mask.
        pub visible: bool,
        /// The element holds keyboard focus ([`super::ui_focus_id`]).
        pub focused: bool,
    }

    /// The ids recorded since the last [`UiIds::clear`]. The harness clears it right before each draw it
    /// captures, so it holds exactly one frame.
    #[derive(Default)]
    pub struct UiIds {
        pub records: Vec<UiIdRecord>,
    }

    impl Global for UiIds {}

    impl UiIds {
        pub fn clear(cx: &mut App) {
            cx.default_global::<UiIds>().records.clear();
        }

        pub fn take(cx: &mut App) -> Vec<UiIdRecord> {
            std::mem::take(&mut cx.default_global::<UiIds>().records)
        }
    }

    pub struct Tracked {
        pub id: SharedString,
        pub focused: bool,
        pub child: AnyElement,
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
            let mask = window.content_mask().bounds;
            let visible = !bounds.is_empty() && !bounds.intersect(&mask).is_empty();
            let records = &mut cx.default_global::<UiIds>().records;
            let order = records.len();
            records.push(UiIdRecord {
                id: self.id.clone(),
                bounds,
                order,
                visible,
                focused: self.focused,
            });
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
