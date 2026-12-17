use crate::expansion::testing::{Case, Expect::*, Target::*, timestamp};

const CLOSURE_PARAM: &str =
    r##"#[export] pub fn apply(callback: impl Fn(u32) -> u32) -> u32 { callback(41) }"##;
const STRING_CLOSURE_PARAM: &str = r##"#[export] pub fn apply(callback: impl Fn(String) -> String) -> u32 { callback("x".to_string()).len() as u32 }"##;
const OPTIONAL_SCALAR_PARAM: &str = r##"#[export] pub fn apply(callback: impl Fn() -> Option<i32>) -> i32 { callback().unwrap_or_default() }"##;
const DIRECT_VECTOR_RETURN_PARAM: &str = r##"#[export] pub fn apply(callback: impl Fn() -> Vec<u32>) -> u32 { callback().into_iter().sum() }"##;
const DIRECT_VECTOR_ARGUMENT_PARAM: &str = r##"#[export] pub fn apply(callback: impl Fn(Vec<u32>) -> u32) -> u32 { callback(vec![1, 2, 3]) }"##;
const FALLIBLE_VOID_PARAM: &str = r##"#[export] pub fn apply(callback: impl Fn() -> Result<(), String>) { let _ = callback(); }"##;
const FALLIBLE_I32_PARAM: &str = r##"#[export] pub fn apply(callback: impl Fn() -> Result<i32, String>) { let _ = callback(); }"##;
const FALLIBLE_STRING_PARAM: &str = r##"#[export] pub fn apply(callback: impl Fn() -> Result<String, String>) { let _ = callback(); }"##;
const CLOSURE_RETURN: &str =
    r##"#[export] pub fn make_callback() -> impl Fn(u32) -> u32 { |value| value + 1 }"##;
const ASYNC_BOXED_CLOSURE_RETURN: &str = r##"#[export] pub async fn make_callback() -> Box<dyn Fn(u32) -> u32> { Box::new(|value| value + 1) }"##;
const RECORD_PARAM_CLOSURE_RETURN: &str = r##"#[data] #[repr(C)] #[derive(Clone, Copy)] pub struct Point { pub x: f64 } #[export] pub fn make_callback() -> impl Fn(Point) -> u32 { |point| point.x as u32 }"##;
const FUNCTION_POINTER_RETURN: &str = r##"#[export] pub fn make_callback() -> fn(u32) -> u32 { fn increment(value: u32) -> u32 { value + 1 } increment }"##;
const CLOSURE_PARAM_RETURN: &str = r##"#[export] pub fn make_runner() -> impl Fn(Box<dyn Fn(u32) -> u32>) -> u32 { |callback| callback(41) }"##;
const STRING_CLOSURE_RETURN: &str =
    r##"#[export] pub fn make_mapper() -> impl Fn(String) -> String { |value| value }"##;
const RESULT_CLOSURE_RETURN: &str = r##"#[export] pub fn try_make_callback() -> Result<impl Fn(u32) -> u32, String> { Ok(|value| value + 1) }"##;
const FALLIBLE_I32_RETURN: &str =
    r##"#[export] pub fn make_callback() -> impl Fn() -> Result<i32, String> { || Ok(7) }"##;
const FALLIBLE_STRING_RETURN: &str = r##"#[export] pub fn make_mapper() -> impl Fn() -> Result<String, String> { || Ok("x".to_string()) }"##;

