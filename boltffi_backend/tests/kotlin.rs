use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    time::UNIX_EPOCH,
};

use boltffi_backend::{
    Error,
    target::kotlin::{
        KotlinApiStyle, KotlinCustomMapping, KotlinDesktopLoader, KotlinFactoryStyle, KotlinHost,
        KotlinTimeTypes,
    },
};

mod support;

use support::{Case, Target, Trimmed};

const NATIVE_OBJECT: &str = "@Suppress(\"FunctionName\")\nprivate object Native {\n";
const EXTERNAL_FUNCTION: &str = "\n    @JvmStatic external fun";

const RUNTIME_FIXTURES: &[&str] = &[
    "stream/protocol_functions",
    "callback/async_callback_string_return",
    "exports/async_class_methods",
];

struct File {
    path: String,
    source: Trimmed,
}

fn host() -> KotlinHost {
    KotlinHost::new("com.boltffi.demo", "Demo").expect("Kotlin host")
}

fn files_with_host(source: &str, host: KotlinHost) -> Vec<(String, String)> {
    host.into_target()
        .expect("Kotlin target")
        .render(&support::bindings(source))
        .expect("Kotlin target renders")
        .files()
        .iter()
        .map(|file| {
            (
                file.path()
                    .as_path()
                    .display()
                    .to_string()
                    .replace('\\', "/"),
                file.contents().to_owned(),
            )
        })
        .collect()
}

fn files(source: &str) -> Vec<(String, String)> {
    files_with_host(source, host())
}

fn trimmed(contents: &str) -> Trimmed {
    Trimmed::new(contents)
        .cut(
            |view| {
                let runtime = view.find("\nprivate object Utf8Codec")?;
                let native = view.find("\n@Suppress(\"FunctionName\")\nprivate object Native")?;
                Some(runtime..native)
            },
            None,
        )
        .cut(
            |view| {
                let native = view.find(NATIVE_OBJECT)?;
                let external = view[native..].find(EXTERNAL_FUNCTION)?;
                Some(native + NATIVE_OBJECT.len() - 1..native + external)
            },
            None,
        )
        .cut(
            |view| {
                let native = view.find(NATIVE_OBJECT)?;
                view[native..]
                    .find(EXTERNAL_FUNCTION)
                    .is_none()
                    .then(|| support::item(view, NATIVE_OBJECT))
                    .flatten()
            },
            Some(""),
        )
}

fn rendered_with_host(fixtures: &[&str], host: KotlinHost) -> Vec<File> {
    files_with_host(&support::fixtures(fixtures), host)
        .into_iter()
        .map(|(path, contents)| File {
            path,
            source: trimmed(&contents),
        })
        .collect()
}

fn view_of<'files>(files: impl IntoIterator<Item = &'files File>) -> String {
    files
        .into_iter()
        .map(|file| format!("===== {} =====\n{}", file.path, file.source.view))
        .collect::<Vec<_>>()
        .join("\n")
}

fn kotlin_view(files: &[File]) -> String {
    view_of(files.iter().filter(|file| file.path.ends_with(".kt")))
}

fn rendered_with(fixtures: &[&str], host: KotlinHost) -> String {
    kotlin_view(&rendered_with_host(fixtures, host))
}

fn rendered(fixtures: &[&str]) -> String {
    rendered_with(fixtures, host())
}

fn rendered_case(case: &Case) -> String {
    rendered(case.fixtures)
}

#[test]
fn kotlin_target_renders_shared_cases_as_changes_to_the_baseline() {
    support::snapshots(Target::Kotlin, rendered_case)
        .for_each(|(name, snapshot)| insta::assert_snapshot!(name, snapshot));
}

#[test]
fn kotlin_emits_only_the_builtin_codecs_used_by_the_module() {
    for (ty, helper) in [
        ("Duration", "Duration"),
        ("SystemTime", "Instant"),
        ("Uuid", "Uuid"),
        ("Url", "Uri"),
    ] {
        let generated = files(&format!(
            "#[export] pub fn echo(value: Option<{ty}>) -> Option<{ty}> {{ value }}"
        ));
        let (_, kotlin) = generated
            .iter()
            .find(|(path, _)| path.ends_with(".kt"))
            .unwrap();
        for candidate in ["Duration", "Instant", "Uuid", "Uri"] {
            for method in ["WireReader.read", "WireWriter.write"] {
                assert_eq!(
                    kotlin.contains(&format!("fun {method}{candidate}(")),
                    candidate == helper,
                    "{method}{candidate} in {ty}-only bindings"
                );
            }
        }
    }
}

