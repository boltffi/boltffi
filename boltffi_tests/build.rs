use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::io;
use std::path::PathBuf;

use boltffi_ast::{PackageInfo, SourceContract};
use boltffi_backend::bridge::c::{
    CBridge, CBridgeContract, Function, Parameter, ParameterKind, Record, Type,
};
use boltffi_backend::core::{BridgeBackend, GeneratedOutput};
use boltffi_binding::{
    Bindings, Decl, EnumDecl, HandlePresence, Native, RecordDecl, Signature, lower,
};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};

fn main() {
    let paths = BuildPaths::from_env();
    println!("cargo:rustc-check-cfg=cfg(boltffi_pending_constants)");
    println!("cargo:rerun-if-changed={}", paths.source.display());
    println!("cargo:rerun-if-changed={}", paths.src.display());
    println!("cargo:rerun-if-changed=tests/callback_class_handles.c");

    let source = boltffi_testing::compiled(source_contract(&paths));
    let bindings = lower::<Native>(&source).expect("test contract lowers");
    let bridge = CBridge::default_header().expect("C bridge");
    let contract = bridge
        .build_contract(&bindings)
        .expect("C bridge contract builds");
    let output = bridge
        .render_bridge(&bindings, &contract)
        .expect("C bridge renders");
    let signature_map = SignatureMap::new(&bindings, &contract);

    GeneratedContract::new(&paths, signature_map)
        .write(&contract)
        .expect("write generated contract checks");
    CGlue::new(&paths)
        .write(&contract, &output)
        .expect("write C glue harness");
}

struct BuildPaths {
    source: PathBuf,
    src: PathBuf,
    out: PathBuf,
}

struct GeneratedContract<'paths> {
    paths: &'paths BuildPaths,
    signature_map: SignatureMap,
}

struct CGlue<'paths> {
    paths: &'paths BuildPaths,
}

struct SignatureMap {
    direct_records: BTreeMap<String, String>,
    c_style_enums: BTreeMap<String, String>,
    callback_vtables: BTreeMap<String, String>,
    nullable_closures: BTreeSet<(String, usize)>,
    span_elements: BTreeMap<(String, usize), Type>,
}

enum SignaturePosition {
    Input,
    Output,
}

impl BuildPaths {
    fn from_env() -> Self {
        let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("manifest dir"));
        let source = manifest.join("src").join("lib.rs");
        let src = manifest.join("src");
        let out = PathBuf::from(env::var("OUT_DIR").expect("out dir"));
        Self { source, src, out }
    }
}

impl<'paths> GeneratedContract<'paths> {
    fn new(paths: &'paths BuildPaths, signature_map: SignatureMap) -> Self {
        Self {
            paths,
            signature_map,
        }
    }

    fn write(&self, contract: &CBridgeContract) -> std::io::Result<()> {
        fs::write(
            self.paths.out.join("signature_asserts.rs"),
            self.signature_asserts(contract).to_string(),
        )?;
        fs::write(
            self.paths.out.join("layout_asserts.rs"),
            self.layout_asserts(contract).to_string(),
        )?;
        fs::write(
            self.paths.out.join("asserted_symbols.rs"),
            self.asserted_symbols(contract).to_string(),
        )
    }

    fn signature_asserts(&self, contract: &CBridgeContract) -> TokenStream {
        let assertions = contract
            .published_functions()
            .map(|function| self.signature_assert(function))
            .collect::<Vec<_>>();
        quote! {
            #(#assertions)*
        }
    }

    fn asserted_symbols(&self, contract: &CBridgeContract) -> TokenStream {
        let symbols = contract
            .published_functions()
            .map(Function::name)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        quote! {
            pub const ASSERTED_SYMBOLS: &[&str] = &[#(#symbols),*];
        }
    }

    fn layout_asserts(&self, contract: &CBridgeContract) -> TokenStream {
        let records = contract
            .direct_records()
            .iter()
            .map(|record| self.record_layout_assert(record))
            .collect::<Vec<_>>();
        let enums = contract
            .enums()
            .iter()
            .filter(|enumeration| self.signature_map.c_style_enums.contains_key(enumeration.name()))
            .map(|enumeration| {
                let rust_ty = self.signature_map.rust_ty(
                    &self.signature_map.c_style_enums,
                    enumeration.name(),
                );
                let repr = self.signature_map.layout_ty(enumeration.repr());
                quote! {
                    const _: () = {
                        assert!(::core::mem::size_of::<#rust_ty>() == ::core::mem::size_of::<#repr>());
                        assert!(::core::mem::align_of::<#rust_ty>() == ::core::mem::align_of::<#repr>());
                    };
                }
            })
            .collect::<Vec<_>>();
        quote! {
            #(#records)*
            #(#enums)*
        }
    }

    fn record_layout_assert(&self, record: &Record) -> TokenStream {
        let rust_ty = self
            .signature_map
            .rust_ty(&self.signature_map.direct_records, record.name());
        let mirror = format_ident!("__BoltffiLayout{}", record.name());
        let fields = record
            .fields()
            .iter()
            .map(|field| {
                let name = format_ident!("{}", field.name());
                let ty = self.signature_map.layout_ty(field.ty());
                quote! { #name: #ty }
            })
            .collect::<Vec<_>>();
        let offsets = record
            .fields()
            .iter()
            .map(|field| {
                let name = format_ident!("{}", field.name());
                quote! {
                    assert!(::core::mem::offset_of!(#rust_ty, #name) == ::core::mem::offset_of!(#mirror, #name));
                }
            })
            .collect::<Vec<_>>();
        quote! {
            #[repr(C)]
            struct #mirror {
                #(#fields,)*
            }

            const _: () = {
                assert!(::core::mem::size_of::<#rust_ty>() == ::core::mem::size_of::<#mirror>());
                assert!(::core::mem::align_of::<#rust_ty>() == ::core::mem::align_of::<#mirror>());
                #(#offsets)*
            };
        }
    }

    fn signature_assert(&self, function: &Function) -> TokenStream {
        let symbol = format_ident!("{}", function.name());
        let params = function
            .slots()
            .iter()
            .enumerate()
            .map(|(index, slot)| {
                self.signature_map
                    .parameter_ty(function.name(), index, slot.ty())
            })
            .collect::<Vec<_>>();
        let returns = self
            .signature_map
            .ty(function.returns(), SignaturePosition::Output);
        quote! {
            #[allow(clippy::type_complexity)]
            const _: unsafe extern "C" fn(#(#params),*) -> #returns =
                crate::#symbol;
        }
    }
}

impl<'paths> CGlue<'paths> {
    fn new(paths: &'paths BuildPaths) -> Self {
        Self { paths }
    }

    fn write(&self, contract: &CBridgeContract, output: &GeneratedOutput) -> io::Result<()> {
        self.write_header(output)?;
        let source = self.harness_source();
        let source_path = self.paths.out.join("glue_harness.c");
        let harness_symbols = self.harness_symbols(contract, &source);
        fs::write(&source_path, source)?;
        fs::write(
            self.paths.out.join("c_harness_symbols.rs"),
            harness_symbols.to_string(),
        )?;
        cc::Build::new()
            .file(source_path)
            .include(&self.paths.out)
            .warnings(true)
            .extra_warnings(true)
            .warnings_into_errors(true)
            .std("c11")
            .compile("boltffi_tests_glue_harness");
        Ok(())
    }

    fn write_header(&self, output: &GeneratedOutput) -> io::Result<()> {
        output.files().iter().try_for_each(|file| {
            let path = self.paths.out.join(file.path().as_path());
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(path, file.contents())
        })
    }

    fn harness_source(&self) -> String {
        let fill_bytes = self.fill_bytes_harness();
        let helpers = self.helpers_harness();
        let bytes = self.bytes_harness();
        let primitives = self.primitives_harness();
        let record_methods = self.record_methods_harness();
        let direct_records = self.direct_records_harness();
        let enums = self.enums_harness();
        let data_enums = self.data_enums_harness();
        let strings = self.strings_harness();
        let encoded_records = self.encoded_records_harness();
        let vectors = self.vectors_harness();
        let collections = self.collections_harness();
        let options = self.options_harness();
        let customs = self.customs_harness();
        let closures = self.closures_harness();
        let callbacks = self.callbacks_harness();
        let callback_classes = include_str!("tests/callback_class_handles.c");
        let classes = self.classes_harness();
        let streams = self.streams_harness();
        let results = self.results_harness();
        let asynchronous = self.asynchronous_harness();
        format!(
            r#"#include "boltffi.h"
#include <stddef.h>
#include <stdint.h>
#include <string.h>

{helpers}
{callback_classes}
{fill_bytes}
{bytes}
{primitives}
{record_methods}
{direct_records}
{enums}
{data_enums}
{strings}
{encoded_records}
{vectors}
{collections}
{options}
{customs}
{closures}
{callbacks}
{classes}
{streams}
{results}
{asynchronous}

int boltffi_tests_run_glue_harness(void) {{
    int fill_bytes = boltffi_tests_check_fill_bytes();
    if (fill_bytes != 0) {{
        return fill_bytes;
    }}
    int bytes = boltffi_tests_check_bytes();
    if (bytes != 0) {{
        return bytes;
    }}
    int primitives = boltffi_tests_check_primitives();
    if (primitives != 0) {{
        return primitives;
    }}
    int record_methods = boltffi_tests_check_record_methods();
    if (record_methods != 0) {{
        return record_methods;
    }}
    int direct_records = boltffi_tests_check_direct_records();
    if (direct_records != 0) {{
        return direct_records;
    }}
    int enums = boltffi_tests_check_enums();
    if (enums != 0) {{
        return enums;
    }}
    int data_enums = boltffi_tests_check_data_enums();
    if (data_enums != 0) {{
        return data_enums;
    }}
    int strings = boltffi_tests_check_strings();
    if (strings != 0) {{
        return strings;
    }}
    int encoded_records = boltffi_tests_check_encoded_records();
    if (encoded_records != 0) {{
        return encoded_records;
    }}
    int vectors = boltffi_tests_check_vectors();
    if (vectors != 0) {{
        return vectors;
    }}
    int collections = boltffi_tests_check_collections();
    if (collections != 0) {{
        return collections;
    }}
    int options = boltffi_tests_check_options();
    if (options != 0) {{
        return options;
    }}
    int customs = boltffi_tests_check_customs();
    if (customs != 0) {{
        return customs;
    }}
    int closures = boltffi_tests_check_closures();
    if (closures != 0) {{
        return closures;
    }}
    int callbacks = boltffi_tests_check_callbacks();
    if (callbacks != 0) {{
        return callbacks;
    }}
    int classes = boltffi_tests_check_classes();
    if (classes != 0) {{
        return classes;
    }}
    int streams = boltffi_tests_check_streams();
    if (streams != 0) {{
        return streams;
    }}
    int results = boltffi_tests_check_results();
    if (results != 0) {{
        return results;
    }}
    int asynchronous = boltffi_tests_check_asynchronous();
    if (asynchronous != 0) {{
        return asynchronous;
    }}
    return 0;
}}
"#
        )
    }

    fn harness_symbols(&self, contract: &CBridgeContract, source: &str) -> TokenStream {
        let source_identifiers = self.source_identifiers(source);
        let symbols = contract
            .published_functions()
            .map(Function::name)
            .filter(|symbol| source_identifiers.contains(*symbol))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        quote! {
            pub const C_HARNESS_SYMBOLS: &[&str] = &[#(#symbols),*];
        }
    }

    fn source_identifiers<'source>(&self, source: &'source str) -> BTreeSet<&'source str> {
        source
            .split(|character: char| !(character == '_' || character.is_ascii_alphanumeric()))
            .filter(|token| !token.is_empty())
            .collect()
    }

    fn helpers_harness(&self) -> &'static str {
        r#"static int boltffi_tests_check_buf(FfiBuf_u8 buf, const uint8_t *expected, uintptr_t expected_len, int code) {
    if (buf.ptr == 0) {
        return code;
    }
    if (buf.len != expected_len) {
        boltffi_free_buf(buf);
        return code + 1;
    }
    uintptr_t index = 0;
    while (index < expected_len) {
        if (buf.ptr[index] != expected[index]) {
            boltffi_free_buf(buf);
            return code + 2;
        }
        index += 1;
    }
    boltffi_free_buf(buf);
    return 0;
}

static int boltffi_tests_check_succeeded(uint8_t outcome, FfiBuf_u8 error, int code) {
    if (outcome != 0) {
        boltffi_free_buf(error);
        return code;
    }
    return 0;
}

static int boltffi_tests_check_i32_buf(FfiBuf_u8 buf, int32_t expected, int code) {
    if (buf.len != sizeof(int32_t)) {
        boltffi_free_buf(buf);
        return code;
    }
    int32_t value = 0;
    memcpy(&value, buf.ptr, sizeof(value));
    boltffi_free_buf(buf);
    if (value != expected) {
        return code + 1;
    }
    return 0;
}

static void boltffi_tests_async_noop(uint64_t data, int8_t status) {
    (void)data;
    (void)status;
}

static FfiBuf_u8 boltffi_tests_string_buf(const char *value, uintptr_t len) {
    uint8_t bytes[64] = {0};
    uint32_t wire_len = (uint32_t)len;
    memcpy(bytes, &wire_len, sizeof(wire_len));
    memcpy(bytes + sizeof(wire_len), value, len);
    return boltffi_buf_from_bytes(bytes, sizeof(wire_len) + len);
}

static FfiBuf_u8 boltffi_tests_i32_vec2_buf(int32_t first, int32_t second) {
    uint8_t bytes[sizeof(uint32_t) + sizeof(int32_t) * 2] = {0};
    uint32_t len = 2;
    memcpy(bytes, &len, sizeof(len));
    memcpy(bytes + sizeof(len), &first, sizeof(first));
    memcpy(bytes + sizeof(len) + sizeof(first), &second, sizeof(second));
    return boltffi_buf_from_bytes(bytes, sizeof(bytes));
}

static int boltffi_tests_check_i32_vec_buf(FfiBuf_u8 buf, const int32_t *expected, uintptr_t count, int code) {
    uintptr_t offset = 0;
    if (buf.len == sizeof(uint32_t) + sizeof(int32_t) * count) {
        uint32_t wire_count = 0;
        memcpy(&wire_count, buf.ptr, sizeof(wire_count));
        if (wire_count != count) {
            boltffi_free_buf(buf);
            return code;
        }
        offset = sizeof(uint32_t);
    } else if (buf.len != sizeof(int32_t) * count) {
        boltffi_free_buf(buf);
        return code + 1;
    }
    uintptr_t index = 0;
    while (index < count) {
        int32_t value = 0;
        memcpy(&value, buf.ptr + offset + sizeof(int32_t) * index, sizeof(value));
        if (value != expected[index]) {
            boltffi_free_buf(buf);
            return code + 2;
        }
        index += 1;
    }
    boltffi_free_buf(buf);
    return 0;
}
"#
    }

    fn fill_bytes_harness(&self) -> &'static str {
        r#"static int boltffi_tests_check_fill_bytes(void) {
    uint8_t buffer[6] = {0, 0, 0, 0, 0, 0};
    uint32_t written = boltffi_function_13boltffi_tests10fill_bytes(boltffi_span_mut(buffer, 6));
    if (written != 6) {
        return 44;
    }
    uintptr_t index = 0;
    while (index < 6) {
        uint8_t expected = (uint8_t)(index * 3 + 1);
        if (buffer[index] != expected) {
            return 45;
        }
        index += 1;
    }
    return 0;
}
"#
    }

    fn bytes_harness(&self) -> &'static str {
        r#"static int boltffi_tests_check_bytes(void) {
    const uint8_t data[8] = {4, 0, 0, 0, 1, 2, 3, 4};
    if (boltffi_function_13boltffi_tests8byte_sum(boltffi_span(data, 8)) != 10) {
        return 51;
    }
    if (boltffi_function_13boltffi_tests17borrowed_byte_sum(boltffi_span(data, 8)) != 10) {
        return 52;
    }
    int echoed = boltffi_tests_check_buf(
        boltffi_function_13boltffi_tests10echo_bytes(boltffi_span(data, 8)),
        data,
        8,
        53
    );
    if (echoed != 0) {
        return echoed;
    }
    return 0;
}
"#
    }

    fn primitives_harness(&self) -> &'static str {
        r#"static int boltffi_tests_check_primitives(void) {
    if (boltffi_function_13boltffi_tests6add_i8(100, 20) != 120) {
        return 101;
    }
    if (boltffi_function_13boltffi_tests6add_u8(200, 30) != 230) {
        return 102;
    }
    if (boltffi_function_13boltffi_tests7add_i16(2000, 3000) != 5000) {
        return 103;
    }
    if (boltffi_function_13boltffi_tests7add_u16(40000, 2000) != 42000) {
        return 104;
    }
    if (boltffi_function_13boltffi_tests7add_i32(100000, 230000) != 330000) {
        return 105;
    }
    if (boltffi_function_13boltffi_tests7add_u32(3000000000u, 42u) != 3000000042u) {
        return 106;
    }
    if (boltffi_function_13boltffi_tests7add_i64(4000000000ll, 50ll) != 4000000050ll) {
        return 107;
    }
    if (boltffi_function_13boltffi_tests7add_u64(9000000000ull, 12ull) != 9000000012ull) {
        return 108;
    }
    if (boltffi_function_13boltffi_tests9add_isize((intptr_t)50, (intptr_t)7) != (intptr_t)57) {
        return 109;
    }
    if (boltffi_function_13boltffi_tests9add_usize((uintptr_t)70, (uintptr_t)8) != (uintptr_t)78) {
        return 110;
    }
    if (boltffi_function_13boltffi_tests10mix_floats(2.5f, 4.0) != 10.5) {
        return 111;
    }
    if (boltffi_function_13boltffi_tests6toggle(true) != false) {
        return 112;
    }
    if (boltffi_function_13boltffi_tests8read_ref(17) != 17) {
        return 113;
    }
    int32_t bumped = 19;
    FfiStatus bump = boltffi_function_13boltffi_tests13bump_in_place(&bumped);
    if (bump.code != FFI_STATUS_OK.code) {
        return 114;
    }
    if (bumped != 20) {
        return 115;
    }
    boltffi_function_13boltffi_tests4noop();
    return 0;
}
"#
    }

    fn direct_records_harness(&self) -> &'static str {
        r#"_Static_assert(sizeof(___FixtureRect) == sizeof(double) * 4, "fixture rect size");
