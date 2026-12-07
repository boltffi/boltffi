use std::collections::BTreeSet;

#[cfg(not(miri))]
use boltffi_ast::PackageInfo;
#[cfg(not(miri))]
use boltffi_backend::bridge::c::CBridge;
#[cfg(not(miri))]
use boltffi_backend::core::bridge::BridgeBackend;
#[cfg(not(miri))]
use boltffi_binding::{
    Bindings, Crossing, Decl, EnumDecl, Native, Param, Receive, RecordDecl, Signature, TypeRef,
    lower,
};

#[cfg(not(miri))]
fn source_contract() -> boltffi_ast::SourceContract {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("lib.rs");
    boltffi_test_source::scan_source(&source, PackageInfo::new("boltffi_tests", None))
        .expect("scan test package")
}

#[cfg(not(miri))]
fn c_published_function_symbols() -> BTreeSet<String> {
    let bindings = native_bindings();
    let bridge = CBridge::default_header().expect("C bridge");
    let contract = bridge.build_contract(&bindings).expect("C bridge contract");
    contract
        .functions()
        .iter()
        .chain(
            contract
                .callbacks()
                .iter()
                .flat_map(|callback| [callback.register(), callback.create_handle()]),
        )
        .map(|function| function.name().to_owned())
        .collect()
}

#[cfg(not(miri))]
fn native_symbol_names() -> BTreeSet<String> {
    native_bindings()
        .symbols()
        .symbols()
        .iter()
        .map(|symbol| symbol.name().as_str().to_owned())
        .collect()
}

#[cfg(not(miri))]
fn native_bindings() -> Bindings<Native> {
    let source = source_contract();
    lower::<Native>(&boltffi_testing::compiled(source)).expect("lower test package")
}

fn asserted_symbols() -> BTreeSet<String> {
    boltffi_tests::contract::ASSERTED_SYMBOLS
        .iter()
        .map(|symbol| (*symbol).to_owned())
        .collect()
}

fn c_harness_symbols() -> BTreeSet<String> {
    boltffi_tests::contract::C_HARNESS_SYMBOLS
        .iter()
        .map(|symbol| (*symbol).to_owned())
        .collect()
}

fn signature_only_c_symbol(symbol: &str) -> bool {
    symbol.ends_with("_panic_message")
        || symbol.ends_with("_cancel")
        || symbol
            == "boltffi_async_method_class_13boltffi_tests15CancellableTask17long_running_task_complete"
}

#[cfg(not(miri))]
fn assert_symbol_sets_eq(
    actual_name: &str,
    actual: BTreeSet<String>,
    expected_name: &str,
    expected: BTreeSet<String>,
) {
    let missing = expected
        .difference(&actual)
        .cloned()
        .collect::<Vec<String>>();
    let extra = actual
        .difference(&expected)
        .cloned()
        .collect::<Vec<String>>();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "{actual_name} differs from {expected_name}; missing: {missing:#?}; extra: {extra:#?}"
    );
}

#[test]
#[cfg(not(miri))]
fn generated_signature_assertions_cover_every_c_contract_function() {
    assert_symbol_sets_eq(
        "asserted symbols",
        asserted_symbols(),
        "C published functions",
        c_published_function_symbols(),
    );
}

#[test]
#[cfg(not(miri))]
fn generated_signature_assertions_cover_every_native_symbol() {
    assert_symbol_sets_eq(
        "asserted symbols",
        asserted_symbols(),
        "native symbols",
        native_symbol_names(),
    );
}

#[test]
#[cfg(not(miri))]
fn c_contract_functions_name_native_symbols() {
    assert_symbol_sets_eq(
        "C published functions",
        c_published_function_symbols(),
        "native symbols",
        native_symbol_names(),
    );
}

#[test]
fn c_harness_executes_every_runtime_contract_symbol() {
    let c_symbols = c_harness_symbols();
    let missing = asserted_symbols()
        .difference(&c_symbols)
        .filter(|symbol| !signature_only_c_symbol(symbol))
        .cloned()
        .collect::<Vec<_>>();
    assert!(
        missing.is_empty(),
        "C harness misses runtime symbols: {missing:#?}"
    );
}

