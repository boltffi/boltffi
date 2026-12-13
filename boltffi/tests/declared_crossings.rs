use boltffi::__private::crossing::{
    Crosses, CrossesByMut, CrossesByRef, CrossesInOption, CrossesInSequence, CrossesInSlice,
    Crossing, CrossingRef, DirectEnum, DirectRecord, DirectVec, Encoded, EncodedSlice,
    InstanceHandle, Invalid, OptionalInstanceHandle, Received, Rejected,
};
use boltffi::{data, error, export};

boltffi::scaffolding!();

#[data]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[data]
#[derive(Clone, Debug, PartialEq)]
pub struct Waypoint {
    pub name: String,
    pub at: Point,
}

#[data]
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Heading {
    North = 0,
    East = 1,
    South = 2,
}

#[data]
#[derive(Clone, Debug, PartialEq)]
pub enum Instruction {
    Turn(Heading),
    Arrive { name: String },
}

#[error]
#[derive(Clone, Debug, PartialEq)]
pub enum RouteError {
    Unreachable { reason: String },
}

impl std::fmt::Display for RouteError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("unreachable")
    }
}

impl std::error::Error for RouteError {}

#[export]
pub struct Engine {
    revolutions: u32,
}

#[export]
impl Engine {
    pub fn new(revolutions: u32) -> Self {
        Self { revolutions }
    }

    pub fn revolutions(&self) -> u32 {
        self.revolutions
    }

    pub fn revolution_reader(&self) -> impl Fn() -> u32 + use<> {
        let revolutions = self.revolutions;
        move || revolutions
    }
}

#[export(single_threaded)]
pub struct Odometer {
    distance: u32,
}

#[export]
impl Odometer {
    pub fn new(distance: u32) -> Self {
        Self { distance }
    }

    pub fn distance(&self) -> u32 {
        self.distance
    }
}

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

fn crosses_in_slice_as<Value, Way, Home>()
where
    Value: CrossesInSlice<Home, As = Way>,
{
}

fn crosses_by_ref_as<Value, Way, Home>()
where
    Value: CrossesByRef<Home, As = Way>,
{
}

fn crosses_by_mut_as<Value, Way, Home>()
where
    Value: CrossesByMut<Home, As = Way>,
{
}

fn crosses_from_its_own_home<Value: Crosses<Value>>() {}

#[test]
fn a_record_of_numbers_crosses_as_its_own_memory() {
    crosses_as::<Point, DirectRecord<Point>, _>();
    crosses_by_ref_as::<Point, DirectRecord<Point>, _>();
    crosses_by_mut_as::<Point, DirectRecord<Point>, _>();
    crosses_in_sequence_as::<Point, DirectVec<Point>, _>();
    crosses_in_slice_as::<Point, EncodedSlice<Point>, _>();
    crosses_in_option_as::<Point, Encoded<Option<Point>>, _>();
    crosses_as::<Vec<Point>, DirectVec<Point>, _>();
}

#[test]
fn a_record_holding_text_crosses_encoded() {
    crosses_as::<Waypoint, Encoded<Waypoint>, _>();
    crosses_by_ref_as::<Waypoint, Received<Encoded<Waypoint>>, _>();
    crosses_in_sequence_as::<Waypoint, Encoded<Vec<Waypoint>>, _>();
    crosses_in_slice_as::<Waypoint, EncodedSlice<Waypoint>, _>();
    crosses_as::<Option<Waypoint>, Encoded<Option<Waypoint>>, _>();
}

#[test]
fn a_c_style_enum_crosses_as_its_discriminant() {
    crosses_as::<Heading, DirectEnum<Heading>, _>();
    crosses_by_mut_as::<Heading, DirectEnum<Heading>, _>();

    #[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))]
    type OptionalHeading = Encoded<Option<Heading>>;
    #[cfg(all(target_arch = "wasm32", not(target_os = "wasi")))]
    type OptionalHeading = boltffi::__private::crossing::OptionalEnum<Heading>;
    crosses_as::<Option<Heading>, OptionalHeading, _>();
}