#[test]
fn kotlin_target_emits_the_shared_runtime() {
    let files = rendered_with_host(RUNTIME_FIXTURES, host());
    let runtime = files
        .iter()
        .filter(|file| file.path.ends_with(".kt"))
        .map(|file| format!("===== {} =====\n{}", file.path, file.source.runtime()))
        .collect::<Vec<_>>()
        .join("\n");

    insta::assert_snapshot!("runtime", runtime);
}

#[test]
fn kotlin_target_renders_host_variants_as_changes_to_their_default_case() {
    let default_view = |name: &str| rendered_case(support::case(name));
    [
        (
            "time_types",
            default_view("builtin_functions"),
            rendered_with(
                &["exports/builtin_functions"],
                host().time_types(KotlinTimeTypes::Kotlin),
            ),
        ),
        (
            "module_object_api_style",
            default_view("primitive_functions"),
            rendered_with(&["exports/primitive_functions"], module_object_host()),
        ),
        (
            "module_object_closure_payload_types",
            default_view("closure_direct_record_return"),
            rendered_with(
                &["exports/closure_direct_record_return"],
                module_object_host(),
            ),
        ),
        (
            "companion_factory_style",
            default_view("kotlin_class_handles"),
            rendered_with(&["exports/kotlin_class_handles"], companion_factory_host()),
        ),
        (
            "custom_type_mappings",
            default_view("custom_string_type_functions"),
            rendered_with(
                &["exports/custom_string_type_functions"],
                host().custom_mapping("Email", KotlinCustomMapping::url_string("URI")),
            ),
        ),
    ]
    .into_iter()
    .for_each(|(name, default, variant)| {
        insta::assert_snapshot!(name, support::diff(&default, &variant));
    });
}

#[test]
fn kotlin_target_uses_configured_c_header_in_jni_bridge() {
    let fixtures = support::baseline().fixtures;
    let default = rendered_with_host(fixtures, host());
    let configured = rendered_with_host(fixtures, host().c_header("jni/demo.h"));
    let bridge = |files: &[File]| view_of(files.iter().filter(|file| !file.path.ends_with(".kt")));
    let jni_source = configured
        .iter()
        .find(|file| file.path.ends_with("jni_glue.c"))
        .map(|file| &file.source.view)
        .expect("Kotlin target should render JNI glue");

    assert!(jni_source.contains("#include \"demo.h\""));
    assert!(!jni_source.contains("#include \"boltffi.h\""));
    assert_eq!(kotlin_view(&default), kotlin_view(&configured));
    insta::assert_snapshot!("bridge_files", bridge(&default));
    insta::assert_snapshot!(
        "configured_c_header",
        support::diff(&bridge(&default), &bridge(&configured))
    );
}

struct Expectation {
    fixtures: &'static [&'static str],
    host: fn() -> KotlinHost,
    present: &'static [&'static str],
    absent: &'static [&'static str],
    counts: &'static [(&'static str, usize)],
}

impl Expectation {
    fn new(
        fixtures: &'static [&'static str],
        present: &'static [&'static str],
        absent: &'static [&'static str],
    ) -> Self {
        Self {
            fixtures,
            host,
            present,
            absent,
            counts: &[],
        }
    }

    fn counting(self, counts: &'static [(&'static str, usize)]) -> Self {
        Self { counts, ..self }
    }

    fn hosted(self, host: fn() -> KotlinHost) -> Self {
        Self { host, ..self }
    }
}

fn module_object_host() -> KotlinHost {
    host().api_style(KotlinApiStyle::ModuleObject)
}

fn companion_factory_host() -> KotlinHost {
    host().factory_style(KotlinFactoryStyle::CompanionMethods)
}

fn mapped_custom_types_host() -> KotlinHost {
    host()
        .custom_mapping("Email", KotlinCustomMapping::url_string("URI"))
        .custom_mapping("Identifier", KotlinCustomMapping::uuid_string("UUID"))
}

