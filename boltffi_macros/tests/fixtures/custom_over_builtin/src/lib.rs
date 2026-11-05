use std::time::Duration;

use boltffi::{CustomTypeConversionError, *};

scaffolding!();

custom_type!(
    pub FixtureInstant,
    remote = std::time::Duration,
    repr = i64,
    into_ffi = instant_into_ffi,
    try_from_ffi = instant_try_from_ffi,
);

pub fn instant_into_ffi(value: &Duration) -> i64 {
    value.as_millis() as i64
}

pub fn instant_try_from_ffi(value: i64) -> Result<Duration, CustomTypeConversionError> {
    u64::try_from(value)
        .map(Duration::from_millis)
        .map_err(|_| CustomTypeConversionError)
}

#[export]
pub fn shift_instant(when: FixtureInstant, by: i64) -> FixtureInstant {
    let millis = instant_into_ffi(&when).saturating_add(by).max(0);
    instant_try_from_ffi(millis).unwrap_or_default()
}

#[export]
pub fn maybe_instant(present: bool) -> Option<FixtureInstant> {
    present.then(|| Duration::from_millis(1234))
}

#[export]
pub fn instants(count: u32) -> Vec<FixtureInstant> {
    (0..count)
        .map(|index| Duration::from_millis(u64::from(index) * 1000))
        .collect()
}

#[cfg(test)]
mod tests {
    use boltffi::__private::{FfiBuf, wire};

    use super::*;

    fn decoded<Value: wire::WireDecode<Home>, Home>(buffer: FfiBuf) -> Value {
        wire::decode::<Value, Home>(unsafe { buffer.as_byte_slice() }).unwrap()
    }

    #[test]
    fn a_custom_over_duration_crosses_as_its_representation_once_the_builtin_is_off() {
        assert_eq!(
            unsafe { boltffi_function_19custom_over_builtin13shift_instant(1000, 250) },
            1250
        );
        assert_eq!(
            decoded::<Option<i64>, _>(unsafe {
                boltffi_function_19custom_over_builtin13maybe_instant(true)
            }),
            Some(1234)
        );
        assert_eq!(
            decoded::<Vec<i64>, _>(unsafe { boltffi_function_19custom_over_builtin8instants(3) }),
            vec![0, 1000, 2000]
        );
    }
}
