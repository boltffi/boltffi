use crate::expansion::testing::{Case, Expect::*, Target::*};

const ANSWER: &str = r#"
    #[export]
    pub fn answer() -> u32 { 42 }
"#;

const ANSWER_WRAPPER: &str = r#"
    #[unsafe(no_mangle)]
    pub extern "C" fn boltffi_function_4demo6answer()
    -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
        let __boltffi_result = self::answer();
        <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
    }
"#;

const MAGIC: &str = r#"
    #[export]
    pub const MAGIC: &[u8] = b"ffi";
"#;

pub const CASES: &[Case] = &[
    Case {
        name: "native_inline_constant_expansion_emits_no_wrapper",
        source: "#[export] pub const ANSWER: u32 = 42;",
        target: Native,
        expect: &[Equals("")],
    },
    Case {
        name: "native_bytes_constant_expansion_emits_accessor",
        source: MAGIC,
        target: Native,
        expect: &[
            Compiles,
            Contains("fn boltffi_const_4demo5MAGIC"),
            Contains("let __boltffi_result = MAGIC ;"),
            Contains("FfiBuf :: wire_encode (& __boltffi_result)"),
        ],
    },
    Case {
        name: "wasm_bytes_constant_expansion_returns_the_buffer_by_value",
        source: MAGIC,
        target: Wasm32,
        expect: &[
            Compiles,
            Contains("fn boltffi_const_4demo5MAGIC"),
            Contains(") -> :: boltffi :: __private :: FfiBuf"),
            Contains("let __boltffi_result = MAGIC ;"),
            Lacks("into_packed"),
        ],
    },
    Case {
        name: "function_expansion_uses_exact_source_declaration",
        source: ANSWER,
        target: Native,
        expect: &[Equals(ANSWER_WRAPPER)],
    },
    Case {
        name: "wasm_function_expansion_uses_wasm_cfg",
        source: ANSWER,
        target: Wasm32,
        expect: &[Equals(ANSWER_WRAPPER), MatchesNative],
    },
    Case {
        name: "function_wrappers_compose_native_and_wasm_without_reemitting_source_item",
        source: ANSWER,
        target: Wasm32,
        expect: &[
            Count("pub fn answer", 0),
            Count("fn boltffi_function_4demo6answer", 1),
        ],
    },
    Case {
        name: "function_expansion_uses_private_source_visibility",
        source: "#[export] fn answer() -> u32 { 42 }",
        target: Native,
        expect: &[
            Contains("# [unsafe (no_mangle)] extern \"C\" fn boltffi_function_4demo6answer"),
            Lacks("pub extern"),
        ],
    },
    Case {
        name: "function_expansion_uses_restricted_source_visibility",
        source: "#[export] pub(crate) fn answer() -> u32 { 42 }",
        target: Native,
        expect: &[Contains(
            "pub (in crate) extern \"C\" fn boltffi_function_4demo6answer",
        )],
    },
];
