use crate::expansion::testing::{Case, Expect::*, Target::*, timestamp};

macro_rules! point {
    () => {
        "#[data] #[repr(C)] #[derive(Clone, Copy)] pub struct Point { pub x: f64 }"
    };
}

macro_rules! profile {
    () => {
        "#[data] #[derive(Clone)] pub struct Profile { pub name: String }"
    };
}

macro_rules! status {
    () => {
        "#[data] #[repr(i32)] #[derive(Clone, Copy)] pub enum Status { Ready = 0, Failed = 1 }"
    };
}

macro_rules! stream {
    ($prelude:expr, $name:literal, $item:ty) => {
        concat!(
            $prelude,
            "use std::sync::Arc; use boltffi::{EventSubscription, StreamProducer};
            #[export] pub struct Engine { producer: StreamProducer<",
            stringify!($item),
            "> }
            #[export] impl Engine {
                #[ffi_stream(item = ",
            stringify!($item),
            ")]
                pub fn ",
            $name,
            "(&self) -> Arc<EventSubscription<",
            stringify!($item),
            ">> { self.producer.subscribe() }
            }"
        )
    };
}

macro_rules! batch_request {
    ($item:literal) => {
        concat!(
            "request : :: boltffi :: __private :: crossing :: BatchRequest < ",
            $item,
            " , { < ",
            $item,
            " as :: boltffi :: __private :: crossing :: CrossesInStream < _ >> :: KIND } >"
        )
    };
}

macro_rules! pop_batch {
    ($item:literal) => {
        concat!(
            "< ",
            $item,
            " as :: boltffi :: __private :: crossing :: CrossesInStream < _ >> :: pop_batch (subscription , request)"
        )
    };
}

macro_rules! engine_crosses {
    () => {
        "< Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >>"
    };
}

macro_rules! timestamp_crosses {
    () => {
        "< Timestamp as :: boltffi :: __private :: crossing :: Crosses < _ >>"
    };
}

macro_rules! engine_with {
    ($members:literal) => {
        concat!(
            "#[export] pub struct Engine; #[export] impl Engine { ",
            $members,
            " }"
        )
    };
}

const ENGINE: &str = "#[export] pub struct Engine;";
const VALUES: &str = stream!("", "values", i32);
const PROFILES: &str = stream!(profile!(), "profiles", Profile);
const STAMP: &str = concat!(
    timestamp!(),
    "#[export] pub struct Engine; #[export] impl Engine { pub fn stamp(&self, when: Timestamp) -> Timestamp { when } }"
);
const REPLACE: &str = "
    #[export] pub trait Listener { fn on_value(&self, value: u32) -> u32; }
    #[export] pub struct Engine;
    #[export] impl Engine {
        pub fn replace(&self, listener: Box<dyn Listener>) -> Box<dyn Listener> { listener }
    }";

