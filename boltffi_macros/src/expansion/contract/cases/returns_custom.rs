use boltffi_ast::{
    CanonicalName, ConstExpr, ConstantDef, ConstantId, CustomTypeId, Path, SourceName, TypeExpr,
};
use proc_macro2::TokenStream;
use quote::quote;

use crate::expansion::testing::{
    self, Case, Expect::*, Target, Target::*, check_compiles, expand_contract, timestamp,
};

macro_rules! fallible {
    ($symbol:literal, $function:literal, $ok:literal) => {
        concat!(
            "# [unsafe (no_mangle)] pub extern \"C\" fn boltffi_function_4demo",
            $symbol,
            " () -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: OutOfRustReturn < ",
            $ok,
            " , { < ",
            $ok,
            " as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > { let __boltffi_result = self :: ",
            $function,
            " () ; match __boltffi_result { :: core :: result :: Result :: Ok (__boltffi_success) => { :: boltffi :: __private :: FfiFallible :: succeeded (< ",
            $ok,
            " as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_success)) } :: core :: result :: Result :: Err (__boltffi_error) => { :: boltffi :: __private :: FfiFallible :: failed (:: boltffi :: __private :: FfiBuf :: from_vec (:: boltffi :: __private :: wire :: WireEncode :: < _ > :: into_wire_bytes (__boltffi_error))) } } }"
        )
    };
}

macro_rules! plain {
    ($symbol:literal, $function:literal, $ty:literal) => {
        concat!(
            "# [unsafe (no_mangle)] pub extern \"C\" fn boltffi_function_4demo",
            $symbol,
            " () -> :: boltffi :: __private :: crossing :: OutOfRustReturn < ",
            $ty,
            " , { < ",
            $ty,
            " as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > { let __boltffi_result = self :: ",
            $function,
            " () ; < ",
            $ty,
            " as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result) }"
        )
    };
}

macro_rules! stamp_source {
    ($($item:literal),*) => {
        concat!(
            timestamp!(),
            "impl Timestamp { fn now() -> Self { Timestamp(7) } fn year(&self) -> u32 { self.0 as u32 } }",
            $($item),*
        )
    };
}

const YEAR: &str = stamp_source!(
    "const _: () = assert!(<Timestamp as ::boltffi::__private::crossing::Crosses<_>>::KIND == <i64 as ::boltffi::__private::crossing::Crosses<_>>::KIND);",
    "#[export] pub fn year(when: Timestamp) -> u32 { when.year() }"
);

const COUNT: &str = "#[export] pub fn maybe_count() -> Option<i32> { Some(7) }";

const NUMBERS: &str = "#[export] pub fn numbers() -> Vec<i32> { vec![1, 2, 3] }";

const GREET: &str = "#[export] pub fn greet() -> String { String::from(\"hello\") }";

const PAYLOAD: &str = "#[export] pub fn payload() -> Vec<u8> { vec![1, 2, 3] }";

const ORIGIN: &str = concat!(
    "#[data] #[repr(C)] #[derive(Clone, Copy)] pub struct Point { pub x: f64 }",
    "#[export] pub fn origin() -> Point { Point { x: 0.0 } }"
);

const COUNT_WRAPPER: &str = plain!(
    "11maybe_count",
    "maybe_count",
    ":: core :: option :: Option < i32 >"
);
const NUMBERS_WRAPPER: &str = plain!("7numbers", "numbers", ":: std :: vec :: Vec < i32 >");
const GREET_WRAPPER: &str = plain!("5greet", "greet", ":: std :: string :: String");
const PAYLOAD_WRAPPER: &str = plain!("7payload", "payload", ":: std :: vec :: Vec < u8 >");
const ORIGIN_WRAPPER: &str = plain!("6origin", "origin", "Point");

