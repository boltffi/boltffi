use std::time::Duration;

use boltffi::{CustomTypeConversionError, *};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Elapsed(Duration);

custom_type!(
    pub FixtureInstant,
    remote = Elapsed,
    repr = i64,
    into_ffi = instant_into_ffi,
    try_from_ffi = instant_try_from_ffi,
);

pub fn instant_into_ffi(value: &Elapsed) -> i64 {
    value.0.as_millis() as i64
}

pub fn instant_try_from_ffi(value: i64) -> Result<Elapsed, CustomTypeConversionError> {
    u64::try_from(value)
        .map(|millis| Elapsed(Duration::from_millis(millis)))
        .map_err(|_| CustomTypeConversionError)
}

#[export]
pub fn shift_instant(when: FixtureInstant, by: i64) -> FixtureInstant {
    let millis = instant_into_ffi(&when).saturating_add(by).max(0);
    instant_try_from_ffi(millis).unwrap_or_default()
}

#[export]
pub fn maybe_instant(present: bool) -> Option<FixtureInstant> {
    present.then(|| Elapsed(Duration::from_millis(1234)))
}

#[export]
pub fn instants(count: u32) -> Vec<FixtureInstant> {
    (0..count)
        .map(|index| Elapsed(Duration::from_millis(u64::from(index) * 1000)))
        .collect()
}

#[export]
pub fn instant_millis(when: &FixtureInstant) -> i64 {
    instant_into_ffi(when)
}

#[export]
pub fn advance_instant(when: &mut FixtureInstant, by: i64) {
    *when = shift_instant(*when, by);
}