pub const CASES: &[Case] = &[
    Case {
        name: "native_closure_param_expansion_builds_invoke_context_closure",
        source: CLOSURE_PARAM,
        target: Native,
        expect: &[Equals(
            r##"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_function_4demo5apply(
    __boltffi_callback_closure: ::boltffi::__private::FfiClosure<
        unsafe extern "C" fn(
            *mut ::core::ffi::c_void,
            ::boltffi::__private::crossing::OutOfRustParam<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
        ) -> ::boltffi::__private::crossing::IntoRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
    >
) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
    let (__boltffi_callback_call, __boltffi_callback_owner) =
        __boltffi_callback_closure.into_owned();
    let callback = move |__boltffi_arg0: u32| { {
        let __boltffi_returned = unsafe {
            let ____boltffi_boltffi_arg0_lent =
                <u32 as ::boltffi::__private::crossing::Crosses<_>>::lend(__boltffi_arg0);
            __boltffi_callback_call(
                __boltffi_callback_owner.context(),
                <u32 as ::boltffi::__private::crossing::Crosses<_>>::lent_param(&____boltffi_boltffi_arg0_lent)
            )
        };
        match unsafe {
            <u32 as ::boltffi::__private::crossing::Crosses<_>>::receive_return(__boltffi_returned)
        } {
            Ok(value) => value,
            Err(rejected) => {
                rejected.record("foreign return");
                panic!("boltffi: foreign code returned a value Rust rejected")
            }
        }
    } };
    let __boltffi_result = self::apply(callback);
    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
}
"##,
        )],
    },
    Case {
        name: "wasm_closure_param_expansion_builds_import_backed_closure",
        source: CLOSURE_PARAM,
        target: Wasm32,
        expect: &[Equals(
            r##"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_function_4demo5apply(callback: u32) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
    let __boltffi_callback_owner = (callback != 0).then(|| {
        ::boltffi::__private::WasmCallbackOwner::new(
            callback,
            __boltffi_callback_closure____closure__u32_to_u32_free
        )
    });
    #[link(wasm_import_module = "env")]
    unsafe extern "C" {
        fn __boltffi_callback_closure____closure__u32_to_u32_call(
            handle: u32,
            __boltffi_ffi_arg0: ::boltffi::__private::crossing::OutOfRustParam<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
        ) -> ::boltffi::__private::crossing::IntoRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }>;
        fn __boltffi_callback_closure____closure__u32_to_u32_free(handle: u32);
    }
    let Some(__boltffi_callback_owner) = __boltffi_callback_owner else {
        ::boltffi::__private::set_last_error(concat!(stringify!(callback), ": null closure handle"));
        return <u32 as ::boltffi::__private::crossing::Crosses<_>>::rejected_return();
    };
    let callback = move |__boltffi_arg0: u32| { {
        let __boltffi_returned = unsafe {
            let ____boltffi_boltffi_arg0_lent =
                <u32 as ::boltffi::__private::crossing::Crosses<_>>::lend(__boltffi_arg0);
            __boltffi_callback_closure____closure__u32_to_u32_call(
                __boltffi_callback_owner.handle(),
                <u32 as ::boltffi::__private::crossing::Crosses<_>>::lent_param(&____boltffi_boltffi_arg0_lent)
            )
        };
        match unsafe {
            <u32 as ::boltffi::__private::crossing::Crosses<_>>::receive_return(__boltffi_returned)
        } {
            Ok(value) => value,
            Err(rejected) => {
                rejected.record("foreign return");
                panic!("boltffi: foreign code returned a value Rust rejected")
            }
        }
    } };
    let __boltffi_result = self::apply(callback);
    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
}
"##,
        )],
    },
    Case {
        name: "native_closure_param_hands_a_custom_argument_over_as_its_representation",
        source: concat!(
            timestamp!(),
            r##"const _: () = assert!(<Timestamp as ::boltffi::__private::crossing::Crosses<_>>::KIND == <i64 as ::boltffi::__private::crossing::Crosses<_>>::KIND); #[export] pub fn apply(callback: impl Fn(Timestamp) -> u32) -> u32 { callback(Timestamp(7)) }"##
        ),
        target: Native,
        expect: &[
            Compiles,
            Contains(
                r##"< Timestamp as :: boltffi :: __private :: crossing :: Crosses < _ >> :: lend (__boltffi_arg0)"##,
            ),
            Lacks(r##"timestamp_into_ffi"##),
        ],
    },
    Case {
        name: "native_closure_return_receives_a_custom_argument_as_its_representation",
        source: concat!(
            timestamp!(),
            r##"impl Timestamp { fn year(&self) -> u32 { self.0 as u32 } } #[export] pub fn make_reader() -> impl Fn(Timestamp) -> u32 { |value| value.year() }"##
        ),
        target: Native,
        expect: &[
            Compiles,
            Contains(
                r##"__boltffi_arg0 : :: boltffi :: __private :: crossing :: IntoRustParam < Timestamp , { < Timestamp as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"##,
            ),
            Contains(
                r##"< Timestamp as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (__boltffi_arg0)"##,
            ),
            Lacks(r##"timestamp_try_from_ffi"##),
        ],
    },
    Case {
        name: "native_closure_param_expansion_decodes_encoded_invoke_return",
        source: STRING_CLOSURE_PARAM,
        target: Native,
        expect: &[
            Contains(
                r##"extern "C" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: OutOfRustParam < :: std :: string :: String , { < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: IntoRustReturn < :: std :: string :: String , { < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"##,
            ),
            Contains(
                r##"< :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: lend (__boltffi_arg0)"##,
            ),
            Contains(
                r##"< :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return ("##,
            ),
            Contains(r##"apply (callback)"##),
        ],
    },
    Case {
        name: "native_closure_param_receives_a_custom_invoke_return_as_its_representation",
        source: concat!(
            timestamp!(),
            r##"impl Timestamp { fn year(&self) -> u32 { self.0 as u32 } } #[export] pub fn apply(callback: impl Fn() -> Timestamp) -> u32 { callback().year() }"##
        ),
        target: Native,
        expect: &[
            Compiles,
            Contains(
                r##"let __boltffi_returned = unsafe { __boltffi_callback_call (__boltffi_callback_owner . context ()) } ;"##,
            ),
            Contains(
                r##"< Timestamp as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return (__boltffi_returned)"##,
            ),
            Lacks(r##"timestamp_try_from_ffi"##),
            Lacks(r##"wire :: decode"##),
        ],
    },
    Case {
        name: "native_closure_param_receives_a_fallible_custom_sequence_through_the_custom_codec",
        source: concat!(
            timestamp!(),
            r##"impl Timestamp { fn year(&self) -> u32 { self.0 as u32 } } #[export] pub fn apply(callback: impl Fn() -> Result<Vec<Timestamp>, String>) -> u32 { callback().map(|values| values.into_iter().map(|value| value.year()).sum()).unwrap_or_default() }"##
        ),
        target: Native,
        expect: &[
            Compiles,
            Contains(r##"match __boltffi_returned . settle ()"##),
            Contains(
                r##"< :: std :: vec :: Vec < Timestamp > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return (__boltffi_returned)"##,
            ),
            Lacks(r##"timestamp_try_from_ffi"##),
            Lacks(r##"Vec < i64 >"##),
        ],
    },
    Case {
        name: "wasm_closure_param_receives_a_fallible_custom_sequence_through_the_custom_codec",
        source: concat!(
            timestamp!(),
            r##"impl Timestamp { fn year(&self) -> u32 { self.0 as u32 } } #[export] pub fn apply(callback: impl Fn() -> Result<Vec<Timestamp>, String>) -> u32 { callback().map(|values| values.into_iter().map(|value| value.year()).sum()).unwrap_or_default() }"##
        ),
        target: Wasm32,
        expect: &[
            Contains(r##"match __boltffi_returned . settle ()"##),
            Contains(
                r##"< :: std :: vec :: Vec < Timestamp > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return (__boltffi_returned)"##,
            ),
            Lacks(r##"timestamp_try_from_ffi"##),
            Lacks(r##"Vec < i64 >"##),
            Lacks(r##"take_packed_bytes"##),
        ],
    },
    Case {
        name: "native_closure_param_receives_a_fallible_custom_invoke_return_as_its_representation",
        source: concat!(
            timestamp!(),
            r##"impl Timestamp { fn year(&self) -> u32 { self.0 as u32 } } #[export] pub fn apply(callback: impl Fn() -> Result<Timestamp, String>) -> u32 { callback().map(|value| value.year()).unwrap_or_default() }"##
        ),
        target: Native,
        expect: &[
            Compiles,
            Contains(
                r##":: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: IntoRustReturn < Timestamp , { < Timestamp as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >"##,
            ),
            Lacks(r##"timestamp_try_from_ffi"##),
        ],
    },
    Case {
        name: "wasm_closure_param_receives_a_fallible_custom_invoke_return_as_its_representation",
        source: concat!(
            timestamp!(),
            r##"impl Timestamp { fn year(&self) -> u32 { self.0 as u32 } } #[export] pub fn apply(callback: impl Fn() -> Result<Timestamp, String>) -> u32 { callback().map(|value| value.year()).unwrap_or_default() }"##
        ),
        target: Wasm32,
        expect: &[
            Contains(
                r##"-> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: IntoRustReturn < Timestamp , { < Timestamp as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >"##,
            ),
            Contains(
                r##"< Timestamp as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return (__boltffi_returned)"##,
            ),
            Lacks(r##"timestamp_try_from_ffi"##),
            Lacks(r##"wire :: decode :: < i64 , _ >"##),
            Lacks(r##"MaybeUninit"##),
        ],
    },
    Case {
        name: "native_async_function_hands_back_a_custom_as_its_representation",
        source: concat!(
            timestamp!(),
            r##"const _: () = assert!(<Timestamp as ::boltffi::__private::crossing::Crosses<_>>::KIND == <i64 as ::boltffi::__private::crossing::Crosses<_>>::KIND); #[export] pub async fn stamp() -> Timestamp { Timestamp(7) }"##
        ),
        target: Native,
        expect: &[
            Compiles,
            Contains(
                r##"< Timestamp as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return"##,
            ),
            Lacks(r##"timestamp_into_ffi"##),
        ],
    },
    Case {
        name: "wasm_closure_param_expansion_decodes_string_invoke_return_from_its_buffer",
        source: STRING_CLOSURE_PARAM,
        target: Wasm32,
        expect: &[
            Contains(
                r##"fn __boltffi_callback_closure____closure__string_to_string_call (handle : u32 , __boltffi_ffi_arg0 : :: boltffi :: __private :: crossing :: OutOfRustParam < :: std :: string :: String , { < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: IntoRustReturn < :: std :: string :: String , { < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"##,
            ),
            Contains(
                r##"__boltffi_callback_closure____closure__string_to_string_call (__boltffi_callback_owner . handle ()"##,
            ),
            Contains(
                r##"< :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return ("##,
            ),
            Lacks(r##"take_packed"##),
        ],
    },
    Case {
        name: "native_closure_param_expansion_receives_optional_scalar_return",
        source: OPTIONAL_SCALAR_PARAM,
        target: Native,
        expect: &[
            Contains(
                r##"extern "C" fn (* mut :: core :: ffi :: c_void) -> :: boltffi :: __private :: crossing :: IntoRustReturn < :: core :: option :: Option < i32 > , { < :: core :: option :: Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"##,
            ),
            Contains(
                r##"< :: core :: option :: Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return"##,
            ),
        ],
    },
    Case {
        name: "wasm_closure_param_expansion_decodes_optional_scalar_return",
        source: OPTIONAL_SCALAR_PARAM,
        target: Wasm32,
        expect: &[
            Contains(
                r##"fn __boltffi_callback_closure____closure__to_opt_i32_call (handle : u32) -> :: boltffi :: __private :: crossing :: IntoRustReturn < :: core :: option :: Option < i32 > , { < :: core :: option :: Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"##,
            ),
            Contains(
                r##"< :: core :: option :: Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return (__boltffi_returned)"##,
            ),
        ],
    },
    Case {
        name: "native_closure_param_expansion_decodes_direct_vector_return",
        source: DIRECT_VECTOR_RETURN_PARAM,
        target: Native,
        expect: &[
            Contains(
                r##"extern "C" fn (* mut :: core :: ffi :: c_void) -> :: boltffi :: __private :: FfiBuf"##,
            ),
            Contains(
                r##":: boltffi :: __private :: crossing :: DirectVec :: < u32 > :: receive_bytes (:: boltffi :: __private :: FfiSpan { ptr : __boltffi_returned . as_ptr () , len : __boltffi_returned . len () , })"##,
            ),
        ],
    },
    Case {
        name: "native_closure_param_expansion_passes_direct_vector_argument",
        source: DIRECT_VECTOR_ARGUMENT_PARAM,
        target: Native,
        expect: &[
            Contains(
                r##"extern "C" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: OutOfRustParam < :: std :: vec :: Vec < u32 > , { < :: std :: vec :: Vec < u32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: IntoRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"##,
            ),
            Contains(
                r##"let ____boltffi_boltffi_arg0_lent = < :: std :: vec :: Vec < u32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: lend (__boltffi_arg0) ;"##,
            ),
            Contains(
                r##"__boltffi_callback_call (__boltffi_callback_owner . context () , < :: std :: vec :: Vec < u32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: lent_param (& ____boltffi_boltffi_arg0_lent))"##,
            ),
        ],
    },
    Case {
        name: "wasm_closure_param_expansion_decodes_direct_vector_return",
        source: DIRECT_VECTOR_RETURN_PARAM,
        target: Wasm32,
        expect: &[
            Contains(
                r##"fn __boltffi_callback_closure____closure__to_vec_u32_call (handle : u32) -> :: boltffi :: __private :: FfiBuf"##,
            ),
            Contains(
                r##":: boltffi :: __private :: crossing :: DirectVec :: < u32 > :: receive_bytes (:: boltffi :: __private :: FfiSpan { ptr : __boltffi_returned . as_ptr () , len : __boltffi_returned . len () , })"##,
            ),
            Lacks(r##"take_return_slot_vec"##),
        ],
    },
    Case {
        name: "native_closure_param_expansion_returns_fallible_void_result",
        source: FALLIBLE_VOID_PARAM,
        target: Native,
        expect: &[
            Contains(r##"__boltffi_callback_call (__boltffi_callback_owner . context ())"##),
            Contains(
                r##"unsafe extern "C" fn (* mut :: core :: ffi :: c_void) -> :: boltffi :: __private :: FfiFallible < () >"##,
            ),
            Contains(
                r##"match __boltffi_returned . settle () { Ok (Ok (__boltffi_returned)) => Ok (())"##,
            ),
            Contains(
                r##":: boltffi :: __private :: wire :: decode :: < :: std :: string :: String , _ > (unsafe { __boltffi_error . as_byte_slice () })"##,
            ),
        ],
    },
    Case {
        name: "wasm_closure_param_expansion_returns_fallible_void_result",
        source: FALLIBLE_VOID_PARAM,
        target: Wasm32,
        expect: &[
            Contains(
                r##"fn __boltffi_callback_closure____closure__to_result_void_err_string_call (handle : u32) -> :: boltffi :: __private :: FfiFallible < () >"##,
            ),
            Contains(
                r##"__boltffi_callback_closure____closure__to_result_void_err_string_call (__boltffi_callback_owner . handle ())"##,
            ),
            Contains(r##"Ok (Ok (__boltffi_returned)) => Ok (())"##),
            Contains(
                r##":: boltffi :: __private :: wire :: decode :: < :: std :: string :: String , _ > (unsafe { __boltffi_error . as_byte_slice () })"##,
            ),
            Lacks(r##"take_packed_bytes"##),
        ],
    },
    Case {
        name: "native_closure_param_expansion_receives_fallible_direct_success_slot",
        source: FALLIBLE_I32_PARAM,
        target: Native,
        expect: &[
            Contains(
                r##"extern "C" fn (* mut :: core :: ffi :: c_void) -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: IntoRustReturn < i32 , { < i32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >"##,
            ),
            Contains(
                r##"Ok (Ok (__boltffi_returned)) => Ok (match unsafe { < i32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return (__boltffi_returned) }"##,
            ),
            Contains(
                r##":: boltffi :: __private :: wire :: decode :: < :: std :: string :: String , _ >"##,
            ),
        ],
    },
    Case {
        name: "wasm_closure_param_expansion_settles_fallible_encoded_success_from_one_slot",
        source: FALLIBLE_STRING_PARAM,
        target: Wasm32,
        expect: &[
            Contains(
                r##"fn __boltffi_callback_closure____closure__to_result_string_err_string_call (handle : u32) -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: IntoRustReturn < :: std :: string :: String , { < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >"##,
            ),
            Contains(r##"match __boltffi_returned . settle ()"##),
            Contains(
                r##"Ok (Ok (__boltffi_returned)) => Ok (match unsafe { < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return (__boltffi_returned) }"##,
            ),
            Contains(
                r##":: boltffi :: __private :: wire :: decode :: < :: std :: string :: String , _ > (unsafe { __boltffi_error . as_byte_slice () })"##,
            ),
            Lacks(r##"MaybeUninit"##),
            Lacks(r##"take_packed_bytes"##),
        ],
    },
    Case {
        name: "native_closure_return_expansion_writes_owned_context_out_pointer",
        source: CLOSURE_RETURN,
        target: Native,
        expect: &[
            Contains(
                r##"pub extern "C" fn boltffi_function_4demo13make_callback () -> :: boltffi :: __private :: FfiClosure < Option < unsafe extern "C" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: IntoRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > , Option < :: boltffi :: __private :: FfiRelease >>"##,
            ),
            Contains(
                r##":: boltffi :: __private :: FfiClosure :: present (:: boltffi :: __private :: FfiClosure :: new (__boltffi_make_callback_closure_call as unsafe extern "C" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: IntoRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > , __boltffi_closure_context , __boltffi_make_callback_closure_release) ,)"##,
            ),
        ],
    },
    Case {
        name: "wasm_closure_return_expansion_exports_call_free_and_returns_handle",
        source: CLOSURE_RETURN,
        target: Wasm32,
        expect: &[
            Contains(r##"pub extern "C" fn boltffi_function_4demo13make_callback () -> u32"##),
            Contains(
                r##"# [cfg (target_arch = "wasm32")] # [unsafe (no_mangle)] pub unsafe extern "C" fn boltffi_closure_function_4demo13make_callback_0_call (__boltffi_context : u32 , __boltffi_arg0 : :: boltffi :: __private :: crossing :: IntoRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"##,
            ),
            Contains(
                r##"# [cfg (target_arch = "wasm32")] # [unsafe (no_mangle)] pub unsafe extern "C" fn boltffi_closure_function_4demo13make_callback_0_free (__boltffi_context : u32)"##,
            ),
            Contains(
                r##"let __boltffi_result = self :: make_callback () ; Box :: into_raw (Box :: new (Box :: new (__boltffi_result) as Box < dyn Fn (u32) -> u32 + 'static >)) as usize as u32 }"##,
            ),
            Lacks(r##"__boltffi_return_out"##),
        ],
    },
    Case {
        name: "native_async_boxed_closure_return_expansion_writes_owned_context_out_pointer",
        source: ASYNC_BOXED_CLOSURE_RETURN,
        target: Native,
        expect: &[
            Contains(
                r##"pub unsafe extern "C" fn boltffi_async_function_4demo13make_callback_complete"##,
            ),
            Contains(
                r##"out_status : * mut :: boltffi :: __private :: FfiStatus ,) -> :: boltffi :: __private :: FfiClosure < Option < unsafe extern "C" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: IntoRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > , Option < :: boltffi :: __private :: FfiRelease >>"##,
            ),
            Contains(r##"__boltffi_make_callback_closure_call"##),
            Contains(r##":: boltffi :: __private :: FfiClosure :: absent ()"##),
        ],
    },
    Case {
        name: "wasm_async_boxed_closure_return_expansion_completes_with_the_wasm_handle",
        source: ASYNC_BOXED_CLOSURE_RETURN,
        target: Wasm32,
        expect: &[
            Contains(
                r##"pub unsafe extern "C" fn boltffi_async_function_4demo13make_callback_complete (handle : :: boltffi :: __private :: RustFutureHandle , out_status : * mut :: boltffi :: __private :: FfiStatus ,) -> u32"##,
            ),
            Contains(r##"boltffi_closure_"##),
            Contains(
                r##"Box :: into_raw (Box :: new (__boltffi_result as Box < dyn Fn (u32) -> u32 + 'static >)) as usize as u32"##,
            ),
            Contains(r##"* out_status = status ; } } 0u32"##),
            Lacks(r##"__boltffi_return_out"##),
        ],
    },
    Case {
        name: "wasm_closure_return_invoke_reads_direct_record_param_from_pointer",
        source: RECORD_PARAM_CLOSURE_RETURN,
        target: Wasm32,
        expect: &[
            Contains(
                r##"pub unsafe extern "C" fn boltffi_closure_function_4demo13make_callback_0_call (__boltffi_context : u32 , __boltffi_arg0 : :: boltffi :: __private :: crossing :: IntoRustParam < Point , { < Point as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"##,
            ),
            Contains(
                r##"let __boltffi_arg0 = unsafe { < Point as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (__boltffi_arg0) }"##,
            ),
        ],
    },
    Case {
        name: "native_function_pointer_closure_return_expansion_boxes_pointer_context",
        source: FUNCTION_POINTER_RETURN,
        target: Native,
        expect: &[
            Contains(
                r##"unsafe extern "C" fn __boltffi_make_callback_closure_call (__boltffi_context : * mut :: core :: ffi :: c_void , __boltffi_arg0 : :: boltffi :: __private :: crossing :: IntoRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"##,
            ),
            Contains(r##"Box :: new (__boltffi_result) as Box < dyn Fn (u32) -> u32 + 'static >"##),
            Contains(
                r##"-> :: boltffi :: __private :: FfiClosure < Option < unsafe extern "C" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: IntoRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > , Option < :: boltffi :: __private :: FfiRelease >>"##,
            ),
        ],
    },
    Case {
        name: "wasm_function_pointer_closure_return_expansion_boxes_pointer_context",
        source: FUNCTION_POINTER_RETURN,
        target: Wasm32,
        expect: &[
            Contains(
                r##"# [cfg (target_arch = "wasm32")] # [unsafe (no_mangle)] pub unsafe extern "C" fn boltffi_closure_function_4demo13make_callback_0_call (__boltffi_context : u32 , __boltffi_arg0 : :: boltffi :: __private :: crossing :: IntoRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"##,
            ),
            Contains(
                r##"pub extern "C" fn boltffi_function_4demo13make_callback () -> u32 { let __boltffi_result = self :: make_callback () ; Box :: into_raw (Box :: new (Box :: new (__boltffi_result) as Box < dyn Fn (u32) -> u32 + 'static >)) as usize as u32 }"##,
            ),
        ],
    },
    Case {
        name: "native_closure_return_invoke_accepts_closure_parameter",
        source: CLOSURE_PARAM_RETURN,
        target: Native,
        expect: &[
            Contains(
                r##"unsafe extern "C" fn __boltffi_make_runner_closure_call (__boltffi_context : * mut :: core :: ffi :: c_void , __boltffi_arg0_closure : :: boltffi :: __private :: FfiClosure < unsafe extern "C" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: OutOfRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: IntoRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"##,
            ),
            Contains(
                r##"let __boltffi_arg0 : :: std :: boxed :: Box < dyn Fn (u32) -> u32 > = Box :: new (move | __boltffi_arg0 : u32 |"##,
            ),
            Contains(
                r##"__boltffi_arg0_call (__boltffi_arg0_owner . context () , < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: lent_param (& ____boltffi_boltffi_arg0_lent))"##,
            ),
        ],
    },
    Case {
        name: "wasm_closure_return_invoke_accepts_closure_parameter",
        source: CLOSURE_PARAM_RETURN,
        target: Wasm32,
        expect: &[
            Contains(
                r##"pub unsafe extern "C" fn boltffi_closure_function_4demo11make_runner_0_call (__boltffi_context : u32 , __boltffi_arg0 : u32) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"##,
            ),
            Contains(
                r##"unsafe extern "C" { fn __boltffi_callback_closure____closure__u32_to_u32_call (handle : u32 , __boltffi_ffi_arg0 : :: boltffi :: __private :: crossing :: OutOfRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: IntoRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > ; fn __boltffi_callback_closure____closure__u32_to_u32_free (handle : u32) ; }"##,
            ),
            Contains(
                r##"__boltffi_callback_closure____closure__u32_to_u32_call (__boltffi_arg0_owner . handle () , < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: lent_param (& ____boltffi_boltffi_arg0_lent))"##,
            ),
        ],
    },
    Case {
        name: "native_encoded_closure_return_invoke_decodes_arg_and_returns_buffer",
        source: STRING_CLOSURE_RETURN,
        target: Native,
        expect: &[
            Contains(
                r##"unsafe extern "C" fn __boltffi_make_mapper_closure_call (__boltffi_context : * mut :: core :: ffi :: c_void , __boltffi_arg0 : :: boltffi :: __private :: crossing :: IntoRustParam < :: std :: string :: String , { < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < :: std :: string :: String , { < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"##,
            ),
            Contains(
                r##"let __boltffi_arg0 = unsafe { < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (__boltffi_arg0) } ;"##,
            ),
            Contains(
                r##"< :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return ("##,
            ),
        ],
    },
    Case {
        name: "native_closure_return_invoke_hands_back_a_custom_as_its_representation",
        source: concat!(
            timestamp!(),
            r##"impl Timestamp { fn now() -> Timestamp { Timestamp(7) } } #[export] pub fn make_clock() -> impl Fn() -> Timestamp { || Timestamp::now() }"##
        ),
        target: Native,
        expect: &[
            Contains(
                r##"fn __boltffi_make_clock_closure_call (__boltffi_context : * mut :: core :: ffi :: c_void ,) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < Timestamp , { < Timestamp as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"##,
            ),
            Contains(
                r##"< Timestamp as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return ("##,
            ),
            Lacks(r##"timestamp_into_ffi"##),
            Lacks(r##"wire_encode"##),
        ],
    },
    Case {
        name: "wasm_encoded_closure_return_invoke_decodes_arg_and_returns_buffer_by_value",
        source: STRING_CLOSURE_RETURN,
        target: Wasm32,
        expect: &[
            Contains(
                r##"# [cfg (target_arch = "wasm32")] # [unsafe (no_mangle)] pub unsafe extern "C" fn boltffi_closure_function_4demo11make_mapper_0_call (__boltffi_context : u32 , __boltffi_arg0 : :: boltffi :: __private :: crossing :: IntoRustParam < :: std :: string :: String , { < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < :: std :: string :: String , { < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"##,
            ),
            Contains(
                r##"let __boltffi_arg0 = unsafe { < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (__boltffi_arg0) } ;"##,
            ),
            Contains(
                r##"let __boltffi_result = __boltffi_closure (__boltffi_arg0) ; < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result)"##,
            ),
            Lacks(r##"into_packed"##),
        ],
    },
    Case {
        name: "native_result_closure_return_expansion_writes_closure_in_fallible_slot",
        source: RESULT_CLOSURE_RETURN,
        target: Native,
        expect: &[
            Contains(
                r##"pub extern "C" fn boltffi_function_4demo17try_make_callback () -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: FfiClosure < Option < unsafe extern "C" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: IntoRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > , Option < :: boltffi :: __private :: FfiRelease >> >"##,
            ),
            Contains(
                r##":: core :: result :: Result :: Ok (__boltffi_success) => { :: boltffi :: __private :: FfiFallible :: succeeded ({ let __boltffi_closure_context = Box :: into_raw (Box :: new (Box :: new (__boltffi_success) as Box < dyn Fn (u32) -> u32 + 'static >))"##,
            ),
            Contains(
                r##":: boltffi :: __private :: FfiClosure :: new (__boltffi_try_make_callback_closure_call as unsafe extern "C" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: IntoRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > , __boltffi_closure_context , __boltffi_try_make_callback_closure_release)"##,
            ),
            Contains(
                r##":: core :: result :: Result :: Err (__boltffi_error) => { :: boltffi :: __private :: FfiFallible :: failed (:: boltffi :: __private :: FfiBuf :: from_vec (:: boltffi :: __private :: wire :: WireEncode :: < _ > :: into_wire_bytes (__boltffi_error))) }"##,
            ),
        ],
    },
    Case {
        name: "native_closure_return_invoke_returns_fallible_direct_success_slot",
        source: FALLIBLE_I32_RETURN,
        target: Native,
        expect: &[
            Contains(
                r##"unsafe extern "C" fn __boltffi_make_callback_closure_call (__boltffi_context : * mut :: core :: ffi :: c_void ,) -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: OutOfRustReturn < i32 , { < i32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >"##,
            ),
            Contains(r##"let __boltffi_result = __boltffi_closure () ; match __boltffi_result"##),
            Contains(
                r##":: core :: result :: Result :: Ok (__boltffi_success) => { :: boltffi :: __private :: FfiFallible :: succeeded (< i32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_success)) }"##,
            ),
            Contains(
                r##":: core :: result :: Result :: Err (__boltffi_error) => { :: boltffi :: __private :: FfiFallible :: failed (:: boltffi :: __private :: FfiBuf :: from_vec (:: boltffi :: __private :: wire :: WireEncode :: < _ > :: into_wire_bytes (__boltffi_error))) }"##,
            ),
        ],
    },
    Case {
        name: "wasm_closure_return_invoke_returns_fallible_encoded_success_in_one_slot",
        source: FALLIBLE_STRING_RETURN,
        target: Wasm32,
        expect: &[
            Contains(
                r##"# [cfg (target_arch = "wasm32")] # [unsafe (no_mangle)] pub unsafe extern "C" fn boltffi_closure_function_4demo11make_mapper_0_call (__boltffi_context : u32 ,) -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: OutOfRustReturn < :: std :: string :: String , { < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >"##,
            ),
            Contains(r##"let __boltffi_result = __boltffi_closure () ; match __boltffi_result"##),
            Contains(
                r##":: core :: result :: Result :: Ok (__boltffi_success) => { :: boltffi :: __private :: FfiFallible :: succeeded (< :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_success)) }"##,
            ),
            Contains(
                r##":: core :: result :: Result :: Err (__boltffi_error) => { :: boltffi :: __private :: FfiFallible :: failed (:: boltffi :: __private :: FfiBuf :: from_vec (:: boltffi :: __private :: wire :: WireEncode :: < _ > :: into_wire_bytes (__boltffi_error))) }"##,
            ),
            Lacks(r##"__boltffi_success_out"##),
            Lacks(r##"into_packed"##),
        ],
    },
];