#[test]
fn c_harness_exercises_the_async_cancellation_path() {
    let c_symbols = c_harness_symbols();
    [
        "boltffi_method_class_13boltffi_tests15CancellableTask17long_running_task",
        "boltffi_async_method_class_13boltffi_tests15CancellableTask17long_running_task_poll",
        "boltffi_async_method_class_13boltffi_tests15CancellableTask17long_running_task_cancel",
        "boltffi_async_method_class_13boltffi_tests15CancellableTask17long_running_task_free",
    ]
    .into_iter()
    .for_each(|symbol| assert!(c_symbols.contains(symbol), "C harness misses {symbol}"));
}

#[test]
fn generated_signature_assertions_cover_mutable_byte_fixture() {
    assert!(asserted_symbols().contains("boltffi_function_13boltffi_tests10fill_bytes"));
}

#[test]
#[cfg(not(miri))]
fn mutable_byte_fixture_lowers_to_encoded_mutable_receive() {
    let bindings = native_bindings();
    let function_names = bindings
        .decls()
        .iter()
        .filter_map(|decl| match decl {
            Decl::Function(function) => Some(function.name().as_path_string()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let function = bindings
        .decls()
        .iter()
        .find_map(|decl| match decl {
            Decl::Function(function) if function.name().as_path_string() == "fill::bytes" => {
                Some(function)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("fill_bytes function in {function_names:?}"));
    let parameter = &function.callable().params()[0];
    assert_eq!(parameter.receive(), Receive::ByMutRef);
    match parameter.crossing() {
        Crossing::Encoded(encoded) => assert_eq!(encoded.ty(), &TypeRef::Bytes),
        other => panic!("expected mutable encoded byte parameter, got {other:?}"),
    }
}

#[test]
#[cfg(not(miri))]
fn lowering_produces_the_claimed_crossing_matrix() {
    let actual = crossing_rows(&native_bindings());
    let expected = [
        "decl:callback",
        "decl:class",
        "decl:constant",
        "decl:custom-type",
        "decl:enum:c-style",
        "decl:enum:data",
        "decl:function",
        "decl:record:direct",
        "decl:record:encoded",
        "decl:stream",
        "error:encoded:return-slot",
        "error:none",
        "param:closure",
        "param:custom",
        "param:direct:by-mut-ref",
        "param:direct:by-ref",
        "param:direct:by-value",
        "param:direct-vec",
        "param:encoded:by-mut-ref",
        "param:encoded:by-ref",
        "param:encoded:by-value",
        "param:handle:by-ref",
        "param:handle:by-value",
        "param:scalar-option",
        "receiver:by-mut-ref",
        "receiver:by-ref",
        "return:closure:return-slot",
        "return:custom",
        "return:direct:return-slot",
        "return:direct-vec:return-slot",
        "return:encoded:return-slot",
        "return:handle:return-slot",
        "return:scalar-option:return-slot",
        "return:void",
    ]
    .into_iter()
    .collect::<BTreeSet<_>>();
    assert_eq!(actual, expected);
}

#[cfg(not(miri))]
fn crossing_rows(bindings: &Bindings<Native>) -> BTreeSet<&'static str> {
    let mut rows = BTreeSet::new();
    bindings
        .decls()
        .iter()
        .for_each(|decl| collect_decl_rows(decl, &mut rows));
    rows
}

#[cfg(not(miri))]
fn collect_decl_rows(decl: &Decl<Native>, rows: &mut BTreeSet<&'static str>) {
    match decl {
        Decl::Record(record) => collect_record_rows(record, rows),
        Decl::Enum(enumeration) => collect_enum_rows(enumeration, rows),
        Decl::Function(function) => {
            rows.insert("decl:function");
            collect_callable_rows(function.callable(), rows);
        }
        Decl::Class(class) => {
            rows.insert("decl:class");
            class
                .initializers()
                .iter()
                .for_each(|initializer| collect_callable_rows(initializer.callable(), rows));
            class
                .methods()
                .iter()
                .for_each(|method| collect_callable_rows(method.callable(), rows));
        }
        Decl::Callback(_) => {
            rows.insert("decl:callback");
        }
        Decl::Stream(_) => {
            rows.insert("decl:stream");
        }
        Decl::Constant(_) => {
            rows.insert("decl:constant");
        }
        Decl::CustomType(_) => {
            rows.insert("decl:custom-type");
        }
    }
}

#[cfg(not(miri))]
fn collect_record_rows(record: &RecordDecl<Native>, rows: &mut BTreeSet<&'static str>) {
    match record {
        RecordDecl::Direct(record) => {
            rows.insert("decl:record:direct");
            record
                .initializers()
                .iter()
                .for_each(|initializer| collect_callable_rows(initializer.callable(), rows));
            record
                .methods()
                .iter()
                .for_each(|method| collect_callable_rows(method.callable(), rows));
        }
        RecordDecl::Encoded(record) => {
            rows.insert("decl:record:encoded");
            record
                .initializers()
                .iter()
                .for_each(|initializer| collect_callable_rows(initializer.callable(), rows));
            record
                .methods()
                .iter()
                .for_each(|method| collect_callable_rows(method.callable(), rows));
        }
    }
}

#[cfg(not(miri))]
fn collect_enum_rows(enumeration: &EnumDecl<Native>, rows: &mut BTreeSet<&'static str>) {
    match enumeration {
        EnumDecl::CStyle(enumeration) => {
            rows.insert("decl:enum:c-style");
            enumeration
                .initializers()
                .iter()
                .for_each(|initializer| collect_callable_rows(initializer.callable(), rows));
            enumeration
                .methods()
                .iter()
                .for_each(|method| collect_callable_rows(method.callable(), rows));
        }
        EnumDecl::Data(enumeration) => {
            rows.insert("decl:enum:data");
            enumeration
                .initializers()
                .iter()
                .for_each(|initializer| collect_callable_rows(initializer.callable(), rows));
            enumeration
                .methods()
                .iter()
                .for_each(|method| collect_callable_rows(method.callable(), rows));
        }
    }
}

#[cfg(not(miri))]
fn collect_callable_rows(callable: &Signature<Native>, rows: &mut BTreeSet<&'static str>) {
    match callable.receiver() {
        Some(Receive::ByValue) => {
            rows.insert("receiver:by-value");
        }
        Some(Receive::ByRef) => {
            rows.insert("receiver:by-ref");
        }
        Some(Receive::ByMutRef) => {
            rows.insert("receiver:by-mut-ref");
        }
        None => {}
    }
    callable
        .params()
        .iter()
        .for_each(|param| collect_param_rows(param, rows));
    collect_return_rows(callable.returns(), rows);
    rows.insert(match callable.error() {
        None => "error:none",
        Some(_) => "error:encoded:return-slot",
    });
}

#[cfg(not(miri))]
fn collect_param_rows(param: &Param<Native>, rows: &mut BTreeSet<&'static str>) {
    rows.insert(match param.crossing() {
        Crossing::Direct(_) => receive_row("param:direct", param.receive()),
        Crossing::Encoded(_) => receive_row("param:encoded", param.receive()),
        Crossing::Handle { .. } => receive_row("param:handle", param.receive()),
        Crossing::ScalarOption { .. } => "param:scalar-option",
        Crossing::DirectVec { .. } => "param:direct-vec",
        Crossing::Closure(_) => "param:closure",
        Crossing::Custom { .. } => "param:custom",
    });
}

#[cfg(not(miri))]
fn collect_return_rows(returns: Option<&Crossing<Native>>, rows: &mut BTreeSet<&'static str>) {
    rows.insert(match returns {
        None => "return:void",
        Some(Crossing::Direct(_)) => "return:direct:return-slot",
        Some(Crossing::Encoded(_)) => "return:encoded:return-slot",
        Some(Crossing::Handle { .. }) => "return:handle:return-slot",
        Some(Crossing::ScalarOption { .. }) => "return:scalar-option:return-slot",
        Some(Crossing::DirectVec { .. }) => "return:direct-vec:return-slot",
        Some(Crossing::Closure(_)) => "return:closure:return-slot",
        Some(Crossing::Custom { .. }) => "return:custom",
    });
}

#[cfg(not(miri))]
fn receive_row(prefix: &'static str, receive: Receive) -> &'static str {
    match (prefix, receive) {
        ("param:direct", Receive::ByValue) => "param:direct:by-value",
        ("param:direct", Receive::ByRef) => "param:direct:by-ref",
        ("param:direct", Receive::ByMutRef) => "param:direct:by-mut-ref",
        ("param:encoded", Receive::ByValue) => "param:encoded:by-value",
        ("param:encoded", Receive::ByRef) => "param:encoded:by-ref",
        ("param:encoded", Receive::ByMutRef) => "param:encoded:by-mut-ref",
        ("param:handle", Receive::ByValue) => "param:handle:by-value",
        ("param:handle", Receive::ByRef) => "param:handle:by-ref",
        ("param:handle", Receive::ByMutRef) => "param:handle:by-mut-ref",
        _ => unreachable!(),
    }
}
