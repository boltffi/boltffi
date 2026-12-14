use boltffi_ast::PackageInfo;
use boltffi_backend::{GeneratedOutput, target::csharp::CSharpHost};
use boltffi_binding::{Bindings, Native, lower};

fn render_csharp(source: &str) -> GeneratedOutput {
    let scanned = boltffi_test_source::scan_file(
        syn::parse_str(source).expect("valid source"),
        PackageInfo::new("demo", None),
    )
    .expect("source should scan");
    let bindings: Bindings<Native> = lower::<Native>(&scanned).expect("source should lower");
    CSharpHost::new()
        .into_target()
        .expect("C# target")
        .render(&bindings)
        .expect("C# target should render")
}

#[test]
fn csharp_callback_proxy_and_bridge_synchronize_release_and_clean_up_failures() {
    let output = render_csharp(
        r#"
        #[export]
        pub trait ValueCallback {
            fn on_value(&self, value: i32) -> i32;
        }

        #[export]
        pub fn invoke(callback: impl ValueCallback, value: i32) -> i32 {
            callback.on_value(value)
        }

        #[export]
        pub fn make_callback() -> Box<dyn ValueCallback> {
            unimplemented!()
        }
        "#,
    );

    let source = output
        .files()
        .iter()
        .find(|file| file.path().as_path().ends_with("ValueCallback.cs"))
        .expect("ValueCallback.cs should be generated")
        .contents();

    assert!(
        source.contains("private readonly object handleLock = new();"),
        "proxy should guard handle transitions with a dedicated lock:\n{source}"
    );

    let ctor_start = source
        .find("internal ValueCallbackProxy(BoltFFICallbackHandle handle)")
        .expect("proxy constructor");
    let ctor_slice = &source[ctor_start..ctor_start + 320];
    let vtable_pos = ctor_slice
        .find("vtable = global::System.Runtime.InteropServices.Marshal.PtrToStructure")
        .expect("vtable initialization");
    let handle_pos = ctor_slice
        .find("this.handle = handle;")
        .expect("handle assignment");
    assert!(
        vtable_pos < handle_pos,
        "vtable should be marshaled before assigning handle:\n{ctor_slice}"
    );

    let clone_start = source
        .find("internal BoltFFICallbackHandle CloneHandle()")
        .expect("CloneHandle");
    let clone_slice = &source[clone_start..clone_start + 520];
    assert!(
        clone_slice.contains("lock (handleLock)")
            && clone_slice.contains("if (handle.IsNull || vtable.clone == 0)"),
        "CloneHandle should synchronize with Release and guard null clone pointer:\n{clone_slice}"
    );

    let release_start = source.find("private void Release()").expect("Release");
    let release_slice = &source[release_start..release_start + 600];
    let lock_end = release_slice
        .find("handle = BoltFFICallbackHandle.Null;")
        .expect("handle cleared inside lock");
    let free_call = release_slice
        .find("free(released);")
        .expect("free call outside lock");
    assert!(
        release_slice.contains("lock (handleLock)")
            && release_slice.contains("if (freePtr != 0)")
            && lock_end < free_call,
        "Release should atomically claim the handle under lock and invoke free outside the lock:\n{release_slice}"
    );

    assert!(
        source.contains("global::System.Runtime.InteropServices.Marshal.FreeHGlobal(pointer);"),
        "static vtable initialization should free unmanaged memory if registration throws:\n{source}"
    );

    assert!(
        source
            .contains("if (handle != 0 && Handles.TryAdd(handle, implementation)) return handle;"),
        "RegisterHandle should avoid zero handles and live collisions:\n{source}"
    );

    let create_start = source
        .find("internal static BoltFFICallbackHandle Create(")
        .expect("Bridge.Create");
    let create_slice = &source[create_start..create_start + 650];
    assert!(
        create_slice.contains("ulong handle = RegisterHandle(implementation);")
            && create_slice.contains("if (nativeHandle.IsNull)")
            && create_slice.contains("catch")
            && create_slice.contains("Handles.TryRemove(handle, out _);"),
        "Bridge.Create should remove registered handle when CreateNative fails or returns null:\n{create_slice}"
    );
}
