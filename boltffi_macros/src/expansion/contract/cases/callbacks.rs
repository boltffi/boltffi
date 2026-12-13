use crate::expansion::testing::{Case, Expect::*, Target::*, timestamp};
const BOXED_PARAM: &str =
    "#[export] pub trait Listener {} #[export] pub fn listen(listener: Box<dyn Listener>) {}";
const BOUNDED_PARAM: &str = "#[export] pub trait Listener {} #[export] pub fn listen(listener: Box<dyn Listener + Send>) { drop(listener); }";
const IMPL_PARAM: &str = "#[export] pub trait Listener { fn on_value(&self, value: u32) -> u32; } #[export] pub fn listen(listener: impl Listener) { let _ = listener.on_value(1); }";
const ASYNC_IMPL_PARAM: &str = "#[export] pub trait Listener { fn on_value(&self, value: u32) -> u32; } #[export] pub async fn listen(listener: impl Listener) -> u32 { listener.on_value(1) }";
const LISTENER: &str = "#[export] pub trait Listener { fn on_value(&self, value: u32) -> u32; }";
const BYTES_RETURNING: &str = "#[export] pub trait Listener { fn payload(&self) -> Vec<u8>; }";
const DIRECT_RETURNING: &str = "#[export] pub trait Listener { fn maybe_count(&self) -> Option<i32>; fn numbers(&self) -> Vec<i32>; }";
const BORROWED_STRING: &str = "#[export] pub trait Listener { fn on_name(&self, name: &str); }";
const BORROWED_U32: &str =
    "#[export] pub trait Listener { fn on_value(&self, value: &u32) -> u32; }";
const ASYNC_STRING: &str =
    "#[export] pub trait Listener { async fn on_event(&self, value: i32) -> String; }";
const ASYNC_DIRECT: &str = "#[export] pub trait Listener { async fn count(&self) -> u32; async fn maybe_count(&self) -> Option<i32>; async fn numbers(&self) -> Vec<i32>; }";
const ASYNC_CALLBACK_RETURNING: &str =
    "#[export] pub trait Listener { async fn listener(&self) -> impl Listener; }";
const ASYNC_FALLIBLE: &str = "#[export] pub trait Listener { async fn try_count(&self) -> Result<u32, String>; async fn try_numbers(&self) -> Result<Vec<u8>, String>; }";
const TYPED_FALLIBLE: &str = "#[error] pub enum Status { Ready, Done } #[export] pub trait Listener { fn load(&self) -> Result<u32, Status>; async fn load_async(&self) -> Result<u32, Status>; }";
const UNIT_FALLIBLE: &str = "#[export] pub trait Listener { fn run(&self) -> Result<(), String>; }";
const CLOSURE_TAKING: &str =
    "#[export] pub trait Listener { fn on_render(&self, callback: impl Fn(u32) -> u32); }";
const STRING_CLOSURE_TAKING: &str =
    "#[export] pub trait Listener { fn on_render(&self, callback: impl Fn(String) -> String); }";
const CLOSURE_RETURNING: &str =
    "#[export] pub trait Listener { fn make_handler(&self) -> impl Fn(u32) -> u32; }";
const BOXED_CLOSURE_RETURNING: &str =
    "#[export] pub trait Listener { fn make_handler(&self) -> Box<dyn Fn(u32) -> u32>; }";
const FALLIBLE_CALLBACK_RETURNING: &str =
    "#[export] pub trait Listener { fn listener(&self) -> Result<Box<dyn Listener>, String>; }";
