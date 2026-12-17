use crate::expansion::testing::{Case, Expect::*, Target::*};

const DIRECT_NORM: &str = r##"
#[data]
#[repr(C)]
pub struct Point { pub x: f64 }
#[export]
pub fn norm(point: Point) -> f64 {
    point.x
}
"##;

const MUTABLE_SHIFT: &str = r##"
#[data]
#[repr(C)]
pub struct Point { pub x: f64 }
#[export]
pub fn shift(point: &mut Point) -> f64 {
    point.x += 1.0;
    point.x
}
"##;

const ENCODED_SCORE: &str = r##"
#[data]
pub struct Profile { pub name: String }
#[export]
pub fn name_score(profile: Profile) -> u32 {
    profile.name.len() as u32
}
"##;

const MUTABLE_RENAME: &str = r##"
#[data]
pub struct Profile { pub name: String }
#[export]
pub fn rename(profile: &mut Profile) -> u32 {
    profile.name.len() as u32
}
"##;

const OPEN_ENGINE: &str = r##"
#[export]
pub struct Engine;
#[export]
pub fn open(engine: Engine) -> Option<Engine> {
    Some(engine)
}
"##;

const ASYNC_ENGINE_ID: &str = r##"
#[export]
pub struct Engine;
#[export]
pub async fn engine_id(engine: &Engine) -> u32 {
    7
}
"##;

const ASYNC_BORROWED_COMPILE: &str = r##"
#[export]
pub struct Engine;
impl Engine {
    pub fn id(&self) -> u32 {
        7
    }
}
#[export]
pub async fn engine_id(engine: &Engine) -> u32 {
    engine.id()
}
"##;

const ASYNC_MUT_ENGINE: &str = r##"
#[export(single_threaded)]
pub struct Engine;
#[export]
pub async fn engine_id(engine: &mut Engine) -> u32 {
    7
}
"##;

const ASYNC_OPTION_ENGINE: &str = r##"
#[export]
pub struct Engine;
#[export]
pub async fn engine_id(engine: &Option<Engine>) -> u32 {
    7
}
"##;

const RETAINED_HANDLE: &str = r##"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_function_4demo9engine_id(
    engine: ::boltffi::__private::crossing::IntoRustRefParam<
        Engine,
        { <Engine as ::boltffi::__private::crossing::CrossesByRef<_>>::KIND }
    >
) -> ::boltffi::__private::RustFutureHandle {
    let __boltffi_engine_storage = unsafe {
        <Engine as ::boltffi::__private::crossing::CrossesByRef<_>>::retain(engine)
    };
    let __boltffi_engine_storage = match __boltffi_engine_storage {
        Ok(value) => value,
        Err(rejected) => {
            rejected.record(stringify!(engine));
            return ::boltffi::__private::rustfuture::rust_future_invalid_arg::<u32>();
        }
    };
    ::boltffi::__private::rustfuture::rust_future_new(async move {
        self::engine_id(
            <Engine as ::boltffi::__private::crossing::CrossesByRef<_>>::borrow_retained(
                &__boltffi_engine_storage
            )
        )
        .await
    })
}
"##;