pub const CASES: &[Case] = &[
    Case {
        name: "native_custom_param_crosses_as_its_representation",
        source: YEAR,
        target: Native,
        expect: &[
            Equals(
                r#"
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo4year(
                    when: ::boltffi::__private::crossing::IntoRustParam<Timestamp, { <Timestamp as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let when = unsafe {
                        <Timestamp as ::boltffi::__private::crossing::Crosses<_>>::receive_param(when)
                    };
                    let when = match when {
                        Ok(value) => value,
                        Err(rejected) => {
                            rejected.record(stringify!(when));
                            return <u32 as ::boltffi::__private::crossing::Crosses<_>>::rejected_return();
                        }
                    };
                    let __boltffi_result = self::year(when);
                    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
                }
                "#,
            ),
            Compiles,
        ],
    },
    Case {
        name: "native_custom_tuple_param_decodes_through_the_custom_codec",
        source: stamp_source!(
            "#[export] pub fn tuple_year(value: (Timestamp, u32)) -> u32 { value.0.year() + value.1 }"
        ),
        target: Native,
        expect: &[
            Contains(
                "< (Timestamp , u32) as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param",
            ),
            Lacks("timestamp_try_from_ffi"),
            Compiles,
        ],
    },
    Case {
        name: "native_custom_map_param_decodes_through_the_custom_codec",
        source: stamp_source!(
            "use std::collections::HashMap;",
            "#[export] pub fn map_years(values: HashMap<String, Timestamp>) -> u32 { values.into_values().map(|value| value.year()).sum() }"
        ),
        target: Native,
        expect: &[
            Contains(
                "< :: std :: collections :: HashMap < :: std :: string :: String , Timestamp > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param",
            ),
            Lacks("timestamp_try_from_ffi"),
            Lacks("HashMap < String , i64 >"),
            Compiles,
        ],
    },
    Case {
        name: "native_custom_map_key_param_expansion_rejects_identity_losing_conversion",
        source: concat!(
            timestamp!(),
            "#[export] pub fn map_years(values: HashMap<Timestamp, u32>) -> u32 { values.into_values().sum() }"
        ),
        target: Native,
        expect: &[Rejects(
            "unsupported expansion: custom encoded map key @ Parameter(0)",
        )],
    },
    Case {
        name: "native_custom_map_key_return_expansion_rejects_identity_losing_conversion",
        source: concat!(
            timestamp!(),
            "#[export] pub fn map_years() -> HashMap<Timestamp, u32> { HashMap::new() }"
        ),
        target: Native,
        expect: &[Rejects(
            "unsupported expansion: custom encoded map key @ Return",
        )],
    },
    Case {
        name: "native_floating_point_map_key_param_expansion_rejects_generated_trait_failure",
        source: "#[export] pub fn sum_values(values: HashMap<f32, u32>) -> u32 { values.into_values().sum() }",
        target: Native,
        expect: &[Rejects(
            "a map key can't be `f32` or `f64`, since floats are not `Eq` or `Hash`; use an integer or `String` key @ Parameter(0)",
        )],
    },
    Case {
        name: "native_oversized_tuple_param_expansion_rejects_missing_runtime_wire_impl",
        source: "#[export] pub fn sum_tuple(values: (u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32)) -> u32 { values.0 }",
        target: Native,
        expect: &[Rejects(
            "unsupported expansion: encoded tuple arity @ Parameter(0)",
        )],
    },
    Case {
        name: "native_custom_return_crosses_as_its_representation",
        source: stamp_source!(
            "const _: () = assert!(<Timestamp as ::boltffi::__private::crossing::Crosses<_>>::KIND == <i64 as ::boltffi::__private::crossing::Crosses<_>>::KIND);",
            "#[export] pub fn stamp() -> Timestamp { Timestamp::now() }"
        ),
        target: Native,
        expect: &[
            Equals(
                r#"
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo5stamp() -> ::boltffi::__private::crossing::OutOfRustReturn<Timestamp, { <Timestamp as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_result = self::stamp();
                    <Timestamp as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
                }
                "#,
            ),
            Compiles,
        ],
    },
    Case {
        name: "native_custom_error_encodes_through_the_custom_codec",
        source: stamp_source!(
            "#[export] pub fn try_stamp() -> Result<u32, Timestamp> { Err(Timestamp::now()) }"
        ),
        target: Native,
        expect: &[
            Contains(
                "pub extern \"C\" fn boltffi_function_4demo9try_stamp () -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >",
            ),
            Contains(
                ":: core :: result :: Result :: Err (__boltffi_error) => { :: boltffi :: __private :: FfiFallible :: failed (:: boltffi :: __private :: FfiBuf :: from_vec (:: boltffi :: __private :: wire :: WireEncode :: < _ > :: into_wire_bytes (__boltffi_error))) }",
            ),
            Lacks("timestamp_into_ffi"),
            Compiles,
        ],
    },
    Case {
        name: "native_nested_custom_return_crosses_through_the_custom_codec",
        source: concat!(
            timestamp!(),
            "#[export] pub fn timeline() -> Vec<Option<Timestamp>> { Vec::new() }"
        ),
        target: Native,
        expect: &[
            Contains(
                "< :: std :: vec :: Vec < :: core :: option :: Option < Timestamp > > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return",
            ),
            Lacks("timestamp_into_ffi"),
            Compiles,
        ],
    },
    Case {
        name: "native_interned_strings_and_customs_cross_together",
        source: concat!(
            timestamp!(),
            r#"
            boltffi::interned_string_pool! {
                pub BrowserName {
                    Chrome = "Chrome",
                    Safari = "Safari",
                }
            }
            #[export]
            pub fn transform(
                browser: boltffi::InternedString<BrowserName>,
                nested: Option<Vec<boltffi::InternedString<BrowserName>>>,
                outcome: Result<boltffi::InternedString<BrowserName>, Timestamp>,
                values: std::collections::HashMap<boltffi::InternedString<BrowserName>, Timestamp>,
            ) -> Result<
                (
                    boltffi::InternedString<BrowserName>,
                    Option<Vec<boltffi::InternedString<BrowserName>>>,
                    std::collections::HashMap<boltffi::InternedString<BrowserName>, Timestamp>,
                ),
                Timestamp,
            > {
                match outcome {
                    Ok(_) => Ok((browser, nested, values)),
                    Err(error) => Err(error),
                }
            }
            "#
        ),
        target: Native,
        expect: &[
            Lacks("timestamp_into_ffi"),
            Lacks("timestamp_try_from_ffi"),
            Compiles,
        ],
    },
    Case {
        name: "wasm_borrowed_class_param_expansion_borrows_required_handle",
        source: concat!(
            "#[export] pub struct Engine;",
            "#[export] pub fn engine_id(engine: &Engine) -> u32 { 7 }"
        ),
        target: Wasm32,
        expect: &[Contains(
            "# [unsafe (no_mangle)] pub unsafe extern \"C\" fn boltffi_function_4demo9engine_id (engine : :: boltffi :: __private :: crossing :: IntoRustRefParam < Engine , { < Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > { let __boltffi_engine_storage = unsafe { < Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: hold (engine) } ; let __boltffi_engine_storage = match __boltffi_engine_storage { Ok (value) => value , Err (rejected) => { rejected . record (stringify ! (engine)) ; return < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return () ; } } ; let __boltffi_result = self :: engine_id (< Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: borrow (& __boltffi_engine_storage)) ; < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result) }",
        )],
    },
    Case {
        name: "native_result_class_string_expansion_returns_handle_in_fallible_slot",
        source: concat!(
            "#[export] pub struct Engine;",
            "#[export] pub fn try_open() -> Result<Engine, String> { Ok(Engine) }"
        ),
        target: Native,
        expect: &[Contains(fallible!("8try_open", "try_open", "Engine"))],
    },
    Case {
        name: "wasm_option_i32_param_expansion_decodes_nan_sentinel_scalar",
        source: "#[export] pub fn set_count(count: Option<i32>) {}",
        target: Wasm32,
        expect: &[Equals(
            r#"
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn boltffi_function_4demo9set_count(
                count: ::boltffi::__private::crossing::IntoRustParam<::core::option::Option<i32>, { <::core::option::Option<i32> as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
            ) -> ::boltffi::__private::FfiStatus {
                let count = unsafe {
                    <::core::option::Option<i32> as ::boltffi::__private::crossing::Crosses<_>>::receive_param(count)
                };
                let count = match count {
                    Ok(value) => value,
                    Err(rejected) => {
                        rejected.record(stringify!(count));
                        return ::boltffi::__private::FfiStatus::INVALID_ARG;
                    }
                };
                self::set_count(count);
                ::boltffi::__private::FfiStatus::OK
            }
            "#,
        )],
    },
    Case {
        name: "native_vec_u32_param_expansion_receives_one_span",
        source: "#[export] pub fn sum(values: Vec<u32>) -> u32 { values.into_iter().sum() }",
        target: Native,
        expect: &[Equals(
            r#"
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn boltffi_function_4demo3sum(
                values: ::boltffi::__private::crossing::IntoRustParam<::std::vec::Vec<u32>, { <::std::vec::Vec<u32> as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
            ) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                let values = unsafe {
                    <::std::vec::Vec<u32> as ::boltffi::__private::crossing::Crosses<_>>::receive_param(values)
                };
                let values = match values {
                    Ok(value) => value,
                    Err(rejected) => {
                        rejected.record(stringify!(values));
                        return <u32 as ::boltffi::__private::crossing::Crosses<_>>::rejected_return();
                    }
                };
                let __boltffi_result = self::sum(values);
                <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
            }
            "#,
        )],
    },
    Case {
        name: "native_vec_record_param_expansion_receives_one_span",
        source: concat!(
            "#[data] #[repr(C)] #[derive(Clone, Copy)] pub struct Point { pub x: f64 }",
            "#[export] pub fn count_points(points: Vec<Point>) -> u32 { points.len() as u32 }"
        ),
        target: Native,
        expect: &[Contains(
            "# [unsafe (no_mangle)] pub unsafe extern \"C\" fn boltffi_function_4demo12count_points (points : :: boltffi :: __private :: crossing :: IntoRustParam < :: std :: vec :: Vec < Point > , { < :: std :: vec :: Vec < Point > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > { let points = unsafe { < :: std :: vec :: Vec < Point > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (points) } ; let points = match points { Ok (value) => value , Err (rejected) => { rejected . record (stringify ! (points)) ; return < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return () ; } } ; let __boltffi_result = self :: count_points (points) ; < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result) }",
        )],
    },
    Case {
        name: "direct_record_return_expansion_packs_passable_output",
        source: ORIGIN,
        target: Native,
        expect: &[Contains(ORIGIN_WRAPPER)],
    },
    Case {
        name: "wasm_direct_record_return_expansion_returns_the_record_by_value",
        source: ORIGIN,
        target: Wasm32,
        expect: &[Contains(ORIGIN_WRAPPER)],
    },
    Case {
        name: "native_result_i32_string_expansion_returns_one_fallible_slot",
        source: "#[export] pub fn try_count() -> Result<i32, String> { Ok(7) }",
        target: Native,
        expect: &[Equals(fallible!("9try_count", "try_count", "i32"))],
    },
    Case {
        name: "wasm_result_unit_string_expansion_returns_a_unit_fallible_slot",
        source: "#[export] pub fn try_ping() -> Result<(), String> { Ok(()) }",
        target: Wasm32,
        expect: &[Equals(fallible!("8try_ping", "try_ping", "()"))],
    },
    Case {
        name: "wasm_result_string_string_expansion_returns_one_fallible_slot",
        source: "#[export] pub fn try_greet() -> Result<String, String> { Ok(String::from(\"hello\")) }",
        target: Wasm32,
        expect: &[Equals(fallible!(
            "9try_greet",
            "try_greet",
            ":: std :: string :: String"
        ))],
    },
    Case {
        name: "native_option_i32_return_expansion_returns_one_option_slot",
        source: COUNT,
        target: Native,
        expect: &[Equals(COUNT_WRAPPER)],
    },
    Case {
        name: "wasm_async_option_c_style_enum_return_crosses_as_the_enum_declares",
        source: concat!(
            "#[data] pub enum Status { Ready, Failed }",
            "#[export] pub async fn maybe_status() -> Option<Status> { Some(Status::Ready) }"
        ),
        target: Wasm32,
        expect: &[
            Contains(
                "< :: core :: option :: Option < Status > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result)",
            ),
            Contains(
                "impl :: boltffi :: __private :: crossing :: CrossesInOption < Status > for Status { type As = :: boltffi :: __private :: crossing :: OptionalEnum < Status > ; }",
            ),
        ],
    },
    Case {
        name: "wasm_option_i32_return_expansion_returns_nan_sentinel_scalar",
        source: COUNT,
        target: Wasm32,
        expect: &[Equals(COUNT_WRAPPER)],
    },
    Case {
        name: "wasm_option_f64_return_expansion_tracks_nan_presence",
        source: "#[export] pub fn maybe_ratio() -> Option<f64> { Some(7.0) }",
        target: Wasm32,
        expect: &[
            Contains(
                "extern \"C\" fn boltffi_function_4demo11maybe_ratio () -> :: boltffi :: __private :: crossing :: OutOfRustReturn < :: core :: option :: Option < f64 > , { < :: core :: option :: Option < f64 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains(
                "< :: core :: option :: Option < f64 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result)",
            ),
        ],
    },
    Case {
        name: "native_vec_i32_return_expansion_sends_direct_vector_buffer",
        source: NUMBERS,
        target: Native,
        expect: &[Equals(NUMBERS_WRAPPER)],
    },
    Case {
        name: "wasm_vec_i32_return_expansion_returns_the_vector_buffer_by_value",
        source: NUMBERS,
        target: Wasm32,
        expect: &[Equals(NUMBERS_WRAPPER)],
    },
    Case {
        name: "native_string_return_expansion_returns_buffer",
        source: GREET,
        target: Native,
        expect: &[Equals(GREET_WRAPPER)],
    },
    Case {
        name: "wasm_string_return_expansion_returns_the_buffer_by_value",
        source: GREET,
        target: Wasm32,
        expect: &[Equals(GREET_WRAPPER)],
    },
    Case {
        name: "native_bytes_return_expansion_keeps_wire_framing",
        source: PAYLOAD,
        target: Native,
        expect: &[Equals(PAYLOAD_WRAPPER)],
    },
    Case {
        name: "wasm_bytes_return_expansion_hands_back_the_buffer_unframed",
        source: PAYLOAD,
        target: Wasm32,
        expect: &[Equals(PAYLOAD_WRAPPER)],
    },
];

fn timestamp_contract(function: &str) -> boltffi_ast::SourceContract {
    testing::contract(&format!("{}{function}", timestamp!()), "demo").expect("fixture scans")
}

#[test]
fn native_custom_slice_constant_encodes_through_the_custom_codec() {
    let mut contract = timestamp_contract("");
    contract.constants.push(ConstantDef::new(
        ConstantId::new("demo::TIMES"),
        SourceName::new("TIMES", CanonicalName::single("TIMES")),
        TypeExpr::slice(TypeExpr::custom(
            CustomTypeId::new("demo::Timestamp"),
            Path::single("Timestamp"),
        )),
        ConstExpr::Raw("& []".to_owned()),
    ));

    let tokens = expand_contract(&contract, Native).expect("expanded constant");

    assert!(
        tokens
            .to_string()
            .contains("let __boltffi_result = TIMES ;")
    );
    assert!(!tokens.to_string().contains("timestamp_into_ffi"));
    check_compiles(
        Native,
        "native_custom_slice_constant",
        quote! {
            pub struct Timestamp(i64);
            pub fn timestamp_into_ffi(value: &Timestamp) -> i64 { value.0 }
            pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> { Ok(Timestamp(value)) }
            pub const TIMES: &[Timestamp] = &[];
            ::boltffi::custom_type!(
                Timestamp,
                remote = Timestamp,
                repr = i64,
                error = (),
                into_ffi = timestamp_into_ffi,
                try_from_ffi = timestamp_try_from_ffi,
            );
            #tokens
        },
    );
}

#[test]
fn function_expansion_invokes_source_name_spelling() {
    let mut contract = testing::contract("#[export] pub fn http_request() -> u32 { 42 }", "demo")
        .expect("fixture scans");
    contract.functions[0].name =
        SourceName::new("HTTPRequest", CanonicalName::single("http_request"));

    let tokens = expand_contract(&contract, Target::Native).expect("expanded function");

    let expected: TokenStream = r#"
        #[unsafe(no_mangle)]
        pub extern "C" fn boltffi_function_4demo12http_request()
        -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
            let __boltffi_result = self::HTTPRequest();
            <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
        }
    "#
    .parse()
    .expect("expected tokens parse");
    assert_eq!(testing::normalized(&tokens), testing::normalized(&expected));
}

#[test]
fn function_expansion_uses_source_parameter_name_spelling() {
    let mut contract = testing::contract(
        "#[export] pub fn syntax_payload(http_code: u32) -> u32 { http_code }",
        "demo",
    )
    .expect("fixture scans");
    contract.functions[0].parameters[0].name =
        SourceName::new("HTTPCode", CanonicalName::single("http_code"));

    let tokens = expand_contract(&contract, Target::Native).expect("expanded function");

    let expected: TokenStream = r#"
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn boltffi_function_4demo14syntax_payload(
            HTTPCode: ::boltffi::__private::crossing::IntoRustParam<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
        ) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
            let HTTPCode = unsafe {
                <u32 as ::boltffi::__private::crossing::Crosses<_>>::receive_param(HTTPCode)
            };
            let HTTPCode = match HTTPCode {
                Ok(value) => value,
                Err(rejected) => {
                    rejected.record(stringify!(HTTPCode));
                    return <u32 as ::boltffi::__private::crossing::Crosses<_>>::rejected_return();
                }
            };
            let __boltffi_result = self::syntax_payload(HTTPCode);
            <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
        }
    "#
    .parse()
    .expect("expected tokens parse");
    assert_eq!(testing::normalized(&tokens), testing::normalized(&expected));
}