#[test]
fn kotlin_target_renders_expected_fragments() {
    [
        Expectation::new(
            &["records/padded_direct_record"],
            &[
                "internal const val STRUCT_SIZE: Int = 12",
                "internal fun wireSize(): Int {\n        return 12",
                "reader.skip(2).readI32()",
                "writer.pad(2).writeI32(value)",
                ".also { reader.skip(3) }",
                "writer.writeU8(flag)\n        writer.pad(3)",
            ],
            &[],
        ),
        Expectation::new(
            &["records/empty_record_methods"],
            &[
                "object Marker {",
                "    fun describe(): String {",
                "    fun intoCode(): UInt {",
                "    fun touch(): Marker {",
            ],
            &[],
        ),
        Expectation::new(&["records/async_record_methods"], &[], &[])
            .counting(&[("return boltffiCallAsync(", 3)]),
        Expectation::new(
            &["constant/associated"],
            &[
                "val BLACK: Color",
                "val CHANNEL_COUNT: UByte\n",
                "get() = 4u",
                "val DEFAULT: Mode\n",
                "get() = Mode.FAST",
                "val FALLBACK: Mode\n",
                "val VARIANT_COUNT: UByte\n",
                "val INITIAL: State\n",
                "get() = State.Idle",
                "val MAX_COLORS: UByte\n",
                "get() = 16u",
                "external fun boltffi_const_",
                "5Color5BLACK",
            ],
            &["\nval BLACK: Color", "UNEXPORTED_ASSOCIATED"],
        ),
        Expectation::new(
            &["constant/enum_alias_collision"],
            &["DEFAULT("],
            &["val DEFAULT: Mode"],
        ),
        Expectation::new(
            &["direct_vector/unsigned_primitive_vector_parameter"],
            &[
                "fun echoU16(values: UShortArray): UShortArray",
                "fun echoU32(values: UIntArray): UIntArray",
                "fun echoU64(values: ULongArray): ULongArray",
                "external fun boltffi_function_4demo8echo_u16(values: ShortArray): ByteArray?",
                "external fun boltffi_function_4demo8echo_u32(values: IntArray): ByteArray?",
                "external fun boltffi_function_4demo8echo_u64(values: LongArray): ByteArray?",
                "Native.boltffi_function_4demo8echo_u16(values.asShortArray())",
                "Native.boltffi_function_4demo8echo_u32(values.asIntArray())",
                "Native.boltffi_function_4demo8echo_u64(values.asLongArray())",
                "DirectVectorCodec.readUShortArray",
                "DirectVectorCodec.readUIntArray",
                "DirectVectorCodec.readULongArray",
            ],
            &[],
        ),
        Expectation::new(
            &["callback/callback_status_result"],
            &[
                "catch (__boltffi_mapStatus_error: Throwable)",
                "return try { impl.mapStatus(status) } catch (__boltffi_mapStatus_error: Throwable) { throw BoltFfiErrorBufferException(",
            ],
            &["catch (__boltffi_mapStatus_error: String)"],
        )
        .counting(&[("impl.mapStatus(status)", 1)]),
        Expectation::new(
            &["callback/callback_encoded_status_result"],
            &[
                "catch (__boltffi_mapMessage_error: Throwable)",
                "val __boltffi_mapMessage_result = try { impl.mapMessage(key) } catch (__boltffi_mapMessage_error: Throwable) { throw BoltFfiErrorBufferException(",
            ],
            &["catch (__boltffi_mapMessage_error: String)"],
        )
        .counting(&[("impl.mapMessage(key)", 1)]),
        Expectation::new(
            &["callback/callback_handle_return"],
            &[
                "if (__boltffi_closed.compareAndSet(false, true)) {",
                "check(!__boltffi_closed.get()) { \"callback handle is closed\" }",
            ],
            &["private var closed"],
        ),
        Expectation::new(
            &["callback/async_callback_return_shapes"],
            &["\ninterface Listener {"],
            &["fun interface"],
        ),
        Expectation::new(
            &["callback/async_callback_unit_result"],
            &[
                "try { impl.remove(key.toUInt()) } catch (__boltffi_remove_error: LoadError) { throw BoltFfiErrorBufferException(",
                "Native.boltffi_async_callback_complete_Fallible_Void(callbackToken, callbackContext)",
            ],
            &[],
        ),
        Expectation::new(
            &["callback/async_callback_string_return"],
            &["fun interface Listener {"],
            &[],
        ),
        Expectation::new(&["records/collection_sizes"], &[], &[").toInt()"]),
        Expectation::new(
            &["records/encoded_with_direct_record"],
            &[
                "internal fun wireSize(): Int {\n        return 12",
                "writer.writeI32(x)",
                "writer.writeBool(active)\n        writer.pad(3)",
                "reader.readBool()\n            ).also { reader.skip(3) }",
                "reader.readI32()",
                "buffer.`get`(offset + 8)",
                "start.writeTo(writer)",
                "Point.fromReader(reader)",
            ],
            &[],
        ),
        Expectation::new(
            &["exports/class_named_map"],
            &[
                "class Map internal constructor",
                "kotlin.collections.Map<String, Int>",
            ],
            &[],
        ),
        Expectation::new(
            &["exports/kotlin_class_handles"],
            &[
                "internal fun boltffiHandle(): Long {",
                "check(handle != 0L) { \"Engine is closed\" }",
                "Native.boltffi_method_class_4demo6Engine5value(this.boltffiHandle())",
                "other.__boltffiTakeHandle()",
                "other?.__boltffiTakeHandle() ?: 0L",
            ],
            &["this.handle", "other.handle", "other?.handle"],
        ),
        Expectation::new(
            &["exports/parameter_defaults"],
            &[
                "fun greet(name: String, greeting: String = \"world\", times: UInt = 3u, offset: Long = -1, shout: Boolean = true, ratio: Float = 0.5f, mode: Mode = Mode.SLOW, suffix: String? = null, limit: UShort? = 7u): String",
                "constructor(port: UShort = 8080u)",
                "private fun new(port: UShort): Server",
                "suspend fun start(port: UShort, first: Handler? = null, second: Handler? = null)",
                "fun port(mapped: Boolean = false)",
                "val value: Int = 3",
                "fun withValue(value: Int = 5): NamedAmount",
                "val floor: Long = Long.MIN_VALUE",
                "val ceiling: ULong = 18446744073709551615uL",
                "val start: Long = Long.MIN_VALUE,",
                "val end: ULong = 18446744073709551615uL",
                "fun span(start: Long = Long.MIN_VALUE, end: ULong = 18446744073709551615uL): ULong",
                "val limit: UInt? = null",
                "fun throttle(limit: UInt? = null): UInt?",
            ],
            &[
                "fun new(port: UShort =",
                "fun new(value: Int",
                "external fun boltffi_greet(name: String, greeting: String =",
            ],
        ),
        Expectation::new(
            &["exports/parameter_defaults"],
            &["fun new(port: UShort = 8080u): Server"],
            &["constructor(port: UShort", "private fun new"],
        )
        .hosted(companion_factory_host),
        Expectation::new(
            &["exports/parameter_defaults"],
            &[
                "email: java.net.URI = java.net.URI.create(\"mailto:ada@example.com\")",
                "email: java.net.URI? = java.net.URI.create(\"mailto:ada@example.com\")",
                "optionalEmail: java.net.URI? = null",
                "identifier: java.util.UUID = java.util.UUID.fromString(\"01234567-89ab-cdef-0123-456789abcdef\")",
            ],
            &[],
        )
        .hosted(mapped_custom_types_host),
        Expectation::new(
            &["exports/long_initializer"],
            &[
                "constructor(balance: Long)",
                "private fun new(balance: Long): Ledger",
                "constructor(count: ULong)",
                "private fun new(count: ULong): Tally",
            ],
            &["constructor(internal val handle: Long)"],
        ),
        Expectation::new(
            &["exports/closure_direct_record_return"],
            &[
                "fun interface ClosureToDemoPoint",
                "fun invoke(): Demo.Point",
                "object Demo {",
            ],
            &[],
        )
        .hosted(module_object_host),
    ]
    .into_iter()
    .for_each(|expectation| {
        let rendered = rendered_with(expectation.fixtures, (expectation.host)());
        expectation.present.iter().for_each(|fragment| {
            assert!(rendered.contains(fragment), "missing `{fragment}` in:\n{rendered}");
        });
        expectation.absent.iter().for_each(|fragment| {
            assert!(!rendered.contains(fragment), "unexpected `{fragment}` in:\n{rendered}");
        });
        expectation.counts.iter().for_each(|(fragment, count)| {
            assert_eq!(rendered.matches(fragment).count(), *count, "`{fragment}` in:\n{rendered}");
        });
    });
}