_Static_assert(_Alignof(___FixtureRect) == _Alignof(double), "fixture rect alignment");

static int boltffi_tests_check_direct_records(void) {
    ___FixtureRect rect = boltffi_function_13boltffi_tests9make_rect(1.0, 2.0, 3.0, 4.0);
    if (rect.x != 1.0 || rect.y != 2.0 || rect.width != 3.0 || rect.height != 4.0) {
        return 201;
    }
    if (boltffi_function_13boltffi_tests9rect_area(rect) != 12.0) {
        return 202;
    }
    if (boltffi_function_13boltffi_tests6rect_x(&rect) != 1.0) {
        return 203;
    }
    FfiStatus status = boltffi_function_13boltffi_tests19scale_rect_in_place(&rect, 2.0);
    if (status.code != FFI_STATUS_OK.code) {
        return 204;
    }
    if (rect.width != 6.0 || rect.height != 8.0) {
        return 205;
    }
    return 0;
}
"#
    }

    fn record_methods_harness(&self) -> &'static str {
        r#"static int boltffi_tests_check_record_methods(void) {
    ___FixturePoint origin = boltffi_init_data_13boltffi_tests12FixturePoint6origin();
    double origin_distance = boltffi_method_data_13boltffi_tests12FixturePoint18distance_to_origin(origin);
    if (origin_distance != 0.0) {
        return 181;
    }
    ___FixturePoint point = boltffi_init_data_13boltffi_tests12FixturePoint6new_at(3.0, 4.0);
    double distance = boltffi_method_data_13boltffi_tests12FixturePoint18distance_to_origin(point);
    if (distance != 5.0) {
        return 182;
    }
    ___FixturePoint scaled = point;
    FfiStatus status = boltffi_method_data_13boltffi_tests12FixturePoint5scale(&scaled, 2.0);
    if (status.code != FFI_STATUS_OK.code) {
        return 183;
    }
    double scaled_distance = boltffi_method_data_13boltffi_tests12FixturePoint18distance_to_origin(scaled);
    if (scaled_distance != 10.0) {
        return 184;
    }
    ___FixturePoint first = { 0.0, 2.0 };
    ___FixturePoint second = { 4.0, 6.0 };
    ___FixturePoint midpoint = boltffi_init_data_13boltffi_tests12FixturePoint11midpoint_to(first, second);
    if (midpoint.x != 2.0 || midpoint.y != 4.0) {
        return 185;
    }
    FfiBuf_u8 owned = boltffi_tests_string_buf("name", 4);
    FfiBuf_u8 owned_config = boltffi_init_data_13boltffi_tests19FixtureStringConfig15from_owned_name(boltffi_span(owned.ptr, owned.len));
    boltffi_free_buf(owned);
    if (owned_config.len == 0) {
        return 188;
    }
    boltffi_free_buf(owned_config);
    FfiBuf_u8 borrowed = boltffi_tests_string_buf("name", 4);
    FfiBuf_u8 borrowed_config = boltffi_init_data_13boltffi_tests19FixtureStringConfig18from_borrowed_name(boltffi_span(borrowed.ptr, borrowed.len));
    boltffi_free_buf(borrowed);
    if (borrowed_config.len == 0) {
        return 189;
    }
    boltffi_free_buf(borrowed_config);
    FfiBuf_u8 string_ref = boltffi_tests_string_buf("name", 4);
    FfiBuf_u8 string_ref_config = boltffi_init_data_13boltffi_tests19FixtureStringConfig20from_string_ref_name(boltffi_span(string_ref.ptr, string_ref.len));
    boltffi_free_buf(string_ref);
    if (string_ref_config.len == 0) {
        return 190;
    }
    boltffi_free_buf(string_ref_config);
    return 0;
}
"#
    }

    fn enums_harness(&self) -> &'static str {
        r#"static int boltffi_tests_check_enums(void) {
    if (boltffi_function_13boltffi_tests11next_status(FIXTURE_STATUS_PENDING) != FIXTURE_STATUS_ACTIVE) {
        return 301;
    }
    if (boltffi_function_13boltffi_tests11next_status(FIXTURE_STATUS_ACTIVE) != FIXTURE_STATUS_COMPLETED) {
        return 302;
    }
    if (boltffi_function_13boltffi_tests11next_status(FIXTURE_STATUS_COMPLETED) != FIXTURE_STATUS_FAILED) {
        return 303;
    }
    if (boltffi_function_13boltffi_tests11next_status(FIXTURE_STATUS_FAILED) != FIXTURE_STATUS_PENDING) {
        return 304;
    }
    const uint8_t active[5] = {1, 1, 0, 0, 0};
    const uint8_t completed[5] = {1, 2, 0, 0, 0};
    int present = boltffi_tests_check_buf(
        boltffi_function_13boltffi_tests12status_after(boltffi_span(active, 5)),
        completed,
        5,
        305
    );
    if (present != 0) {
        return present;
    }
    const uint8_t absent[1] = {0};
    return boltffi_tests_check_buf(
        boltffi_function_13boltffi_tests12status_after(boltffi_span(absent, 1)),
        absent,
        1,
        306
    );
}
"#
    }

    fn data_enums_harness(&self) -> &'static str {
        r#"static int boltffi_tests_check_data_enums(void) {
    const uint8_t rect[20] = {
        2, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 8, 64,
        0, 0, 0, 0, 0, 0, 16, 64
    };
    if (boltffi_function_13boltffi_tests4area(boltffi_span(rect, 20)) != 12.0) {
        return 321;
    }
    const uint8_t line[12] = {
        1, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 20, 64
    };
    FfiBuf_u8 widened = boltffi_function_13boltffi_tests5widen(boltffi_span(line, 12), 2.0);
    double area = boltffi_function_13boltffi_tests4area(boltffi_span(widened.ptr, widened.len));
    boltffi_free_buf(widened);
    if (area != 7.0) {
        return 322;
    }
    return 0;
}
"#
    }

    fn strings_harness(&self) -> &'static str {
        r#"static int boltffi_tests_check_strings(void) {
    const uint8_t hello[9] = {5, 0, 0, 0, 'h', 'e', 'l', 'l', 'o'};
    if (boltffi_function_13boltffi_tests12borrowed_len(boltffi_span(hello, 9)) != 5) {
        return 401;
    }
    const uint8_t shouted_expected[9] = {5, 0, 0, 0, 'H', 'E', 'L', 'L', 'O'};
    int shouted = boltffi_tests_check_buf(
        boltffi_function_13boltffi_tests5shout(boltffi_span(hello, 9)),
        shouted_expected,
        9,
        402
    );
    if (shouted != 0) {
        return shouted;
    }
    uint8_t base[8] = {4, 0, 0, 0, 'b', 'a', 's', 'e'};
    const uint8_t suffix[6] = {2, 0, 0, 0, ':', 'x'};
    const uint8_t rewritten_expected[10] = {6, 0, 0, 0, 'b', 'a', 's', 'e', ':', 'x'};
    FfiWriteback rewritten = boltffi_writeback(base, 8);
    FfiStatus status = boltffi_function_13boltffi_tests7rewrite(&rewritten, boltffi_span(suffix, 6));
    if (status.code != FFI_STATUS_OK.code) {
        return 405;
    }
    return boltffi_tests_check_buf(rewritten.output, rewritten_expected, 10, 406);
}
"#
    }

    fn encoded_records_harness(&self) -> &'static str {
        r#"static int boltffi_tests_check_encoded_records(void) {
    uint8_t record[27] = {
        3, 0, 0, 0, 'o', 'l', 'd',
        0, 0, 0, 0, 0, 0, 0, 64,
        0, 0, 0, 0, 0, 0, 8, 64,
        2, 0, 0, 0
    };
    if (boltffi_function_13boltffi_tests10peek_label(boltffi_span(record, 27)) != 3) {
        return 451;
    }
    const uint8_t description_expected[21] = {17, 0, 0, 0, 'o', 'l', 'd', ':', '2', ':', '3', ':', 'C', 'o', 'm', 'p', 'l', 'e', 't', 'e', 'd'};
    int description = boltffi_tests_check_buf(
        boltffi_function_13boltffi_tests16describe_message(boltffi_span(record, 27)),
        description_expected,
        21,
        452
    );
    if (description != 0) {
        return description;
    }
    const uint8_t label[7] = {3, 0, 0, 0, 'n', 'e', 'w'};
    FfiWriteback relabeled = boltffi_writeback(record, 27);
    FfiStatus status = boltffi_function_13boltffi_tests7relabel(&relabeled, boltffi_span(label, 7));
    if (status.code != FFI_STATUS_OK.code) {
        return 455;
    }
    const uint8_t relabeled_expected[21] = {17, 0, 0, 0, 'n', 'e', 'w', ':', '2', ':', '3', ':', 'C', 'o', 'm', 'p', 'l', 'e', 't', 'e', 'd'};
    int relabeled_description = boltffi_tests_check_buf(
        boltffi_function_13boltffi_tests16describe_message(boltffi_span(relabeled.output.ptr, relabeled.output.len)),
        relabeled_expected,
        21,
        456
    );
    boltffi_free_buf(relabeled.output);
    if (relabeled_description != 0) {
        return relabeled_description;
    }
    const uint8_t made[8] = {4, 0, 0, 0, 'm', 'a', 'd', 'e'};
    FfiBuf_u8 message = boltffi_function_13boltffi_tests12make_message(boltffi_span(made, 8));
    if (message.len < 8 || message.ptr[0] != 4 || message.ptr[4] != 'm' || message.ptr[7] != 'e') {
        boltffi_free_buf(message);
        return 459;
    }
    boltffi_free_buf(message);
    return 0;
}
"#
    }

    fn vectors_harness(&self) -> &'static str {
        r#"static int boltffi_tests_check_vectors(void) {
    uint32_t values[4] = {1, 2, 3, 4};
    if (boltffi_function_13boltffi_tests7sum_u32(boltffi_span((const uint8_t *)values, sizeof(values) / sizeof(values[0]))) != 10) {
        return 501;
    }
    double floats[3] = {2.0, 4.0, 6.0};
    FfiBuf_u8 halved = boltffi_function_13boltffi_tests9halve_f64(boltffi_span((const uint8_t *)floats, sizeof(floats) / sizeof(floats[0])));
    if (halved.len != sizeof(double) * 3) {
        boltffi_free_buf(halved);
        return 502;
    }
    if (halved.align != _Alignof(double)) {
        boltffi_free_buf(halved);
        return 503;
    }
    double *halved_values = (double *)halved.ptr;
    if (halved_values[0] != 1.0 || halved_values[1] != 2.0 || halved_values[2] != 3.0) {
        boltffi_free_buf(halved);
        return 504;
    }
    boltffi_free_buf(halved);
    ___FixtureRect rects[2] = {
        {1.0, 1.0, 2.0, 2.0},
        {-1.0, 0.0, 1.0, 5.0},
    };
    ___FixtureRect bounds = boltffi_function_13boltffi_tests12bounding_box(boltffi_span((const uint8_t *)rects, sizeof(rects) / sizeof(rects[0])));
    if (bounds.x != -1.0 || bounds.y != 0.0 || bounds.width != 4.0 || bounds.height != 5.0) {
        return 505;
    }
    const uint8_t labels[14] = {2, 0, 0, 0, 1, 0, 0, 0, 'a', 1, 0, 0, 0, 'b'};
    const uint8_t joined_expected[7] = {3, 0, 0, 0, 'a', '|', 'b'};
    int joined = boltffi_tests_check_buf(
        boltffi_function_13boltffi_tests11join_labels(boltffi_span(labels, 14)),
        joined_expected,
        7,
        506
    );
    if (joined != 0) {
        return joined;
    }
    const uint8_t text[9] = {5, 0, 0, 0, 'a', '|', 'b', '|', 'c'};
    FfiBuf_u8 split = boltffi_function_13boltffi_tests12split_labels(boltffi_span(text, 9));
    const uint8_t roundtrip_expected[9] = {5, 0, 0, 0, 'a', '|', 'b', '|', 'c'};
    int roundtrip = boltffi_tests_check_buf(
        boltffi_function_13boltffi_tests11join_labels(boltffi_span(split.ptr, split.len)),
        roundtrip_expected,
        9,
        509
    );
    boltffi_free_buf(split);
    if (roundtrip != 0) {
        return roundtrip;
    }
    FfiBuf_u8 statuses = boltffi_function_13boltffi_tests8statuses(4);
    uintptr_t status_offset = 0;
    if (statuses.len == sizeof(uint32_t) + sizeof(int32_t) * 4) {
        uint32_t count = 0;
        memcpy(&count, statuses.ptr, sizeof(count));
        if (count != 4) {
            boltffi_free_buf(statuses);
            return 512;
        }
        status_offset = sizeof(uint32_t);
    } else if (statuses.len != sizeof(int32_t) * 4) {
        boltffi_free_buf(statuses);
        return 513;
    }
    int32_t status_values[4] = {0, 0, 0, 0};
    memcpy(status_values, statuses.ptr + status_offset, sizeof(status_values));
    if (status_values[0] != FIXTURE_STATUS_PENDING || status_values[1] != FIXTURE_STATUS_ACTIVE || status_values[2] != FIXTURE_STATUS_COMPLETED || status_values[3] != FIXTURE_STATUS_FAILED) {
        boltffi_free_buf(statuses);
        return 514;
    }
    boltffi_free_buf(statuses);
    return 0;
}
"#
    }

    fn collections_harness(&self) -> &'static str {
        r#"static int boltffi_tests_check_collections(void) {
    const uint8_t labels[26] = {
        2, 0, 0, 0,
        3, 0, 0, 0, 'o', 'n', 'e', 1, 0, 0, 0,
        3, 0, 0, 0, 't', 'w', 'o', 2, 0, 0, 0
    };
    if (boltffi_function_13boltffi_tests5tally(boltffi_span(labels, 26)) != 3) {
        return 551;
    }
    FfiBuf_u8 inverted = boltffi_function_13boltffi_tests6invert(boltffi_span(labels, 26));
    int32_t inverted_total = boltffi_function_13boltffi_tests5tally(boltffi_span(inverted.ptr, inverted.len));
    boltffi_free_buf(inverted);
    if (inverted_total != -3) {
        return 552;
    }
    const uint8_t label[9] = {5, 0, 0, 0, 'l', 'a', 'b', 'e', 'l'};
    const uint8_t pair_expected[15] = {14, 0, 0, 0, 7, 0, 0, 0, 'l', 'a', 'b', 'e', 'l', ':', '7'};
    int pair = boltffi_tests_check_buf(
        boltffi_function_13boltffi_tests7pair_up(7, boltffi_span(label, 9)),
        pair_expected,
        15,
        553
    );
    if (pair != 0) {
        return pair;
    }
    const uint8_t deep[20] = {
        3, 0, 0, 0,
        1, 2, 0, 0, 0, 'a', 'b',
        0,
        1, 3, 0, 0, 0, 'c', 'd', 'e'
    };
    if (boltffi_function_13boltffi_tests4deep(boltffi_span(deep, 20)) != 5) {
        return 556;
    }
    return 0;
}
"#
    }

    fn options_harness(&self) -> &'static str {
        r#"static int boltffi_tests_check_options(void) {
    FfiOption_int32_t some = boltffi_function_13boltffi_tests19simple_maybe_double(4);
    if (!some.is_some || some.value != 8) {
        return 601;
    }
    if (boltffi_function_13boltffi_tests19simple_maybe_double(-1).is_some) {
        return 604;
    }
    FfiOption_int32_t five = {true, 5};
    FfiOption_int32_t doubled = boltffi_function_13boltffi_tests12maybe_double(five);
    if (!doubled.is_some || doubled.value != 10) {
        return 607;
    }
    FfiOption_int32_t absent = {false, 0};
    if (boltffi_function_13boltffi_tests12maybe_double(absent).is_some) {
        return 608;
    }
    FfiOption_double four = {true, 4.0};
    FfiOption_double scaled = boltffi_function_13boltffi_tests11maybe_scale(four);
    if (!scaled.is_some || scaled.value != 6.0) {
        return 609;
    }
    FfiBuf_u8 point = boltffi_function_13boltffi_tests11maybe_point(true);
    if (point.len != 17 || point.ptr[0] != 1) {
        boltffi_free_buf(point);
        return 610;
    }
    boltffi_free_buf(point);
    ___FixtureRect rect = {9.0, 8.0, 7.0, 6.0};
    uint8_t optional_rect[1 + sizeof(___FixtureRect)] = {1};
    memcpy(optional_rect + 1, &rect, sizeof(rect));
    ___FixtureRect returned = boltffi_function_13boltffi_tests15point_or_origin(boltffi_span(optional_rect, sizeof(optional_rect)));
    if (returned.x != 9.0 || returned.y != 8.0 || returned.width != 7.0 || returned.height != 6.0) {
        return 611;
    }
    const uint8_t label[8] = {1, 3, 0, 0, 0, 't', 'a', 'g'};
    const uint8_t label_expected[13] = {1, 8, 0, 0, 0, 't', 'a', 'g', ':', 's', 'e', 'e', 'n'};
    return boltffi_tests_check_buf(
        boltffi_function_13boltffi_tests11maybe_label(boltffi_span(label, 8)),
        label_expected,
        13,
        612
    );
}
"#
    }

    fn customs_harness(&self) -> &'static str {
        r#"static int boltffi_tests_check_customs(void) {
    if (boltffi_function_13boltffi_tests13shift_instant(1000, 250) != 1250) {
        return 651;
    }
    const uint8_t maybe_expected[9] = {1, 210, 4, 0, 0, 0, 0, 0, 0};
    int maybe = boltffi_tests_check_buf(
        boltffi_function_13boltffi_tests13maybe_instant(true),
        maybe_expected,
        9,
        653
    );
    if (maybe != 0) {
        return maybe;
    }
    const uint8_t instants_expected[28] = {
        3, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0,
        232, 3, 0, 0, 0, 0, 0, 0,
        208, 7, 0, 0, 0, 0, 0, 0
    };
    int instants = boltffi_tests_check_buf(
        boltffi_function_13boltffi_tests8instants(3),
        instants_expected,
        28,
        656
    );
    if (instants != 0) {
        return instants;
    }
    const uint8_t borrowed[8] = {232, 3, 0, 0, 0, 0, 0, 0};
    if (boltffi_function_13boltffi_tests14instant_millis(boltffi_span(borrowed, 8)) != 1000) {
        return 657;
    }
    uint8_t advanced[8] = {232, 3, 0, 0, 0, 0, 0, 0};
    const uint8_t advanced_expected[8] = {226, 4, 0, 0, 0, 0, 0, 0};
    FfiWriteback advancing = boltffi_writeback(advanced, 8);
    FfiStatus status = boltffi_function_13boltffi_tests15advance_instant(&advancing, 250);
    if (status.code != FFI_STATUS_OK.code) {
        return 658;
    }
    return boltffi_tests_check_buf(advancing.output, advanced_expected, 8, 659);
}
"#
    }

    fn closures_harness(&self) -> &'static str {
        r#"static uint32_t boltffi_tests_closure_add_three(void *context, uint32_t value) {
    (void)context;
    return value + 3;
}

