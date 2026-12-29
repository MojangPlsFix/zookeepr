//! Wire methods that exist only in `test-hooks` builds (never in a release binary, `just no-test-hooks`).

use super::{Method, TEST_CLOCK};

pub(super) fn route(name: &str) -> Option<Method> {
    match name {
        TEST_CLOCK => Some(Method::TestClock),
        crate::ipc::hold::TEST_RELEASE => Some(Method::TestRelease),
        _ => None,
    }
}
