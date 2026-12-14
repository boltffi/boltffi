use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use boltffi_ast::PackageInfo;
use boltffi_backend::bridge::{c::CBridge, python_cext::PythonCExtBridge};
use boltffi_backend::core::{BridgeLayer, GeneratedOutput, Target};
use boltffi_backend::target::python::PythonCExtHost;
use boltffi_binding::{Native, lower};

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn render_stream_output() -> GeneratedOutput {
    let source = r#"
#[export]
pub struct Counter;

#[export]
impl Counter {
    pub fn new() -> Self {
        Self
    }

    #[ffi_stream(item = i32)]
    pub fn values(&self) -> std::sync::Arc<boltffi::EventSubscription<i32>> {
        unimplemented!()
    }
}
"#;
    let parsed = boltffi_test_source::scan_file(
        syn::parse_str(source).expect("valid fixture source"),
        PackageInfo::new("stream_demo", None),
    )
    .expect("fixture should scan");
    let bindings = lower::<Native>(&parsed).expect("fixture should lower");
    let target = Target::new(
        PythonCExtHost::new(),
        BridgeLayer::new(
            CBridge::default_header().expect("C header bridge"),
            PythonCExtBridge::native_module().expect("CPython extension bridge"),
        ),
    );
    target
        .render(&bindings)
        .expect("Python target should render")
}

fn find_file<'a>(output: &'a GeneratedOutput, suffix: &str) -> &'a str {
    output
        .files()
        .iter()
        .find(|file| file.path().as_path().ends_with(Path::new(suffix)))
        .unwrap_or_else(|| panic!("missing generated file ending with {suffix}"))
        .contents()
}

#[test]
fn python_stream_wait_releases_gil_and_defers_free_until_wait_exits() {
    let output = render_stream_output();
    let extension = find_file(&output, "_native.c");

    assert!(extension.contains("Py_BEGIN_ALLOW_THREADS"));
    assert!(extension.contains("Py_END_ALLOW_THREADS"));
    assert!(extension.contains("boltffi_python_stream_wait_begin("));
    assert!(extension.contains("boltffi_python_stream_wait_end("));
    assert!(extension.contains("boltffi_python_stream_defer_free("));
    assert!(extension.contains("size_t pending_frees;"));
    assert!(extension.contains("while (pending_frees > 0)"));
}