static FfiBuf_u8 boltffi_tests_closure_uppercase(void *context, FfiSpan text) {
    (void)context;
    (void)text;
    const uint8_t result[12] = {8, 0, 0, 0, 'H', 'E', 'L', 'L', 'O', ':', 'I', 'N'};
    return boltffi_buf_from_bytes(result, 12);
}

static void boltffi_tests_closure_release(void *context) {
    (void)context;
}

static int boltffi_tests_check_closures(void) {
    const FfiClosure_U32ToU32 add_three = {
        .call = boltffi_tests_closure_add_three,
        .context = 0,
        .release = boltffi_tests_closure_release,
    };
    const FfiClosure_U32ToU32 absent = {0};
    if (boltffi_function_13boltffi_tests5apply(add_three, 10) != 23) {
        return 681;
    }
    if (boltffi_function_13boltffi_tests11apply_boxed(add_three, 10) != 26) {
        return 682;
    }
    if (boltffi_function_13boltffi_tests14apply_optional(add_three, 10) != 13) {
        return 683;
    }
    if (boltffi_function_13boltffi_tests14apply_optional(absent, 10) != 10) {
        return 684;
    }
    FfiClosure_U32ToU32 adder = boltffi_function_13boltffi_tests10make_adder(5);
    if (adder.call == 0 || adder.release == 0) {
        return 685;
    }
    uint32_t added = adder.call(adder.context, 7);
    adder.release(adder.context);
    if (added != 12) {
        return 686;
    }
    FfiClosure_U32ToU32 boxed = boltffi_function_13boltffi_tests16make_boxed_adder(6);
    if (boxed.call == 0 || boxed.release == 0) {
        return 687;
    }
    uint32_t boxed_added = boxed.call(boxed.context, 8);
    boxed.release(boxed.context);
    if (boxed_added != 14) {
        return 688;
    }
    FfiFallible_FfiClosure_U32ToU32 tried = boltffi_function_13boltffi_tests14try_make_adder(false);
    if (tried.outcome != 0 || tried.success.call == 0 || tried.success.release == 0) {
        return 694;
    }
    uint32_t tried_added = tried.success.call(tried.success.context, 4);
    tried.success.release(tried.success.context);
    if (tried_added != 5) {
        return 695;
    }
    FfiFallible_FfiClosure_U32ToU32 refused = boltffi_function_13boltffi_tests14try_make_adder(true);
    if (refused.outcome != 1) {
        return 698;
    }
    boltffi_free_buf(refused.error);
    const FfiClosure_StringToString uppercase = {
        .call = boltffi_tests_closure_uppercase,
        .context = 0,
        .release = boltffi_tests_closure_release,
    };
    const uint8_t text[9] = {5, 0, 0, 0, 'h', 'e', 'l', 'l', 'o'};
    const uint8_t expected[12] = {8, 0, 0, 0, 'H', 'E', 'L', 'L', 'O', ':', 'I', 'N'};
    return boltffi_tests_check_buf(
        boltffi_function_13boltffi_tests9map_label(uppercase, boltffi_span(text, 9)),
        expected,
        12,
        689
    );
}
"#
    }

    fn callbacks_harness(&self) -> &'static str {
        r#"static void boltffi_tests_callback_free(uint64_t handle) {
    (void)handle;
}

static uint64_t boltffi_tests_callback_clone(uint64_t handle) {
    return handle;
}

static int32_t boltffi_tests_callback_on_value(uint64_t handle, int32_t value) {
    return (int32_t)handle + value;
}

static uint32_t boltffi_tests_provider_count(uint64_t handle) {
    return (uint32_t)handle;
}

static ___FixturePoint boltffi_tests_provider_item(uint64_t handle, uint32_t index) {
    ___FixturePoint point = { (double)index + 1.0, (double)handle };
    return point;
}

static FfiBuf_u8 boltffi_tests_vec_callback(uint64_t handle, FfiSpan values) {
    const int32_t *elements = (const int32_t *)values.ptr;
    if (values.len != 2) {
        return boltffi_tests_i32_vec2_buf(-1, -1);
    }
    return boltffi_tests_i32_vec2_buf(elements[0] + (int32_t)handle, elements[1] + (int32_t)handle);
}

static ___FixturePoint boltffi_tests_struct_callback(uint64_t handle, ___FixturePoint point) {
    (void)point;
    ___FixturePoint result = { (double)handle, (double)handle + 1.0 };
    return result;
}

static FfiOption_int32_t boltffi_tests_option_callback(uint64_t handle, int32_t key) {
    FfiOption_int32_t option = {key > (int32_t)handle, key * 10};
    return option;
}

static ___FixtureStatus boltffi_tests_enum_callback(uint64_t handle, int32_t id) {
    return (___FixtureStatus)((handle + (uint64_t)id) % 4);
}

static int32_t boltffi_tests_multi_method_a(uint64_t handle, int32_t x) {
    return (int32_t)handle + x;
}

static int32_t boltffi_tests_multi_method_b(uint64_t handle, int32_t x, int32_t y) {
    return (int32_t)handle + x * y;
}

static int32_t boltffi_tests_multi_method_c(uint64_t handle) {
    return (int32_t)handle * 2;
}

static void boltffi_tests_async_fetch(uint64_t handle, uint32_t key, void (*callback)(void *, FfiStatus, uint64_t), void *context) {
    callback(context, FFI_STATUS_OK, handle + key);
}

static void boltffi_tests_async_find(uint64_t handle, int32_t key, void (*callback)(void *, FfiStatus, FfiOption_int64_t), void *context) {
    FfiOption_int64_t found = {key > 0, (int64_t)handle + key * 100};
    callback(context, FFI_STATUS_OK, found);
}

static void boltffi_tests_async_load(uint64_t handle, int64_t id, void (*callback)(void *, FfiStatus, int64_t), void *context) {
    callback(context, FFI_STATUS_OK, (int64_t)handle + id);
}

static void boltffi_tests_async_compute(uint64_t handle, int32_t a, int32_t b, void (*callback)(void *, FfiStatus, int64_t), void *context) {
    callback(context, FFI_STATUS_OK, (int64_t)handle + (int64_t)a * b);
}

static void boltffi_tests_async_make_callback(uint64_t handle, void (*callback)(void *, FfiStatus, BoltFFICallbackHandle), void *context) {
    BoltFFICallbackHandle value_callback =
        boltffi_create_callback_13boltffi_tests17SyncValueCallback(handle);
    callback(context, FFI_STATUS_OK, value_callback);
}

static int32_t boltffi_tests_closure_callback(uint64_t handle, FfiClosure_I32ToI32 closure) {
    int32_t first = closure.call(closure.context, 10);
    int32_t second = closure.call(closure.context, 20);
    closure.release(closure.context);
    return first * second + (int32_t)handle;
}

