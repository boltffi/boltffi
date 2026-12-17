use crate::expansion::testing::{Case, Expect::*, Target::*, timestamp};

macro_rules! point {
    () => {
        "#[data] #[repr(C)] #[derive(Clone, Copy)] pub struct Point { pub x: f64 }"
    };
}

macro_rules! profile {
    () => {
        "#[data] pub struct Profile { pub name: String }"
    };
}

macro_rules! status {
    () => {
        "#[data] pub enum Status { Ready, Failed }"
    };
}

macro_rules! event {
    () => {
        "#[data] pub enum Event { Empty, Count(u32), Named { name: String } }"
    };
}

const P_COMPUTE: &str = concat!(
    point!(),
    "#[data(impl)] impl Point { pub async fn compute(&self) -> f64 { self.x } }"
);

const P_SHIFT: &str = concat!(
    point!(),
    "#[data(impl)] impl Point { pub fn shift(&mut self) -> f64 { self.x } }"
);

const PR_DISPLAY: &str = concat!(
    profile!(),
    "#[data(impl)] impl Profile { pub fn display_name(&self) -> String { self.name.clone() } }"
);

const S_REPLACE: &str = concat!(
    status!(),
    "#[data(impl)] impl Status { pub fn replace(&mut self) {} }"
);

const S_LOAD: &str = concat!(
    status!(),
    "#[data(impl)] impl Status { pub async fn load() -> Self { Self::Ready } }"
);

const E_REPLACE: &str = concat!(
    event!(),
    "#[data(impl)] impl Event { pub fn replace(&mut self) {} }"
);

const E_ALABEL: &str = concat!(
    event!(),
    "#[data(impl)] impl Event { pub async fn label(&self) -> String { String::new() } }"
);

const E_EMPTY: &str = concat!(
    event!(),
    "#[data(impl)] impl Event { pub fn empty_event() -> Self { Self::Empty } }"
);