#[test]
fn kotlin_target_qualifies_maps_beside_a_class_named_map() {
    let rendered = rendered(&["exports/class_named_map"]);

    assert!(
        rendered
            .match_indices("Map<")
            .all(|(index, _)| rendered[..index].ends_with("kotlin.collections.")),
        "every map type is qualified, so an exported class named Map cannot shadow it"
    );
}

#[test]
fn kotlin_target_rejects_callback_methods_shadowing_handle_members() {
    let error = host()
        .into_target()
        .expect("Kotlin target")
        .render(&support::bindings(
            r#"
            #[export]
            pub trait Listener {
                fn raw_handle(&self) -> u32;
            }

            #[export]
            pub fn make_listener() -> Box<dyn Listener> {
                loop {}
            }
            "#,
        ))
        .expect_err("a callback method shadowing the generated handle members must not render");
    assert!(
        matches!(
            &error,
            Error::KotlinNameCollision { scope, name }
                if scope == "ListenerHandle" && name == "rawHandle()"
        ),
        "{error:?}"
    );
}

fn kotlin_compiler() -> Option<PathBuf> {
    kotlin_compiler_with_probe(&["-version"])
}

fn kotlin_compiler_with_probe(probe: &[&str]) -> Option<PathBuf> {
    let compiler = if cfg!(windows) {
        "kotlinc.bat"
    } else {
        "kotlinc"
    };
    env::split_paths(&env::var_os("PATH")?)
        .find_map(|directory| directory.join(compiler).canonicalize().ok())
        .filter(|compiler| {
            Command::new(compiler)
                .args(probe)
                .output()
                .is_ok_and(|output| output.status.success())
        })
}