static int boltffi_tests_check_callbacks(void) {
    ___SyncValueCallbackVTable value_vtable = {
        boltffi_tests_callback_free,
        boltffi_tests_callback_clone,
        boltffi_tests_callback_on_value
    };
    ___SyncDataProviderVTable provider_vtable = {
        boltffi_tests_callback_free,
        boltffi_tests_callback_clone,
        boltffi_tests_provider_count,
        boltffi_tests_provider_item
    };
    ___SyncVecCallbackVTable vec_vtable = {
        boltffi_tests_callback_free,
        boltffi_tests_callback_clone,
        boltffi_tests_vec_callback
    };
    ___SyncStructCallbackVTable struct_vtable = {
        boltffi_tests_callback_free,
        boltffi_tests_callback_clone,
        boltffi_tests_struct_callback
    };
    ___SyncClosureCallbackVTable closure_vtable = {
        boltffi_tests_callback_free,
        boltffi_tests_callback_clone,
        boltffi_tests_closure_callback
    };
    ___SyncOptionCallbackVTable option_vtable = {
        boltffi_tests_callback_free,
        boltffi_tests_callback_clone,
        boltffi_tests_option_callback
    };
    ___SyncEnumCallbackVTable enum_vtable = {
        boltffi_tests_callback_free,
        boltffi_tests_callback_clone,
        boltffi_tests_enum_callback
    };
    ___SyncMultiMethodCallbackVTable multi_vtable = {
        boltffi_tests_callback_free,
        boltffi_tests_callback_clone,
        boltffi_tests_multi_method_a,
        boltffi_tests_multi_method_b,
        boltffi_tests_multi_method_c
    };
    ___AsyncFetcherVTable async_fetch_vtable = {
        boltffi_tests_callback_free,
        boltffi_tests_callback_clone,
        boltffi_tests_async_fetch
    };
    ___AsyncOptionFetcherVTable async_option_vtable = {
        boltffi_tests_callback_free,
        boltffi_tests_callback_clone,
        boltffi_tests_async_find
    };
    ___AsyncMultiMethodVTable async_multi_vtable = {
        boltffi_tests_callback_free,
        boltffi_tests_callback_clone,
        boltffi_tests_async_load,
        boltffi_tests_async_compute
    };
    ___AsyncCallbackFactoryVTable async_factory_vtable = {
        boltffi_tests_callback_free,
        boltffi_tests_callback_clone,
        boltffi_tests_async_make_callback
    };
    boltffi_register_callback_13boltffi_tests17SyncValueCallback(&value_vtable);
    boltffi_register_callback_13boltffi_tests16SyncDataProvider(&provider_vtable);
    boltffi_register_callback_13boltffi_tests15SyncVecCallback(&vec_vtable);
    boltffi_register_callback_13boltffi_tests18SyncStructCallback(&struct_vtable);
    boltffi_register_callback_13boltffi_tests18SyncOptionCallback(&option_vtable);
    boltffi_register_callback_13boltffi_tests19SyncClosureCallback(&closure_vtable);
    boltffi_register_callback_13boltffi_tests16SyncEnumCallback(&enum_vtable);
    boltffi_register_callback_13boltffi_tests23SyncMultiMethodCallback(&multi_vtable);
    boltffi_register_callback_13boltffi_tests12AsyncFetcher(&async_fetch_vtable);
    boltffi_register_callback_13boltffi_tests18AsyncOptionFetcher(&async_option_vtable);
    boltffi_register_callback_13boltffi_tests16AsyncMultiMethod(&async_multi_vtable);
    boltffi_register_callback_13boltffi_tests20AsyncCallbackFactory(&async_factory_vtable);
    BoltFFICallbackHandle callback = boltffi_create_callback_13boltffi_tests17SyncValueCallback(5);
    if (boltffi_function_13boltffi_tests16invoke_sync_impl(callback, 10) != 15) {
        return 711;
    }
    if (boltffi_function_13boltffi_tests17invoke_sync_boxed(callback, 11) != 16) {
        return 712;
    }
    BoltFFICallbackHandle closure_callback =
        boltffi_create_callback_13boltffi_tests19SyncClosureCallback(3);
    if (boltffi_function_13boltffi_tests19invoke_sync_closure(closure_callback, 1) != 234) {
        return 788;
    }
    BoltFFICallbackHandle provider = boltffi_create_callback_13boltffi_tests16SyncDataProvider(2);
    if (boltffi_function_13boltffi_tests17sum_provider_impl(provider) != 7.0) {
        return 713;
    }
    if (boltffi_function_13boltffi_tests18sum_provider_boxed(provider) != 7.0) {
        return 714;
    }
    BoltFFICallbackHandle vec = boltffi_create_callback_13boltffi_tests15SyncVecCallback(3);
    int32_t values[2] = {10, 20};
    int32_t expected_values[2] = {13, 23};
    int vec_impl = boltffi_tests_check_i32_vec_buf(
        boltffi_function_13boltffi_tests15invoke_vec_impl(vec, boltffi_span((const uint8_t *)values, sizeof(values) / sizeof(values[0]))),
        expected_values,
        2,
        715
    );
    if (vec_impl != 0) {
        return vec_impl;
    }
    int vec_boxed = boltffi_tests_check_i32_vec_buf(
        boltffi_function_13boltffi_tests16invoke_vec_boxed(vec, boltffi_span((const uint8_t *)values, sizeof(values) / sizeof(values[0]))),
        expected_values,
        2,
        718
    );
    if (vec_boxed != 0) {
        return vec_boxed;
    }
    BoltFFICallbackHandle struct_callback = boltffi_create_callback_13boltffi_tests18SyncStructCallback(6);
    ___FixturePoint point = { 1.0, 2.0 };
    ___FixturePoint struct_impl = boltffi_function_13boltffi_tests18invoke_struct_impl(struct_callback, point);
    if (struct_impl.x != 6.0 || struct_impl.y != 7.0) {
        return 721;
    }
    ___FixturePoint point_boxed = { 2.0, 3.0 };
    ___FixturePoint struct_boxed = boltffi_function_13boltffi_tests19invoke_struct_boxed(struct_callback, point_boxed);
    if (struct_boxed.x != 6.0 || struct_boxed.y != 7.0) {
        return 724;
    }
    BoltFFICallbackHandle option = boltffi_create_callback_13boltffi_tests18SyncOptionCallback(4);
    FfiOption_int32_t option_impl = boltffi_function_13boltffi_tests18invoke_option_impl(option, 7);
    if (!option_impl.is_some || option_impl.value != 70) {
        return 727;
    }
    if (boltffi_function_13boltffi_tests19invoke_option_boxed(option, 3).is_some) {
        return 730;
    }
    BoltFFICallbackHandle enum_callback = boltffi_create_callback_13boltffi_tests16SyncEnumCallback(1);
    if (boltffi_function_13boltffi_tests16invoke_enum_impl(enum_callback, 2) != FIXTURE_STATUS_FAILED) {
        return 733;
    }
    if (boltffi_function_13boltffi_tests17invoke_enum_boxed(enum_callback, 3) != FIXTURE_STATUS_PENDING) {
        return 734;
    }
    BoltFFICallbackHandle multi = boltffi_create_callback_13boltffi_tests23SyncMultiMethodCallback(2);
    if (boltffi_function_13boltffi_tests24invoke_multi_method_impl(multi, 3, 4) != 23) {
        return 735;
    }
    if (boltffi_function_13boltffi_tests25invoke_multi_method_boxed(multi, 3, 4) != 23) {
        return 736;
    }
    if (boltffi_function_13boltffi_tests20invoke_two_sync_impl(callback, callback, 1) != 12) {
        return 737;
    }
    if (boltffi_function_13boltffi_tests22invoke_three_sync_impl(callback, callback, callback, 1) != 18) {
        return 738;
    }
    if (boltffi_function_13boltffi_tests17invoke_mixed_sync(callback, callback, 1) != 36) {
        return 739;
    }
    if (boltffi_function_13boltffi_tests18invoke_mixed_three(callback, callback, callback, 1) != 18) {
        return 740;
    }
    BoltFFICallbackHandle returned = boltffi_function_13boltffi_tests19make_value_callback(7);
    if (boltffi_function_13boltffi_tests16invoke_sync_impl(returned, 5) != 12) {
        return 741;
    }
    BoltFFICallbackHandle missing = boltffi_function_13boltffi_tests14maybe_callback(false);
    if (missing.handle != 0) {
        return 742;
    }
    BoltFFICallbackHandle present = boltffi_function_13boltffi_tests14maybe_callback(true);
    if (boltffi_function_13boltffi_tests16invoke_sync_impl(present, 1) != 8) {
        return 743;
    }
    BoltFFICallbackHandle shared = boltffi_function_13boltffi_tests15shared_callback();
    if (boltffi_function_13boltffi_tests16invoke_sync_impl(shared, 4) != 15) {
        return 744;
    }
    FfiFallible_BoltFFICallbackHandle fallible_fallible = boltffi_function_13boltffi_tests17try_make_callback(false);
    BoltFFICallbackHandle fallible = fallible_fallible.success;
    int empty = boltffi_tests_check_succeeded(fallible_fallible.outcome, fallible_fallible.error, 745);
    if (empty != 0) {
        return empty;
    }
    if (boltffi_function_13boltffi_tests16invoke_sync_impl(fallible, 1) != 14) {
        return 746;
    }
    BoltFFICallbackHandle async_fetch = boltffi_create_callback_13boltffi_tests12AsyncFetcher(10);
    RustFutureHandle async_value = boltffi_function_13boltffi_tests17invoke_async_impl(async_fetch, 5);
    boltffi_async_function_13boltffi_tests17invoke_async_impl_poll(async_value, 0, boltffi_tests_async_noop);
    FfiStatus async_status = FFI_STATUS_INTERNAL_ERROR;
    uint64_t async_result = boltffi_async_function_13boltffi_tests17invoke_async_impl_complete(async_value, &async_status);
    boltffi_async_function_13boltffi_tests17invoke_async_impl_free(async_value);
    if (async_status.code != FFI_STATUS_OK.code || async_result != 15) {
        return 747;
    }
    RustFutureHandle async_two = boltffi_function_13boltffi_tests21invoke_two_async_impl(async_fetch, async_fetch, 2);
    boltffi_async_function_13boltffi_tests21invoke_two_async_impl_poll(async_two, 0, boltffi_tests_async_noop);
    FfiStatus async_two_status = FFI_STATUS_INTERNAL_ERROR;
    uint64_t async_two_result = boltffi_async_function_13boltffi_tests21invoke_two_async_impl_complete(async_two, &async_two_status);
    boltffi_async_function_13boltffi_tests21invoke_two_async_impl_free(async_two);
    if (async_two_status.code != FFI_STATUS_OK.code || async_two_result != 144) {
        return 748;
    }
    RustFutureHandle async_three = boltffi_function_13boltffi_tests23invoke_three_async_impl(async_fetch, async_fetch, async_fetch, 1);
    boltffi_async_function_13boltffi_tests23invoke_three_async_impl_poll(async_three, 0, boltffi_tests_async_noop);
    FfiStatus async_three_status = FFI_STATUS_INTERNAL_ERROR;
    uint64_t async_three_result = boltffi_async_function_13boltffi_tests23invoke_three_async_impl_complete(async_three, &async_three_status);
    boltffi_async_function_13boltffi_tests23invoke_three_async_impl_free(async_three);
    if (async_three_status.code != FFI_STATUS_OK.code || async_three_result != 33) {
        return 749;
    }
    BoltFFICallbackHandle async_option = boltffi_create_callback_13boltffi_tests18AsyncOptionFetcher(9);
    RustFutureHandle async_option_future = boltffi_function_13boltffi_tests24invoke_async_option_impl(async_option, 2);
    boltffi_async_function_13boltffi_tests24invoke_async_option_impl_poll(async_option_future, 0, boltffi_tests_async_noop);
    FfiStatus async_option_status = FFI_STATUS_INTERNAL_ERROR;
    FfiOption_int64_t async_option_result = boltffi_async_function_13boltffi_tests24invoke_async_option_impl_complete(async_option_future, &async_option_status);
    boltffi_async_function_13boltffi_tests24invoke_async_option_impl_free(async_option_future);
    if (async_option_status.code != FFI_STATUS_OK.code || !async_option_result.is_some || async_option_result.value != 209) {
        return 753;
    }
    BoltFFICallbackHandle async_multi = boltffi_create_callback_13boltffi_tests16AsyncMultiMethod(5);
    RustFutureHandle async_multi_future = boltffi_function_13boltffi_tests23invoke_async_multi_impl(async_multi, 7, 2, 3);
    boltffi_async_function_13boltffi_tests23invoke_async_multi_impl_poll(async_multi_future, 0, boltffi_tests_async_noop);
    FfiStatus async_multi_status = FFI_STATUS_INTERNAL_ERROR;
    int64_t async_multi_result = boltffi_async_function_13boltffi_tests23invoke_async_multi_impl_complete(async_multi_future, &async_multi_status);
    boltffi_async_function_13boltffi_tests23invoke_async_multi_impl_free(async_multi_future);
    if (async_multi_status.code != FFI_STATUS_OK.code || async_multi_result != 23) {
        return 754;
    }
    BoltFFICallbackHandle async_factory =
        boltffi_create_callback_13boltffi_tests20AsyncCallbackFactory(12);
    RustFutureHandle async_factory_future =
        boltffi_function_13boltffi_tests25invoke_async_factory_impl(async_factory, 5);
    boltffi_async_function_13boltffi_tests25invoke_async_factory_impl_poll(
        async_factory_future,
        0,
        boltffi_tests_async_noop
    );
    FfiStatus async_factory_status = FFI_STATUS_INTERNAL_ERROR;
    int32_t async_factory_result =
        boltffi_async_function_13boltffi_tests25invoke_async_factory_impl_complete(
            async_factory_future,
            &async_factory_status
        );
    boltffi_async_function_13boltffi_tests25invoke_async_factory_impl_free(
        async_factory_future
    );
    if (async_factory_status.code != FFI_STATUS_OK.code || async_factory_result != 17) {
        return 755;
    }
    const uint8_t record[27] = {
        3, 0, 0, 0, 'o', 'l', 'd',
        0, 0, 0, 0, 0, 0, 0, 64,
        0, 0, 0, 0, 0, 0, 8, 64,
        2, 0, 0, 0
    };
    RustFutureHandle echo = boltffi_function_13boltffi_tests25async_echo_message_record(boltffi_span(record, 27));
    boltffi_async_function_13boltffi_tests25async_echo_message_record_poll(echo, 0, boltffi_tests_async_noop);
    FfiStatus echo_status = FFI_STATUS_INTERNAL_ERROR;
    int echo_check = boltffi_tests_check_buf(
        boltffi_async_function_13boltffi_tests25async_echo_message_record_complete(echo, &echo_status),
        record,
        27,
        755
    );
    boltffi_async_function_13boltffi_tests25async_echo_message_record_free(echo);
    if (echo_status.code != FFI_STATUS_OK.code || echo_check != 0) {
        return 758;
    }
    uint64_t sync_processor = boltffi_init_class_13boltffi_tests13SyncProcessor3new(3);
    if (boltffi_method_class_13boltffi_tests13SyncProcessor10apply_impl(sync_processor, callback, 4) != 17) {
        boltffi_release_class_13boltffi_tests13SyncProcessor(sync_processor);
        return 759;
    }
    if (boltffi_method_class_13boltffi_tests13SyncProcessor11apply_boxed(sync_processor, callback, 5) != 20) {
        boltffi_release_class_13boltffi_tests13SyncProcessor(sync_processor);
        return 760;
    }
    ___FixturePoint processor_point = { 1.0, 2.0 };
    ___FixturePoint processor_point_result = boltffi_method_class_13boltffi_tests13SyncProcessor17apply_struct_impl(sync_processor, struct_callback, processor_point);
    if (processor_point_result.x != 6.0 || processor_point_result.y != 7.0) {
        boltffi_release_class_13boltffi_tests13SyncProcessor(sync_processor);
        return 761;
    }
    FfiOption_int32_t processor_option = boltffi_method_class_13boltffi_tests13SyncProcessor17apply_option_impl(sync_processor, option, 5);
    boltffi_release_class_13boltffi_tests13SyncProcessor(sync_processor);
    if (!processor_option.is_some || processor_option.value != 150) {
        return 764;
    }
    uint64_t async_processor = boltffi_init_class_13boltffi_tests14AsyncProcessor3new(100);
    RustFutureHandle fetched = boltffi_method_class_13boltffi_tests14AsyncProcessor17fetch_with_offset(async_processor, async_fetch, 4);
    boltffi_async_method_class_13boltffi_tests14AsyncProcessor17fetch_with_offset_poll(fetched, 0, boltffi_tests_async_noop);
    FfiStatus fetched_status = FFI_STATUS_INTERNAL_ERROR;
    uint64_t fetched_value = boltffi_async_method_class_13boltffi_tests14AsyncProcessor17fetch_with_offset_complete(fetched, &fetched_status);
    boltffi_async_method_class_13boltffi_tests14AsyncProcessor17fetch_with_offset_free(fetched);
    if (fetched_status.code != FFI_STATUS_OK.code || fetched_value != 114) {
        boltffi_release_class_13boltffi_tests14AsyncProcessor(async_processor);
        return 767;
    }
    RustFutureHandle found = boltffi_method_class_13boltffi_tests14AsyncProcessor16find_with_offset(async_processor, async_option, 2);
    boltffi_async_method_class_13boltffi_tests14AsyncProcessor16find_with_offset_poll(found, 0, boltffi_tests_async_noop);
    FfiStatus found_status = FFI_STATUS_INTERNAL_ERROR;
    FfiOption_int64_t found_value = boltffi_async_method_class_13boltffi_tests14AsyncProcessor16find_with_offset_complete(found, &found_status);
    boltffi_async_method_class_13boltffi_tests14AsyncProcessor16find_with_offset_free(found);
    boltffi_release_class_13boltffi_tests14AsyncProcessor(async_processor);
    if (found_status.code != FFI_STATUS_OK.code || !found_value.is_some || found_value.value != 309) {
        return 771;
    }
    return 0;
}
"#
    }

    fn classes_harness(&self) -> &'static str {
        r#"static int boltffi_tests_check_classes(void) {
    uint64_t counter = boltffi_init_class_13boltffi_tests11TestCounter3new(40);
    if (counter == 0) {
        return 731;
    }
    if (boltffi_method_class_13boltffi_tests11TestCounter3get(counter) != 40) {
        boltffi_release_class_13boltffi_tests11TestCounter(counter);
        return 732;
    }
    FfiStatus counter_set = boltffi_method_class_13boltffi_tests11TestCounter3set(counter, 41);
    if (counter_set.code != FFI_STATUS_OK.code || boltffi_method_class_13boltffi_tests11TestCounter3get(counter) != 41) {
        boltffi_release_class_13boltffi_tests11TestCounter(counter);
        return 733;
    }
    if (boltffi_method_class_13boltffi_tests11TestCounter3add(counter, 1) != 42) {
        boltffi_release_class_13boltffi_tests11TestCounter(counter);
        return 734;
    }
    RustFutureHandle counter_get = boltffi_method_class_13boltffi_tests11TestCounter9async_get(counter);
    boltffi_async_method_class_13boltffi_tests11TestCounter9async_get_poll(counter_get, 0, boltffi_tests_async_noop);
    FfiStatus counter_get_status = FFI_STATUS_INTERNAL_ERROR;
    int32_t counter_async_value = boltffi_async_method_class_13boltffi_tests11TestCounter9async_get_complete(counter_get, &counter_get_status);
    boltffi_async_method_class_13boltffi_tests11TestCounter9async_get_free(counter_get);
    if (counter_get_status.code != FFI_STATUS_OK.code || counter_async_value != 42) {
        boltffi_release_class_13boltffi_tests11TestCounter(counter);
        return 735;
    }
    RustFutureHandle counter_add = boltffi_method_class_13boltffi_tests11TestCounter9async_add(counter, 8);
    boltffi_async_method_class_13boltffi_tests11TestCounter9async_add_poll(counter_add, 0, boltffi_tests_async_noop);
    FfiStatus counter_add_status = FFI_STATUS_INTERNAL_ERROR;
    int32_t counter_add_value = boltffi_async_method_class_13boltffi_tests11TestCounter9async_add_complete(counter_add, &counter_add_status);
    boltffi_async_method_class_13boltffi_tests11TestCounter9async_add_free(counter_add);
    if (counter_add_status.code != FFI_STATUS_OK.code || counter_add_value != 50) {
        boltffi_release_class_13boltffi_tests11TestCounter(counter);
        return 736;
    }
    if (boltffi_function_13boltffi_tests22borrow_keyword_counter(counter) != 50) {
        boltffi_release_class_13boltffi_tests11TestCounter(counter);
        return 1191;
    }
    if (boltffi_function_13boltffi_tests33consume_counter_with_storage_name(counter, 7) != 57) {
        return 1192;
    }
    uint64_t thread_safe = boltffi_init_class_13boltffi_tests17ThreadSafeCounter3new(10);
    if (thread_safe == 0) {
        return 737;
    }
    FfiStatus thread_set = boltffi_method_class_13boltffi_tests17ThreadSafeCounter3set(thread_safe, 20);
    if (thread_set.code != FFI_STATUS_OK.code) {
        boltffi_release_class_13boltffi_tests17ThreadSafeCounter(thread_safe);
        return 738;
    }
    if (boltffi_method_class_13boltffi_tests17ThreadSafeCounter3get(thread_safe) != 20) {
        boltffi_release_class_13boltffi_tests17ThreadSafeCounter(thread_safe);
        return 739;
    }
    if (boltffi_method_class_13boltffi_tests17ThreadSafeCounter3add(thread_safe, 5) != 25) {
        boltffi_release_class_13boltffi_tests17ThreadSafeCounter(thread_safe);
        return 740;
    }
    if (boltffi_method_class_13boltffi_tests17ThreadSafeCounter9increment(thread_safe) != 26) {
        boltffi_release_class_13boltffi_tests17ThreadSafeCounter(thread_safe);
        return 741;
    }
    if (boltffi_function_13boltffi_tests23shared_counter_snapshot(thread_safe) != 26) {
        boltffi_release_class_13boltffi_tests17ThreadSafeCounter(thread_safe);
        return 819;
    }
    RustFutureHandle shared_snapshot = boltffi_function_13boltffi_tests29async_shared_counter_snapshot(thread_safe);
    if (shared_snapshot == 0) {
        boltffi_release_class_13boltffi_tests17ThreadSafeCounter(thread_safe);
        return 820;
    }
    /* The future holds a strong reference, so closing the handle here must not
       free the object while the call is still in flight. */
    boltffi_release_class_13boltffi_tests17ThreadSafeCounter(thread_safe);
    boltffi_async_function_13boltffi_tests29async_shared_counter_snapshot_poll(shared_snapshot, 0, boltffi_tests_async_noop);
    FfiStatus shared_snapshot_status = FFI_STATUS_INTERNAL_ERROR;
    int32_t shared_snapshot_value = boltffi_async_function_13boltffi_tests29async_shared_counter_snapshot_complete(shared_snapshot, &shared_snapshot_status);
    boltffi_async_function_13boltffi_tests29async_shared_counter_snapshot_free(shared_snapshot);
    if (shared_snapshot_status.code != FFI_STATUS_OK.code || shared_snapshot_value != 26) {
        return 821;
    }
    uint64_t map = boltffi_init_class_13boltffi_tests10FixtureMap3new();
    if (map == 0) {
        return 739;
    }
    ___FixtureMarkerOptions marker_options = { 44 };
    uint64_t marker = boltffi_method_class_13boltffi_tests10FixtureMap10add_marker(map, marker_options);
    if (marker == 0 || boltffi_method_class_13boltffi_tests13FixtureMarker2id(marker) != 44) {
        boltffi_release_class_13boltffi_tests10FixtureMap(map);
        return 740;
    }
    boltffi_release_class_13boltffi_tests13FixtureMarker(marker);
    uint64_t maybe = boltffi_method_class_13boltffi_tests10FixtureMap12maybe_marker(map, marker_options, true);
    if (maybe == 0 || boltffi_method_class_13boltffi_tests13FixtureMarker2id(maybe) != 44) {
        boltffi_release_class_13boltffi_tests10FixtureMap(map);
        return 741;
    }
    boltffi_release_class_13boltffi_tests13FixtureMarker(maybe);
    uint64_t missing = boltffi_method_class_13boltffi_tests10FixtureMap12maybe_marker(map, marker_options, false);
    if (missing != 0) {
        boltffi_release_class_13boltffi_tests10FixtureMap(map);
        return 742;
    }
    uint64_t default_marker = boltffi_method_class_13boltffi_tests10FixtureMap14default_marker(marker_options);
    if (default_marker == 0 || boltffi_method_class_13boltffi_tests13FixtureMarker2id(default_marker) != 44) {
        boltffi_release_class_13boltffi_tests10FixtureMap(map);
        return 743;
    }
    boltffi_release_class_13boltffi_tests13FixtureMarker(default_marker);
    uint64_t cloned_map = boltffi_method_class_13boltffi_tests10FixtureMap12clone_handle(map);
    if (cloned_map == 0) {
        boltffi_release_class_13boltffi_tests10FixtureMap(map);
        return 744;
    }
    boltffi_release_class_13boltffi_tests10FixtureMap(cloned_map);
    boltffi_release_class_13boltffi_tests10FixtureMap(map);
    uint64_t fixture = boltffi_init_class_13boltffi_tests16ClassTestFixture11new_default();
    if (fixture == 0) {
        return 745;
    }
    FfiStatus set_id = boltffi_method_class_13boltffi_tests16ClassTestFixture6set_id(fixture, 77);
    if (set_id.code != FFI_STATUS_OK.code || boltffi_method_class_13boltffi_tests16ClassTestFixture6get_id(fixture) != 77) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 746;
    }
    FfiBuf_u8 name = boltffi_tests_string_buf("ali", 3);
    FfiStatus set_name = boltffi_method_class_13boltffi_tests16ClassTestFixture8set_name(fixture, boltffi_span(name.ptr, name.len));
    boltffi_free_buf(name);
    const uint8_t ali_expected[7] = {3, 0, 0, 0, 'a', 'l', 'i'};
    int name_check = boltffi_tests_check_buf(
        boltffi_method_class_13boltffi_tests16ClassTestFixture8get_name(fixture),
        ali_expected,
        7,
        747
    );
    if (set_name.code != FFI_STATUS_OK.code || name_check != 0) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 750;
    }
    ___FixturePoint point = { 3.0, 4.0 };
    FfiStatus set_point = boltffi_method_class_13boltffi_tests16ClassTestFixture9set_point(fixture, point);
    ___FixturePoint fixture_point = boltffi_method_class_13boltffi_tests16ClassTestFixture9get_point(fixture);
    if (set_point.code != FFI_STATUS_OK.code || fixture_point.x != 3.0 || fixture_point.y != 4.0) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 754;
    }
    FfiStatus set_status = boltffi_method_class_13boltffi_tests16ClassTestFixture10set_status(fixture, FIXTURE_STATUS_COMPLETED);
    if (set_status.code != FFI_STATUS_OK.code || boltffi_method_class_13boltffi_tests16ClassTestFixture10get_status(fixture) != FIXTURE_STATUS_COMPLETED) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 755;
    }
    FfiStatus add_value = boltffi_method_class_13boltffi_tests16ClassTestFixture9add_value(fixture, 33);
    if (add_value.code != FFI_STATUS_OK.code || boltffi_method_class_13boltffi_tests16ClassTestFixture12values_count(fixture) != 1) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 756;
    }
    FfiStatus clear_values = boltffi_method_class_13boltffi_tests16ClassTestFixture12clear_values(fixture);
    if (clear_values.code != FFI_STATUS_OK.code || boltffi_method_class_13boltffi_tests16ClassTestFixture12values_count(fixture) != 0) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 757;
    }
    int32_t values[3] = {1, 4, -2};
    FfiStatus set_values = boltffi_method_class_13boltffi_tests16ClassTestFixture10set_values(fixture, boltffi_span((const uint8_t *)values, sizeof(values) / sizeof(values[0])));
    int32_t expected_values[3] = {1, 4, -2};
    int values_check = boltffi_tests_check_i32_vec_buf(
        boltffi_method_class_13boltffi_tests16ClassTestFixture10get_values(fixture),
        expected_values,
        3,
        756
    );
    if (set_values.code != FFI_STATUS_OK.code || values_check != 0) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 759;
    }
    FfiOption_int32_t optional = {true, 99};
    FfiStatus set_optional = boltffi_method_class_13boltffi_tests16ClassTestFixture12set_optional(fixture, optional);
    FfiOption_int32_t optional_value = boltffi_method_class_13boltffi_tests16ClassTestFixture12get_optional(fixture);
    if (set_optional.code != FFI_STATUS_OK.code || !optional_value.is_some || optional_value.value != 99) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 763;
    }
    if (boltffi_method_class_13boltffi_tests16ClassTestFixture12values_count(fixture) != 3) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 764;
    }
    if (boltffi_method_class_13boltffi_tests16ClassTestFixture11compute_sum(fixture) != 3) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 765;
    }
    FfiFallible_int32_t value_out_fallible = boltffi_method_class_13boltffi_tests16ClassTestFixture13try_get_value(fixture, 1);
    int32_t value_out = value_out_fallible.success;
    int value_empty = boltffi_tests_check_succeeded(value_out_fallible.outcome, value_out_fallible.error, 766);
    if (value_empty != 0 || value_out != 4) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 767;
    }
    FfiOption_int32_t found = boltffi_method_class_13boltffi_tests16ClassTestFixture10find_value(fixture, 4);
    if (!found.is_some || found.value != 1) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 768;
    }
    ___FixturePoint near_point = { 2.0, 1.0 };
    int32_t near_expected[2] = {1, -2};
    int near = boltffi_tests_check_i32_vec_buf(
        boltffi_method_class_13boltffi_tests16ClassTestFixture17values_near_point(fixture, near_point),
        near_expected,
        2,
        771
    );
    if (near != 0) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return near;
    }
    const uint8_t echo_data[8] = {4, 0, 0, 0, 1, 2, 3, 4};
    int echo = boltffi_tests_check_buf(
        boltffi_method_class_13boltffi_tests16ClassTestFixture10echo_bytes(fixture, boltffi_span(echo_data, 8)),
        echo_data,
        8,
        774
    );
    if (echo != 0) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return echo;
    }
    if (boltffi_method_class_13boltffi_tests16ClassTestFixture15with_primitives(fixture, 1, 2, 3, 4, 5, 6, 7.0f, 8.0, true) != 37) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 777;
    }
    if (boltffi_method_class_13boltffi_tests16ClassTestFixture10static_add(5, 6) != 11) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 778;
    }
    FfiBuf_u8 left = boltffi_tests_string_buf("ab", 2);
    FfiBuf_u8 right = boltffi_tests_string_buf("cd", 2);
    const uint8_t concat_expected[8] = {4, 0, 0, 0, 'a', 'b', 'c', 'd'};
    int concat = boltffi_tests_check_buf(
        boltffi_method_class_13boltffi_tests16ClassTestFixture13static_concat(boltffi_span(left.ptr, left.len), boltffi_span(right.ptr, right.len)),
        concat_expected,
        8,
        779
    );
    boltffi_free_buf(left);
    boltffi_free_buf(right);
    if (concat != 0) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return concat;
    }
    ___FixturePoint static_point = boltffi_method_class_13boltffi_tests16ClassTestFixture17static_make_point(8.0, 9.0);
    if (static_point.x != 8.0 || static_point.y != 9.0) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 782;
    }
    if (boltffi_method_class_13boltffi_tests16ClassTestFixture22static_identity_status(FIXTURE_STATUS_FAILED) != FIXTURE_STATUS_FAILED) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 785;
    }
    FfiBuf_u8 parse_text = boltffi_tests_string_buf("123", 3);
    FfiFallible_int32_t parsed_fallible = boltffi_method_class_13boltffi_tests16ClassTestFixture16static_try_parse(boltffi_span(parse_text.ptr, parse_text.len));
    int32_t parsed = parsed_fallible.success;
    boltffi_free_buf(parse_text);
    int parse_empty = boltffi_tests_check_succeeded(parsed_fallible.outcome, parsed_fallible.error, 786);
    if (parse_empty != 0 || parsed != 123) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 787;
    }
    FfiOption_int32_t maybe_value = boltffi_method_class_13boltffi_tests16ClassTestFixture18static_maybe_value(true);
    if (!maybe_value.is_some || maybe_value.value != 42) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 788;
    }
    RustFutureHandle async_get_id = boltffi_method_class_13boltffi_tests16ClassTestFixture12async_get_id(fixture);
    boltffi_async_method_class_13boltffi_tests16ClassTestFixture12async_get_id_poll(async_get_id, 0, boltffi_tests_async_noop);
    FfiStatus async_id_status = FFI_STATUS_INTERNAL_ERROR;
    int32_t async_id = boltffi_async_method_class_13boltffi_tests16ClassTestFixture12async_get_id_complete(async_get_id, &async_id_status);
    boltffi_async_method_class_13boltffi_tests16ClassTestFixture12async_get_id_free(async_get_id);
    if (async_id_status.code != FFI_STATUS_OK.code || async_id != 77) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 791;
    }
    RustFutureHandle async_set_id = boltffi_method_class_13boltffi_tests16ClassTestFixture12async_set_id(fixture, 88);
    boltffi_async_method_class_13boltffi_tests16ClassTestFixture12async_set_id_poll(async_set_id, 0, boltffi_tests_async_noop);
    FfiStatus async_set_status = FFI_STATUS_INTERNAL_ERROR;
    boltffi_async_method_class_13boltffi_tests16ClassTestFixture12async_set_id_complete(async_set_id, &async_set_status);
    boltffi_async_method_class_13boltffi_tests16ClassTestFixture12async_set_id_free(async_set_id);
    if (async_set_status.code != FFI_STATUS_OK.code || boltffi_method_class_13boltffi_tests16ClassTestFixture6get_id(fixture) != 88) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 792;
    }
    RustFutureHandle async_get_name = boltffi_method_class_13boltffi_tests16ClassTestFixture14async_get_name(fixture);
    boltffi_async_method_class_13boltffi_tests16ClassTestFixture14async_get_name_poll(async_get_name, 0, boltffi_tests_async_noop);
    FfiStatus async_name_status = FFI_STATUS_INTERNAL_ERROR;
    int async_name = boltffi_tests_check_buf(
        boltffi_async_method_class_13boltffi_tests16ClassTestFixture14async_get_name_complete(async_get_name, &async_name_status),
        ali_expected,
        7,
        793
    );
    boltffi_async_method_class_13boltffi_tests16ClassTestFixture14async_get_name_free(async_get_name);
    if (async_name_status.code != FFI_STATUS_OK.code || async_name != 0) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 796;
    }
    FfiBuf_u8 zed = boltffi_tests_string_buf("zed", 3);
    RustFutureHandle async_set_name = boltffi_method_class_13boltffi_tests16ClassTestFixture14async_set_name(fixture, boltffi_span(zed.ptr, zed.len));
    boltffi_free_buf(zed);
    boltffi_async_method_class_13boltffi_tests16ClassTestFixture14async_set_name_poll(async_set_name, 0, boltffi_tests_async_noop);
    FfiStatus async_set_name_status = FFI_STATUS_INTERNAL_ERROR;
    boltffi_async_method_class_13boltffi_tests16ClassTestFixture14async_set_name_complete(async_set_name, &async_set_name_status);
    boltffi_async_method_class_13boltffi_tests16ClassTestFixture14async_set_name_free(async_set_name);
    const uint8_t zed_expected[7] = {3, 0, 0, 0, 'z', 'e', 'd'};
    int zed_check = boltffi_tests_check_buf(
        boltffi_method_class_13boltffi_tests16ClassTestFixture8get_name(fixture),
        zed_expected,
        7,
        797
    );
    if (async_set_name_status.code != FFI_STATUS_OK.code || zed_check != 0) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 800;
    }
    RustFutureHandle async_sum = boltffi_method_class_13boltffi_tests16ClassTestFixture17async_compute_sum(fixture);
    boltffi_async_method_class_13boltffi_tests16ClassTestFixture17async_compute_sum_poll(async_sum, 0, boltffi_tests_async_noop);
    FfiStatus async_sum_status = FFI_STATUS_INTERNAL_ERROR;
    int32_t async_sum_value = boltffi_async_method_class_13boltffi_tests16ClassTestFixture17async_compute_sum_complete(async_sum, &async_sum_status);
    boltffi_async_method_class_13boltffi_tests16ClassTestFixture17async_compute_sum_free(async_sum);
    if (async_sum_status.code != FFI_STATUS_OK.code || async_sum_value != 3) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 801;
    }
    RustFutureHandle async_add_value = boltffi_method_class_13boltffi_tests16ClassTestFixture15async_add_value(fixture, 10);
    boltffi_async_method_class_13boltffi_tests16ClassTestFixture15async_add_value_poll(async_add_value, 0, boltffi_tests_async_noop);
    FfiStatus async_add_value_status = FFI_STATUS_INTERNAL_ERROR;
    int32_t async_add_value_count = boltffi_async_method_class_13boltffi_tests16ClassTestFixture15async_add_value_complete(async_add_value, &async_add_value_status);
    boltffi_async_method_class_13boltffi_tests16ClassTestFixture15async_add_value_free(async_add_value);
    if (async_add_value_status.code != FFI_STATUS_OK.code || async_add_value_count != 4) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 802;
    }
    RustFutureHandle async_find = boltffi_method_class_13boltffi_tests16ClassTestFixture10async_find(fixture, 10);
    boltffi_async_method_class_13boltffi_tests16ClassTestFixture10async_find_poll(async_find, 0, boltffi_tests_async_noop);
    FfiStatus async_find_status = FFI_STATUS_INTERNAL_ERROR;
    FfiOption_int32_t async_found = boltffi_async_method_class_13boltffi_tests16ClassTestFixture10async_find_complete(async_find, &async_find_status);
    boltffi_async_method_class_13boltffi_tests16ClassTestFixture10async_find_free(async_find);
    if (async_find_status.code != FFI_STATUS_OK.code || !async_found.is_some || async_found.value != 3) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 806;
    }
    RustFutureHandle async_try_get = boltffi_method_class_13boltffi_tests16ClassTestFixture13async_try_get(fixture, 3);
    boltffi_async_method_class_13boltffi_tests16ClassTestFixture13async_try_get_poll(async_try_get, 0, boltffi_tests_async_noop);
    FfiStatus async_try_get_status = FFI_STATUS_INTERNAL_ERROR;
    FfiFallible_int32_t async_try_get_value_fallible = boltffi_async_method_class_13boltffi_tests16ClassTestFixture13async_try_get_complete(async_try_get, &async_try_get_status);
    int32_t async_try_get_value = async_try_get_value_fallible.success;
    int async_try_get_empty = boltffi_tests_check_succeeded(async_try_get_value_fallible.outcome, async_try_get_value_fallible.error, 807);
    boltffi_async_method_class_13boltffi_tests16ClassTestFixture13async_try_get_free(async_try_get);
    if (async_try_get_status.code != FFI_STATUS_OK.code || async_try_get_empty != 0 || async_try_get_value != 10) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 808;
    }
    const uint8_t record[27] = {
        3, 0, 0, 0, 'o', 'l', 'd',
        0, 0, 0, 0, 0, 0, 0, 64,
        0, 0, 0, 0, 0, 0, 8, 64,
        2, 0, 0, 0
    };
    RustFutureHandle async_record = boltffi_method_class_13boltffi_tests16ClassTestFixture25async_echo_message_record(fixture, boltffi_span(record, 27));
    boltffi_async_method_class_13boltffi_tests16ClassTestFixture25async_echo_message_record_poll(async_record, 0, boltffi_tests_async_noop);
    FfiStatus async_record_status = FFI_STATUS_INTERNAL_ERROR;
    int async_record_check = boltffi_tests_check_buf(
        boltffi_async_method_class_13boltffi_tests16ClassTestFixture25async_echo_message_record_complete(async_record, &async_record_status),
        record,
        27,
        809
    );
    boltffi_async_method_class_13boltffi_tests16ClassTestFixture25async_echo_message_record_free(async_record);
    if (async_record_status.code != FFI_STATUS_OK.code || async_record_check != 0) {
        boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
        return 812;
    }
    boltffi_release_class_13boltffi_tests16ClassTestFixture(fixture);
    uint64_t with_id = boltffi_init_class_13boltffi_tests16ClassTestFixture11new_with_id(123);
    if (with_id == 0 || boltffi_method_class_13boltffi_tests16ClassTestFixture6get_id(with_id) != 123) {
        return 813;
    }
    boltffi_release_class_13boltffi_tests16ClassTestFixture(with_id);
    uint64_t named = boltffi_init_class_13boltffi_tests16ClassTestFixture13new_with_name(boltffi_span(ali_expected, 7));
    if (named == 0) {
        return 794;
    }
    boltffi_release_class_13boltffi_tests16ClassTestFixture(named);
    ___FixturePoint constructor_point = { 6.0, 7.0 };
    uint64_t with_point = boltffi_init_class_13boltffi_tests16ClassTestFixture14new_with_point(constructor_point);
    if (with_point == 0) {
        return 814;
    }
    ___FixturePoint with_point_value = boltffi_method_class_13boltffi_tests16ClassTestFixture9get_point(with_point);
    if (with_point_value.x != 6.0 || with_point_value.y != 7.0) {
        return 817;
    }
    boltffi_release_class_13boltffi_tests16ClassTestFixture(with_point);
    uint64_t with_status = boltffi_init_class_13boltffi_tests16ClassTestFixture15new_with_status(FIXTURE_STATUS_ACTIVE);
    if (with_status == 0 || boltffi_method_class_13boltffi_tests16ClassTestFixture10get_status(with_status) != FIXTURE_STATUS_ACTIVE) {
        return 795;
    }
    boltffi_release_class_13boltffi_tests16ClassTestFixture(with_status);
    ___FixturePoint full_point = { 1.0, 2.0 };
    uint64_t full = boltffi_init_class_13boltffi_tests16ClassTestFixture8new_full(321, boltffi_span(zed_expected, 7), full_point, FIXTURE_STATUS_FAILED);
    if (full == 0 || boltffi_method_class_13boltffi_tests16ClassTestFixture6get_id(full) != 321 || boltffi_method_class_13boltffi_tests16ClassTestFixture10get_status(full) != FIXTURE_STATUS_FAILED) {
        return 818;
    }
    boltffi_release_class_13boltffi_tests16ClassTestFixture(full);
    FfiFallible_uint64_t created_fallible = boltffi_init_class_13boltffi_tests16ClassTestFixture7try_new(9);
    uint64_t created = created_fallible.success;
    int create_empty = boltffi_tests_check_succeeded(created_fallible.outcome, created_fallible.error, 796);
    if (create_empty != 0 || created == 0) {
        return 797;
    }
    boltffi_release_class_13boltffi_tests16ClassTestFixture(created);
    return 0;
}
"#
    }

    fn streams_harness(&self) -> &'static str {
        r#"static int8_t boltffi_tests_stream_poll_result = -1;

