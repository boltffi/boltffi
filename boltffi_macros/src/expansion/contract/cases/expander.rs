use boltffi_ast::{CanonicalName, Primitive, StreamDef, StreamId, TypeExpr};
use boltffi_binding::lower_with_declarations;
use quote::{format_ident, quote};

use crate::expansion::{
    contract::Expansion,
    expander::Expander,
    testing::{self, Case, Expect::*, Target::*},
};

const ALL_DECLARATIONS: &str = r##"
use std::sync::Arc;
use boltffi::{EventSubscription, StreamProducer};

#[export]
pub trait Listener {
    fn on_value(&self, value: u32) -> u32;
}

#[data]
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Point { pub x: f64 }

#[data]
pub enum Status { Ready, Done }

#[export]
pub struct Engine { producer: StreamProducer<u32> }

#[export]
impl Engine {
    #[ffi_stream(item = u32)]
    pub fn values(&self) -> Arc<EventSubscription<u32>> { self.producer.subscribe() }
}

#[export]
pub const MAGIC: &[u8] = b"ffi";

#[export]
pub fn answer() -> u32 { 42 }
"##;

const ASYNC_OWNED_CLASS_CALLBACK: &str = r##"
#[export]
pub struct RustHandle;
#[export]
impl RustHandle {
    pub fn value(&self) -> u32 { 42 }
}
#[export]
pub trait Receiver {
    async fn attach(&self, handle: RustHandle);
}
"##;

const ASYNC_OWNED_REJECTION: &str = "unsupported expansion: owned class parameters require a synchronous callback method in demo::Receiver";

pub const CASES: &[Case] = &[
    Case {
        name: "expands_all_declaration_families_in_contract_order",
        source: ALL_DECLARATIONS,
        target: Native,
        expect: &[
            Order(&[
                "boltffi_register_callback_4demo8Listener",
                "fn boltffi_release_class_4demo6Engine",
                "fn boltffi_stream_4demo6Engine6values_subscribe",
                "fn boltffi_const_4demo5MAGIC",
                "fn boltffi_function_4demo6answer",
            ]),
            Contains("DeclaredRecord for Point"),
            Contains("Discriminated for Status"),
            Compiles,
        ],
    },
    Case {
        name: "asynchronous_owned_class_callback_requires_a_supported_lifetime_protocol_native",
        source: ASYNC_OWNED_CLASS_CALLBACK,
        target: Native,
        expect: &[Rejects(ASYNC_OWNED_REJECTION)],
    },
    Case {
        name: "asynchronous_owned_class_callback_requires_a_supported_lifetime_protocol_wasm",
        source: ASYNC_OWNED_CLASS_CALLBACK,
        target: Wasm32,
        expect: &[Rejects(ASYNC_OWNED_REJECTION)],
    },
    Case {
        name: "renders_associated_constant_access_through_its_owner",
        source: r##"
#[data]
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Color { pub r: u8, pub g: u8, pub b: u8, pub a: u8 }
#[data(impl)]
impl Color {
    pub const BLACK: Self = Self { r: 0, g: 0, b: 0, a: 255 };
}
"##,
        target: Native,
        expect: &[Compiles, Contains("Color :: BLACK")],
    },
    Case {
        name: "unmarked_associated_constants_do_not_reach_macro_expansion",
        source: r##"
#[export]
pub struct Engine;
#[export]
impl Engine {
    pub fn new() -> Self { Self }
}
impl Engine {
    pub const UNEXPORTED_ASSOCIATED: u8 = 99;
}
"##,
        target: Native,
        expect: &[Lacks("unexported_associated")],
    },
];

#[test]
fn renders_ownerless_stream_from_free_function() {
    let mut contract = testing::contract("", "demo").expect("source scans");
    contract.streams.push(StreamDef::new(
        StreamId::new("demo::events"),
        CanonicalName::single("events"),
        TypeExpr::Primitive(Primitive::U32),
    ));

    let tokens = testing::expand_contract(&contract, Native).expect("contract expands");
    let rendered = tokens.to_string();

    assert!(rendered.contains("fn boltffi_stream_4demo6events_subscribe () -> u64"));
    assert!(rendered.contains("let subscription = events ()"));
    testing::check_compiles(
        Native,
        "expander_ownerless_stream",
        quote! {
            use std::sync::Arc;
            use boltffi::{EventSubscription, StreamProducer};

            pub fn events() -> Arc<EventSubscription<u32>> {
                StreamProducer::<u32>::new(16).subscribe()
            }

            #tokens
        },
    );
}

#[test]
fn unmarked_associated_constants_are_not_scanned() {
    let contract = testing::contract(
        "#[export] pub struct Engine; impl Engine { pub const UNEXPORTED_ASSOCIATED: u8 = 99; }",
        "demo",
    )
    .expect("source scans");
    assert!(contract.constants.is_empty());
}

#[test]
fn a_class_extension_renders_members_through_the_declared_handle() {
    let contract = testing::contract(
        "#[export] pub struct Engine; #[export] impl Engine { pub fn start(&self) {} }",
        "demo",
    )
    .expect("source scans");
    let lowered =
        lower_with_declarations::<boltffi_binding::Native>(&contract).expect("contract lowers");
    let expansion = Expansion::new(&lowered);

    let rendered = Expander::invocation(&contract, testing::declared_ids(&contract))
        .extending_classes()
        .surface(&expansion)
        .expect("contract expands")
        .to_string();

    assert!(rendered.contains("fn boltffi_method_class_4demo6Engine5start"));
    assert!(rendered.contains(
        "< Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: borrow"
    ));
    assert!(!rendered.contains("boltffi_release_class_4demo6Engine"));
    assert!(!rendered.contains("BoltFFIThreadSafe"));
}

#[test]
fn scans_and_expands_a_hyphenated_package() {
    let contract = testing::contract(
        "#[data]\n#[repr(C)]\npub struct Point { pub x: u8 }\n",
        "my-root",
    )
    .expect("source scans");

    testing::expand_contract(&contract, Native).expect("a declaration of this crate expands");
}

#[test]
fn expands_native_and_wasm32_surfaces_together() {
    let source = ALL_DECLARATIONS;
    let surfaces = [
        (
            "__boltffi_native",
            quote! { #[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))] },
            Native,
        ),
        (
            "__boltffi_wasm32",
            quote! { #[cfg(target_arch = "wasm32")] },
            Wasm32,
        ),
    ]
    .into_iter()
    .map(|(name, cfg, target)| {
        let name = format_ident!("{name}");
        let tokens = testing::expand(source, target).expect("surface expands");
        quote! {
            #cfg
            mod #name {
                use super::*;

                #tokens
            }
        }
    })
    .collect::<proc_macro2::TokenStream>();
    let rendered = surfaces.to_string();
    let user = testing::user_items(source);
    testing::check_compiles(Native, "expander_all_surfaces", quote! { #user #surfaces });

    assert!(
        rendered.contains("# [cfg (any (not (target_arch = \"wasm32\") , target_os = \"wasi\"))]")
    );
    assert!(rendered.contains("# [cfg (target_arch = \"wasm32\")]"));
    assert!(rendered.contains("mod __boltffi_native"));
    assert!(rendered.contains("mod __boltffi_wasm32"));
}