fn run_with_generated_kotlin(
    compiler: &Path,
    label: &str,
    files: Vec<(String, String)>,
    caller_file: &str,
    caller: &str,
) {
    let kotlin_home = env::var_os("KOTLIN_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            compiler
                .parent()
                .and_then(Path::parent)
                .expect("Kotlin compiler installation directory")
                .to_path_buf()
        });
    let coroutines = ["lib", "libexec/lib"]
        .into_iter()
        .map(|directory| {
            kotlin_home
                .join(directory)
                .join("kotlinx-coroutines-core-jvm.jar")
        })
        .find(|path| path.is_file())
        .expect("Kotlin installation must include kotlinx-coroutines-core-jvm.jar");
    let directory = env::temp_dir().join(format!(
        "boltffi-kotlin-{label}-{}-{}",
        std::process::id(),
        UNIX_EPOCH.elapsed().expect("system clock").as_nanos()
    ));
    fs::create_dir_all(&directory).expect("create Kotlin test directory");
    let source_paths = files
        .into_iter()
        .filter(|(path, _)| path.ends_with(".kt"))
        .map(|(path, source)| {
            let path = directory.join(path);
            fs::create_dir_all(path.parent().expect("generated Kotlin directory"))
                .expect("create generated Kotlin directory");
            fs::write(&path, source).expect("write generated Kotlin");
            path
        })
        .collect::<Vec<_>>();
    let caller_path = directory.join(caller_file);
    fs::write(&caller_path, caller).expect("write Kotlin caller");
    let jar = directory.join(format!("{label}.jar"));
    let compilation = Command::new(compiler)
        .arg("-classpath")
        .arg(&coroutines)
        .args(&source_paths)
        .arg(caller_path)
        .args(["-include-runtime", "-d"])
        .arg(&jar)
        .output()
        .expect("run Kotlin compiler");
    assert!(
        compilation.status.success(),
        "generated Kotlin failed to compile in {}:\n{}\n{}",
        directory.display(),
        String::from_utf8_lossy(&compilation.stdout),
        String::from_utf8_lossy(&compilation.stderr)
    );
    let main_class = format!(
        "com.boltffi.demo.{}Kt",
        Path::new(caller_file)
            .file_stem()
            .and_then(|name| name.to_str())
            .expect("Kotlin caller file name")
    );
    let execution = Command::new("java")
        .arg("-classpath")
        .arg(env::join_paths([&jar, &coroutines]).expect("Kotlin runtime classpath"))
        .arg(main_class)
        .output()
        .expect("run Kotlin caller");
    assert!(
        execution.status.success(),
        "Kotlin {label} assertions failed:\n{}\n{}",
        String::from_utf8_lossy(&execution.stdout),
        String::from_utf8_lossy(&execution.stderr)
    );
    fs::remove_dir_all(directory).expect("remove Kotlin test directory");
}

#[test]
fn kotlin_exception_messages_compile_and_preserve_payloads() {
    let Some(compiler) = kotlin_compiler() else {
        eprintln!("Kotlin compiler is unavailable; exception runtime coverage runs in the demo");
        return;
    };

    run_with_generated_kotlin(
        &compiler,
        "error-messages",
        files(&support::fixture("enums/error_message")),
        "ErrorMessages.kt",
        include_str!("fixtures/kotlin/error_messages.kt"),
    );
}