pub const CASES: &[Case] = &[
    Case {
        name: "native_direct_record_expansion_declares_its_memory_to_rustc",
        source: point!(),
        target: Native,
        expect: &[
            Contains(
                "impl :: boltffi :: __private :: crossing :: Crosses < Point > for Point { type As = < :: boltffi :: __private :: crossing :: Decided < { < Point as :: boltffi :: __private :: crossing :: DeclaredRecord > :: CROSSES_AS_MEMORY } > as :: boltffi :: __private :: crossing :: Choose < :: boltffi :: __private :: crossing :: DirectRecord < Point > , :: boltffi :: __private :: crossing :: Encoded < Point , () > >> :: Way ; }",
            ),
            Contains("unsafe impl :: boltffi :: __private :: crossing :: DeclaredRecord for Point"),
            Contains(
                "const REPR : & 'static [:: boltffi :: __private :: crossing :: Repr] = & [:: boltffi :: __private :: crossing :: Repr :: C] ;",
            ),
            Contains("& [< f64 as :: boltffi :: __private :: capture :: TypeDesc < _ >> :: FIELD]"),
            Lacks(":: wire :: Blittable for Point"),
            Contains(
                "return < Point as :: boltffi :: __private :: crossing :: DeclaredRecord > :: encode_memory (self , buffer) ;",
            ),
            Contains(
                "return < Point as :: boltffi :: __private :: crossing :: DeclaredRecord > :: decode_memory (buffer)",
            ),
            Contains(
                "impl :: boltffi :: __private :: crossing :: CrossesInSequence < Point > for Point { type As = < :: boltffi :: __private :: crossing :: Decided < { < Point as :: boltffi :: __private :: crossing :: DeclaredRecord > :: CROSSES_AS_MEMORY } > as :: boltffi :: __private :: crossing :: Choose < :: boltffi :: __private :: crossing :: DirectVec < Point > , :: boltffi :: __private :: crossing :: Encoded < :: std :: vec :: Vec < Point > , () > >> :: Way ; }",
            ),
            Contains(
                "const _ : () = if let :: core :: option :: Option :: Some (memory) = < Point as :: boltffi :: __private :: crossing :: DeclaredRecord > :: MEMORY {",
            ),
            Contains(":: core :: mem :: size_of :: < Point > () as u64 == memory . size ()"),
            Contains(
                "memory . places_fields_at (& [:: core :: mem :: offset_of ! (Point , x) as u64])",
            ),
        ],
    },
    Case {
        name: "native_encoded_record_expansion_emits_wire_traits",
        source: profile!(),
        target: Native,
        expect: &[
            Contains(
                "impl :: boltffi :: __private :: crossing :: Crosses < Profile > for Profile { type As = < :: boltffi :: __private :: crossing :: Decided < { < Profile as :: boltffi :: __private :: crossing :: DeclaredRecord > :: CROSSES_AS_MEMORY } > as :: boltffi :: __private :: crossing :: Choose < :: boltffi :: __private :: crossing :: DirectRecord < Profile > , :: boltffi :: __private :: crossing :: Encoded < Profile , () > >> :: Way ; }",
            ),
            Contains("impl :: boltffi :: __private :: wire :: WireEncode for Profile"),
            Contains("impl :: boltffi :: __private :: wire :: WireDecode for Profile"),
            Contains(
                ":: boltffi :: __private :: wire :: WireEncode :: < _ > :: wire_size (& self . name)",
            ),
            Contains(
                "let (name , __boltffi_name_used) = < :: std :: string :: String as :: boltffi :: __private :: wire :: WireDecode < _ >> :: decode_from",
            ),
        ],
    },
    Case {
        name: "native_encoded_record_encodes_custom_fields_through_their_codec",
        source: concat!(
            timestamp!(),
            "#[data] pub struct Profile { pub when: Timestamp }"
        ),
        target: Native,
        expect: &[
            Contains(
                ":: boltffi :: __private :: wire :: WireEncode :: < _ > :: wire_size (& self . when)",
            ),
            Contains(
                "let (when , __boltffi_when_used) = < Timestamp as :: boltffi :: __private :: wire :: WireDecode < _ >> :: decode_from",
            ),
            Lacks("timestamp_into_ffi"),
            Lacks("timestamp_try_from_ffi"),
            Compiles,
        ],
    },
    Case {
        name: "native_direct_record_expansion_emits_initializer_wrapper",
        source: concat!(
            point!(),
            "#[data(impl)] impl Point { pub fn new(x: f64) -> Self { Self { x } } }"
        ),
        target: Native,
        expect: &[
            Contains("fn boltffi_init_data_4demo5Point3new"),
            Contains("Point :: new (x)"),
        ],
    },
    Case {
        name: "native_direct_record_expansion_emits_static_method_wrapper",
        source: concat!(
            point!(),
            "#[data(impl)] impl Point { pub fn origin_x() -> f64 { 0.0 } }"
        ),
        target: Native,
        expect: &[
            Contains("fn boltffi_method_data_4demo5Point8origin_x"),
            Lacks("fn boltffi_init_data_4demo5Point8origin_x"),
            Lacks("__boltffi_receiver"),
            Contains("Point :: origin_x ()"),
        ],
    },
    Case {
        name: "native_direct_record_expansion_emits_async_initializer_wrapper",
        source: concat!(
            point!(),
            "#[data(impl)] impl Point { pub async fn load() -> Self { Self { x: 1.0 } } }"
        ),
        target: Native,
        expect: &[
            Contains("fn boltffi_init_data_4demo5Point4load"),
            Contains(
                ":: boltffi :: __private :: rustfuture :: rust_future_new (async move { Point :: load () . await })",
            ),
            Contains("fn boltffi_async_init_data_4demo5Point4load_poll"),
            Contains("fn boltffi_async_init_data_4demo5Point4load_complete"),
            Compiles,
        ],
    },
    Case {
        name: "native_direct_record_expansion_emits_instance_method_wrapper",
        source: concat!(
            point!(),
            "#[data(impl)] impl Point { pub fn norm(&self) -> f64 { self.x } }"
        ),
        target: Native,
        expect: &[
            Contains("fn boltffi_method_data_4demo5Point4norm"),
            Contains(
                "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustParam < Point , { < Point as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains(
                "let __boltffi_receiver = unsafe { < Point as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (__boltffi_receiver) } ;",
            ),
            Contains("__boltffi_receiver . norm ()"),
        ],
    },
    Case {
        name: "native_direct_record_method_returning_self_renders_concrete_record_type",
        source: concat!(
            point!(),
            "#[data(impl)] impl Point { pub fn copy(&self) -> Self { *self } }"
        ),
        target: Native,
        expect: &[
            Contains("fn boltffi_method_data_4demo5Point4copy"),
            Contains(
                "-> :: boltffi :: __private :: crossing :: OutOfRustReturn < Point , { < Point as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains("__boltffi_receiver . copy ()"),
        ],
    },
    Case {
        name: "native_direct_record_expansion_emits_async_instance_method_wrapper",
        source: P_COMPUTE,
        target: Native,
        expect: &[
            Contains("fn boltffi_method_data_4demo5Point7compute"),
            Contains(
                ":: boltffi :: __private :: rustfuture :: rust_future_new (async move { __boltffi_receiver . compute () . await })",
            ),
            Contains("fn boltffi_async_method_data_4demo5Point7compute_poll"),
        ],
    },
    Case {
        name: "wasm_direct_record_expansion_emits_async_instance_method_wrapper",
        source: P_COMPUTE,
        target: Wasm32,
        expect: &[
            Contains("fn boltffi_method_data_4demo5Point7compute"),
            Contains(
                "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustParam < Point , { < Point as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains(
                ":: boltffi :: __private :: rustfuture :: rust_future_new (async move { __boltffi_receiver . compute () . await })",
            ),
            Contains("fn boltffi_async_method_data_4demo5Point7compute_poll_sync"),
        ],
    },
    Case {
        name: "wasm_direct_record_expansion_completes_async_return_by_value",
        source: concat!(
            point!(),
            "#[data(impl)] impl Point { pub async fn duplicate(&self) -> Self { *self } }"
        ),
        target: Wasm32,
        expect: &[
            Contains(
                "fn boltffi_async_method_data_4demo5Point9duplicate_complete (handle : :: boltffi :: __private :: RustFutureHandle , out_status : * mut :: boltffi :: __private :: FfiStatus ,) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < Point , { < Point as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains(
                "< Point as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result)",
            ),
            Contains(
                "< Point as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return ()",
            ),
            Lacks("__boltffi_return_out"),
        ],
    },
    Case {
        name: "native_direct_record_expansion_lends_a_mutable_receiver_through_its_crossing",
        source: P_SHIFT,
        target: Native,
        expect: &[
            Contains("fn boltffi_method_data_4demo5Point5shift"),
            Contains(
                "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustMutParam < Point , { < Point as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: KIND } >",
            ),
            Contains(
                "< Point as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: hold (__boltffi_receiver)",
            ),
            Contains(
                "< Point as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: borrow_mut (& mut ____boltffi_boltffi_receiver_storage) . shift ()",
            ),
            Contains(":: write_back (____boltffi_boltffi_receiver_storage , __boltffi_receiver)"),
        ],
    },
    Case {
        name: "wasm_direct_record_expansion_writes_mutable_receiver_back",
        source: P_SHIFT,
        target: Wasm32,
        expect: &[
            Contains("fn boltffi_method_data_4demo5Point5shift"),
            Contains(
                "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustMutParam < Point , { < Point as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: KIND } >",
            ),
            Contains(
                "< Point as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: hold (__boltffi_receiver)",
            ),
            Contains(
                "< Point as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: borrow_mut (& mut ____boltffi_boltffi_receiver_storage) . shift ()",
            ),
            Contains(":: write_back (____boltffi_boltffi_receiver_storage , __boltffi_receiver)"),
        ],
    },
    Case {
        name: "native_encoded_record_expansion_emits_static_initializer_wrapper",
        source: concat!(
            profile!(),
            "#[data(impl)] impl Profile { pub fn from_name(name: String) -> Self { Self { name } } }"
        ),
        target: Native,
        expect: &[
            Contains("fn boltffi_init_data_4demo7Profile9from_name"),
            Contains("Profile :: from_name (name)"),
            Contains(
                "< :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (name)",
            ),
            Contains(
                "< Profile as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result)",
            ),
        ],
    },
    Case {
        name: "native_encoded_record_expansion_emits_fallible_initializer_slot",
        source: concat!(
            profile!(),
            "#[data(impl)] impl Profile { pub fn try_from_name(name: String) -> Result<Self, String> { Ok(Self { name }) } }"
        ),
        target: Native,
        expect: &[
            Contains(
                "fn boltffi_init_data_4demo7Profile13try_from_name (name : :: boltffi :: __private :: crossing :: IntoRustParam < :: std :: string :: String , { < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: OutOfRustReturn < Profile , { < Profile as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >",
            ),
            Contains("return :: boltffi :: __private :: FfiFallible :: rejected () ;"),
            Contains("Profile :: try_from_name (name)"),
            Contains(
                ":: core :: result :: Result :: Ok (__boltffi_success) => { :: boltffi :: __private :: FfiFallible :: succeeded (< Profile as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_success)) }",
            ),
        ],
    },
    Case {
        name: "native_encoded_record_expansion_emits_instance_method_wrapper",
        source: PR_DISPLAY,
        target: Native,
        expect: &[
            Contains("fn boltffi_method_data_4demo7Profile12display_name"),
            Contains(
                "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustParam < Profile , { < Profile as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains(
                "< Profile as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (__boltffi_receiver)",
            ),
            Contains("__boltffi_receiver . display_name ()"),
        ],
    },
    Case {
        name: "native_encoded_record_expansion_emits_async_instance_method_wrapper",
        source: concat!(
            profile!(),
            "#[data(impl)] impl Profile { pub async fn display_name(&self) -> String { self.name.clone() } }"
        ),
        target: Native,
        expect: &[
            Contains("fn boltffi_method_data_4demo7Profile12display_name"),
            Contains("fn boltffi_async_method_data_4demo7Profile12display_name_poll"),
            Contains(":: boltffi :: __private :: rustfuture :: rust_future_new (async move"),
            Compiles,
        ],
    },
    Case {
        name: "wasm_encoded_record_expansion_emits_instance_method_wrapper",
        source: PR_DISPLAY,
        target: Wasm32,
        expect: &[
            Contains("fn boltffi_method_data_4demo7Profile12display_name"),
            Contains(
                "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustParam < Profile , { < Profile as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains(
                "< Profile as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (__boltffi_receiver)",
            ),
            Contains("__boltffi_receiver . display_name ()"),
            Lacks("into_packed"),
        ],
    },
    Case {
        name: "native_c_style_enum_expansion_emits_scalar_transport_traits",
        source: status!(),
        target: Native,
        expect: &[
            Contains(
                "impl :: boltffi :: __private :: crossing :: Crosses < Status > for Status { type As = :: boltffi :: __private :: crossing :: DirectEnum < Status > ; }",
            ),
            Contains("unsafe impl :: boltffi :: __private :: crossing :: Discriminated for Status"),
            Contains("type Discriminant = i32"),
            Contains("impl :: boltffi :: __private :: wire :: WireEncode for Status"),
            Contains("impl :: boltffi :: __private :: wire :: WireDecode for Status"),
            Contains("Status :: Ready as i32"),
            Contains("Status :: Failed as i32"),
            Contains("Some (Status :: Ready)"),
            Contains("Some (Status :: Failed)"),
            Contains(
                "< Self as :: boltffi :: __private :: crossing :: Discriminated > :: from_discriminant (value)",
            ),
            Contains("InvalidWireValue :: EnumTag"),
        ],
    },
    Case {
        name: "native_c_style_enum_expansion_emits_instance_method_wrapper",
        source: concat!(
            status!(),
            "#[data(impl)] impl Status { pub fn is_ready(&self) -> bool { matches!(self, Self::Ready) } }"
        ),
        target: Native,
        expect: &[
            Contains("fn boltffi_method_data_4demo6Status8is_ready"),
            Contains(
                "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustParam < Status , { < Status as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains(
                "< Status as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (__boltffi_receiver)",
            ),
            Contains("__boltffi_receiver . is_ready ()"),
        ],
    },
    Case {
        name: "native_scalar_enum_expansion_lends_a_mutable_receiver_through_its_crossing",
        source: S_REPLACE,
        target: Native,
        expect: &[
            Contains(
                "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustMutParam < Status , { < Status as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: KIND } >",
            ),
            Contains(
                "< Status as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: hold (__boltffi_receiver)",
            ),
            Contains(
                "< Status as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: borrow_mut (& mut ____boltffi_boltffi_receiver_storage) . replace ()",
            ),
            Contains(":: write_back (____boltffi_boltffi_receiver_storage , __boltffi_receiver)"),
        ],
    },
    Case {
        name: "wasm32_scalar_enum_expansion_lends_a_mutable_receiver_through_its_crossing",
        source: S_REPLACE,
        target: Wasm32,
        expect: &[
            Contains(
                "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustMutParam < Status , { < Status as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: KIND } >",
            ),
            Contains(
                "< Status as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: hold (__boltffi_receiver)",
            ),
            Contains(
                "< Status as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: borrow_mut (& mut ____boltffi_boltffi_receiver_storage) . replace ()",
            ),
            Contains(":: write_back (____boltffi_boltffi_receiver_storage , __boltffi_receiver)"),
            Lacks("receiver_out"),
        ],
    },
    Case {
        name: "native_c_style_enum_expansion_emits_static_method_wrapper",
        source: concat!(
            status!(),
            "#[data(impl)] impl Status { pub fn count() -> u32 { 2 } }"
        ),
        target: Native,
        expect: &[
            Contains("fn boltffi_method_data_4demo6Status5count"),
            Lacks("fn boltffi_init_data_demo_status_count"),
            Lacks("__boltffi_receiver"),
            Contains("Status :: count ()"),
        ],
    },
    Case {
        name: "native_c_style_enum_expansion_emits_initializer_wrapper",
        source: concat!(
            status!(),
            "#[data(impl)] impl Status { pub fn default_status() -> Self { Self::Ready } }"
        ),
        target: Native,
        expect: &[
            Contains("fn boltffi_init_data_4demo6Status14default_status"),
            Lacks("fn boltffi_method_data_demo_status_default_status"),
            Contains("Status :: default_status ()"),
            Contains(
                "-> :: boltffi :: __private :: crossing :: OutOfRustReturn < Status , { < Status as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
        ],
    },
    Case {
        name: "native_c_style_enum_expansion_emits_async_initializer_wrapper",
        source: S_LOAD,
        target: Native,
        expect: &[
            Contains("fn boltffi_init_data_4demo6Status4load"),
            Contains(
                ":: boltffi :: __private :: rustfuture :: rust_future_new (async move { Status :: load () . await })",
            ),
            Contains("fn boltffi_async_init_data_4demo6Status4load_poll"),
            Contains("fn boltffi_async_init_data_4demo6Status4load_complete"),
        ],
    },
    Case {
        name: "wasm_c_style_enum_expansion_emits_async_initializer_wrapper",
        source: S_LOAD,
        target: Wasm32,
        expect: &[
            Contains("fn boltffi_init_data_4demo6Status4load"),
            Contains(
                ":: boltffi :: __private :: rustfuture :: rust_future_new (async move { Status :: load () . await })",
            ),
            Contains("fn boltffi_async_init_data_4demo6Status4load_poll_sync"),
            Contains("fn boltffi_async_init_data_4demo6Status4load_complete"),
        ],
    },
    Case {
        name: "native_c_style_enum_method_returning_self_renders_concrete_enum_type",
        source: concat!(
            status!(),
            "#[data(impl)] impl Status { pub fn clone_status(&self) -> Self { Self::Ready } }"
        ),
        target: Native,
        expect: &[
            Contains("fn boltffi_method_data_4demo6Status12clone_status"),
            Contains(
                "-> :: boltffi :: __private :: crossing :: OutOfRustReturn < Status , { < Status as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains("__boltffi_receiver . clone_status ()"),
        ],
    },
    Case {
        name: "native_data_enum_expansion_emits_wire_traits_for_payload_variants",
        source: event!(),
        target: Native,
        expect: &[
            Contains(
                "impl :: boltffi :: __private :: crossing :: Crosses < Event > for Event { type As = :: boltffi :: __private :: crossing :: Encoded < Event , () > ; }",
            ),
            Contains("impl :: boltffi :: __private :: wire :: WireEncode for Event"),
            Contains("impl :: boltffi :: __private :: wire :: WireDecode for Event"),
            Contains("Event :: Empty => 4usize"),
            Contains("Event :: Count (__boltffi_payload0)"),
            Contains("Event :: Named { name }"),
            Contains("buffer [0 .. 4] . copy_from_slice (& (1i32 as i32) . to_le_bytes ())"),
            Contains("InvalidWireValue :: EnumTag"),
            Contains(
                "let (__boltffi_payload0 , __boltffi_payload0_used) = < u32 as :: boltffi :: __private :: wire :: WireDecode < _ >> :: decode_from",
            ),
            Contains(
                "let (name , __boltffi_name_used) = < :: std :: string :: String as :: boltffi :: __private :: wire :: WireDecode < _ >> :: decode_from",
            ),
        ],
    },
    Case {
        name: "native_data_enum_expansion_emits_encoded_instance_method_wrapper",
        source: concat!(
            event!(),
            "#[data(impl)] impl Event { pub fn label(&self) -> String { String::new() } }"
        ),
        target: Native,
        expect: &[
            Contains("fn boltffi_method_data_4demo5Event5label"),
            Contains(
                "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustParam < Event , { < Event as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains(
                "let __boltffi_receiver = unsafe { < Event as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (__boltffi_receiver) } ;",
            ),
            Lacks("____boltffi_boltffi_receiver_storage"),
            Contains("__boltffi_receiver . label ()"),
        ],
    },
    Case {
        name: "native_data_enum_expansion_lends_a_mutable_receiver_through_its_crossing",
        source: E_REPLACE,
        target: Native,
        expect: &[
            Contains(
                "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustMutParam < Event , { < Event as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: KIND } >",
            ),
            Contains(
                "< Event as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: hold (__boltffi_receiver)",
            ),
            Contains(
                "< Event as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: borrow_mut (& mut ____boltffi_boltffi_receiver_storage) . replace ()",
            ),
            Contains(":: write_back (____boltffi_boltffi_receiver_storage , __boltffi_receiver)"),
        ],
    },
    Case {
        name: "wasm32_data_enum_expansion_lends_a_mutable_receiver_through_its_crossing",
        source: E_REPLACE,
        target: Wasm32,
        expect: &[
            Contains(
                "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustMutParam < Event , { < Event as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: KIND } >",
            ),
            Contains(
                "< Event as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: hold (__boltffi_receiver)",
            ),
            Contains(
                "< Event as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: borrow_mut (& mut ____boltffi_boltffi_receiver_storage) . replace ()",
            ),
            Contains(":: write_back (____boltffi_boltffi_receiver_storage , __boltffi_receiver)"),
        ],
    },
    Case {
        name: "native_data_enum_expansion_emits_async_instance_method_wrapper",
        source: E_ALABEL,
        target: Native,
        expect: &[
            Contains("fn boltffi_method_data_4demo5Event5label"),
            Contains("fn boltffi_async_method_data_4demo5Event5label_poll"),
            Contains(":: boltffi :: __private :: rustfuture :: rust_future_new (async move"),
            Compiles,
        ],
    },
    Case {
        name: "wasm_data_enum_expansion_emits_async_instance_method_wrapper",
        source: E_ALABEL,
        target: Wasm32,
        expect: &[
            Contains("fn boltffi_method_data_4demo5Event5label"),
            Contains(
                "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustParam < Event , { < Event as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains(":: boltffi :: __private :: rustfuture :: rust_future_new (async move"),
            Contains("fn boltffi_async_method_data_4demo5Event5label_poll_sync"),
        ],
    },
    Case {
        name: "native_data_enum_expansion_emits_static_method_wrapper",
        source: concat!(
            event!(),
            "#[data(impl)] impl Event { pub fn kind_count() -> u32 { 3 } }"
        ),
        target: Native,
        expect: &[
            Contains("fn boltffi_method_data_4demo5Event10kind_count"),
            Lacks("fn boltffi_init_data_demo_event_kind_count"),
            Lacks("__boltffi_receiver"),
            Contains("Event :: kind_count ()"),
        ],
    },
    Case {
        name: "native_data_enum_expansion_emits_initializer_wrapper",
        source: E_EMPTY,
        target: Native,
        expect: &[
            Contains("fn boltffi_init_data_4demo5Event11empty_event"),
            Lacks("fn boltffi_method_data_demo_event_empty_event"),
            Contains("Event :: empty_event ()"),
            Contains(
                "fn boltffi_init_data_4demo5Event11empty_event () -> :: boltffi :: __private :: crossing :: OutOfRustReturn < Event , { < Event as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains(
                "< Event as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result)",
            ),
        ],
    },
    Case {
        name: "wasm_data_enum_expansion_emits_initializer_wrapper",
        source: E_EMPTY,
        target: Wasm32,
        expect: &[
            Contains(
                "fn boltffi_init_data_4demo5Event11empty_event () -> :: boltffi :: __private :: crossing :: OutOfRustReturn < Event , { < Event as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains("Event :: empty_event ()"),
            Contains(
                "< Event as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result) }",
            ),
            Lacks("into_packed"),
        ],
    },
    Case {
        name: "native_data_enum_expansion_emits_async_initializer_wrapper",
        source: concat!(
            event!(),
            "#[data(impl)] impl Event { pub async fn load() -> Self { Self::Empty } }"
        ),
        target: Native,
        expect: &[
            Contains("fn boltffi_init_data_4demo5Event4load"),
            Contains(
                ":: boltffi :: __private :: rustfuture :: rust_future_new (async move { Event :: load () . await })",
            ),
            Contains("fn boltffi_async_init_data_4demo5Event4load_poll"),
            Contains("fn boltffi_async_init_data_4demo5Event4load_complete"),
        ],
    },
];
