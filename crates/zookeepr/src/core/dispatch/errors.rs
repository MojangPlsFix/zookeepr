//! The kept errors on the wire: `errors.list`, `errors.clear` and the copy of the Windows app's, `errors.app`.

use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::errors::{ERRORS_APP, ErrorsList};
use zookeepr_proto::handshake::Role;
use zookeepr_proto::msg::Request;

use super::{Action, Method, send};

/// A decoded `errors.*` request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ErrorsOp {
    List,
    Clear,
    /// Keep these as the app's, in place of the ones it sent before.
    App(ErrorsList),
}

/// Decides an `errors.*` request from a connection of `role`; only the app speaks for the app.
pub(super) fn on_request(method: Method, role: Option<Role>, req: &Request) -> Action {
    let op = match method {
        Method::ErrorsApp if role != Some(Role::App) => Err(ErrorBody::bad_request(format!(
            "{ERRORS_APP} is accepted only on an app connection"
        ))),
        Method::ErrorsApp => req.params::<ErrorsList>().map(ErrorsOp::App),
        Method::ErrorsClear => Ok(ErrorsOp::Clear),
        _ => Ok(ErrorsOp::List),
    };
    match op {
        Ok(op) => Action::Errors { id: req.id, op },
        Err(err) => send(req.id, Err(err)),
    }
}