#[test]
fn kotlin_target_rejects_incompatible_exception_properties() {
    let target = KotlinHost::new("com.boltffi.demo", "Demo")
        .expect("Kotlin host")
        .into_target()
        .expect("Kotlin target");

    [
        (
            "pub enum ServiceError { Failed { message: u32 } }",
            "ServiceError.Failed",
            "message",
        ),
        (
            "pub enum ServiceError { Failed { message: Option<u32> } }",
            "ServiceError.Failed",
            "message",
        ),
        (
            "pub enum ServiceError { Failed { cause: String } }",
            "ServiceError.Failed",
            "cause",
        ),
        (
            "#[repr(C)] pub struct ServiceError { pub message: u32 }",
            "ServiceError",
            "message",
        ),
        (
            "pub struct ServiceError { pub cause: String }",
            "ServiceError",
            "cause",
        ),
        (
            "pub enum ServiceError { Failed { localized_message: String } }",
            "ServiceError.Failed",
            "localizedMessage",
        ),
        (
            "pub enum ServiceError { Failed { localized_message: Option<String> } }",
            "ServiceError.Failed",
            "localizedMessage",
        ),
        (
            "pub struct ServiceError { pub localized_message: String }",
            "ServiceError",
            "localizedMessage",
        ),
    ]
    .into_iter()
    .for_each(|(declaration, expected_scope, expected_name)| {
        let source = format!(
            "#[error] {declaration}\n\
             #[export] pub fn fail() -> Result<(), ServiceError> {{ Ok(()) }}"
        );
        let error = target
            .render(&support::bindings(&source))
            .expect_err("incompatible exception properties must not render");

        assert!(
            matches!(
                &error,
                Error::KotlinNameCollision { scope, name }
                    if scope == expected_scope && name == expected_name
            ),
            "{error:?}"
        );
    });
}

#[test]
fn kotlin_target_rejects_methods_shadowing_generated_class_members() {
    let render = |source: &str| {
        KotlinHost::new("com.boltffi.demo", "Demo")
            .expect("Kotlin host")
            .into_target()
            .expect("Kotlin target")
            .render(&support::bindings(source))
    };

    let error = render(
        r#"
        #[export]
        pub struct Engine {
            value: i64,
        }

        #[export]
        impl Engine {
            pub fn new() -> Self {
                Self { value: 0 }
            }

            pub fn boltffi_handle(&self) -> i64 {
                self.value
            }
        }
        "#,
    )
    .expect_err("a method shadowing the generated handle accessor must not render");
    assert!(
        matches!(
            &error,
            Error::KotlinNameCollision { scope, name }
                if scope == "Engine" && name == "boltffiHandle()"
        ),
        "{error:?}"
    );

    let error = render(
        r#"
        #[export]
        pub struct Engine {
            value: i64,
        }

        #[export]
        impl Engine {
            pub fn new() -> Self {
                Self { value: 0 }
            }

            pub fn close(&self) {}
        }
        "#,
    )
    .expect_err("a method shadowing the generated close() must not render");
    assert!(
        matches!(
            &error,
            Error::KotlinNameCollision { scope, name }
                if scope == "Engine" && name == "close()"
        ),
        "{error:?}"
    );

    render(
        r#"
        #[export]
        pub struct Engine {
            value: i64,
        }

        #[export]
        impl Engine {
            pub fn new() -> Self {
                Self { value: 0 }
            }

            pub fn close(&self, force: bool) {
                let _ = force;
            }
        }
        "#,
    )
    .expect("close overloads taking parameters remain valid");
}

#[test]
fn kotlin_generated_defaults_and_long_initializers_compile() {
    let Some(compiler) = kotlin_compiler() else {
        eprintln!("Kotlin compiler is unavailable; default-argument coverage runs in the demo");
        return;
    };

    let source = support::fixtures(&["exports/parameter_defaults", "exports/long_initializer"]);
    [
        KotlinHost::new("com.boltffi.demo", "Demo").expect("Kotlin host"),
        KotlinHost::new("com.boltffi.demo", "Demo")
            .expect("Kotlin host")
            .custom_mapping("Email", KotlinCustomMapping::url_string("URI"))
            .custom_mapping("Identifier", KotlinCustomMapping::uuid_string("UUID")),
    ]
    .into_iter()
    .for_each(|host| {
        run_with_generated_kotlin(
            &compiler,
            "defaults",
            files_with_host(&source, host),
            "DefaultsAndInitializers.kt",
            include_str!("fixtures/kotlin/defaults_and_initializers.kt"),
        );
    });
}