pub const CASES: &[Case] = &[
    Case {
        name: "native_class_expansion_emits_release_function",
        source: ENGINE,
        target: Native,
        expect: &[
            Contains("fn boltffi_release_class_4demo6Engine"),
            Contains("handle : u64"),
            Contains("if handle != 0"),
            Contains(
                ":: boltffi :: __private :: Instance :: < Engine > :: release (handle as usize as * mut :: boltffi :: __private :: Instance :: < Engine >)",
            ),
        ],
    },
    Case {
        name: "native_class_stream_expansion_emits_direct_batch_protocol",
        source: VALUES,
        target: Native,
        expect: &[
            Compiles,
            Contains("fn boltffi_stream_4demo6Engine6values_subscribe"),
            Contains("fn boltffi_stream_4demo6Engine6values_pop_batch"),
            Contains(") -> u64"),
            Contains("subscription_handle : u64"),
            Contains("callback : :: boltffi :: __private :: StreamContinuationCallback"),
            Contains("subscription . poll (callback_data , callback)"),
            Contains("Arc :: from_raw"),
            Contains(batch_request!("i32")),
            Contains(pop_batch!("i32")),
        ],
    },
    Case {
        name: "native_class_stream_expansion_emits_direct_record_batch_protocol",
        source: stream!(point!(), "points", Point),
        target: Native,
        expect: &[
            Compiles,
            Contains("subscription_handle : u64"),
            Contains(batch_request!("Point")),
            Contains(pop_batch!("Point")),
        ],
    },
    Case {
        name: "native_class_stream_expansion_packs_direct_enum_items",
        source: stream!(status!(), "statuses", Status),
        target: Native,
        expect: &[
            Compiles,
            Contains(batch_request!("Status")),
            Contains(pop_batch!("Status")),
        ],
    },
    Case {
        name: "native_class_stream_expansion_emits_encoded_batch_protocol",
        source: PROFILES,
        target: Native,
        expect: &[
            Compiles,
            Contains(batch_request!("Profile")),
            Contains(pop_batch!("Profile")),
        ],
    },
    Case {
        name: "native_class_stream_expansion_uses_owned_storage_for_str_items",
        source: stream!("", "lines", String),
        target: Native,
        expect: &[
            Compiles,
            Contains("EventSubscription < :: std :: string :: String >"),
        ],
    },
    Case {
        name: "native_class_stream_expansion_uses_owned_storage_for_slice_items",
        source: stream!("", "byte_chunks", Vec<u8>),
        target: Native,
        expect: &[
            Compiles,
            Contains("EventSubscription < :: std :: vec :: Vec < u8 > >"),
        ],
    },
    Case {
        name: "native_class_stream_expansion_emits_tuple_batches",
        source: stream!("", "points", (i32, String)),
        target: Native,
        expect: &[
            Compiles,
            Contains(batch_request!("(i32 , :: std :: string :: String)")),
            Contains(pop_batch!("(i32 , :: std :: string :: String)")),
        ],
    },
    Case {
        name: "native_class_stream_expansion_emits_map_batches",
        source: stream!("use std::collections::HashMap;", "counts", HashMap<String, u32>),
        target: Native,
        expect: &[
            Compiles,
            Contains("CrossesInStream < _ >> :: pop_batch (subscription , request)"),
        ],
    },
    Case {
        name: "native_class_stream_encodes_custom_items_through_their_codec",
        source: stream!(timestamp!(), "timestamps", Timestamp),
        target: Native,
        expect: &[Compiles, Lacks("timestamp_into_ffi")],
    },
    Case {
        name: "native_class_stream_encodes_custom_tuple_items_through_their_codec",
        source: stream!(timestamp!(), "events", (Timestamp, i32)),
        target: Native,
        expect: &[Compiles, Lacks("timestamp_into_ffi")],
    },
    Case {
        name: "native_class_stream_encodes_custom_map_items_through_their_codec",
        source: stream!(
            concat!("use std::collections::HashMap;", timestamp!()),
            "timeline",
            HashMap<String, Timestamp>
        ),
        target: Native,
        expect: &[Compiles, Lacks("timestamp_into_ffi")],
    },
    Case {
        name: "wasm_class_stream_expansion_returns_encoded_batches_by_value",
        source: PROFILES,
        target: Wasm32,
        expect: &[
            Compiles,
            Contains("fn boltffi_stream_4demo6Engine8profiles_pop_batch"),
            Contains("fn boltffi_stream_4demo6Engine8profiles_subscribe"),
            Contains("fn boltffi_stream_4demo6Engine8profiles_poll (subscription_handle : u32 ,)"),
            Contains("subscription . poll_wasm (subscription_handle)"),
            Lacks("StreamContinuationCallback"),
            Contains(") -> u32"),
            Contains("subscription_handle : u32"),
            Lacks("into_packed ()"),
            Contains(batch_request!("Profile")),
            Contains(pop_batch!("Profile")),
        ],
    },
    Case {
        name: "native_class_expansion_emits_initializer_and_static_method_wrappers",
        source: engine_with!("pub fn new(seed: u64) -> Self { Self } pub fn count() -> u32 { 1 }"),
        target: Native,
        expect: &[
            Contains("fn boltffi_init_class_4demo6Engine3new"),
            Contains("Engine :: new (seed)"),
            Contains("fn boltffi_method_class_4demo6Engine5count"),
            Contains("Engine :: count ()"),
            Contains("trait BoltFFIThreadSafe : Send + Sync"),
            Lacks("fn boltffi_init_class_demo_engine_count"),
        ],
    },
    Case {
        name: "native_class_expansion_emits_instance_method_wrapper",
        source: engine_with!("pub fn start(&self) {}"),
        target: Native,
        expect: &[
            Contains("fn boltffi_method_class_4demo6Engine5start"),
            Contains(
                "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustRefParam < Engine , { < Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: KIND } >",
            ),
            Contains(
                "< Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: hold (__boltffi_receiver)",
            ),
            Contains("rejected . record (stringify ! (__boltffi_receiver))"),
            Contains(":: borrow (& ____boltffi_boltffi_receiver_storage) . start ()"),
            Contains("trait BoltFFIThreadSafe : Send + Sync"),
            Contains("_assert :: < Engine > ()"),
        ],
    },
    Case {
        name: "native_single_threaded_class_expansion_omits_thread_safety_assertion",
        source: "#[export(single_threaded)] pub struct Engine; #[export] impl Engine { pub fn start(&mut self) {} }",
        target: Native,
        expect: &[
            Contains("fn boltffi_method_class_4demo6Engine5start"),
            Lacks("BoltFFIThreadSafe"),
        ],
    },
    Case {
        name: "native_class_method_returning_self_renders_concrete_class_type",
        source: engine_with!("pub fn clone_engine(&self) -> Self { Self }"),
        target: Native,
        expect: &[
            Contains("fn boltffi_method_class_4demo6Engine12clone_engine"),
            Contains(
                "< Engine as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result)",
            ),
            Lacks("< Self as"),
        ],
    },
    Case {
        name: "native_class_expansion_emits_async_instance_method_wrapper",
        source: engine_with!("pub async fn compute(&self) -> u32 { 7 }"),
        target: Native,
        expect: &[
            Compiles,
            Contains("fn boltffi_method_class_4demo6Engine7compute"),
            Contains("fn boltffi_async_method_class_4demo6Engine7compute_poll"),
            Contains("rust_future_new (async move"),
            Contains(
                "let ____boltffi_boltffi_receiver_storage = unsafe { < Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: retain (__boltffi_receiver) } ;",
            ),
            Contains(
                "< Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: borrow_retained (& ____boltffi_boltffi_receiver_storage) . compute () . await",
            ),
        ],
    },
    Case {
        name: "wasm_class_expansion_uses_wasm_handle_carrier",
        source: engine_with!("pub fn id(&self) -> u32 { 1 }"),
        target: Wasm32,
        expect: &[
            Contains("fn boltffi_release_class_4demo6Engine (handle : u32)"),
            Contains("fn boltffi_method_class_4demo6Engine2id"),
            Contains(
                "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustRefParam < Engine , { < Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: KIND } >",
            ),
            Contains(":: borrow (& ____boltffi_boltffi_receiver_storage) . id ()"),
        ],
    },
    Case {
        name: "native_class_initializer_with_closure_param_expands",
        source: engine_with!(
            "pub fn new(build: impl Fn(u32) -> u32) -> Self { let _ = build(1); Self }"
        ),
        target: Native,
        expect: &[
            Compiles,
            Contains("fn boltffi_init_class_4demo6Engine3new"),
            Contains("__boltffi_build_closure . into_owned ()"),
            Contains("Engine :: new (build)"),
        ],
    },
    Case {
        name: "native_class_method_returning_closure_expands",
        source: engine_with!("pub fn handler(&self) -> impl Fn(u32) -> u32 { |value| value + 1 }"),
        target: Native,
        expect: &[
            Contains(
                "fn boltffi_method_class_4demo6Engine7handler (__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustRefParam < Engine , { < Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: KIND } >) -> :: boltffi :: __private :: FfiClosure < Option < unsafe extern \"C\" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: IntoRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > , Option < :: boltffi :: __private :: FfiRelease >>",
            ),
            Contains("__boltffi_handler_closure_call"),
            Contains(
                "< Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: borrow (& ____boltffi_boltffi_receiver_storage) . handler ()",
            ),
        ],
    },
    Case {
        name: "native_class_method_with_callback_param_and_return_expands",
        source: REPLACE,
        target: Native,
        expect: &[
            Compiles,
            Contains("fn boltffi_method_class_4demo6Engine7replace"),
            Contains("BoxFromCallbackHandle"),
            Contains("pub struct ListenerVTable"),
            Contains("pub unsafe extern \"C\" fn boltffi_register_callback_4demo8Listener"),
            Contains("__boltffi_local_4demo8Listener_handle"),
            Contains(
                "< Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: borrow (& ____boltffi_boltffi_receiver_storage) . replace (listener)",
            ),
        ],
    },
    Case {
        name: "native_class_method_with_custom_param_and_return_expands",
        source: STAMP,
        target: Native,
        expect: &[
            Compiles,
            Contains("fn boltffi_method_class_4demo6Engine5stamp"),
            Contains(concat!(timestamp_crosses!(), " :: receive_param (when)")),
            Contains(concat!(timestamp_crosses!(), " :: send_return")),
            Contains(concat!(
                engine_crosses!(),
                " :: borrow (& ____boltffi_boltffi_receiver_storage) . stamp (when)"
            )),
            Lacks("timestamp_into_ffi"),
            Lacks("timestamp_try_from_ffi"),
            Lacks("wire_encode"),
        ],
    },
    Case {
        name: "wasm_class_method_with_custom_param_and_return_expands",
        source: STAMP,
        target: Wasm32,
        expect: &[
            Compiles,
            Contains("fn boltffi_method_class_4demo6Engine5stamp"),
            Contains(concat!(timestamp_crosses!(), " :: receive_param (when)")),
            Contains(concat!(timestamp_crosses!(), " :: send_return")),
            Contains(concat!(
                engine_crosses!(),
                " :: borrow (& ____boltffi_boltffi_receiver_storage) . stamp (when)"
            )),
            Lacks("timestamp_into_ffi"),
            Lacks("timestamp_try_from_ffi"),
            Lacks("wire_encode"),
        ],
    },
    Case {
        name: "native_class_result_self_initializer_expands",
        source: engine_with!("pub fn try_new() -> Result<Self, String> { Ok(Self) }"),
        target: Native,
        expect: &[
            Contains(
                "fn boltffi_init_class_4demo6Engine7try_new () -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: OutOfRustReturn < Engine , { < Engine as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >",
            ),
            Contains("let __boltffi_result = Engine :: try_new () ;"),
            Contains(
                ":: core :: result :: Result :: Ok (__boltffi_success) => { :: boltffi :: __private :: FfiFallible :: succeeded (< Engine as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_success)) }",
            ),
        ],
    },
    Case {
        name: "native_class_method_returning_nullable_self_expands",
        source: engine_with!("pub fn maybe_self(&self) -> Option<Self> { None }"),
        target: Native,
        expect: &[
            Contains("fn boltffi_method_class_4demo6Engine10maybe_self"),
            Contains(
                "-> :: boltffi :: __private :: crossing :: OutOfRustReturn < :: core :: option :: Option < Engine > , { < :: core :: option :: Option < Engine > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains(
                "< :: core :: option :: Option < Engine > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result)",
            ),
        ],
    },
];
