//! The toasts of the driven app, as it recorded them.

use serde_json::{Value, json};

use crate::vm::attention::{Order, Toast};

/// A recorded toast, as `query` reports it.
fn toast_entry(toast: &Toast) -> Value {
    json!({
        "id": toast.id.to_string(),
        "kind": toast.kind.name(),
        "env": toast.env,
        "terminal": toast.terminal,
        "title": toast.title,
        "body": toast.body,
        "attribution": toast.attribution,
        "route": toast.route.name(),
        "withdrawn": false,
    })
}

/// What `order` does to the recorded toasts: one that is taken back stays recorded, as `withdrawn`.
pub(super) fn record(recorded: &mut Vec<Value>, order: &Order) {
    let gone = |toast: &Value| match order {
        Order::Show(_) => false,
        Order::Withdraw(ids) => ids.iter().any(|id| toast["id"] == id.to_string().as_str()),
        Order::WithdrawAll => true,
    };
    for toast in recorded.iter_mut().filter(|toast| gone(toast)) {
        toast["withdrawn"] = json!(true);
    }
    if let Order::Show(toast) = order {
        recorded.push(toast_entry(toast));
    }
}