#[test]
fn kotlin_wire_tags_compile_and_preserve_optional_and_result_payloads() {
    let source = support::fixtures(&[
        "exports/result_values",
        "enums/shape",
        "records/unsigned_defaults",
    ]);
    let files = files_with_host(
        &source,
        KotlinHost::new("com.boltffi.demo", "Demo").expect("Kotlin host"),
    );
    let kotlin = files
        .iter()
        .find(|(path, _)| path.ends_with(".kt"))
        .map(|(_, contents)| contents)
        .expect("generated Kotlin");
    assert!(!kotlin.contains("0.toUByte()"));
    assert!(!kotlin.contains("1.toUByte()"));
    assert!(!kotlin.contains("0.toUInt()"));

    let Some(compiler) = kotlin_compiler() else {
        eprintln!("Kotlin compiler is unavailable");
        return;
    };
    run_with_generated_kotlin(
        &compiler,
        "wire-tags",
        files,
        "WireTags.kt",
        include_str!("fixtures/kotlin/wire_tags.kt"),
    );
}

#[test]
fn kotlin_time_types_preserve_the_wire_format_and_jni_contract() {
    let source = r#"
        #[data]
        pub struct Timing {
            pub elapsed: Duration,
            pub timestamp: SystemTime,
        }

        #[export]
        pub struct Countdown;

        #[export]
        impl Countdown {
            pub fn new(delay: Duration) -> Self { Self }
            pub fn from_seconds(seconds: u64) -> Self { Self }
            pub fn from_optional(delay: Option<Duration>) -> Self { Self }
        }

        #[export]
        pub fn observe(callback: impl Fn(Option<Duration>) -> SystemTime) {}

        #[export]
        pub fn echo(value: Vec<Option<Duration>>) -> Vec<Option<Duration>> { value }
    "#;
    let java = files(source);
    let kotlin = files_with_host(source, host().time_types(KotlinTimeTypes::Kotlin));
    for (path, contents) in &kotlin {
        let (_, original) = java.iter().find(|(name, _)| name == path).unwrap();
        if path.ends_with(".kt") {
            assert!(!contents.contains("java.time."));
            assert!(!original.contains("kotlin.time."));
        } else {
            assert_eq!(contents, original, "{path}");
        }
    }

    // A newer compiler can still target an older API where Instant is experimental.
    let Some(compiler) =
        kotlin_compiler_with_probe(&["-e", "kotlin.time.Instant.fromEpochSeconds(0L)"])
    else {
        eprintln!("Skipping the Instant runtime check, which requires Kotlin 2.3+");
        return;
    };
    // Give the default bindings their own package so both codecs can run in one JVM.
    let mut modules = kotlin;
    modules.extend(files_with_host(
        source,
        KotlinHost::new("com.boltffi.legacy", "Demo").expect("Kotlin host"),
    ));
    run_with_generated_kotlin(
        &compiler,
        "time-types",
        modules,
        "TimeTypes.kt",
        include_str!("fixtures/kotlin/time_types.kt"),
    );
}

#[test]
fn kotlin_target_closes_native_loader_if_body_when_desktop_loader_is_none() {
    let host = KotlinHost::new("com.boltffi.demo", "Demo")
        .expect("Kotlin host")
        .desktop_loader(KotlinDesktopLoader::None);

    let files = files_with_host(&support::fixture("exports/primitive_functions"), host);
    let (_, contents) = files
        .iter()
        .find(|(path, _)| path.ends_with(".kt"))
        .expect("Kotlin target should render a Kotlin source file");

    let open_braces = contents.matches('{').count();
    let close_braces = contents.matches('}').count();
    assert_eq!(
        open_braces, close_braces,
        "unbalanced braces ({open_braces} open, {close_braces} close) when desktop_loader is \
         none:\n{contents}"
    );
}

#[test]
fn mutable_direct_parameters_are_refused_instead_of_losing_the_write() {
    let output = host()
        .into_target()
        .expect("Kotlin target")
        .render_partial(&support::bindings(&support::fixtures(&[
            "exports/mutable_direct_parameters",
        ])))
        .expect("Kotlin target renders partially");
    let refused = output
        .coverage()
        .unsupported()
        .iter()
        .map(|unsupported| {
            format!(
                "{} {}: {}",
                unsupported.declaration().kind(),
                unsupported.declaration().name(),
                unsupported.reason()
            )
        })
        .collect::<Vec<_>>();

    assert_eq!(
        refused,
        [
            "function bump: mutable direct parameter",
            "function shift: mutable direct parameter",
            "function toggle: mutable direct parameter",
        ]
    );
    assert!(output.files().iter().any(|file| {
        file.contents()
            .contains("fun readOnly(point: Point): Double")
    }));
}