#[test]
#[cfg(unix)]
fn python_stream_wait_runtime_releases_gil_and_prevents_concurrent_free_uaf() {
    let Ok(includes_out) = Command::new("python3-config").arg("--includes").output() else {
        return;
    };
    if !includes_out.status.success() {
        return;
    }
    let Ok(ext_suffix_out) = Command::new("python3-config")
        .arg("--extension-suffix")
        .output()
    else {
        return;
    };
    if !ext_suffix_out.status.success() {
        return;
    }

    let includes = String::from_utf8(includes_out.stdout).expect("utf8 includes");
    let ext_suffix = String::from_utf8(ext_suffix_out.stdout)
        .expect("utf8 ext suffix")
        .trim()
        .to_owned();

    let output = render_stream_output();
    let temp = TempDir::new("boltffi-py-stream-gil");
    for file in output.files() {
        let dest = temp.path().join(file.path().as_path());
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        std::fs::write(&dest, file.contents()).expect("write generated file");
    }

    let header_file = output
        .files()
        .iter()
        .find(|file| file.path().as_path().extension().is_some_and(|e| e == "h"))
        .expect("generated header");
    let header_text = header_file.contents();

    let extract_symbol = |needle: &str| -> String {
        header_text
            .lines()
            .find_map(|line| {
                let idx = line.find(needle)?;
                let start = line[..idx]
                    .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .map(|pos| pos + 1)
                    .unwrap_or(0);
                let end = idx
                    + line[idx..]
                        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                        .unwrap_or(line.len() - idx);
                Some(line[start..end].to_owned())
            })
            .unwrap_or_else(|| panic!("could not find symbol containing {needle} in header"))
    };

    let sym_new = extract_symbol("Counter3new");
    let sym_release = extract_symbol("release_class");
    let sym_subscribe = extract_symbol("values_subscribe");
    let sym_pop = extract_symbol("values_pop_batch");
    let sym_poll = extract_symbol("values_poll");
    let sym_wait = extract_symbol("values_wait");
    let sym_unsub = extract_symbol("values_unsubscribe");
    let sym_free = extract_symbol("values_free");

    let mock_c = format!(
        r#"
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

typedef struct {{
    pthread_mutex_t mu;
    pthread_cond_t cv;
    int waiting;
    int unsubscribed;
    int freed_while_waiting;
    int free_count;
}} MockSub;

static MockSub g_sub = {{
    PTHREAD_MUTEX_INITIALIZER,
    PTHREAD_COND_INITIALIZER,
    0, 0, 0, 0
}};

typedef struct {{ uint8_t *ptr; uintptr_t len; uintptr_t cap; uintptr_t align; }} FfiBuf_u8;
typedef struct {{ uint8_t *ptr; uintptr_t len; uintptr_t cap; }} FfiString;
void boltffi_free_buf(FfiBuf_u8 buf) {{ (void)buf; }}
FfiString boltffi_buf_into_string(FfiBuf_u8 buf) {{
    (void)buf;
    FfiString empty = {{ NULL, 0, 0 }};
    return empty;
}}
FfiBuf_u8 boltffi_buf_from_bytes(const uint8_t *ptr, uintptr_t len) {{
    (void)ptr; (void)len;
    FfiBuf_u8 empty = {{ NULL, 0, 0, 1 }};
    return empty;
}}
FfiBuf_u8 boltffi_buf_with_len(uintptr_t len) {{
    (void)len;
    FfiBuf_u8 empty = {{ NULL, 0, 0, 1 }};
    return empty;
}}
FfiBuf_u8 boltffi_callback_error(const uint8_t *ptr, uintptr_t len) {{
    (void)ptr; (void)len;
    FfiBuf_u8 empty = {{ NULL, 0, 0, 1 }};
    return empty;
}}
void boltffi_free_string(FfiString s) {{ (void)s; }}
int32_t boltffi_last_error_message(FfiString *out) {{ (void)out; return 0; }}
void boltffi_clear_last_error(void) {{}}

uint64_t {sym_new}(void) {{ return 1; }}
void {sym_release}(uint64_t h) {{ (void)h; }}

void mock_reset_sub(void) {{
    pthread_mutex_lock(&g_sub.mu);
    g_sub.waiting = 0;
    g_sub.unsubscribed = 0;
    g_sub.freed_while_waiting = 0;
    g_sub.free_count = 0;
    pthread_mutex_unlock(&g_sub.mu);
}}

uint64_t {sym_subscribe}(uint64_t receiver) {{
    (void)receiver;
    return (uint64_t)(uintptr_t)&g_sub;
}}

uintptr_t {sym_pop}(uint64_t sub, int32_t *out, uintptr_t cap) {{
    (void)sub; (void)out; (void)cap;
    return 0;
}}

void {sym_poll}(uint64_t sub, uint64_t data, void *cb) {{
    (void)sub; (void)data; (void)cb;
}}

int32_t {sym_wait}(uint64_t sub, uint32_t timeout_ms) {{
    MockSub *s = (MockSub *)(uintptr_t)sub;
    pthread_mutex_lock(&s->mu);
    s->waiting = 1;
    pthread_cond_broadcast(&s->cv);
    struct timespec ts;
    clock_gettime(CLOCK_REALTIME, &ts);
    ts.tv_sec += timeout_ms / 1000;
    ts.tv_nsec += (long)(timeout_ms % 1000) * 1000000L;
    if (ts.tv_nsec >= 1000000000L) {{
        ts.tv_sec += 1;
        ts.tv_nsec -= 1000000000L;
    }}
    while (!s->unsubscribed) {{
        int rc = pthread_cond_timedwait(&s->cv, &s->mu, &ts);
        if (rc != 0) break;
    }}
    int status = s->unsubscribed ? 2 : 0;
    s->waiting = 0;
    pthread_mutex_unlock(&s->mu);
    return status;
}}

void {sym_unsub}(uint64_t sub) {{
    MockSub *s = (MockSub *)(uintptr_t)sub;
    pthread_mutex_lock(&s->mu);
    s->unsubscribed = 1;
    pthread_cond_broadcast(&s->cv);
    pthread_mutex_unlock(&s->mu);
}}

void {sym_free}(uint64_t sub) {{
    MockSub *s = (MockSub *)(uintptr_t)sub;
    pthread_mutex_lock(&s->mu);
    if (s->waiting) {{
        s->freed_while_waiting = 1;
    }}
    s->free_count += 1;
    pthread_mutex_unlock(&s->mu);
}}

int mock_get_freed_while_waiting(void) {{ return g_sub.freed_while_waiting; }}
int mock_get_free_count(void) {{ return g_sub.free_count; }}
int mock_wait_until_waiting(void) {{
    pthread_mutex_lock(&g_sub.mu);
    struct timespec ts;
    clock_gettime(CLOCK_REALTIME, &ts);
    ts.tv_sec += 2;
    while (!g_sub.waiting) {{
        if (pthread_cond_timedwait(&g_sub.cv, &g_sub.mu, &ts) != 0) {{
            pthread_mutex_unlock(&g_sub.mu);
            return 0;
        }}
    }}
    pthread_mutex_unlock(&g_sub.mu);
    return 1;
}}
"#
    );

    let mock_src = temp.path().join("mock_native.c");
    let lib_filename = if cfg!(target_os = "macos") {
        "libstream_demo.dylib"
    } else {
        "libstream_demo.so"
    };
    let mock_so = temp.path().join("stream_demo").join(lib_filename);
    std::fs::write(&mock_src, mock_c).expect("write mock_native.c");

    let cc_mock = Command::new("cc")
        .args(["-shared", "-fPIC", "-O2", "-pthread"])
        .arg(&mock_src)
        .arg("-o")
        .arg(&mock_so)
        .status()
        .expect("compile mock_native library");
    assert!(cc_mock.success(), "compiling mock_native library failed");

    let native_c = output
        .files()
        .iter()
        .find(|file| file.path().as_path().ends_with(Path::new("_native.c")))
        .expect("_native.c")
        .path()
        .as_path();
    let native_c_abs = temp.path().join(native_c);
    let native_so = temp
        .path()
        .join("stream_demo")
        .join(format!("_native{ext_suffix}"));

    let mut cc_ext = Command::new("cc");
    cc_ext.args(["-shared", "-fPIC", "-O2"]);
    if cfg!(target_os = "macos") {
        cc_ext.args(["-undefined", "dynamic_lookup"]);
    }
    for flag in includes.split_whitespace() {
        cc_ext.arg(flag);
    }
    cc_ext
        .arg("-I")
        .arg(temp.path())
        .arg("-I")
        .arg(native_c_abs.parent().unwrap())
        .arg(&native_c_abs);
    if !cfg!(target_os = "macos") {
        cc_ext.arg("-ldl");
    }
    cc_ext.arg("-o").arg(&native_so);
    let ext_out = cc_ext.output().expect("compile python extension");
    assert!(
        ext_out.status.success(),
        "compiling python C extension failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&ext_out.stdout),
        String::from_utf8_lossy(&ext_out.stderr),
    );

    let py_script = format!(
        r#"
import ctypes, sys, threading, time
sys.path.insert(0, {root:?})
import stream_demo
mock = ctypes.CDLL({so:?})

counter = stream_demo.Counter()
mock.mock_reset_sub()
sub = counter.values()

wait_result = []
def waiter():
    wait_result.append(sub.wait(5000))

t = threading.Thread(target=waiter)
t.start()

# Must observe waiter inside native wait while this Python thread holds the GIL
assert mock.mock_wait_until_waiting() == 1, "wait() did not release the GIL"

t0 = time.monotonic()
sub.unsubscribe()
t.join(timeout=2.0)
elapsed = time.monotonic() - t0

assert not t.is_alive(), "waiter thread hung"
assert elapsed < 1.5, f"unsubscribe took too long ({{elapsed:.3f}}s)"
assert wait_result == [2], f"unexpected wait_result: {{wait_result}}"
assert mock.mock_get_freed_while_waiting() == 0, "native free() ran while wait() was still in flight (UAF!)"
assert mock.mock_get_free_count() == 1, f"expected free_count == 1, got {{mock.mock_get_free_count()}}"

# Aliased Arc subscriptions sharing the same native handle: freeing two aliases
# while a third waits must not block unsubscribe on the surviving alias and must
# replay every deferred native free once the wait exits.
import gc
mock.mock_reset_sub()
alias1 = counter.values()
alias2 = counter.values()
alias3 = counter.values()

alias_wait_result = []
def alias_waiter():
    alias_wait_result.append(alias1.wait(5000))

t2 = threading.Thread(target=alias_waiter)
t2.start()
assert mock.mock_wait_until_waiting() == 1, "aliased wait() did not release the GIL"

del alias2
del alias3
gc.collect()
assert mock.mock_get_freed_while_waiting() == 0, "deferred alias free ran while wait() was in flight"
assert mock.mock_get_free_count() == 0, f"expected 0 frees during wait, got {{mock.mock_get_free_count()}}"

alias1.unsubscribe()
t2.join(timeout=2.0)
assert not t2.is_alive(), "aliased waiter thread hung"
assert alias_wait_result == [2], f"unexpected aliased wait_result: {{alias_wait_result}}"
assert mock.mock_get_freed_while_waiting() == 0, "native free() ran while aliased wait() was still in flight"
assert mock.mock_get_free_count() == 3, f"expected all 3 Arc drops replayed, got {{mock.mock_get_free_count()}}"
print("PYTHON_STREAM_GIL_OK")
"#,
        root = temp.path().to_str().unwrap(),
        so = mock_so.to_str().unwrap(),
    );

    let py_out = Command::new("python3")
        .arg("-c")
        .arg(&py_script)
        .output()
        .expect("run python3 verification");
    assert!(
        py_out.status.success(),
        "python3 runtime test failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&py_out.stdout),
        String::from_utf8_lossy(&py_out.stderr),
    );
    assert!(
        String::from_utf8_lossy(&py_out.stdout).contains("PYTHON_STREAM_GIL_OK"),
        "missing success marker"
    );
}
