use boltffi::export;

boltffi::scaffolding!();

#[cfg(feature = "borrowed_record")]
mod borrowed_record;
#[cfg(feature = "borrowed_string")]
mod borrowed_string;

#[export]
pub struct Meter {
    reading: u32,
}

#[export]
impl Meter {
    pub fn new(reading: u32) -> Self {
        Self { reading }
    }

    pub fn reading(&self) -> u32 {
        self.reading
    }

    pub async fn difference(&self, other: &Meter) -> u32 {
        self.reading.abs_diff(other.reading)
    }
}

#[export]
pub async fn meter_reading(meter: &Meter) -> u32 {
    meter.reading()
}

pub fn every_async_borrow_exports() -> [*const (); 2] {
    [
        boltffi_function_13async_borrows13meter_reading as *const (),
        boltffi_method_class_13async_borrows5Meter10difference as *const (),
    ]
}