static void boltffi_tests_stream_capture(uint64_t data, StreamPollResult result) {
    (void)data;
    boltffi_tests_stream_poll_result = result;
}

static int boltffi_tests_check_streams(void) {
    uint64_t stream = boltffi_init_class_13boltffi_tests13CounterStream3new();
    if (stream == 0) {
        return 751;
    }
    uint64_t subscription = boltffi_stream_13boltffi_tests13CounterStream9subscribe_subscribe(stream);
    if (subscription == 0) {
        boltffi_release_class_13boltffi_tests13CounterStream(stream);
        return 752;
    }
    FfiStatus first = boltffi_method_class_13boltffi_tests13CounterStream4emit(stream, 10);
    FfiStatus second = boltffi_method_class_13boltffi_tests13CounterStream4emit(stream, 20);
    if (first.code != FFI_STATUS_OK.code || second.code != FFI_STATUS_OK.code) {
        boltffi_stream_13boltffi_tests13CounterStream9subscribe_free(subscription);
        boltffi_release_class_13boltffi_tests13CounterStream(stream);
        return 753;
    }
    if (boltffi_stream_13boltffi_tests13CounterStream9subscribe_wait(subscription, 0) != 1) {
        boltffi_stream_13boltffi_tests13CounterStream9subscribe_free(subscription);
        boltffi_release_class_13boltffi_tests13CounterStream(stream);
        return 754;
    }
    boltffi_tests_stream_poll_result = -1;
    boltffi_stream_13boltffi_tests13CounterStream9subscribe_poll(subscription, 0, boltffi_tests_stream_capture);
    if (boltffi_tests_stream_poll_result != 0) {
        boltffi_stream_13boltffi_tests13CounterStream9subscribe_free(subscription);
        boltffi_release_class_13boltffi_tests13CounterStream(stream);
        return 755;
    }
    int32_t values[2] = {0, 0};
    uintptr_t count = boltffi_stream_13boltffi_tests13CounterStream9subscribe_pop_batch(subscription, boltffi_span_mut((uint8_t *)values, sizeof(values) / sizeof(values[0])));
    if (count != 2 || values[0] != 10 || values[1] != 20) {
        boltffi_stream_13boltffi_tests13CounterStream9subscribe_free(subscription);
        boltffi_release_class_13boltffi_tests13CounterStream(stream);
        return 756;
    }
    int32_t batch_values[3] = {30, 40, 50};
    if (boltffi_method_class_13boltffi_tests13CounterStream10emit_batch(stream, boltffi_span((const uint8_t *)batch_values, sizeof(batch_values) / sizeof(batch_values[0]))) != 3) {
        boltffi_stream_13boltffi_tests13CounterStream9subscribe_free(subscription);
        boltffi_release_class_13boltffi_tests13CounterStream(stream);
        return 757;
    }
    boltffi_stream_13boltffi_tests13CounterStream9subscribe_unsubscribe(subscription);
    if (boltffi_stream_13boltffi_tests13CounterStream9subscribe_wait(subscription, 0) != 1) {
        boltffi_stream_13boltffi_tests13CounterStream9subscribe_free(subscription);
        boltffi_release_class_13boltffi_tests13CounterStream(stream);
        return 758;
    }
    int32_t buffered[3] = {0, 0, 0};
    uintptr_t buffered_count = boltffi_stream_13boltffi_tests13CounterStream9subscribe_pop_batch(subscription, boltffi_span_mut((uint8_t *)buffered, 3));
    if (buffered_count != 3 || buffered[0] != 30 || buffered[1] != 40 || buffered[2] != 50) {
        boltffi_stream_13boltffi_tests13CounterStream9subscribe_free(subscription);
        boltffi_release_class_13boltffi_tests13CounterStream(stream);
        return 822;
    }
    if (boltffi_stream_13boltffi_tests13CounterStream9subscribe_wait(subscription, 0) != -1) {
        boltffi_stream_13boltffi_tests13CounterStream9subscribe_free(subscription);
        boltffi_release_class_13boltffi_tests13CounterStream(stream);
        return 823;
    }
    boltffi_stream_13boltffi_tests13CounterStream9subscribe_free(subscription);
    boltffi_release_class_13boltffi_tests13CounterStream(stream);
    uint64_t point_stream = boltffi_init_class_13boltffi_tests11PointStream3new();
    if (point_stream == 0) {
        return 759;
    }
    uint64_t point_subscription = boltffi_stream_13boltffi_tests11PointStream9subscribe_subscribe(point_stream);
    if (point_subscription == 0) {
        boltffi_release_class_13boltffi_tests11PointStream(point_stream);
        return 760;
    }
    ___FixturePoint point = { 1.5, 2.5 };
    FfiStatus point_emit = boltffi_method_class_13boltffi_tests11PointStream4emit(point_stream, point);
    if (point_emit.code != FFI_STATUS_OK.code) {
        boltffi_stream_13boltffi_tests11PointStream9subscribe_free(point_subscription);
        boltffi_release_class_13boltffi_tests11PointStream(point_stream);
        return 761;
    }
    ___FixturePoint point_batch[1] = {0};
    uintptr_t point_batch_count = boltffi_stream_13boltffi_tests11PointStream9subscribe_pop_batch(point_subscription, boltffi_span_mut((uint8_t *)point_batch, sizeof(point_batch) / sizeof(point_batch[0])));
    if (point_batch_count != 1 || point_batch[0].x != 1.5 || point_batch[0].y != 2.5) {
        boltffi_stream_13boltffi_tests11PointStream9subscribe_free(point_subscription);
        boltffi_release_class_13boltffi_tests11PointStream(point_stream);
        return 762;
    }
    ___FixturePoint point_again = { 3.5, 4.5 };
    FfiStatus point_again_emit = boltffi_method_class_13boltffi_tests11PointStream4emit(point_stream, point_again);
    if (point_again_emit.code != FFI_STATUS_OK.code) {
        boltffi_stream_13boltffi_tests11PointStream9subscribe_free(point_subscription);
        boltffi_release_class_13boltffi_tests11PointStream(point_stream);
        return 765;
    }
    boltffi_tests_stream_poll_result = -1;
    boltffi_stream_13boltffi_tests11PointStream9subscribe_poll(point_subscription, 0, boltffi_tests_stream_capture);
    if (boltffi_tests_stream_poll_result != 0) {
        boltffi_stream_13boltffi_tests11PointStream9subscribe_free(point_subscription);
        boltffi_release_class_13boltffi_tests11PointStream(point_stream);
        return 766;
    }
    boltffi_stream_13boltffi_tests11PointStream9subscribe_unsubscribe(point_subscription);
    if (boltffi_stream_13boltffi_tests11PointStream9subscribe_wait(point_subscription, 0) != 1) {
        boltffi_stream_13boltffi_tests11PointStream9subscribe_free(point_subscription);
        boltffi_release_class_13boltffi_tests11PointStream(point_stream);
        return 767;
    }
    point_batch_count = boltffi_stream_13boltffi_tests11PointStream9subscribe_pop_batch(point_subscription, boltffi_span_mut((uint8_t *)point_batch, 1));
    if (point_batch_count != 1 || point_batch[0].x != 3.5 || point_batch[0].y != 4.5) {
        boltffi_stream_13boltffi_tests11PointStream9subscribe_free(point_subscription);
        boltffi_release_class_13boltffi_tests11PointStream(point_stream);
        return 824;
    }
    if (boltffi_stream_13boltffi_tests11PointStream9subscribe_wait(point_subscription, 0) != -1) {
        boltffi_stream_13boltffi_tests11PointStream9subscribe_free(point_subscription);
        boltffi_release_class_13boltffi_tests11PointStream(point_stream);
        return 825;
    }
    boltffi_stream_13boltffi_tests11PointStream9subscribe_free(point_subscription);
    boltffi_release_class_13boltffi_tests11PointStream(point_stream);
    uint64_t label_stream = boltffi_init_class_13boltffi_tests11LabelStream3new();
    if (label_stream == 0) {
        return 768;
    }
    uint64_t label_subscription = boltffi_stream_13boltffi_tests11LabelStream9subscribe_subscribe(label_stream);
    if (label_subscription == 0) {
        boltffi_release_class_13boltffi_tests11LabelStream(label_stream);
        return 769;
    }
    FfiBuf_u8 label = boltffi_tests_string_buf("one", 3);
    FfiStatus label_emit = boltffi_method_class_13boltffi_tests11LabelStream4emit(label_stream, boltffi_span(label.ptr, label.len));
    boltffi_free_buf(label);
    if (label_emit.code != FFI_STATUS_OK.code) {
        boltffi_stream_13boltffi_tests11LabelStream9subscribe_free(label_subscription);
        boltffi_release_class_13boltffi_tests11LabelStream(label_stream);
        return 770;
    }
    FfiBuf_u8 labels = boltffi_stream_13boltffi_tests11LabelStream9subscribe_pop_batch(label_subscription, 1);
    const uint8_t joined_expected[7] = {3, 0, 0, 0, 'o', 'n', 'e'};
    int joined = boltffi_tests_check_buf(
        boltffi_function_13boltffi_tests11join_labels(boltffi_span(labels.ptr, labels.len)),
        joined_expected,
        7,
        771
    );
    boltffi_free_buf(labels);
    if (joined != 0) {
        boltffi_stream_13boltffi_tests11LabelStream9subscribe_free(label_subscription);
        boltffi_release_class_13boltffi_tests11LabelStream(label_stream);
        return joined;
    }
    FfiBuf_u8 label_again = boltffi_tests_string_buf("two", 3);
    FfiStatus label_again_emit = boltffi_method_class_13boltffi_tests11LabelStream4emit(label_stream, boltffi_span(label_again.ptr, label_again.len));
    boltffi_free_buf(label_again);
    if (label_again_emit.code != FFI_STATUS_OK.code) {
        boltffi_stream_13boltffi_tests11LabelStream9subscribe_free(label_subscription);
        boltffi_release_class_13boltffi_tests11LabelStream(label_stream);
        return 774;
    }
    boltffi_tests_stream_poll_result = -1;
    boltffi_stream_13boltffi_tests11LabelStream9subscribe_poll(label_subscription, 0, boltffi_tests_stream_capture);
    if (boltffi_tests_stream_poll_result != 0) {
        boltffi_stream_13boltffi_tests11LabelStream9subscribe_free(label_subscription);
        boltffi_release_class_13boltffi_tests11LabelStream(label_stream);
        return 775;
    }
    boltffi_stream_13boltffi_tests11LabelStream9subscribe_unsubscribe(label_subscription);
    if (boltffi_stream_13boltffi_tests11LabelStream9subscribe_wait(label_subscription, 0) != 1) {
        boltffi_stream_13boltffi_tests11LabelStream9subscribe_free(label_subscription);
        boltffi_release_class_13boltffi_tests11LabelStream(label_stream);
        return 776;
    }
    FfiBuf_u8 buffered_labels = boltffi_stream_13boltffi_tests11LabelStream9subscribe_pop_batch(label_subscription, 1);
    const uint8_t buffered_expected[7] = {3, 0, 0, 0, 't', 'w', 'o'};
    int buffered_joined = boltffi_tests_check_buf(
        boltffi_function_13boltffi_tests11join_labels(boltffi_span(buffered_labels.ptr, buffered_labels.len)),
        buffered_expected,
        7,
        826
    );
    boltffi_free_buf(buffered_labels);
    if (buffered_joined != 0) {
        boltffi_stream_13boltffi_tests11LabelStream9subscribe_free(label_subscription);
        boltffi_release_class_13boltffi_tests11LabelStream(label_stream);
        return buffered_joined;
    }
    if (boltffi_stream_13boltffi_tests11LabelStream9subscribe_wait(label_subscription, 0) != -1) {
        boltffi_stream_13boltffi_tests11LabelStream9subscribe_free(label_subscription);
        boltffi_release_class_13boltffi_tests11LabelStream(label_stream);
        return 829;
    }
    boltffi_stream_13boltffi_tests11LabelStream9subscribe_free(label_subscription);
    boltffi_release_class_13boltffi_tests11LabelStream(label_stream);
    return 0;
}
"#
    }

    fn results_harness(&self) -> &'static str {
        r#"static int boltffi_tests_check_results(void) {
    FfiFallible_int32_t thiserror_success = boltffi_function_13boltffi_tests11try_service(false);
    int thiserror_empty = boltffi_tests_check_succeeded(thiserror_success.outcome, thiserror_success.error, 890);
    if (thiserror_empty != 0) {
        return thiserror_empty;
    }
    if (thiserror_success.success != 42) {
        return 891;
    }
    const uint8_t thiserror_expected[15] = {11, 0, 0, 0, 'u', 'n', 'a', 'v', 'a', 'i', 'l', 'a', 'b', 'l', 'e'};
    FfiFallible_int32_t thiserror_failed = boltffi_function_13boltffi_tests11try_service(true);
    if (thiserror_failed.outcome != 1) {
        return 892;
    }
    int thiserror_failure = boltffi_tests_check_buf(
        thiserror_failed.error,
        thiserror_expected,
        sizeof(thiserror_expected),
        892
    );
    if (thiserror_failure != 0) {
        return thiserror_failure;
    }
    FfiFallible_int32_t fixture_error_value_fallible = boltffi_function_13boltffi_tests15fallible_divide(12, 3);
    int32_t fixture_error_value = fixture_error_value_fallible.success;
    int fixture_error_empty = boltffi_tests_check_succeeded(fixture_error_value_fallible.outcome, fixture_error_value_fallible.error, 690);
    if (fixture_error_empty != 0 || fixture_error_value != 4) {
        return 691;
    }
    FfiFallible_FfiBuf_u8 lookup_fallible = boltffi_function_13boltffi_tests15fallible_lookup(2);
    FfiBuf_u8 lookup = lookup_fallible.success;
    int lookup_empty = boltffi_tests_check_succeeded(lookup_fallible.outcome, lookup_fallible.error, 692);
    if (lookup_empty != 0) {
        return lookup_empty;
    }
    const uint8_t lookup_expected[7] = {3, 0, 0, 0, 't', 'w', 'o'};
    int lookup_check = boltffi_tests_check_buf(lookup, lookup_expected, 7, 693);
    if (lookup_check != 0) {
        return lookup_check;
    }
    FfiFallible_int32_t simple_value_fallible = boltffi_function_13boltffi_tests17simple_try_divide(9, 3);
    int32_t simple_value = simple_value_fallible.success;
    int simple_empty = boltffi_tests_check_succeeded(simple_value_fallible.outcome, simple_value_fallible.error, 696);
    if (simple_empty != 0 || simple_value != 3) {
        return 697;
    }
    FfiFallible_int32_t value_fallible = boltffi_function_13boltffi_tests10try_divide(12, 3);
    int32_t value = value_fallible.success;
    if (value_fallible.outcome != 0) {
        boltffi_free_buf(value_fallible.error);
        return 701;
    }
    if (value != 4) {
        return 702;
    }
    FfiFallible_void ping = boltffi_function_13boltffi_tests8try_ping(false);
    int ping_empty = boltffi_tests_check_succeeded(ping.outcome, ping.error, 703);
    if (ping_empty != 0) {
        return ping_empty;
    }
    FfiFallible_FfiBuf_u8 greeting_fallible = boltffi_function_13boltffi_tests9try_greet(false);
    FfiBuf_u8 greeting = greeting_fallible.success;
    int greeting_empty = boltffi_tests_check_succeeded(greeting_fallible.outcome, greeting_fallible.error, 704);
    if (greeting_empty != 0) {
        return greeting_empty;
    }
    const uint8_t greeting_expected[9] = {5, 0, 0, 0, 'h', 'e', 'l', 'l', 'o'};
    int greeting_check = boltffi_tests_check_buf(greeting, greeting_expected, 9, 705);
    if (greeting_check != 0) {
        return greeting_check;
    }
    FfiFallible____FixtureRect rect_fallible = boltffi_function_13boltffi_tests8try_rect(false);
    ___FixtureRect rect = rect_fallible.success;
    int rect_empty = boltffi_tests_check_succeeded(rect_fallible.outcome, rect_fallible.error, 708);
    if (rect_empty != 0) {
        return rect_empty;
    }
    if (rect.x != 1.0 || rect.y != 2.0 || rect.width != 3.0 || rect.height != 4.0) {
        return 709;
    }
    FfiFallible_FfiBuf_u8 message_fallible = boltffi_function_13boltffi_tests11try_message(false);
    FfiBuf_u8 message = message_fallible.success;
    int message_empty = boltffi_tests_check_succeeded(message_fallible.outcome, message_fallible.error, 710);
    if (message_empty != 0) {
        return message_empty;
    }
    if (message.len < 6 || message.ptr[0] != 2 || message.ptr[4] != 'o' || message.ptr[5] != 'k') {
        boltffi_free_buf(message);
        return 711;
    }
    boltffi_free_buf(message);
    const uint8_t error_expected[18] = {14, 0, 0, 0, 'd', 'i', 'v', 'i', 'd', 'e', ' ', 'b', 'y', ' ', 'z', 'e', 'r', 'o'};
    FfiFallible_int32_t divide_failed = boltffi_function_13boltffi_tests10try_divide(12, 0);
    if (divide_failed.outcome != 1) {
        return 712;
    }
    int divide_error = boltffi_tests_check_buf(
        divide_failed.error,
        error_expected,
        18,
        712
    );
    if (divide_error != 0) {
        return divide_error;
    }
    FfiFallible_int32_t status_failed = boltffi_function_13boltffi_tests14try_status_err(-1);
    if (status_failed.outcome != 1) {
        return 715;
    }
    int status_error = boltffi_tests_check_i32_buf(
        status_failed.error,
        FIXTURE_STATUS_FAILED,
        715
    );
    if (status_error != 0) {
        return status_error;
    }
    FfiFallible_int32_t shape_failed = boltffi_function_13boltffi_tests13try_shape_err(-5);
    if (shape_failed.outcome != 1 || shape_failed.error.len == 0) {
        return 718;
    }
    boltffi_free_buf(shape_failed.error);
    RustFutureHandle fetch = boltffi_function_13boltffi_tests20async_fallible_fetch(8);
    boltffi_async_function_13boltffi_tests20async_fallible_fetch_poll(fetch, 0, boltffi_tests_async_noop);
    FfiStatus fetch_status = FFI_STATUS_INTERNAL_ERROR;
    FfiFallible_FfiBuf_u8 fetch_value_fallible = boltffi_async_function_13boltffi_tests20async_fallible_fetch_complete(fetch, &fetch_status);
    FfiBuf_u8 fetch_value = fetch_value_fallible.success;
    int fetch_empty = boltffi_tests_check_succeeded(fetch_value_fallible.outcome, fetch_value_fallible.error, 719);
    if (fetch_status.code != FFI_STATUS_OK.code || fetch_empty != 0) {
        boltffi_async_function_13boltffi_tests20async_fallible_fetch_free(fetch);
        return 720;
    }
    const uint8_t fetch_expected[11] = {7, 0, 0, 0, 'v', 'a', 'l', 'u', 'e', '_', '8'};
    int fetch_check = boltffi_tests_check_buf(fetch_value, fetch_expected, 11, 721);
    boltffi_async_function_13boltffi_tests20async_fallible_fetch_free(fetch);
    if (fetch_check != 0) {
        return fetch_check;
    }
    uint64_t service = boltffi_init_class_13boltffi_tests15FallibleService3new();
    if (service == 0) {
        return 724;
    }
    FfiStatus service_mode = boltffi_method_class_13boltffi_tests15FallibleService16set_failure_mode(service, 0);
    FfiFallible_int32_t service_value_fallible = boltffi_method_class_13boltffi_tests15FallibleService9get_value(service, 9);
    int32_t service_value = service_value_fallible.success;
    int service_empty = boltffi_tests_check_succeeded(service_value_fallible.outcome, service_value_fallible.error, 725);
    if (service_mode.code != FFI_STATUS_OK.code || service_empty != 0 || service_value != 18) {
        boltffi_release_class_13boltffi_tests15FallibleService(service);
        return 726;
    }
    FfiOption_int32_t service_option = boltffi_method_class_13boltffi_tests15FallibleService12get_optional(service, 5);
    if (!service_option.is_some || service_option.value != 15) {
        boltffi_release_class_13boltffi_tests15FallibleService(service);
        return 727;
    }
    FfiFallible_FfiOption_int32_t nested = boltffi_method_class_13boltffi_tests15FallibleService17get_nested_result(service, 3);
    int nested_empty = boltffi_tests_check_succeeded(nested.outcome, nested.error, 730);
    if (nested_empty != 0 || !nested.success.is_some || nested.success.value != 12) {
        boltffi_release_class_13boltffi_tests15FallibleService(service);
        return 734;
    }
    FfiFallible_uint64_t counter_handle_fallible = boltffi_method_class_13boltffi_tests15FallibleService16try_make_counter(service, 7);
    uint64_t counter_handle = counter_handle_fallible.success;
    int counter_err_empty = boltffi_tests_check_succeeded(counter_handle_fallible.outcome, counter_handle_fallible.error, 738);
    if (counter_err_empty != 0 || counter_handle == 0) {
        boltffi_release_class_13boltffi_tests15FallibleService(service);
        return 740;
    }
    boltffi_release_class_13boltffi_tests11TestCounter(counter_handle);
    RustFutureHandle async_service = boltffi_method_class_13boltffi_tests15FallibleService15async_get_value(service, 4);
    boltffi_async_method_class_13boltffi_tests15FallibleService15async_get_value_poll(async_service, 0, boltffi_tests_async_noop);
    FfiStatus async_service_status = FFI_STATUS_INTERNAL_ERROR;
    FfiFallible_int32_t async_service_value_fallible = boltffi_async_method_class_13boltffi_tests15FallibleService15async_get_value_complete(async_service, &async_service_status);
    int32_t async_service_value = async_service_value_fallible.success;
    int async_service_empty = boltffi_tests_check_succeeded(async_service_value_fallible.outcome, async_service_value_fallible.error, 735);
    boltffi_async_method_class_13boltffi_tests15FallibleService15async_get_value_free(async_service);
    if (async_service_status.code != FFI_STATUS_OK.code || async_service_empty != 0 || async_service_value != 8) {
        boltffi_release_class_13boltffi_tests15FallibleService(service);
        return 736;
    }
    boltffi_release_class_13boltffi_tests15FallibleService(service);
    uint64_t task = boltffi_init_class_13boltffi_tests15CancellableTask3new();
    if (task == 0) {
        return 737;
    }
    if (boltffi_method_class_13boltffi_tests15CancellableTask11was_started(task)) {
        boltffi_release_class_13boltffi_tests15CancellableTask(task);
        return 738;
    }
    RustFutureHandle instant = boltffi_method_class_13boltffi_tests15CancellableTask12instant_task(task);
    boltffi_async_method_class_13boltffi_tests15CancellableTask12instant_task_poll(instant, 0, boltffi_tests_async_noop);
    FfiStatus instant_status = FFI_STATUS_INTERNAL_ERROR;
    int32_t instant_value = boltffi_async_method_class_13boltffi_tests15CancellableTask12instant_task_complete(instant, &instant_status);
    boltffi_async_method_class_13boltffi_tests15CancellableTask12instant_task_free(instant);
    if (instant_status.code != FFI_STATUS_OK.code || instant_value != 99) {
        boltffi_release_class_13boltffi_tests15CancellableTask(task);
        return 739;
    }
    if (!boltffi_method_class_13boltffi_tests15CancellableTask11was_started(task) || !boltffi_method_class_13boltffi_tests15CancellableTask13was_completed(task)) {
        boltffi_release_class_13boltffi_tests15CancellableTask(task);
        return 740;
    }
    if (boltffi_method_class_13boltffi_tests15CancellableTask15iteration_count(task) != 0) {
        boltffi_release_class_13boltffi_tests15CancellableTask(task);
        return 741;
    }
    boltffi_release_class_13boltffi_tests15CancellableTask(task);
    uint64_t cancel_task = boltffi_init_class_13boltffi_tests15CancellableTask3new();
    if (cancel_task == 0) {
        return 742;
    }
    RustFutureHandle long_running = boltffi_method_class_13boltffi_tests15CancellableTask17long_running_task(cancel_task);
    boltffi_async_method_class_13boltffi_tests15CancellableTask17long_running_task_poll(long_running, 0, boltffi_tests_async_noop);
    if (!boltffi_method_class_13boltffi_tests15CancellableTask11was_started(cancel_task) || boltffi_method_class_13boltffi_tests15CancellableTask13was_completed(cancel_task)) {
        boltffi_async_method_class_13boltffi_tests15CancellableTask17long_running_task_free(long_running);
        boltffi_release_class_13boltffi_tests15CancellableTask(cancel_task);
        return 743;
    }
    boltffi_async_method_class_13boltffi_tests15CancellableTask17long_running_task_cancel(long_running);
    boltffi_async_method_class_13boltffi_tests15CancellableTask17long_running_task_free(long_running);
    boltffi_release_class_13boltffi_tests15CancellableTask(cancel_task);
    return 0;
}
"#
    }

    fn asynchronous_harness(&self) -> &'static str {
        r#"static int boltffi_tests_check_asynchronous(void) {
    RustFutureHandle future = boltffi_function_13boltffi_tests9async_add(20, 22);
    if (future == 0) {
        return 801;
    }
    boltffi_async_function_13boltffi_tests9async_add_poll(
        future,
        0,
        boltffi_tests_async_noop
    );
    FfiStatus status = FFI_STATUS_INTERNAL_ERROR;
    int32_t value = boltffi_async_function_13boltffi_tests9async_add_complete(future, &status);
    if (status.code != FFI_STATUS_OK.code) {
        boltffi_async_function_13boltffi_tests9async_add_free(future);
        return 802;
    }
    if (value != 42) {
        boltffi_async_function_13boltffi_tests9async_add_free(future);
        return 803;
    }
    boltffi_async_function_13boltffi_tests9async_add_free(future);
    const uint8_t ali[7] = {3, 0, 0, 0, 'A', 'l', 'i'};
    RustFutureHandle greet = boltffi_function_13boltffi_tests11async_greet(boltffi_span(ali, 7));
    if (greet == 0) {
        return 804;
    }
    boltffi_async_function_13boltffi_tests11async_greet_poll(
        greet,
        0,
        boltffi_tests_async_noop
    );
    FfiStatus greet_status = FFI_STATUS_INTERNAL_ERROR;
    const uint8_t greet_expected[13] = {9, 0, 0, 0, 'h', 'e', 'l', 'l', 'o', ' ', 'A', 'l', 'i'};
    int greet_check = boltffi_tests_check_buf(
        boltffi_async_function_13boltffi_tests11async_greet_complete(greet, &greet_status),
        greet_expected,
        13,
        805
    );
    boltffi_async_function_13boltffi_tests11async_greet_free(greet);
    if (greet_status.code != FFI_STATUS_OK.code) {
        return 808;
    }
    if (greet_check != 0) {
        return greet_check;
    }
    RustFutureHandle rect_future = boltffi_function_13boltffi_tests15async_make_rect(2.0, -3.0);
    if (rect_future == 0) {
        return 809;
    }
    boltffi_async_function_13boltffi_tests15async_make_rect_poll(
        rect_future,
        0,
        boltffi_tests_async_noop
    );
    FfiStatus rect_status = FFI_STATUS_INTERNAL_ERROR;
    ___FixtureRect rect = boltffi_async_function_13boltffi_tests15async_make_rect_complete(rect_future, &rect_status);
    boltffi_async_function_13boltffi_tests15async_make_rect_free(rect_future);
    if (rect_status.code != FFI_STATUS_OK.code) {
        return 810;
    }
    if (rect.x != 2.0 || rect.y != -3.0 || rect.width != 3.0 || rect.height != 4.0) {
        return 811;
    }
    RustFutureHandle ping = boltffi_function_13boltffi_tests10async_ping();
    if (ping == 0) {
        return 812;
    }
    boltffi_async_function_13boltffi_tests10async_ping_poll(
        ping,
        0,
        boltffi_tests_async_noop
    );
    FfiStatus ping_status = FFI_STATUS_INTERNAL_ERROR;
    boltffi_async_function_13boltffi_tests10async_ping_complete(ping, &ping_status);
    boltffi_async_function_13boltffi_tests10async_ping_free(ping);
    if (ping_status.code != FFI_STATUS_OK.code) {
        return 813;
    }
    return 0;
}
"#
    }
}

