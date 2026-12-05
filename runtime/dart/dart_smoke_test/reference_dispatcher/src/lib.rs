//! Stand-in for a generated callback object: `fromFunction` on the owner
//! thread, `NativeCallable.listener` plus a gate off it.

use std::ffi::c_void;
use std::sync::Mutex;

use boltffi_dart_runtime::{call, release, Hooks, HooksHeader};

type FastPathFn = extern "C" fn(i64, *mut i64) -> i64;
type ListenerFn = extern "C" fn(i64, *mut c_void, *mut i64);
type TestDoneFn = extern "C" fn(i64, i64, i64);

struct DemoHooks {
    header: HooksHeader,
}

impl Hooks for DemoHooks {
    fn header(&self) -> &HooksHeader {
        &self.header
    }
}

static FAST_PATH: Mutex<Option<FastPathFn>> = Mutex::new(None);
static LISTENER: Mutex<Option<ListenerFn>> = Mutex::new(None);

fn fast_path() -> FastPathFn {
    FAST_PATH.lock().unwrap().expect("fast path not registered")
}

fn listener() -> ListenerFn {
    LISTENER.lock().unwrap().expect("listener not registered")
}

#[unsafe(no_mangle)]
pub extern "C" fn reference_register() -> u64 {
    Box::into_raw(Box::new(DemoHooks {
        header: HooksHeader::new(),
    })) as u64
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn reference_release(handle: u64) {
    unsafe { release::<DemoHooks>(handle) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn reference_outstanding(handle: u64) -> i64 {
    unsafe { (handle as usize as *const DemoHooks).as_ref() }
        .map_or(0, |hooks| hooks.header.outstanding() as i64)
}

#[unsafe(no_mangle)]
pub extern "C" fn reference_set_fast_path(f: FastPathFn) {
    *FAST_PATH.lock().unwrap() = Some(f);
}

#[unsafe(no_mangle)]
pub extern "C" fn reference_set_listener(f: ListenerFn) {
    *LISTENER.lock().unwrap() = Some(f);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn reference_dispatch_call(
    handle: u64,
    value: i64,
    out_status: *mut i64,
) -> i64 {
    unsafe {
        call::<DemoHooks, i64, i64>(
            handle,
            value,
            |_, value| fast_path()(value, out_status),
            |_, value, gate, answer| {
                *out_status = 0;
                listener()(value, gate, answer)
            },
            || {
                *out_status = 2;
                0
            },
        )
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn reference_start_cross_thread_call(
    handle: u64,
    value: i64,
    request_id: i64,
    done_fn: TestDoneFn,
) {
    std::thread::spawn(move || {
        let mut status = 0i64;
        let result = unsafe { reference_dispatch_call(handle, value, &mut status) };
        done_fn(request_id, status, result);
    });
}
