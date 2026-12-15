// mutants: loops forever when the peer never closes
 
#[mutants::skip]
pub fn wait_forever() {}