impl SignatureMap {
    fn new(bindings: &Bindings<Native>, contract: &CBridgeContract) -> Self {
        Self {
            direct_records: Self::direct_records(bindings, contract),
            c_style_enums: Self::c_style_enums(bindings, contract),
            callback_vtables: Self::callback_vtables(contract),
            nullable_closures: Self::nullable_closures(bindings, contract),
            span_elements: Self::span_elements(contract),
        }
    }

    fn parameter_ty(&self, symbol: &str, index: usize, ty: &Type) -> TokenStream {
        let key = (symbol.to_owned(), index);
        match (ty, self.span_elements.get(&key)) {
            (Type::Closure { call, .. }, _) if self.nullable_closures.contains(&key) => {
                self.nullable_closure(call)
            }
            (Type::Span, Some(element)) => {
                let element = self.ty(element, SignaturePosition::Input);
                quote! { ::boltffi::__private::FfiSpan<#element> }
            }
            (Type::SpanMut, Some(element)) => {
                let element = self.ty(element, SignaturePosition::Input);
                quote! { ::boltffi::__private::FfiSpanMut<#element> }
            }
            _ => self.ty(ty, SignaturePosition::Input),
        }
    }

    fn span_elements(contract: &CBridgeContract) -> BTreeMap<(String, usize), Type> {
        let vectors = contract.functions().iter().flat_map(|function| {
            slot_positions(function).filter_map(|(position, parameter)| match parameter.kind() {
                ParameterKind::DirectVector { element, .. } => {
                    Some(((function.name().to_owned(), position), element.clone()))
                }
                _ => None,
            })
        });
        let batches = contract
            .streams()
            .iter()
            .filter_map(|stream| stream.direct_batch())
            .map(|batch| {
                (
                    (
                        batch.function().name().to_owned(),
                        batch.function().slots().len() - 1,
                    ),
                    batch.item().clone(),
                )
            });
        vectors.chain(batches).collect()
    }

    fn nullable_closure(&self, call: &Type) -> TokenStream {
        let call = self.ty(call, SignaturePosition::Input);
        quote! {
            ::boltffi::__private::FfiClosure<Option<#call>, Option<::boltffi::__private::FfiRelease>>
        }
    }

    fn ty(&self, ty: &Type, position: SignaturePosition) -> TokenStream {
        match ty {
            Type::Void => quote! { () },
            Type::Bool => quote! { bool },
            Type::Int8 => quote! { i8 },
            Type::Uint8 => quote! { u8 },
            Type::Int16 => quote! { i16 },
            Type::Uint16 => quote! { u16 },
            Type::Int32 => quote! { i32 },
            Type::Uint32 => quote! { u32 },
            Type::Int64 => quote! { i64 },
            Type::Uint64 => quote! { u64 },
            Type::Float32 => quote! { f32 },
            Type::Float64 => quote! { f64 },
            Type::SignedPointerWidth => quote! { isize },
            Type::PointerWidth => quote! { usize },
            Type::Status => quote! { ::boltffi::__private::FfiStatus },
            Type::Buffer => quote! { ::boltffi::__private::FfiBuf },
            Type::Span => quote! { ::boltffi::__private::FfiSpan },
            Type::SpanMut => quote! { ::boltffi::__private::FfiSpanMut },
            Type::Writeback => quote! { ::boltffi::__private::FfiWriteback },
            Type::Option(value) => {
                let value = self.ty(value, position);
                quote! { ::boltffi::__private::FfiOption<#value> }
            }
            Type::Fallible(success) => {
                let success = self.ty(success, position);
                quote! { ::boltffi::__private::FfiFallible<#success> }
            }
            Type::FutureHandle => quote! { ::boltffi::__private::RustFutureHandle },
            Type::StreamPollResult => quote! { ::boltffi::__private::StreamPollResult },
            Type::WaitResult => quote! { i32 },
            Type::CallbackHandle(_) => quote! { ::boltffi::__private::CallbackHandle },
            Type::DirectRecord(name) => {
                self.crossing_slot(&self.direct_records, name.as_str(), position)
            }
            Type::CStyleEnum { name, .. } => {
                self.crossing_slot(&self.c_style_enums, name.as_str(), position)
            }
            Type::ConstPointer(pointee) => {
                let pointee = self.pointee_ty(pointee, position);
                quote! { *const #pointee }
            }
            Type::MutPointer(pointee) => {
                let pointee = self.pointee_ty(pointee, position);
                quote! { *mut #pointee }
            }
            Type::FunctionPointer { returns, params } => self.function_pointer(returns, params),
            Type::Closure { call, .. } => match position {
                SignaturePosition::Input => {
                    let call = self.ty(call, position);
                    quote! { ::boltffi::__private::FfiClosure<#call> }
                }
                SignaturePosition::Output => self.nullable_closure(call),
            },
            Type::Named(name) => {
                let ty = self.rust_ty(&self.callback_vtables, name.as_str());
                quote! { #ty }
            }
            other => panic!("unsupported C signature type: {other:?}"),
        }
    }

    fn layout_ty(&self, ty: &Type) -> TokenStream {
        match ty {
            Type::Bool => quote! { bool },
            Type::Int8 => quote! { i8 },
            Type::Uint8 => quote! { u8 },
            Type::Int16 => quote! { i16 },
            Type::Uint16 => quote! { u16 },
            Type::Int32 => quote! { i32 },
            Type::Uint32 => quote! { u32 },
            Type::Int64 => quote! { i64 },
            Type::Uint64 => quote! { u64 },
            Type::Float32 => quote! { f32 },
            Type::Float64 => quote! { f64 },
            Type::SignedPointerWidth => quote! { isize },
            Type::PointerWidth => quote! { usize },
            other => panic!("unsupported C layout type: {other:?}"),
        }
    }

    fn rust_ty(&self, names: &BTreeMap<String, String>, c_name: &str) -> TokenStream {
        let rust_name = names
            .get(c_name)
            .unwrap_or_else(|| panic!("{c_name} is not mapped to a Rust layout type"));
        let ty = format_ident!("{}", rust_name);
        quote! { crate::#ty }
    }

    fn pointee_ty(&self, ty: &Type, position: SignaturePosition) -> TokenStream {
        match ty {
            Type::Void => quote! { ::core::ffi::c_void },
            _ => self.ty(ty, position),
        }
    }

    fn function_pointer(&self, returns: &Type, params: &[Type]) -> TokenStream {
        if self.is_future_continuation(returns, params) {
            return quote! {
                extern "C" fn(u64, ::boltffi::__private::rustfuture::RustFuturePoll)
            };
        }
        if self.is_stream_continuation(returns, params) {
            return quote! {
                extern "C" fn(u64, ::boltffi::__private::StreamPollResult)
            };
        }
        let returns = self.ty(returns, SignaturePosition::Output);
        let params = params
            .iter()
            .map(|param| self.ty(param, SignaturePosition::Input))
            .collect::<Vec<_>>();
        quote! { unsafe extern "C" fn(#(#params),*) -> #returns }
    }

    fn nullable_closures(
        bindings: &Bindings<Native>,
        contract: &CBridgeContract,
    ) -> BTreeSet<(String, usize)> {
        let callables = Self::exported_callables(bindings);
        contract
            .functions()
            .iter()
            .filter_map(|function| {
                callables
                    .get(function.name())
                    .map(|callable| (function, *callable))
            })
            .flat_map(|(function, callable)| {
                Self::nullable_closures_for_callable(function, callable)
            })
            .collect()
    }

    fn nullable_closures_for_callable(
        function: &Function,
        callable: &Signature<Native>,
    ) -> BTreeSet<(String, usize)> {
        slot_positions(function)
            .skip(usize::from(callable.receiver().is_some()))
            .zip(callable.params())
            .filter(|((_, parameter), source)| {
                matches!(parameter.kind(), ParameterKind::Closure { .. })
                    && source
                        .crossing()
                        .as_closure()
                        .is_some_and(|closure| closure.presence() == HandlePresence::Nullable)
            })
            .map(|((position, _), _)| (function.name().to_owned(), position))
            .collect()
    }

    fn exported_callables(bindings: &Bindings<Native>) -> BTreeMap<String, &Signature<Native>> {
        bindings
            .decls()
            .iter()
            .fold(BTreeMap::new(), |mut callables, decl| {
                match decl {
                    Decl::Function(function) => {
                        Self::insert_callable(
                            &mut callables,
                            function.symbol(),
                            function.callable(),
                        );
                    }
                    Decl::Record(record) => match record.as_ref() {
                        RecordDecl::Direct(record) => {
                            record.initializers().iter().for_each(|initializer| {
                                Self::insert_callable(
                                    &mut callables,
                                    initializer.symbol(),
                                    initializer.callable(),
                                )
                            });
                            record.methods().iter().for_each(|method| {
                                Self::insert_callable(
                                    &mut callables,
                                    method.target(),
                                    method.callable(),
                                )
                            });
                        }
                        RecordDecl::Encoded(record) => {
                            record.initializers().iter().for_each(|initializer| {
                                Self::insert_callable(
                                    &mut callables,
                                    initializer.symbol(),
                                    initializer.callable(),
                                )
                            });
                            record.methods().iter().for_each(|method| {
                                Self::insert_callable(
                                    &mut callables,
                                    method.target(),
                                    method.callable(),
                                )
                            });
                        }
                    },
                    Decl::Enum(enumeration) => match enumeration.as_ref() {
                        EnumDecl::CStyle(enumeration) => {
                            enumeration.initializers().iter().for_each(|initializer| {
                                Self::insert_callable(
                                    &mut callables,
                                    initializer.symbol(),
                                    initializer.callable(),
                                )
                            });
                            enumeration.methods().iter().for_each(|method| {
                                Self::insert_callable(
                                    &mut callables,
                                    method.target(),
                                    method.callable(),
                                )
                            });
                        }
                        EnumDecl::Data(enumeration) => {
                            enumeration.initializers().iter().for_each(|initializer| {
                                Self::insert_callable(
                                    &mut callables,
                                    initializer.symbol(),
                                    initializer.callable(),
                                )
                            });
                            enumeration.methods().iter().for_each(|method| {
                                Self::insert_callable(
                                    &mut callables,
                                    method.target(),
                                    method.callable(),
                                )
                            });
                        }
                    },
                    Decl::Class(class) => {
                        class.initializers().iter().for_each(|initializer| {
                            Self::insert_callable(
                                &mut callables,
                                initializer.symbol(),
                                initializer.callable(),
                            )
                        });
                        class.methods().iter().for_each(|method| {
                            Self::insert_callable(
                                &mut callables,
                                method.target(),
                                method.callable(),
                            )
                        });
                    }
                    Decl::Callback(_)
                    | Decl::Stream(_)
                    | Decl::Constant(_)
                    | Decl::CustomType(_) => {}
                }
                callables
            })
    }

    fn insert_callable<'bindings>(
        callables: &mut BTreeMap<String, &'bindings Signature<Native>>,
        symbol: &boltffi_binding::NativeSymbol,
        callable: &'bindings Signature<Native>,
    ) {
        callables.insert(symbol.name().as_str().to_owned(), callable);
    }

    fn is_future_continuation(&self, returns: &Type, params: &[Type]) -> bool {
        matches!(returns, Type::Void) && matches!(params, [Type::Uint64, Type::Int8])
    }

    fn is_stream_continuation(&self, returns: &Type, params: &[Type]) -> bool {
        matches!(returns, Type::Void) && matches!(params, [Type::Uint64, Type::StreamPollResult])
    }

    fn crossing_slot(
        &self,
        names: &BTreeMap<String, String>,
        c_name: &str,
        position: SignaturePosition,
    ) -> TokenStream {
        let rust_name = names
            .get(c_name)
            .unwrap_or_else(|| panic!("{c_name} is not mapped to a Rust crossing type"));
        let ty = format_ident!("{}", rust_name);
        let kind = quote! {
            { <crate::#ty as ::boltffi::__private::crossing::Crosses<_>>::KIND }
        };
        match position {
            SignaturePosition::Input => quote! {
                ::boltffi::__private::crossing::IntoRustParam<crate::#ty, #kind>
            },
            SignaturePosition::Output => quote! {
                ::boltffi::__private::crossing::OutOfRustReturn<crate::#ty, #kind>
            },
        }
    }

    fn direct_records(
        bindings: &Bindings<Native>,
        contract: &CBridgeContract,
    ) -> BTreeMap<String, String> {
        bindings
            .decls()
            .iter()
            .filter_map(|decl| match decl {
                Decl::Record(record) => match record.as_ref() {
                    RecordDecl::Direct(record) => {
                        contract.source_direct_record(record.id()).map(|c_record| {
                            (c_record.name().to_owned(), rust_type_name(record.name()))
                        })
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    fn c_style_enums(
        bindings: &Bindings<Native>,
        contract: &CBridgeContract,
    ) -> BTreeMap<String, String> {
        bindings
            .decls()
            .iter()
            .filter_map(|decl| match decl {
                Decl::Enum(enumeration) => match enumeration.as_ref() {
                    EnumDecl::CStyle(enumeration) => contract
                        .source_c_style_enum(enumeration.id())
                        .map(|c_enum| {
                            (c_enum.name().to_owned(), rust_type_name(enumeration.name()))
                        }),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    fn callback_vtables(contract: &CBridgeContract) -> BTreeMap<String, String> {
        contract
            .callbacks()
            .iter()
            .map(|callback| {
                (
                    callback.vtable().name().to_owned(),
                    format!("{}VTable", rust_type_name(callback.name())),
                )
            })
            .collect()
    }
}

trait PublishedFunctions {
    fn published_functions(&self) -> Box<dyn Iterator<Item = &Function> + '_>;
}

impl PublishedFunctions for CBridgeContract {
    fn published_functions(&self) -> Box<dyn Iterator<Item = &Function> + '_> {
        Box::new(
            self.functions().iter().chain(
                self.callbacks()
                    .iter()
                    .flat_map(|callback| [callback.register(), callback.create_handle()]),
            ),
        )
    }
}

fn source_contract(paths: &BuildPaths) -> SourceContract {
    let package = PackageInfo::new(
        env::var("CARGO_PKG_NAME").expect("package name"),
        env::var("CARGO_PKG_VERSION").ok(),
    );
    boltffi_test_source::scan_source(&paths.source, package).expect("scan test package")
}

fn rust_type_name(name: &boltffi_binding::CanonicalName) -> String {
    name.parts()
        .iter()
        .map(|part| {
            let mut characters = part.as_str().chars();
            characters.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(characters).collect::<String>()
            })
        })
        .collect()
}

fn slot_positions(function: &Function) -> impl Iterator<Item = (usize, &Parameter)> {
    function.params().iter().scan(0, |position, parameter| {
        let start = *position;
        *position += parameter.slots().len();
        Some((start, parameter))
    })
}
