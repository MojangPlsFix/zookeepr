// mutants: loops forever when the peer never closes
#[mutants::skip]
pub fn wait_forever() {}

// mutants: the clamp is a provably equivalent mutant of min
#[mutants::exclude_re("replace clamp ")]
pub fn clamp() {}