const NULLABLE_ARC_PARAM: &str = "#[export] pub trait Listener {} #[export] pub fn maybe(listener: Option<std::sync::Arc<dyn Listener>>) -> u32 { listener.is_some() as u32 }";
const BOXED_RETURN: &str = "#[export] pub trait Listener {} #[export] pub fn make_listener() -> Box<dyn Listener> { unimplemented!() }";
const ARC_RETURN: &str = "#[export] pub trait Listener {} #[export] pub fn shared_listener() -> std::sync::Arc<dyn Listener> { unimplemented!() }";
const NULLABLE_ARC_RETURN: &str = "#[export] pub trait Listener {} #[export] pub fn maybe_listener() -> Option<std::sync::Arc<dyn Listener>> { None }";
const NULLABLE_BOXED_RETURN: &str = "#[export] pub trait Listener {} #[export] pub fn maybe_boxed_listener() -> Option<Box<dyn Listener>> { None }";
const RESULT_BOXED_RETURN: &str = "#[export] pub trait Listener {} #[export] pub fn try_make_listener() -> Result<Box<dyn Listener>, String> { unimplemented!() }";
const ASYNC_TRAIT_SRC: &str = "#[async_trait] #[export] pub trait Listener { async fn on_event(&self, value: i32) -> String; }";
pub const CASES: &[Case] = &[
    Case {
        name: "native_boxed_callback_param_expansion_recovers_boxed_trait_object",
        source: BOXED_PARAM,
        target: Native,
        expect: &[
            Contains(
                "# [unsafe (no_mangle)] pub unsafe extern \"C\" fn boltffi_function_4demo6listen (listener : :: boltffi :: __private :: CallbackHandle) -> :: boltffi :: __private :: FfiStatus {",
            ),
            Contains(
                "let __boltffi_listener_handle = listener ; if __boltffi_listener_handle . is_null () { :: boltffi :: __private :: set_last_error (concat ! (stringify ! (listener) , \": null callback handle\")) ; return :: boltffi :: __private :: FfiStatus :: INVALID_ARG ; } let listener : :: std :: boxed :: Box < dyn Listener > = unsafe { :: boltffi :: __private :: callback_box (Listener , __boltffi_listener_handle) as _ } ; self :: listen (listener) ; :: boltffi :: __private :: FfiStatus :: OK }",
            ),
        ],
    },
    Case {
        name: "native_bounded_callback_param_expansion_recovers_foreign_proxy",
        source: BOUNDED_PARAM,
        target: Native,
        expect: &[
            Contains("let listener : :: std :: boxed :: Box < dyn Listener + Send > = unsafe"),
            Contains(":: boltffi :: __private :: callback_box (Listener ,"),
            Compiles,
        ],
    },
    Case {
        name: "native_impl_trait_callback_param_expansion_recovers_foreign_proxy",
        source: IMPL_PARAM,
        target: Native,
        expect: &[
            Contains("listener : :: boltffi :: __private :: CallbackHandle"),
            Contains("let listener : _ = unsafe"),
            Contains(":: boltffi :: __private :: callback_box (Listener ,"),
            Contains("listen (listener)"),
            Compiles,
        ],
    },
    Case {
        name: "wasm_impl_trait_callback_param_expansion_recovers_foreign_proxy",
        source: IMPL_PARAM,
        target: Wasm32,
        expect: &[
            Contains("listener : u32"),
            Contains(":: boltffi :: __private :: CallbackHandle :: from_wasm_handle"),
            Contains("let listener : _ = unsafe"),
            Contains(":: boltffi :: __private :: callback_box (Listener ,"),
            Compiles,
        ],
    },
    Case {
        name: "native_async_impl_trait_callback_param_expansion_captures_foreign_proxy",
        source: ASYNC_IMPL_PARAM,
        target: Native,
        expect: &[
            Contains("listener : :: boltffi :: __private :: CallbackHandle"),
            Contains("let listener : _ = unsafe"),
            Contains(":: boltffi :: __private :: rustfuture :: rust_future_new (async move"),
            Contains("listen (listener) . await"),
            Compiles,
        ],
    },
    Case {
        name: "wasm_async_impl_trait_callback_param_expansion_captures_foreign_proxy",
        source: ASYNC_IMPL_PARAM,
        target: Wasm32,
        expect: &[
            Contains("listener : u32"),
            Contains(":: boltffi :: __private :: CallbackHandle :: from_wasm_handle"),
            Contains("let listener : _ = unsafe"),
            Contains(":: boltffi :: __private :: rustfuture :: rust_future_new (async move"),
            Contains("listen (listener) . await"),
            Compiles,
        ],
    },
    Case {
        name: "native_callback_trait_expansion_emits_vtable_and_local_handle_protocol",
        source: LISTENER,
        target: Native,
        expect: &[
            Contains("pub struct ListenerVTable"),
            Contains(
                "pub on_value : extern \"C\" fn (handle : u64 , :: boltffi :: __private :: crossing :: OutOfRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: IntoRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains(
                "< u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: lend (value)",
            ),
            Contains(
                "< u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return (",
            ),
            Contains(
                "< u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (",
            ),
            Contains("pub unsafe extern \"C\" fn boltffi_register_callback_4demo8Listener"),
            Contains("pub extern \"C\" fn boltffi_create_callback_4demo8Listener"),
            Contains("impl Listener for ForeignListener"),
            Contains("impl :: boltffi :: __private :: ArcFromCallbackHandle for dyn Listener"),
            Contains("pub fn __boltffi_local_4demo8Listener_handle"),
            Contains("static __BOLTFFI_LOCAL_LISTENER_VTABLE"),
        ],
    },
    Case {
        name: "wasm_callback_trait_expansion_emits_imports_and_local_registry_protocol",
        source: LISTENER,
        target: Wasm32,
        expect: &[
            Contains("fn __boltffi_callback_lifecycle_4demo8Listener_free (handle : u32)"),
            Contains("fn __boltffi_callback_lifecycle_4demo8Listener_clone (handle : u32) -> u32"),
            Contains(
                "fn __boltffi_callback_method_4demo8Listener8on_value (handle : u32 , __boltffi_arg0 : :: boltffi :: __private :: crossing :: OutOfRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: IntoRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains("pub extern \"C\" fn boltffi_create_callback_4demo8Listener"),
            Contains("impl Listener for ForeignListener"),
            Contains("pub struct LocalListener"),
            Contains("impl Listener for LocalListener"),
            Contains("if handle < 2147483648u32"),
            Contains("let handle = __boltffi_local_4demo8Listener_clone (handle)"),
            Contains(":: std :: sync :: Arc :: new (LocalListener { handle })"),
            Contains("Box :: new (LocalListener { handle })"),
            Contains("static __BOLTFFI_LOCAL_LISTENER_REGISTRY"),
            Contains("pub extern \"C\" fn __boltffi_local_4demo8Listener8on_value"),
            Contains("pub fn __boltffi_local_4demo8Listener_handle"),
            Contains(
                "impl Drop for LocalListener { fn drop (& mut self) { __boltffi_local_4demo8Listener_free (self . handle) ; } }",
            ),
        ],
    },
    Case {
        name: "wasm_callback_method_returning_bytes_returns_the_buffer_by_value",
        source: BYTES_RETURNING,
        target: Wasm32,
        expect: &[
            Contains(
                "fn __boltffi_callback_method_4demo8Listener7payload (handle : u32) -> :: boltffi :: __private :: crossing :: IntoRustReturn < :: std :: vec :: Vec < u8 > , { < :: std :: vec :: Vec < u8 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains(
                "let __boltffi_returned = unsafe { __boltffi_callback_method_4demo8Listener7payload (self . handle) } ; match unsafe { < :: std :: vec :: Vec < u8 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return (__boltffi_returned) }",
            ),
            Contains(
                "pub extern \"C\" fn __boltffi_local_4demo8Listener7payload (handle : u32) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < :: std :: vec :: Vec < u8 > , { < :: std :: vec :: Vec < u8 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains(
                "fn payload (& self) -> :: std :: vec :: Vec < u8 > { __boltffi_local_4demo8Listener_handle_lookup (self . handle) . payload () }",
            ),
            Lacks("WasmCallbackOutBuf"),
            Lacks("take_packed_bytes"),
        ],
    },
    Case {
        name: "native_callback_method_direct_returns_use_return_renderers",
        source: DIRECT_RETURNING,
        target: Native,
        expect: &[
            Contains(
                "pub maybe_count : extern \"C\" fn (handle : u64) -> :: boltffi :: __private :: crossing :: IntoRustReturn < :: core :: option :: Option < i32 > , { < :: core :: option :: Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains(
                "pub numbers : extern \"C\" fn (handle : u64) -> :: boltffi :: __private :: FfiBuf",
            ),
            Contains(
                "< :: core :: option :: Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return",
            ),
            Contains(
                "let __boltffi_result = callback . maybe_count () ; < :: core :: option :: Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result)",
            ),
            Contains(
                "let __boltffi_result = callback . numbers () ; < :: std :: vec :: Vec < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result)",
            ),
            Contains(
                ":: boltffi :: __private :: crossing :: DirectVec :: < i32 > :: receive_bytes (:: boltffi :: __private :: FfiSpan { ptr : __boltffi_returned . as_ptr () , len : __boltffi_returned . len () , })",
            ),
        ],
    },
    Case {
        name: "wasm_callback_method_direct_returns_use_return_renderers",
        source: DIRECT_RETURNING,
        target: Wasm32,
        expect: &[
            Contains(
                "fn __boltffi_callback_method_4demo8Listener11maybe_count (handle : u32) -> :: boltffi :: __private :: crossing :: IntoRustReturn < :: core :: option :: Option < i32 > , { < :: core :: option :: Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains(
                "fn __boltffi_callback_method_4demo8Listener7numbers (handle : u32) -> :: boltffi :: __private :: FfiBuf",
            ),
            Contains(
                "let __boltffi_returned = unsafe { __boltffi_callback_method_4demo8Listener11maybe_count (self . handle) } ; match unsafe { < :: core :: option :: Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return (__boltffi_returned) }",
            ),
            Contains(
                "pub extern \"C\" fn __boltffi_local_4demo8Listener11maybe_count (handle : u32) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < :: core :: option :: Option < i32 > , { < :: core :: option :: Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains(
                "pub extern \"C\" fn __boltffi_local_4demo8Listener7numbers (handle : u32) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < :: std :: vec :: Vec < i32 > , { < :: std :: vec :: Vec < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains(
                "let __boltffi_result = callback . numbers () ; < :: std :: vec :: Vec < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result)",
            ),
            Contains(
                ":: boltffi :: __private :: crossing :: DirectVec :: < i32 > :: receive_bytes (:: boltffi :: __private :: FfiSpan { ptr : __boltffi_returned . as_ptr () , len : __boltffi_returned . len () , })",
            ),
            Lacks("write_return_slot"),
            Lacks("take_return_slot_vec"),
        ],
    },
    Case {
        name: "native_callback_method_borrowed_string_param_encodes_reference",
        source: BORROWED_STRING,
        target: Native,
        expect: &[
            Contains("fn on_name (& self , name : & str)"),
            Contains(
                "pub on_name : extern \"C\" fn (handle : u64 , :: boltffi :: __private :: crossing :: OutOfRustRefParam < str , { < str as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: KIND } >)",
            ),
            Contains(
                "let __boltffi_name_lent = < str as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: lend (name) ;",
            ),
        ],
    },
    Case {
        name: "native_callback_method_borrowed_direct_scalar_param_passes_value",
        source: BORROWED_U32,
        target: Native,
        expect: &[
            Contains("fn on_value (& self , value : & u32) -> u32"),
            Contains(
                "let __boltffi_value_lent = < u32 as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: lend (value) ;",
            ),
            Contains(
                "(self . handle , < u32 as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: lent_param (& __boltffi_value_lent))",
            ),
        ],
    },
    Case {
        name: "native_async_callback_method_expansion_uses_completion_callback",
        source: ASYNC_STRING,
        target: Native,
        expect: &[
            Contains(
                "pub on_event : extern \"C\" fn (handle : u64 , :: boltffi :: __private :: crossing :: OutOfRustParam < i32 , { < i32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > , completion : :: boltffi :: __private :: AsyncCallback < :: boltffi :: __private :: crossing :: IntoRustReturn < :: std :: string :: String , { < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > , completion_data : * mut :: core :: ffi :: c_void)",
            ),
            Contains("async fn on_event (& self , value : i32) -> :: std :: string :: String"),
            Contains("__boltffi_completion_data"),
            Contains(
                "< :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return (__boltffi_returned)",
            ),
            Lacks("impl :: boltffi :: __private :: ArcFromCallbackHandle for dyn Listener"),
            Lacks("impl :: boltffi :: __private :: BoxFromCallbackHandle for dyn Listener"),
            Lacks("impl :: boltffi :: __private :: CallbackForeignType for dyn Listener"),
        ],
    },
    Case {
        name: "wasm_async_callback_method_expansion_uses_start_import_and_complete_export",
        source: ASYNC_STRING,
        target: Wasm32,
        expect: &[
            Contains(
                "fn __boltffi_callback_async_start_4demo8Listener8on_event (handle : u32 , request_id : u32 , __boltffi_arg0 : :: boltffi :: __private :: crossing :: OutOfRustParam < i32 , { < i32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >)",
            ),
            Contains(
                "pub unsafe extern \"C\" fn boltffi_callback_4demo8Listener8on_event_complete",
            ),
            Contains("AsyncCallbackRegistry :: current"),
            Contains("boltffi: foreign code returned a value Rust could not decode"),
            Lacks("pub struct LocalListener"),
            Lacks("impl :: boltffi :: __private :: ArcFromCallbackHandle for dyn Listener"),
            Lacks("impl :: boltffi :: __private :: BoxFromCallbackHandle for dyn Listener"),
            Lacks("impl :: boltffi :: __private :: CallbackForeignType for dyn Listener"),
        ],
    },
    Case {
        name: "native_async_callback_method_direct_returns_use_buffer_completion",
        source: ASYNC_DIRECT,
        target: Native,
        expect: &[
            Contains(
                "completion : :: boltffi :: __private :: AsyncCallback < :: boltffi :: __private :: FfiBuf >",
            ),
            Contains(
                "completion : :: boltffi :: __private :: AsyncCallback < :: boltffi :: __private :: crossing :: IntoRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >",
            ),
            Contains(
                "completion : :: boltffi :: __private :: AsyncCallback < :: boltffi :: __private :: crossing :: IntoRustReturn < :: core :: option :: Option < i32 > , { < :: core :: option :: Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >",
            ),
            Contains(
                "< :: core :: option :: Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return (__boltffi_returned)",
            ),
            Contains(
                ":: boltffi :: __private :: crossing :: DirectVec :: < i32 > :: receive_bytes (:: boltffi :: __private :: FfiSpan { ptr : __boltffi_returned . as_ptr () , len : __boltffi_returned . len () , })",
            ),
        ],
    },
    Case {
        name: "wasm_async_callback_method_direct_returns_use_completion_bytes",
        source: ASYNC_DIRECT,
        target: Wasm32,
        expect: &[
            Contains(
                "fn __boltffi_callback_async_start_4demo8Listener11maybe_count (handle : u32 , request_id : u32)",
            ),
            Contains(
                "fn __boltffi_callback_async_start_4demo8Listener5count (handle : u32 , request_id : u32)",
            ),
            Contains("wire :: decode :: < u32 , _ >"),
            Contains("wire :: decode :: < :: core :: option :: Option < i32 > , _ >"),
            Contains("__boltffi_completion . data . as_slice ()"),
            Contains(
                "receive_bytes (:: boltffi :: __private :: FfiSpan :: of (__boltffi_completion . data . as_slice ()))",
            ),
        ],
    },
    Case {
        name: "wasm_async_callback_method_callback_return_uses_completion_bytes",
        source: ASYNC_CALLBACK_RETURNING,
        target: Wasm32,
        expect: &[
            Contains(
                "fn __boltffi_callback_async_start_4demo8Listener8listener (handle : u32 , request_id : u32)",
            ),
            Contains("wire :: decode :: < u32 , _ >"),
            Contains("CallbackHandle :: from_wasm_handle"),
            Contains(":: boltffi :: __private :: callback_box (Listener ,"),
        ],
    },
    Case {
        name: "native_async_callback_method_result_return_settles_one_fallible_completion",
        source: ASYNC_FALLIBLE,
        target: Native,
        expect: &[
            Contains(
                "completion : :: boltffi :: __private :: AsyncCallback < :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: IntoRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > >",
            ),
            Contains(
                "completion : :: boltffi :: __private :: AsyncCallback < :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: IntoRustReturn < :: std :: vec :: Vec < u8 > , { < :: std :: vec :: Vec < u8 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > >",
            ),
            Contains(
                "async fn try_count (& self) -> :: core :: result :: Result < u32 , :: std :: string :: String >",
            ),
            Contains(
                "async fn try_numbers (& self) -> :: core :: result :: Result < :: std :: vec :: Vec < u8 > , :: std :: string :: String >",
            ),
            Contains(
                "ForeignCall :: < :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: IntoRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > > :: start",
            ),
            Contains("match __boltffi_returned . settle ()"),
            Contains(
                "Ok (Ok (__boltffi_returned)) => Ok (match unsafe { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return (__boltffi_returned) }",
            ),
            Contains(
                ":: boltffi :: __private :: wire :: decode :: < :: std :: string :: String , _ >",
            ),
            Lacks(":: boltffi :: __private :: wire :: decode :: < u32 , _ >"),
        ],
    },
    Case {
        name: "wasm_async_callback_method_result_return_decodes_completion_branch",
        source: ASYNC_FALLIBLE,
        target: Wasm32,
        expect: &[
            Contains(
                "fn __boltffi_callback_async_start_4demo8Listener9try_count (handle : u32 , request_id : u32)",
            ),
            Contains(
                "fn __boltffi_callback_async_start_4demo8Listener11try_numbers (handle : u32 , request_id : u32)",
            ),
            Contains(
                "async fn try_count (& self) -> :: core :: result :: Result < u32 , :: std :: string :: String >",
            ),
            Contains(
                "async fn try_numbers (& self) -> :: core :: result :: Result < :: std :: vec :: Vec < u8 > , :: std :: string :: String >",
            ),
            Contains("if __boltffi_completion . code . is_success ()"),
            Contains(
                ":: boltffi :: __private :: wire :: decode :: < u32 , _ > (__boltffi_completion . data . as_slice ())",
            ),
            Contains(
                ":: boltffi :: __private :: wire :: decode :: < :: std :: vec :: Vec < u8 > , _ > (__boltffi_completion . data . as_slice ())",
            ),
            Contains(
                ":: boltffi :: __private :: wire :: decode :: < :: std :: string :: String , _ > (__boltffi_completion . data . as_slice ())",
            ),
        ],
    },
    Case {
        name: "native_typed_callback_errors_restore_unexpected_error_conversion",
        source: TYPED_FALLIBLE,
        target: Native,
        expect: &[
            Count(":: boltffi :: __private :: callback_error ! (Status ,", 2),
            Contains("impl :: boltffi :: __private :: ClassifiedCallbackError for Status { }"),
        ],
    },
    Case {
        name: "wasm_typed_callback_errors_convert_unexpected_sync_and_async_errors",
        source: TYPED_FALLIBLE,
        target: Wasm32,
        expect: &[
            Count(":: boltffi :: __private :: callback_error ! (Status ,", 2),
            Contains(
                ":: boltffi :: __private :: UnexpectedFfiCallbackError :: new (\"async callback request was cancelled\" ,)",
            ),
            Contains("async callback request was cancelled"),
            Contains("AsyncCallbackCompletionCode :: Cancelled"),
        ],
    },
    Case {
        name: "wasm_callback_unit_result_settles_one_fallible_slot_on_both_sides",
        source: UNIT_FALLIBLE,
        target: Wasm32,
        expect: &[
            Contains(
                "fn __boltffi_callback_method_4demo8Listener3run (handle : u32) -> :: boltffi :: __private :: FfiFallible < () >",
            ),
            Contains(
                "pub extern \"C\" fn __boltffi_local_4demo8Listener3run (handle : u32) -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: OutOfRustReturn < () , { < () as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >",
            ),
            Contains(
                "fn run (& self) -> :: core :: result :: Result < () , :: std :: string :: String >",
            ),
            Contains("Ok (Ok (__boltffi_returned)) => Ok (())"),
            Contains(
                "fn run (& self) -> :: core :: result :: Result < () , :: std :: string :: String > { __boltffi_local_4demo8Listener_handle_lookup (self . handle) . run () }",
            ),
        ],
    },
    Case {
        name: "native_callback_method_closure_param_expansion_registers_closure",
        source: CLOSURE_TAKING,
        target: Native,
        expect: &[
            Contains("fn on_render (& self , callback : impl Fn (u32) -> u32)"),
            Contains("__boltffi_callback_call"),
            Contains("__boltffi_callback_context"),
            Contains("__boltffi_callback_release"),
            Contains("pub on_render : extern \"C\" fn"),
            Lacks("impl :: boltffi :: __private :: ArcFromCallbackHandle for dyn Listener"),
            Lacks("pub (crate) fn __boltffi_local_4demo8Listener_handle"),
        ],
    },
    Case {
        name: "native_callback_method_closure_param_expansion_encodes_closure_invocation",
        source: STRING_CLOSURE_TAKING,
        target: Native,
        expect: &[
            Contains(
                "fn on_render (& self , callback : impl Fn (:: std :: string :: String) -> :: std :: string :: String)",
            ),
            Contains(
                "extern \"C\" fn __boltffi_callback_call (__boltffi_context : * mut :: core :: ffi :: c_void , __boltffi_arg0 : :: boltffi :: __private :: crossing :: IntoRustParam < :: std :: string :: String , { < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < :: std :: string :: String , { < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains(
                "let __boltffi_arg0 = unsafe { < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (__boltffi_arg0) } ;",
            ),
            Contains(
                "< :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (",
            ),
            Lacks("impl :: boltffi :: __private :: ArcFromCallbackHandle for dyn Listener"),
        ],
    },
    Case {
        name: "wasm_callback_method_closure_param_expansion_encodes_closure_invocation",
        source: STRING_CLOSURE_TAKING,
        target: Wasm32,
        expect: &[
            Contains(
                "fn on_render (& self , callback : impl Fn (:: std :: string :: String) -> :: std :: string :: String)",
            ),
            Contains("pub unsafe extern \"C\" fn boltffi_closure_"),
            Contains(
                "(__boltffi_context : u32 , __boltffi_arg0 : :: boltffi :: __private :: crossing :: IntoRustParam < :: std :: string :: String , { < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < :: std :: string :: String , { < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains(
                "let __boltffi_arg0 = unsafe { < :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (__boltffi_arg0) } ;",
            ),
            Contains(
                "< :: std :: string :: String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (",
            ),
            Lacks("impl :: boltffi :: __private :: ArcFromCallbackHandle for dyn Listener"),
        ],
    },
    Case {
        name: "native_callback_method_closure_return_expansion_reads_native_registration",
        source: CLOSURE_RETURNING,
        target: Native,
        expect: &[
            Contains(
                "pub make_handler : extern \"C\" fn (handle : u64) -> :: boltffi :: __private :: FfiClosure < Option < unsafe extern \"C\" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: OutOfRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: IntoRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > , Option < :: boltffi :: __private :: FfiRelease >>",
            ),
            Contains("fn make_handler (& self) -> impl Fn (u32) -> u32"),
            Contains(
                "let __boltffi_closure_closure : :: boltffi :: __private :: FfiClosure < Option < unsafe extern \"C\" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: OutOfRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: IntoRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > , Option < :: boltffi :: __private :: FfiRelease >> = __boltffi_returned",
            ),
            Contains(
                "let __boltffi_returned = unsafe { ((* self . vtable) . make_handler) (self . handle) }",
            ),
            Contains(
                "let (__boltffi_closure_call , __boltffi_closure_owner) = __boltffi_closure_closure . into_owned ()",
            ),
        ],
    },
    Case {
        name: "wasm_callback_method_closure_return_expansion_reads_wasm_handle",
        source: CLOSURE_RETURNING,
        target: Wasm32,
        expect: &[
            Contains(
                "fn __boltffi_callback_method_4demo8Listener12make_handler (handle : u32) -> u32",
            ),
            Contains("fn make_handler (& self) -> impl Fn (u32) -> u32"),
            Contains(
                "let __boltffi_returned = unsafe { __boltffi_callback_method_4demo8Listener12make_handler (self . handle) } ; { let __boltffi_closure : u32 = __boltffi_returned",
            ),
            Contains("WasmCallbackOwner :: new (__boltffi_closure"),
            Lacks("__boltffi_return_out"),
        ],
    },
    Case {
        name: "native_callback_local_method_closure_return_expansion_writes_local_registration",
        source: BOXED_CLOSURE_RETURNING,
        target: Native,
        expect: &[
            Contains(
                "extern \"C\" fn __boltffi_local_4demo8Listener12make_handler (handle : u64) -> :: boltffi :: __private :: FfiClosure < Option < unsafe extern \"C\" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: IntoRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > , Option < :: boltffi :: __private :: FfiRelease >>",
            ),
            Contains(
                ":: boltffi :: __private :: FfiClosure :: present (:: boltffi :: __private :: FfiClosure :: new (",
            ),
        ],
    },
    Case {
        name: "native_callback_method_returning_callback_result_carries_handle_in_fallible_slot",
        source: FALLIBLE_CALLBACK_RETURNING,
        target: Native,
        expect: &[
            Contains(
                "pub listener : extern \"C\" fn (handle : u64) -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: CallbackHandle >",
            ),
            Contains("match __boltffi_returned . settle ()"),
            Contains("BoxFromCallbackHandle"),
            Contains(
                "Ok (Ok (__boltffi_returned)) => Ok (unsafe { :: boltffi :: __private :: callback_box (Listener , __boltffi_returned) as _ })",
            ),
            Contains(
                ":: boltffi :: __private :: FfiFallible :: succeeded (< dyn Listener as :: boltffi :: __private :: CallbackLocalHandle > :: local_callback_handle (:: std :: sync :: Arc :: from (__boltffi_success)))",
            ),
            Lacks("boltffi_create_callback_4demo8Listener (__boltffi_success)"),
        ],
    },
    Case {
        name: "native_callback_method_crosses_a_custom_as_its_representation",
        source: concat!(
            timestamp!(),
            "#[export] pub trait Listener { fn moved(&self, at: Timestamp) -> Timestamp; }"
        ),
        target: Native,
        expect: &[
            Contains(
                "pub moved : extern \"C\" fn (handle : u64 , :: boltffi :: __private :: crossing :: OutOfRustParam < Timestamp , { < Timestamp as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: IntoRustReturn < Timestamp , { < Timestamp as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >",
            ),
            Contains(
                "< Timestamp as :: boltffi :: __private :: crossing :: Crosses < _ >> :: lend (at)",
            ),
            Lacks("timestamp_into_ffi"),
            Lacks("timestamp_try_from_ffi"),
            Lacks("wire_encode"),
        ],
    },
    Case {
        name: "wasm_nullable_arc_callback_param_expansion_recovers_optional_shared_trait_object",
        source: NULLABLE_ARC_PARAM,
        target: Wasm32,
        expect: &[Contains(
            "# [unsafe (no_mangle)] pub unsafe extern \"C\" fn boltffi_function_4demo5maybe (listener : u32) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > { let __boltffi_listener_handle = :: boltffi :: __private :: CallbackHandle :: from_wasm_handle (listener) ; let listener : Option < :: std :: sync :: Arc < dyn Listener > > = if __boltffi_listener_handle . is_null () { None } else { Some (unsafe { :: boltffi :: __private :: callback_arc (Listener , __boltffi_listener_handle) as _ }) } ; let __boltffi_result = self :: maybe (listener) ; < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result) }",
        )],
    },
    Case {
        name: "native_boxed_callback_return_expansion_creates_callback_handle",
        source: BOXED_RETURN,
        target: Native,
        expect: &[
            Contains(
                "# [unsafe (no_mangle)] pub extern \"C\" fn boltffi_function_4demo13make_listener () -> :: boltffi :: __private :: CallbackHandle {",
            ),
            Contains(
                "let __boltffi_result = self :: make_listener () ; < dyn Listener as :: boltffi :: __private :: CallbackLocalHandle > :: local_callback_handle (:: std :: sync :: Arc :: from (__boltffi_result)) }",
            ),
        ],
    },
    Case {
        name: "native_arc_callback_return_expansion_reuses_shared_callback_handle",
        source: ARC_RETURN,
        target: Native,
        expect: &[
            Contains(
                "# [unsafe (no_mangle)] pub extern \"C\" fn boltffi_function_4demo15shared_listener () -> :: boltffi :: __private :: CallbackHandle {",
            ),
            Contains(
                "let __boltffi_result = self :: shared_listener () ; < dyn Listener as :: boltffi :: __private :: CallbackLocalHandle > :: local_callback_handle (__boltffi_result) }",
            ),
        ],
    },
    Case {
        name: "wasm_nullable_arc_callback_return_expansion_creates_optional_callback_handle",
        source: NULLABLE_ARC_RETURN,
        target: Wasm32,
        expect: &[Contains(
            "# [unsafe (no_mangle)] pub extern \"C\" fn boltffi_function_4demo14maybe_listener () -> u32 { let __boltffi_result = self :: maybe_listener () ; match __boltffi_result { :: core :: option :: Option :: Some (__boltffi_callback) => < dyn Listener as :: boltffi :: __private :: CallbackLocalHandle > :: local_callback_handle (__boltffi_callback) . handle () as u32 , :: core :: option :: Option :: None => 0 , } }",
        )],
    },
    Case {
        name: "wasm_nullable_boxed_callback_return_expansion_creates_optional_callback_handle",
        source: NULLABLE_BOXED_RETURN,
        target: Wasm32,
        expect: &[Contains(
            "# [unsafe (no_mangle)] pub extern \"C\" fn boltffi_function_4demo20maybe_boxed_listener () -> u32 { let __boltffi_result = self :: maybe_boxed_listener () ; match __boltffi_result { :: core :: option :: Option :: Some (__boltffi_callback) => < dyn Listener as :: boltffi :: __private :: CallbackLocalHandle > :: local_callback_handle (:: std :: sync :: Arc :: from (__boltffi_callback)) . handle () as u32 , :: core :: option :: Option :: None => 0 , } }",
        )],
    },
    Case {
        name: "native_result_boxed_callback_return_expansion_returns_handle_in_fallible_slot",
        source: RESULT_BOXED_RETURN,
        target: Native,
        expect: &[
            Contains(
                "# [unsafe (no_mangle)] pub extern \"C\" fn boltffi_function_4demo17try_make_listener () -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: CallbackHandle > {",
            ),
            Contains(
                "let __boltffi_result = self :: try_make_listener () ; match __boltffi_result { :: core :: result :: Result :: Ok (__boltffi_success) => { :: boltffi :: __private :: FfiFallible :: succeeded (< dyn Listener as :: boltffi :: __private :: CallbackLocalHandle > :: local_callback_handle (:: std :: sync :: Arc :: from (__boltffi_success))) } :: core :: result :: Result :: Err (__boltffi_error) => { :: boltffi :: __private :: FfiFallible :: failed (:: boltffi :: __private :: FfiBuf :: from_vec (:: boltffi :: __private :: wire :: WireEncode :: < _ > :: into_wire_bytes (__boltffi_error))) } } }",
            ),
        ],
    },
    Case {
        name: "native_async_trait_callback_method_expansion_uses_async_trait_attribute",
        source: ASYNC_TRAIT_SRC,
        target: Native,
        expect: &[Contains(
            "# [:: async_trait :: async_trait] impl Listener for ForeignListener",
        )],
    },
];
