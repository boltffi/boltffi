use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, SystemTime};

use boltffi::__private::crossing::url::Url;
use boltffi::__private::crossing::uuid::Uuid;
use boltffi::__private::crossing::{
    Bytes, Crosses, CrossesByMut, CrossesByRef, CrossesInOption, CrossesInSequence, Crossing,
    CrossingRef, Direct, DirectSlice, DirectSliceMut, DirectVec, Encoded, EncodedSlice, Fallible,
    Received, ScalarOption, Text, Void,
};
use boltffi::__private::{FfiSpan, wire};
use boltffi::InternedString;

boltffi::scaffolding!();

fn crosses_as<Value, Way, Home>()
where
    Value: Crosses<Home, As = Way>,
{
}

fn crosses_in_sequence_as<Value, Way, Home>()
where
    Value: CrossesInSequence<Home, As = Way>,
{
}

fn crosses_in_option_as<Value, Way, Home>()
where
    Value: CrossesInOption<Home, As = Way>,
{
}

fn crosses_by_ref_as<Value, Way, Home>()
where
    Value: CrossesByRef<Home, As = Way> + ?Sized,
{
}

fn crosses_by_mut_as<Value, Way, Home>()
where
    Value: CrossesByMut<Home, As = Way> + ?Sized,
{
}

#[test]
fn numbers_cross_as_themselves_with_direct_vectors() {
    crosses_as::<f64, Direct<f64>, _>();
    crosses_as::<bool, Direct<bool>, _>();
    crosses_in_sequence_as::<i32, DirectVec<i32>, _>();
    crosses_as::<Vec<u64>, DirectVec<u64>, _>();
    crosses_by_ref_as::<[f32], DirectSlice<f32>, _>();
    crosses_by_mut_as::<[i16], DirectSliceMut<i16>, _>();
    crosses_by_mut_as::<u32, Direct<u32>, _>();
}

#[test]
fn optional_numbers_cross_as_scalars_where_the_platform_carries_them() {
    crosses_in_option_as::<f64, ScalarOption<f64>, _>();
    #[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))]
    crosses_as::<Option<i64>, ScalarOption<i64>, _>();
    #[cfg(all(target_arch = "wasm32", not(target_os = "wasi")))]
    crosses_as::<Option<i64>, Encoded<Option<i64>>, _>();
}

#[test]
fn strings_and_bytes_cross_as_text_and_bytes() {
    crosses_as::<String, Text, _>();
    crosses_by_ref_as::<str, Text, _>();
    crosses_by_mut_as::<str, Text, _>();
    crosses_by_ref_as::<String, Received<Text>, _>();
    crosses_as::<Vec<u8>, Bytes, _>();
    crosses_by_ref_as::<[u8], Bytes, _>();
}

#[test]
fn containers_of_encoded_values_cross_encoded() {
    crosses_as::<Vec<String>, Encoded<Vec<String>>, _>();
    crosses_as::<Option<String>, Encoded<Option<String>>, _>();
    crosses_as::<Vec<Vec<f64>>, Encoded<Vec<Vec<f64>>>, _>();
    crosses_by_ref_as::<Vec<f64>, Received<Encoded<Vec<f64>>>, _>();
    crosses_by_ref_as::<[String], EncodedSlice<String>, _>();
}

boltffi::interned_string_pool! {
    BrowserName {
        Chrome = "Chrome",
        Safari = "Safari",
    }
}

#[test]
fn interned_strings_cross_encoded_from_any_pool() {
    crosses_as::<InternedString<BrowserName>, Encoded<InternedString<BrowserName>>, _>();
    crosses_as::<Vec<InternedString<BrowserName>>, Encoded<Vec<InternedString<BrowserName>>>, _>();
    crosses_as::<
        Option<InternedString<BrowserName>>,
        Encoded<Option<InternedString<BrowserName>>>,
        _,
    >();
    crosses_by_ref_as::<
        InternedString<BrowserName>,
        Received<Encoded<InternedString<BrowserName>>>,
        _,
    >();
}

#[test]
fn an_interned_string_is_received_as_the_pool_value_it_names() {
    type Way = <InternedString<BrowserName> as Crosses<()>>::As;
    let safari = InternedString::<BrowserName>::from_str("Safari");

    let lent = <Way as Crossing>::lend(safari.clone());
    let param = <Way as Crossing>::lent_param(&lent);
    let received = unsafe { <Way as Crossing>::receive_param(param) };

    assert_eq!(received.unwrap(), safari);
}

#[test]
fn results_maps_tuples_and_time_cross_encoded() {
    crosses_as::<Result<u32, String>, Fallible<u32, String, Direct<u32>, ((), ())>, _>();
    crosses_as::<Result<(), String>, Fallible<(), String, Void, ((), ())>, _>();
    crosses_as::<HashMap<String, u32>, Encoded<HashMap<String, u32>, ((), ())>, _>();
    crosses_as::<BTreeMap<u8, bool>, Encoded<BTreeMap<u8, bool>, ((), ())>, _>();
    crosses_as::<(u8, String), Encoded<(u8, String), ((), ())>, _>();
    crosses_as::<Duration, Encoded<Duration>, _>();
    crosses_as::<SystemTime, Encoded<SystemTime>, _>();
    crosses_as::<Uuid, Encoded<Uuid>, _>();
    crosses_as::<Url, Encoded<Url>, _>();
}

#[test]
fn unit_crosses_only_as_a_result() {
    crosses_as::<(), Void, _>();
}

#[test]
fn an_aliased_vector_reaches_its_elements_way_of_crossing() {
    type Readings = Vec<f64>;
    type Way = <Readings as Crosses<()>>::As;
    let readings: Readings = vec![1.5, 2.5];

    let lent = <Way as Crossing>::lend(readings.clone());
    let param = <Way as Crossing>::lent_param(&lent);
    let received = unsafe { <Way as Crossing>::receive_param(param) };

    assert_eq!(received.unwrap(), readings);
}

#[test]
fn a_borrowed_str_crosses_without_a_copy() {
    let encoded = wire::encode(&"north".to_owned());
    let param = FfiSpan {
        ptr: encoded.as_ptr(),
        len: encoded.len(),
    };

    let held = unsafe { <Text as CrossingRef>::hold(param) }.unwrap();
    let text = <Text as CrossingRef>::borrow(&held);

    assert_eq!(text, "north");
}