pub const CASES: &[Case] = &[
    Case {
        name: "async_borrowed_class_param_expansion_retains_required_handle",
        source: ASYNC_ENGINE_ID,
        target: Native,
        expect: &[Includes(RETAINED_HANDLE)],
    },
    Case {
        name: "direct_record_param_expansion_unpacks_passable_input",
        source: DIRECT_NORM,
        target: Native,
        expect: &[Includes(
            r##"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_function_4demo4norm(
    point: ::boltffi::__private::crossing::IntoRustParam<Point, { <Point as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
) -> ::boltffi::__private::crossing::OutOfRustReturn<f64, { <f64 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
    let point = unsafe {
        <Point as ::boltffi::__private::crossing::Crosses<_>>::receive_param(
            point
        )
    };
    let point = match point {
        Ok(value) => value,
        Err(rejected) => {
            rejected.record(stringify!(point));
            return < f64 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return () ;
        }
    };
    let __boltffi_result = self::norm(point);
    <f64 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
        __boltffi_result
    )
}
"##,
        )],
    },
    Case {
        name: "wasm_direct_record_param_expansion_reads_writer_pointer",
        source: DIRECT_NORM,
        target: Wasm32,
        expect: &[Includes(
            r##"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_function_4demo4norm(
    point: ::boltffi::__private::crossing::IntoRustParam<Point, { <Point as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
) -> ::boltffi::__private::crossing::OutOfRustReturn<f64, { <f64 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
    let point = unsafe {
        <Point as ::boltffi::__private::crossing::Crosses<_>>::receive_param(
            point
        )
    };
    let point = match point {
        Ok(value) => value,
        Err(rejected) => {
            rejected.record(stringify!(point));
            return < f64 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return () ;
        }
    };
    let __boltffi_result = self::norm(point);
    <f64 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
        __boltffi_result
    )
}
"##,
        )],
    },
    Case {
        name: "mutable_direct_record_param_expansion_passes_mutable_local",
        source: MUTABLE_SHIFT,
        target: Native,
        expect: &[Includes(
            r##"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_function_4demo5shift(
    point: ::boltffi::__private::crossing::IntoRustMutParam<Point, { <Point as ::boltffi::__private::crossing::CrossesByMut<_>>::KIND }>
) -> ::boltffi::__private::crossing::OutOfRustReturn<f64, { <f64 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
    let __boltffi_point_storage = unsafe {
        <Point as ::boltffi::__private::crossing::CrossesByMut<_>>::hold(point)
    };
    let mut __boltffi_point_storage = match __boltffi_point_storage {
        Ok(value) => value,
        Err(rejected) => {
            rejected.record(stringify!(point));
            return < f64 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return () ;
        }
    };
    let __boltffi_result = self::shift(<Point as ::boltffi::__private::crossing::CrossesByMut<_>>::borrow_mut(&mut __boltffi_point_storage));
    unsafe {
        <Point as ::boltffi::__private::crossing::CrossesByMut<_>>::write_back(
            __boltffi_point_storage,
            point
        )
    };
    <f64 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
        __boltffi_result
    )
}
"##,
        )],
    },
    Case {
        name: "wasm_mutable_direct_record_param_expansion_writes_mutated_value_back",
        source: MUTABLE_SHIFT,
        target: Wasm32,
        expect: &[Includes(
            r##"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_function_4demo5shift(
    point: ::boltffi::__private::crossing::IntoRustMutParam<Point, { <Point as ::boltffi::__private::crossing::CrossesByMut<_>>::KIND }>
) -> ::boltffi::__private::crossing::OutOfRustReturn<f64, { <f64 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
    let __boltffi_point_storage = unsafe {
        <Point as ::boltffi::__private::crossing::CrossesByMut<_>>::hold(point)
    };
    let mut __boltffi_point_storage = match __boltffi_point_storage {
        Ok(value) => value,
        Err(rejected) => {
            rejected.record(stringify!(point));
            return < f64 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return () ;
        }
    };
    let __boltffi_result = self::shift(<Point as ::boltffi::__private::crossing::CrossesByMut<_>>::borrow_mut(&mut __boltffi_point_storage));
    unsafe {
        <Point as ::boltffi::__private::crossing::CrossesByMut<_>>::write_back(
            __boltffi_point_storage,
            point
        )
    };
    <f64 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
        __boltffi_result
    )
}
"##,
        )],
    },
    Case {
        name: "native_encoded_record_param_expansion_returns_on_decode_failure",
        source: ENCODED_SCORE,
        target: Native,
        expect: &[Includes(
            r##"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_function_4demo10name_score(
    profile: ::boltffi::__private::crossing::IntoRustParam<Profile, { <Profile as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
    let profile = unsafe {
        <Profile as ::boltffi::__private::crossing::Crosses<_>>::receive_param(
            profile
        )
    };
    let profile = match profile {
        Ok(value) => value,
        Err(rejected) => {
            rejected.record(stringify!(profile));
            return < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return () ;
        }
    };
    let __boltffi_result = self::name_score(profile);
    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
        __boltffi_result
    )
}
"##,
        )],
    },
    Case {
        name: "native_mutable_encoded_record_param_expansion_reads_and_replaces_one_writeback",
        source: MUTABLE_RENAME,
        target: Native,
        expect: &[Includes(
            r##"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_function_4demo6rename(profile: ::boltffi::__private::crossing::IntoRustMutParam<Profile, { <Profile as ::boltffi::__private::crossing::CrossesByMut<_>>::KIND }>) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
    let __boltffi_profile_storage = unsafe {
        <Profile as ::boltffi::__private::crossing::CrossesByMut<_>>::hold(profile)
    };
    let mut __boltffi_profile_storage = match __boltffi_profile_storage {
        Ok(value) => value, Err(rejected) => {
            rejected.record(stringify!(profile));
            return<u32 as ::boltffi::__private::crossing::Crosses<_>>::rejected_return();
        }
    };
    let __boltffi_result = self::rename(<Profile as ::boltffi::__private::crossing::CrossesByMut<_>>::borrow_mut(&mut __boltffi_profile_storage));
    unsafe {
        <Profile as ::boltffi::__private::crossing::CrossesByMut<_>>::write_back(__boltffi_profile_storage, profile)
    };
    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
}
"##,
        )],
    },
    Case {
        name: "native_class_param_expansion_consumes_required_handle_and_returns_nullable_handle",
        source: OPEN_ENGINE,
        target: Native,
        expect: &[Includes(
            r##"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_function_4demo4open(
    engine: ::boltffi::__private::crossing::IntoRustParam<Engine, { <Engine as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
) -> ::boltffi::__private::crossing::OutOfRustReturn<::core::option::Option<Engine>, { <::core::option::Option<Engine> as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
    let engine = unsafe {
        <Engine as ::boltffi::__private::crossing::Crosses<_>>::receive_param(
            engine
        )
    };
    let engine = match engine {
        Ok(value) => value,
        Err(rejected) => {
            rejected.record(stringify!(engine));
            return <::core::option::Option<Engine> as ::boltffi::__private::crossing::Crosses<_>>::rejected_return();
        }
    };
    let __boltffi_result = self::open(engine);
    <::core::option::Option<Engine> as ::boltffi::__private::crossing::Crosses<_>>::send_return(
        __boltffi_result
    )
}
"##,
        )],
    },
    Case {
        name: "native_mutable_byte_vec_param_expansion_reads_and_replaces_one_writeback",
        source: r##"
#[export]
pub fn grow(bytes: &mut Vec<u8>) {}
"##,
        target: Native,
        expect: &[Equals(
            r##"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_function_4demo4grow(bytes: ::boltffi::__private::crossing::IntoRustMutParam<::std::vec::Vec<u8>, { <::std::vec::Vec<u8> as ::boltffi::__private::crossing::CrossesByMut<_>>::KIND }>) -> ::boltffi::__private::FfiStatus {
    let __boltffi_bytes_storage = unsafe {
        <::std::vec::Vec<u8> as ::boltffi::__private::crossing::CrossesByMut<_>>::hold(bytes)
    };
    let mut __boltffi_bytes_storage = match __boltffi_bytes_storage {
        Ok(value) => value, Err(rejected) => {
            rejected.record(stringify!(bytes));
            return ::boltffi::__private::FfiStatus::INVALID_ARG;
        }
    };
    self::grow(<::std::vec::Vec<u8> as ::boltffi::__private::crossing::CrossesByMut<_>>::borrow_mut(&mut __boltffi_bytes_storage));
    unsafe {
        <::std::vec::Vec<u8> as ::boltffi::__private::crossing::CrossesByMut<_>>::write_back(__boltffi_bytes_storage, bytes)
    };
    ::boltffi::__private::FfiStatus::OK
}
"##,
        )],
    },
    Case {
        name: "native_async_function_expansion_exports_poll_handle_lifecycle",
        source: r##"
#[export]
pub async fn answer() -> u32 {
    42
}
"##,
        target: Native,
        expect: &[Equals(
            r##"
#[unsafe(no_mangle)]
pub extern "C" fn boltffi_function_4demo6answer() -> ::boltffi::__private::RustFutureHandle {
    ::boltffi::__private::rustfuture::rust_future_new(async move {
        self::answer().await
    })
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_async_function_4demo6answer_poll(
    handle: ::boltffi::__private::RustFutureHandle,
    callback_data: u64,
    callback: ::boltffi::__private::RustFutureContinuationCallback,
) -> i8 {
    unsafe {
        ::boltffi::__private::rustfuture::rust_future_poll::<u32>(
            handle,
            callback,
            callback_data
        )
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_async_function_4demo6answer_complete(
    handle: ::boltffi::__private::RustFutureHandle,
    out_status: *mut ::boltffi::__private::FfiStatus,
) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
    match unsafe { ::boltffi::__private::rustfuture::rust_future_complete::<u32>(handle) } {
        Ok(__boltffi_result) => {
            if !out_status.is_null() {
                unsafe {
                    *out_status = ::boltffi::__private::FfiStatus::OK;
                }
            }
            <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
        }
        Err(status) => {
            if !out_status.is_null() {
                unsafe {
                    *out_status = status;
                }
            }
            <u32 as ::boltffi::__private::crossing::Crosses<_>>::rejected_return()
        }
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_async_function_4demo6answer_panic_message(
    handle: ::boltffi::__private::RustFutureHandle,
) -> ::boltffi::__private::FfiBuf {
    match unsafe { ::boltffi::__private::rustfuture::rust_future_panic_message::<u32>(handle) } {
        Some(message) => ::boltffi::__private::FfiBuf::wire_encode(&message),
        None => ::boltffi::__private::FfiBuf::empty(),
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_async_function_4demo6answer_cancel(
    handle: ::boltffi::__private::RustFutureHandle
) {
    unsafe {
        ::boltffi::__private::rustfuture::rust_future_cancel::<u32>(handle)
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_async_function_4demo6answer_free(
    handle: ::boltffi::__private::RustFutureHandle
) {
    unsafe {
        ::boltffi::__private::rustfuture::rust_future_free::<u32>(handle)
    }
}
"##,
        )],
    },
    Case {
        name: "native_async_encoded_return_expansion_completes_with_encoded_value",
        source: r##"
#[export]
pub async fn greet() -> String {
    String::from("hello")
}
"##,
        target: Native,
        expect: &[Equals(
            r##"
#[unsafe(no_mangle)]
pub extern "C" fn boltffi_function_4demo5greet() -> ::boltffi::__private::RustFutureHandle {
    ::boltffi::__private::rustfuture::rust_future_new(async move {
        self::greet().await
    })
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_async_function_4demo5greet_poll(
    handle: ::boltffi::__private::RustFutureHandle,
    callback_data: u64,
    callback: ::boltffi::__private::RustFutureContinuationCallback,
) -> i8 {
    unsafe {
        ::boltffi::__private::rustfuture::rust_future_poll::<::std::string::String>(
            handle,
            callback,
            callback_data
        )
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_async_function_4demo5greet_complete(
    handle: ::boltffi::__private::RustFutureHandle,
    out_status: *mut ::boltffi::__private::FfiStatus,
) -> ::boltffi::__private::crossing::OutOfRustReturn<::std::string::String, { <::std::string::String as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
    match unsafe { ::boltffi::__private::rustfuture::rust_future_complete::<::std::string::String>(handle) } {
        Ok(__boltffi_result) => {
            if !out_status.is_null() {
                unsafe {
                    *out_status = ::boltffi::__private::FfiStatus::OK;
                }
            }
            <::std::string::String as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
        }
        Err(status) => {
            if !out_status.is_null() {
                unsafe {
                    *out_status = status;
                }
            }
            <::std::string::String as ::boltffi::__private::crossing::Crosses<_>>::rejected_return()
        }
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_async_function_4demo5greet_panic_message(
    handle: ::boltffi::__private::RustFutureHandle,
) -> ::boltffi::__private::FfiBuf {
    match unsafe { ::boltffi::__private::rustfuture::rust_future_panic_message::<::std::string::String>(handle) } {
        Some(message) => ::boltffi::__private::FfiBuf::wire_encode(&message),
        None => ::boltffi::__private::FfiBuf::empty(),
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_async_function_4demo5greet_cancel(
    handle: ::boltffi::__private::RustFutureHandle
) {
    unsafe {
        ::boltffi::__private::rustfuture::rust_future_cancel::<::std::string::String>(handle)
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_async_function_4demo5greet_free(
    handle: ::boltffi::__private::RustFutureHandle
) {
    unsafe {
        ::boltffi::__private::rustfuture::rust_future_free::<::std::string::String>(handle)
    }
}
"##,
        )],
    },
    Case {
        name: "native_async_result_expansion_completes_with_one_fallible_slot",
        source: r##"
#[export]
pub async fn try_count() -> Result<i32, String> {
    Ok(7)
}
"##,
        target: Native,
        expect: &[Equals(
            r##"
# [unsafe (no_mangle)] pub extern "C" fn boltffi_function_4demo9try_count () -> :: boltffi :: __private :: RustFutureHandle {
:: boltffi :: __private :: rustfuture :: rust_future_new (async move {
self :: try_count () . await }) }
# [unsafe (no_mangle)] pub unsafe extern "C" fn boltffi_async_function_4demo9try_count_poll (handle : :: boltffi :: __private :: RustFutureHandle , callback_data : u64 , callback : :: boltffi :: __private :: RustFutureContinuationCallback ,) -> i8 {
unsafe {
:: boltffi :: __private :: rustfuture :: rust_future_poll :: < ::core::result::Result < i32 , ::std::string::String > > (handle , callback , callback_data) }
} # [unsafe (no_mangle)] pub unsafe extern "C" fn boltffi_async_function_4demo9try_count_complete (handle : :: boltffi :: __private :: RustFutureHandle , out_status : * mut :: boltffi :: __private :: FfiStatus ,) -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: OutOfRustReturn < i32 , {
< i32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND }
> > {
match unsafe {
:: boltffi :: __private :: rustfuture :: rust_future_complete :: < ::core::result::Result < i32 , ::std::string::String > > (handle) }
{
Ok (__boltffi_result) => {
if ! out_status . is_null () {
unsafe {
* out_status = :: boltffi :: __private :: FfiStatus :: OK ;
} }
match __boltffi_result {
:: core :: result :: Result :: Ok (__boltffi_success) => {
:: boltffi :: __private :: FfiFallible :: succeeded (< i32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_success)) }
:: core :: result :: Result :: Err (__boltffi_error) => {
:: boltffi :: __private :: FfiFallible :: failed (:: boltffi :: __private :: FfiBuf :: from_vec (:: boltffi :: __private :: wire :: WireEncode :: < _ > :: into_wire_bytes (__boltffi_error))) }
} }
Err (status) => {
if ! out_status . is_null () {
unsafe {
* out_status = status ;
} }
:: boltffi :: __private :: FfiFallible :: rejected () }
} }
# [unsafe (no_mangle)] pub unsafe extern "C" fn boltffi_async_function_4demo9try_count_panic_message (handle : :: boltffi :: __private :: RustFutureHandle ,) -> :: boltffi :: __private :: FfiBuf {
match unsafe {
:: boltffi :: __private :: rustfuture :: rust_future_panic_message :: < ::core::result::Result < i32 , ::std::string::String > > (handle) }
{
Some (message) => :: boltffi :: __private :: FfiBuf :: wire_encode (& message) , None => :: boltffi :: __private :: FfiBuf :: empty () , }
} # [unsafe (no_mangle)] pub unsafe extern "C" fn boltffi_async_function_4demo9try_count_cancel (handle : :: boltffi :: __private :: RustFutureHandle) {
unsafe {
:: boltffi :: __private :: rustfuture :: rust_future_cancel :: < ::core::result::Result < i32 , ::std::string::String > > (handle) }
} # [unsafe (no_mangle)] pub unsafe extern "C" fn boltffi_async_function_4demo9try_count_free (handle : :: boltffi :: __private :: RustFutureHandle) {
unsafe {
:: boltffi :: __private :: rustfuture :: rust_future_free :: < ::core::result::Result < i32 , ::std::string::String > > (handle) }
}
"##,
        )],
    },
    Case {
        name: "wasm_async_void_function_expansion_exports_sync_poll_lifecycle",
        source: r##"
#[export]
pub async fn ping() {}
"##,
        target: Wasm32,
        expect: &[Equals(
            r##"
#[unsafe(no_mangle)]
pub extern "C" fn boltffi_function_4demo4ping() -> ::boltffi::__private::RustFutureHandle {
    ::boltffi::__private::rustfuture::rust_future_new(async move {
        self::ping().await
    })
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_async_function_4demo4ping_poll_sync(
    handle: ::boltffi::__private::RustFutureHandle,
) -> i32 {
    unsafe {
        ::boltffi::__private::rust_future_poll_sync::<()>(handle)
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_async_function_4demo4ping_complete(
    handle: ::boltffi::__private::RustFutureHandle,
    out_status: *mut ::boltffi::__private::FfiStatus,
) {
    match unsafe { ::boltffi::__private::rustfuture::rust_future_complete::<()>(handle) } {
        Ok(_) => {
            if !out_status.is_null() {
                unsafe {
                    *out_status = ::boltffi::__private::FfiStatus::OK;
                }
            }
        }
        Err(status) => {
            if !out_status.is_null() {
                unsafe {
                    *out_status = status;
                }
            }
        }
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_async_function_4demo4ping_panic_message(
    handle: ::boltffi::__private::RustFutureHandle,
) -> ::boltffi::__private::FfiBuf {
    match unsafe { ::boltffi::__private::rustfuture::rust_future_panic_message::<()>(handle) } {
        Some(message) => ::boltffi::__private::FfiBuf::wire_encode(&message),
        None => ::boltffi::__private::FfiBuf::empty(),
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_async_function_4demo4ping_cancel(
    handle: ::boltffi::__private::RustFutureHandle
) {
    unsafe {
        ::boltffi::__private::rustfuture::rust_future_cancel::<()>(handle)
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_async_function_4demo4ping_free(
    handle: ::boltffi::__private::RustFutureHandle
) {
    unsafe {
        ::boltffi::__private::rustfuture::rust_future_free::<()>(handle)
    }
}
"##,
        )],
    },
    Case {
        name: "native_async_owned_string_param_expansion_decodes_before_spawning_future",
        source: r##"
#[export]
pub async fn name_len(name: String) -> u32 {
    name.len() as u32
}
"##,
        target: Native,
        expect: &[Equals(
            r##"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_function_4demo8name_len(
    name: ::boltffi::__private::crossing::IntoRustParam<
        ::std::string::String,
        { <::std::string::String as ::boltffi::__private::crossing::Crosses<_>>::KIND }
    >
) -> ::boltffi::__private::RustFutureHandle {
    let name = unsafe {
        <::std::string::String as ::boltffi::__private::crossing::Crosses<_>>::receive_param(name)
    };
    let name = match name {
        Ok(value) => value,
        Err(rejected) => {
            rejected.record(stringify!(name));
            return ::boltffi::__private::rustfuture::rust_future_invalid_arg::<u32>();
        }
    };
    ::boltffi::__private::rustfuture::rust_future_new(async move { self::name_len(name).await })
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_async_function_4demo8name_len_poll(
    handle: ::boltffi::__private::RustFutureHandle,
    callback_data: u64,
    callback: ::boltffi::__private::RustFutureContinuationCallback,
) -> i8 {
    unsafe {
        ::boltffi::__private::rustfuture::rust_future_poll::<u32>(handle, callback, callback_data)
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_async_function_4demo8name_len_complete(
    handle: ::boltffi::__private::RustFutureHandle,
    out_status: *mut ::boltffi::__private::FfiStatus,
) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
    match unsafe { ::boltffi::__private::rustfuture::rust_future_complete::<u32>(handle) } {
        Ok(__boltffi_result) => {
            if !out_status.is_null() {
                unsafe {
                    *out_status = ::boltffi::__private::FfiStatus::OK;
                }
            }
            <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
        }
        Err(status) => {
            if !out_status.is_null() {
                unsafe {
                    *out_status = status;
                }
            }
            <u32 as ::boltffi::__private::crossing::Crosses<_>>::rejected_return()
        }
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_async_function_4demo8name_len_panic_message(
    handle: ::boltffi::__private::RustFutureHandle,
) -> ::boltffi::__private::FfiBuf {
    match unsafe { ::boltffi::__private::rustfuture::rust_future_panic_message::<u32>(handle) } {
        Some(message) => ::boltffi::__private::FfiBuf::wire_encode(&message),
        None => ::boltffi::__private::FfiBuf::empty(),
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_async_function_4demo8name_len_cancel(
    handle: ::boltffi::__private::RustFutureHandle
) {
    unsafe { ::boltffi::__private::rustfuture::rust_future_cancel::<u32>(handle) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_async_function_4demo8name_len_free(
    handle: ::boltffi::__private::RustFutureHandle
) {
    unsafe { ::boltffi::__private::rustfuture::rust_future_free::<u32>(handle) }
}
"##,
        )],
    },
    Case {
        name: "void_function_expansion_returns_void",
        source: r##"
#[export]
pub fn ping() {}
"##,
        target: Native,
        expect: &[Equals(
            r##"
#[unsafe(no_mangle)]
pub extern "C" fn boltffi_function_4demo4ping() {
    self::ping();
}
"##,
        )],
    },
    Case {
        name: "native_mutable_primitive_param_expansion_writes_back_through_one_pointer",
        source: r##"
#[export]
pub fn bump(count: &mut i32) {
    *count += 1;
}
"##,
        target: Native,
        expect: &[Equals(
            r##"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_function_4demo4bump(count: ::boltffi::__private::crossing::IntoRustMutParam<i32, { <i32 as ::boltffi::__private::crossing::CrossesByMut<_>>::KIND }>) -> ::boltffi::__private::FfiStatus {
    let __boltffi_count_storage = unsafe {
        <i32 as ::boltffi::__private::crossing::CrossesByMut<_>>::hold(count)
    };
    let mut __boltffi_count_storage = match __boltffi_count_storage {
        Ok(value) => value, Err(rejected) => {
            rejected.record(stringify!(count));
            return ::boltffi::__private::FfiStatus::INVALID_ARG;
        }
    };
    self::bump(<i32 as ::boltffi::__private::crossing::CrossesByMut<_>>::borrow_mut(&mut __boltffi_count_storage));
    unsafe {
        <i32 as ::boltffi::__private::crossing::CrossesByMut<_>>::write_back(__boltffi_count_storage, count)
    };
    ::boltffi::__private::FfiStatus::OK
}
"##,
        )],
    },
    Case {
        name: "native_string_param_expansion_decodes_owned_string",
        source: r##"
#[export]
pub fn name_len(name: String) -> u32 {
    name.len() as u32
}
"##,
        target: Native,
        expect: &[Equals(
            r##"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_function_4demo8name_len(
    name: ::boltffi::__private::crossing::IntoRustParam<::std::string::String, { <::std::string::String as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
    let name = unsafe {
        <::std::string::String as ::boltffi::__private::crossing::Crosses<_>>::receive_param(
            name
        )
    };
    let name = match name {
        Ok(value) => value,
        Err(rejected) => {
            rejected.record(stringify!(name));
            return < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return () ;
        }
    };
    let __boltffi_result = self::name_len(name);
    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
        __boltffi_result
    )
}
"##,
        )],
    },
    Case {
        name: "native_borrowed_string_param_expansion_decodes_str_ref",
        source: r##"
#[export]
pub fn name_len(name: &str) -> u32 {
    name.len() as u32
}
"##,
        target: Native,
        expect: &[Equals(
            r##"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_function_4demo8name_len(
    name: ::boltffi::__private::crossing::IntoRustRefParam<str, { <str as ::boltffi::__private::crossing::CrossesByRef<_>>::KIND }>
) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
    let __boltffi_name_storage = unsafe {
        <str as ::boltffi::__private::crossing::CrossesByRef<_>>::hold(name)
    };
    let __boltffi_name_storage = match __boltffi_name_storage {
        Ok(value) => value,
        Err(rejected) => {
            rejected.record(stringify!(name));
            return < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return () ;
        }
    };
    let __boltffi_result = self::name_len(<str as ::boltffi::__private::crossing::CrossesByRef<_>>::borrow(&__boltffi_name_storage));
    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
        __boltffi_result
    )
}
"##,
        )],
    },
    Case {
        name: "native_mutable_str_param_expansion_reads_and_replaces_one_writeback",
        source: r##"
#[export]
pub fn rewrite(name: &mut str) -> u32 {
    name.len() as u32
}
"##,
        target: Native,
        expect: &[Equals(
            r##"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_function_4demo7rewrite(name: ::boltffi::__private::crossing::IntoRustMutParam<str, { <str as ::boltffi::__private::crossing::CrossesByMut<_>>::KIND }>) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
    let __boltffi_name_storage = unsafe {
        <str as ::boltffi::__private::crossing::CrossesByMut<_>>::hold(name)
    };
    let mut __boltffi_name_storage = match __boltffi_name_storage {
        Ok(value) => value, Err(rejected) => {
            rejected.record(stringify!(name));
            return<u32 as ::boltffi::__private::crossing::Crosses<_>>::rejected_return();
        }
    };
    let __boltffi_result = self::rewrite(<str as ::boltffi::__private::crossing::CrossesByMut<_>>::borrow_mut(&mut __boltffi_name_storage));
    unsafe {
        <str as ::boltffi::__private::crossing::CrossesByMut<_>>::write_back(__boltffi_name_storage, name)
    };
    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
}
"##,
        )],
    },
    Case {
        name: "native_option_i32_param_expansion_receives_one_option_slot",
        source: r##"
#[export]
pub fn set_count(count: Option<i32>) {}
"##,
        target: Native,
        expect: &[Equals(
            r##"
#[unsafe(no_mangle)]
pub unsafe extern "C" fn boltffi_function_4demo9set_count(count: ::boltffi::__private::crossing::IntoRustParam<::core::option::Option<i32>, { <::core::option::Option<i32> as ::boltffi::__private::crossing::Crosses<_>>::KIND }>) -> ::boltffi::__private::FfiStatus {
    let count = unsafe {
        <::core::option::Option<i32> as ::boltffi::__private::crossing::Crosses<_>>::receive_param(count)
    };
    let count = match count {
        Ok(value) => value, Err(rejected) => {
            rejected.record(stringify!(count));
            return ::boltffi::__private::FfiStatus::INVALID_ARG;
        }
    };
    self::set_count(count);
    ::boltffi::__private::FfiStatus::OK
}
"##,
        )],
    },
    Case {
        name: "native_borrowed_string_return_expansion_encodes_result",
        source: r##"
#[export]
pub fn label() -> &'static str { "up" }
"##,
        target: Native,
        expect: &[Compiles],
    },
    Case {
        name: "async_borrowed_class_param_expansion_compiles",
        source: ASYNC_BORROWED_COMPILE,
        target: Native,
        expect: &[Compiles],
    },
    Case {
        name: "async_borrowed_class_param_expansion_compiles_wasm32",
        source: ASYNC_BORROWED_COMPILE,
        target: Wasm32,
        expect: &[Compiles],
    },
    Case {
        name: "async_mutably_borrowed_class_param_expansion_is_rejected",
        source: ASYNC_MUT_ENGINE,
        target: Native,
        expect: &[Rejects("unsupported expansion: async reference parameter")],
    },
    Case {
        name: "async_borrowed_optional_class_param_expansion_is_rejected",
        source: ASYNC_OPTION_ENGINE,
        target: Native,
        expect: &[Rejects("unsupported expansion: async reference parameter")],
    },
    Case {
        name: "wasm_bytes_param_crosses_in_the_slot_native_uses",
        source: r##"
#[export]
pub fn bytes_len(bytes: Vec<u8>) -> u32 {
    bytes.len() as u32
}
"##,
        target: Wasm32,
        expect: &[MatchesNative],
    },
    Case {
        name: "wasm_borrowed_bytes_param_crosses_in_the_slot_native_uses",
        source: r##"
#[export]
pub fn bytes_sum(bytes: &[u8]) -> u32 {
    bytes.iter().map(|byte| u32::from(*byte)).sum()
}
"##,
        target: Wasm32,
        expect: &[MatchesNative],
    },
    Case {
        name: "wasm_mutable_bytes_param_crosses_in_the_slot_native_uses",
        source: r##"
#[export]
pub fn fill(bytes: &mut [u8]) -> u32 {
    bytes.len() as u32
}
"##,
        target: Wasm32,
        expect: &[MatchesNative],
    },
    Case {
        name: "wasm_borrowed_byte_vec_param_keeps_decoding_into_owned_storage",
        source: r##"
#[export]
pub fn vec_sum(bytes: &Vec<u8>) -> u32 {
    bytes.len() as u32
}
"##,
        target: Wasm32,
        expect: &[
            Contains(
                "< :: std :: vec :: Vec < u8 > as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: hold (bytes)",
            ),
            Contains(
                "self :: vec_sum (< :: std :: vec :: Vec < u8 > as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: borrow (& __boltffi_bytes_storage))",
            ),
        ],
    },
    Case {
        name: "wasm_two_borrowed_bytes_params_each_borrow_their_own_payload",
        source: r##"
#[export]
pub fn both_sum(left: &[u8], right: &[u8]) -> u32 {
    (left.len() + right.len()) as u32
}
"##,
        target: Wasm32,
        expect: &[
            Contains(
                "< [u8] as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: hold (left)",
            ),
            Contains(
                "< [u8] as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: hold (right)",
            ),
            Contains("left : :: boltffi :: __private :: crossing :: IntoRustRefParam < [u8]"),
            Contains("right : :: boltffi :: __private :: crossing :: IntoRustRefParam < [u8]"),
        ],
    },
    Case {
        name: "wasm_owned_class_param_expansion_compiles",
        source: OPEN_ENGINE,
        target: Wasm32,
        expect: &[Compiles],
    },
];