#[test]
fn enums_carrying_data_and_errors_cross_encoded() {
    crosses_as::<Instruction, Encoded<Instruction>, _>();
    crosses_as::<RouteError, Encoded<RouteError>, _>();
}

#[test]
fn a_declared_type_crosses_from_its_own_home() {
    crosses_from_its_own_home::<Point>();
    crosses_from_its_own_home::<Waypoint>();
    crosses_from_its_own_home::<Heading>();
}

#[test]
fn a_returned_record_is_received_back() {
    type Way = <Point as Crosses<Point>>::As;
    let point = Point { x: 1.5, y: -2.0 };

    let lent = <Way as Crossing>::lend(point);
    let param = <Way as Crossing>::lent_param(&lent);
    let received = unsafe { <Way as Crossing>::receive_param(param) };

    assert_eq!(received.unwrap(), point);
}

#[test]
fn an_encoded_record_round_trips() {
    type Way = <Waypoint as Crosses<Waypoint>>::As;
    let waypoint = Waypoint {
        name: "summit".to_owned(),
        at: Point { x: 4.0, y: 8.0 },
    };

    let lent = <Way as Crossing>::lend(waypoint.clone());
    let param = <Way as Crossing>::lent_param(&lent);
    let received = unsafe { <Way as Crossing>::receive_param(param) };

    assert_eq!(received.unwrap(), waypoint);
}

#[test]
fn a_discriminant_no_variant_has_is_rejected() {
    type Way = <Heading as Crosses<Heading>>::As;

    let received = unsafe { <Way as Crossing>::receive_param(9) };

    assert!(
        matches!(received, Err(Rejected::Invalid(invalid)) if matches!(&*invalid, Invalid::UnknownVariant(discriminant) if discriminant == "9"))
    );
}

#[test]
#[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))]
fn a_mutable_enum_is_written_back() {
    use boltffi::__private::crossing::CrossingMut;

    type Way = <Heading as CrossesByMut<Heading>>::As;
    let mut caller_discriminant = 0_i32;
    let param = &mut caller_discriminant as *mut i32;

    let mut held = unsafe { <Way as CrossingMut>::hold(param) }.unwrap();
    *<Way as CrossingMut>::borrow_mut(&mut held) = Heading::South;
    unsafe { <Way as CrossingMut>::write_back(held, param) };

    assert_eq!(caller_discriminant, 2);
}

#[test]
fn a_class_crosses_as_a_handle_to_its_instance() {
    crosses_as::<Engine, InstanceHandle<Engine>, _>();
    crosses_by_ref_as::<Engine, InstanceHandle<Engine>, _>();
    crosses_as::<Option<Engine>, OptionalInstanceHandle<Engine>, _>();
}

#[test]
fn an_exported_closure_can_outlive_its_receiver() {
    let read_revolutions = Engine::new(900).revolution_reader();
    assert_eq!(read_revolutions(), 900);
}

#[test]
fn only_a_single_threaded_class_crosses_by_mutable_reference() {
    crosses_by_mut_as::<Odometer, InstanceHandle<Odometer>, _>();
}

#[test]
fn a_returned_class_is_borrowed_through_its_handle() {
    type Way = <Engine as Crosses<Engine>>::As;
    type Borrowed = <Engine as CrossesByRef<Engine>>::As;

    let handle = <Way as Crossing>::send_return(Engine::new(900));
    let held = unsafe { <Borrowed as CrossingRef>::hold(handle) }.unwrap();
    assert_eq!(<Borrowed as CrossingRef>::borrow(&held).revolutions(), 900);

    let taken = unsafe { <Way as Crossing>::receive_param(handle) };
    assert_eq!(taken.unwrap().revolutions(), 900);
}
