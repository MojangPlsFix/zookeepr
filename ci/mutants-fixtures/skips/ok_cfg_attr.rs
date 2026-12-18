// mutants: loops forever when the peer never closes
#[cfg_attr(test, mutants::skip)]
pub fn wait_forever() {}
