//! The kept errors on the wire: `errors.list`, `errors.clear` and the copy of the Windows app's, `errors.app`.

use zookeepr_proto::errors::ErrorsList;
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

pub(super) fn on_request(method: Method, req: &Request) -> Action {
    let op = match method {
        Method::ErrorsApp => req.params::<ErrorsList>().map(ErrorsOp::App),
        Method::ErrorsClear => Ok(ErrorsOp::Clear),
        _ => Ok(ErrorsOp::List),
    };
    match op {
        Ok(op) => Action::Errors { id: req.id, op },
        Err(err) => send(req.id, Err(err)),
    }
}
