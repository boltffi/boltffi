use std::cell::Cell;

use boltffi::export;

#[export]
pub struct CellTally {
    count: Cell<u32>,
}

#[export]
impl CellTally {
    pub fn count(&self) -> u32 {
        self.count.get()
    }
}
