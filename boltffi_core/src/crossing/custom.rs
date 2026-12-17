use core::fmt::Debug;

use super::{
    Bytes, Choose, Converted, Crossing, Decided, DeclaredRecord, Direct, DirectEnum, DirectRecord,
    DirectVec, Discriminated, Encoded, Fallible, InstanceHandle, Number, OptionalInstanceHandle,
    ScalarOption, Text, Void,
};
use crate::custom_ffi::CustomType;
use crate::wire::{WireDecode, WireEncode};

/// Whether a custom type crosses in its representation's slot when its
/// representation crosses through `Self`, which is the binding classifier's
/// rule for custom types.
///
/// A custom over a number crosses in the number's slot, through every
/// layer of custom; a custom over anything else crosses as its
/// representation's encoding.
pub trait Representation: Crossing {
    type Custom;
}

type InRepresentation = Decided<true>;

type AsEncoding = Decided<false>;

/// The way a custom type registered under `Home` crosses when its
/// representation crosses through `ReprWay`.
pub type CustomWayOf<Custom, Home, ReprWay> = <<ReprWay as Representation>::Custom as Choose<
    Converted<Custom, Home, ReprWay>,
    Encoded<Custom, Home>,
>>::Way;

impl<Value: Number> Representation for Direct<Value> {
    type Custom = InRepresentation;
}

impl<Value, Home, ReprWay> Representation for Converted<Value, Home, ReprWay>
where
    Value: CustomType<Home>,
    Value::Error: Debug,
    ReprWay: Representation<Value = Value::Repr>,
{
    type Custom = ReprWay::Custom;
}

impl<Record: DeclaredRecord + Copy> Representation for DirectRecord<Record> {
    type Custom = AsEncoding;
}

impl<Enum: Discriminated> Representation for DirectEnum<Enum> {
    type Custom = AsEncoding;
}

impl<Element: Copy + Send + 'static> Representation for DirectVec<Element> {
    type Custom = AsEncoding;
}

impl<Value: WireEncode<Home> + WireDecode<Home>, Home> Representation for Encoded<Value, Home> {
    type Custom = AsEncoding;
}

impl Representation for Text {
    type Custom = AsEncoding;
}

impl Representation for Bytes {
    type Custom = AsEncoding;
}

impl<Class> Representation for InstanceHandle<Class> {
    type Custom = AsEncoding;
}

impl<Class> Representation for OptionalInstanceHandle<Class> {
    type Custom = AsEncoding;
}

impl Representation for Void {
    type Custom = AsEncoding;
}

impl<Success, Error, SuccessWay, SuccessHome, ErrorHome> Representation
    for Fallible<Success, Error, SuccessWay, (SuccessHome, ErrorHome)>
where
    Success: WireEncode<SuccessHome> + WireDecode<SuccessHome>,
    Error: WireEncode<ErrorHome> + WireDecode<ErrorHome>,
    SuccessWay: Crossing<Value = Success>,
{
    type Custom = AsEncoding;
}

impl<Value> Representation for ScalarOption<Value>
where
    ScalarOption<Value>: Crossing,
{
    type Custom = AsEncoding;
}