#[test]
fn kotlin_target_compares_array_fields_by_content() {
    let rendered = rendered(&["records/array_fields"]);

    [
        "        if (other !is Blob) return false",
        "this.payload.contentEquals(other.payload)",
        "this.checksum.contentEquals(other.checksum)",
        "this.ratio.equals(other.ratio)",
        "result = 31 * result + this.samples.contentHashCode()",
        "        if (other !is BlobError) return false",
        "            if (other !is Data) return false",
        "        override fun hashCode(): kotlin.Int = this.payload.contentHashCode()",
        "this.pages[index].indices.all { index1 -> this.pages[index][index1].contentEquals(other.pages[index][index1]) }",
        "(this.maybeChunks?.let { left -> other.maybeChunks?.let { right -> left.size == right.size",
        "?: false } ?: (other.maybeChunks == null))",
        "this.named.entries.fold(0) { hash, entry -> hash + entry.key.hashCode().xor(entry.value.contentHashCode()) }",
    ]
    .into_iter()
    .for_each(|expected| assert!(rendered.contains(expected), "missing `{expected}`"));
    assert!(!rendered.contains("if (other !is Label) return false"));
    assert!(!rendered.contains("if (other !is Named) return false"));
}

#[test]
fn kotlin_array_fields_compare_by_content_at_runtime() {
    let Some(compiler) = kotlin_compiler() else {
        eprintln!("Kotlin compiler is unavailable; skipping array field runtime assertions");
        return;
    };

    run_with_generated_kotlin(
        &compiler,
        "array-fields",
        files(&support::fixtures(&["records/array_fields"])),
        "ArrayFields.kt",
        include_str!("fixtures/kotlin/array_fields.kt"),
    );
}

#[test]
fn kotlin_stream_handles_outlive_in_flight_native_calls() {
    let Some(compiler) = kotlin_compiler() else {
        eprintln!("Kotlin compiler is unavailable; stream lifecycle coverage runs in the demo");
        return;
    };

    run_with_generated_kotlin(
        &compiler,
        "stream-lifecycle",
        files(&support::fixtures(&["stream/protocol_functions"])),
        "StreamLifecycle.kt",
        include_str!("fixtures/kotlin/stream_lifecycle.kt"),
    );
}

#[test]
fn kotlin_encoded_receivers_do_not_share_a_buffer_with_a_same_named_argument() {
    let source = r#"
        #[data]
        pub struct Label { pub text: String }

        #[data(impl)]
        impl Label {
            pub fn compare(&self, label: Label) -> bool { false }
        }

        #[data]
        pub enum Choice { Text(String), Empty }

        #[data(impl)]
        impl Choice {
            pub async fn compare(&self, choice: Choice) -> bool { false }
        }
    "#;
    let generated = files(source);
    let (_, kotlin) = generated
        .iter()
        .find(|(path, _)| path.ends_with(".kt"))
        .unwrap();
    for argument in ["label", "choice"] {
        let buffers = format!(
            "(__boltffi_receiver.directBuffer(), __boltffi_receiver.size(), __boltffi_{argument}_wire.directBuffer(), __boltffi_{argument}_wire.size())"
        );
        assert!(
            kotlin.contains(&buffers),
            "expected distinct JNI arguments for {argument}"
        );
    }
}

#[test]
fn kotlin_wire_writer_pool_reuses_and_evicts_writers_at_runtime() {
    let Some(compiler) = kotlin_compiler() else {
        eprintln!("Kotlin compiler is unavailable; skipping wire writer pool runtime assertions");
        return;
    };

    let source = r#"
        #[export]
        pub fn echo_duration(value: Duration) -> Duration { value }

        #[export]
        pub async fn send_durations(first: Duration, rest: Vec<Option<Duration>>) {}

        #[export]
        pub trait Timer {
            fn delay(&self) -> Duration;
        }
    "#;
    run_with_generated_kotlin(
        &compiler,
        "wire-writer-pool",
        files_with_host(source, host().time_types(KotlinTimeTypes::Kotlin)),
        "WireWriterPool.kt",
        include_str!("fixtures/kotlin/wire_writer_pool.kt"),
    );
}

#[test]
fn kotlin_wire_writer_encodes_utf8_and_arrays_at_runtime() {
    let Some(compiler) = kotlin_compiler() else {
        eprintln!("Kotlin compiler is unavailable; skipping wire writer UTF-8 runtime assertions");
        return;
    };

    run_with_generated_kotlin(
        &compiler,
        "wire-writer-utf8",
        files(&support::fixture("records/array_fields")),
        "WireWriterUtf8.kt",
        include_str!("fixtures/kotlin/wire_writer_utf8.kt"),
    );
}
