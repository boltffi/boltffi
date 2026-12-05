//! C ABI bridge.
//!
//! This bridge turns native BoltFFI bindings into a single C header. The
//! contract is still typed Rust data, so host renderers can inspect the C ABI
//! without parsing header text.

mod callback;
mod contract;
mod enumeration;
mod function;
mod header;
mod identifier;
mod name;
mod names;
mod parameter;
mod record;
mod stream;
mod support;
pub(crate) mod syntax;
mod template;
mod ty;

pub use callback::{Callback, CallbackSlot};
pub use contract::CBridgeContract;
pub use enumeration::{Enum, EnumVariant};
pub use function::Function;
pub use header::{CBridge, HeaderInclude};
pub use identifier::Identifier;
pub use parameter::{
    CallbackCompletionParameter, ClosureCall, ClosureParameter, ContinuationParameter,
    DirectVectorSpanParameter, Parameter, ParameterGroup, ParameterIndex,
};
pub use record::{Field, Record};
pub use stream::{DirectStreamBatch, Stream, StreamBatch};
pub use support::SupportFunctions;
pub use syntax::{ArgumentList, Expression, Literal, Statement, Syntax, TypeFragment};
pub use ty::Type;

const C_BRIDGE_LAYER: &str = "c bridge";
const C_BRIDGE_CONTRACT: &str = "c";

#[cfg(test)]
mod tests {
    use boltffi_ast::PackageInfo;
    use boltffi_binding::{Native, lower};

    use crate::core::bridge::BridgeBackend;

    use super::{CBridge, Identifier, ParameterGroup, Type};

    fn bindings(source: &str) -> boltffi_binding::Bindings<Native> {
        let file = syn::parse_str(source).expect("valid source fixture");
        let source = boltffi_test_source::scan_file(file, PackageInfo::new("demo", None))
            .expect("fixture should scan");
        lower::<Native>(&boltffi_testing::compiled(source)).expect("fixture should lower")
    }

    fn header(source: &str) -> String {
        let bindings = bindings(source);
        let bridge = CBridge::default_header().expect("header bridge");
        let contract = bridge.build_contract(&bindings).expect("C bridge contract");
        let output = bridge
            .render_bridge(&bindings, &contract)
            .expect("C header render");
        let files = output.files();
        assert_eq!(files.len(), 1);
        files[0].contents().to_owned()
    }

    fn contract(source: &str) -> super::CBridgeContract {
        let bindings = bindings(source);
        let bridge = CBridge::default_header().expect("header bridge");
        bridge.build_contract(&bindings).expect("C bridge contract")
    }

    #[test]
    fn c_header_renders_bindings_declaration_surface() {
        let header = header(
            r#"
            use std::sync::Arc;
            use boltffi::EventSubscription;

            #[repr(C)]
            #[data]
            pub struct Point {
                pub x: f64,
                pub y: f64,
            }

            #[data]
            pub struct Person {
                pub name: String,
            }

            #[repr(u8)]
            #[data]
            pub enum Mode {
                Fast = 1,
                Slow = 2,
            }

            #[data]
            pub enum Shape {
                Dot(Point),
                Label(String),
            }

            custom_type!(
                pub Timestamp,
                remote = TimestampRust,
                repr = i64,
                into_ffi = timestamp_into_ffi,
                try_from_ffi = timestamp_from_ffi
            );

            #[export]
            pub trait Listener {
                fn notify(&self, code: u32);
                fn on_value(&self, value: u32) -> i64;
                async fn load(&self, key: u32) -> String;
                async fn locate(&self, point: Point) -> Point;
                async fn maybe_value(&self, key: u32) -> Option<i64>;
                async fn values(&self, count: u32) -> Vec<u32>;
                async fn try_load(&self, key: u32) -> Result<String, Mode>;
            }

            #[export(single_threaded)]
            pub struct Engine;

            #[export]
            impl Engine {
                pub fn new(seed: u64) -> Self { todo!() }
                pub fn version() -> u32 { 1 }
                pub fn score(&self, point: Point) -> u32 { 0 }
                pub fn advance(&mut self, delta: u32) {}

                #[ffi_stream(item = Point, mode = "batch")]
                pub fn points(&self) -> Arc<EventSubscription<Point>> { todo!() }

                #[ffi_stream(item = String)]
                pub fn names(&self) -> Arc<EventSubscription<String>> { todo!() }
            }

            #[data(impl)]
            impl Point {
                pub fn origin() -> Self { todo!() }
                pub fn distance(&self, other: Point) -> f64 { todo!() }
            }

            #[data(impl)]
            impl Person {
                pub fn rename(&self, name: String) -> String { name }
            }

            #[data(impl)]
            impl Mode {
                pub fn default() -> Self { todo!() }
                pub fn code(&self) -> u8 { 0 }
            }

            #[export]
            pub fn add(left: i32, right: i32) -> i32 { left + right }

            #[export]
            pub async fn fetch_count() -> u32 { 7 }

            #[export]
            pub async fn refresh() {}

            #[export]
            pub fn greet(name: String) -> String { name }

            #[export]
            pub fn keep_shape(shape: Shape) -> Shape { shape }

            #[export]
            pub fn remember(time: TimestampRust) -> TimestampRust { time }

            #[export]
            pub fn shift(offset: isize) -> isize { offset }

            #[export]
            pub fn install(listener: impl Listener, callback: impl Fn(u32) -> u32) {}

            #[export]
            pub fn install_void(callback: impl Fn(u32)) {}

            #[export]
            pub const ANSWER: u32 = 42;

            #[export]
            pub const MAGIC: &'static [u8] = b"ffi";
            "#,
        );
        let golden = include_str!("../../../fixtures/c_bridge_declaration_surface.h");
        assert_eq!(header.trim_end(), golden.trim_end());
    }

    #[test]
    fn c_header_renders_async_callback_completion_payloads() {
        let header = header(
            r#"
            use boltffi::*;

            #[repr(C)]
            #[data]
            pub struct Point {
                pub x: f64,
                pub y: f64,
            }

            #[repr(i32)]
            #[data]
            pub enum MathError {
                Bad = 1,
            }

            #[export]
            #[allow(async_fn_in_trait)]
            pub trait AsyncCallbacks: Send + Sync {
                async fn value(&self, key: i32) -> i32;
                async fn point(&self, point: Point) -> Point;
                async fn maybe(&self, key: i32) -> Option<i64>;
                async fn numbers(&self, count: i32) -> Vec<i32>;
                async fn fallible(&self, key: i32) -> Result<String, MathError>;
            }
            "#,
        );
        [
            "void (*value)(uint64_t, int32_t, void (*)(void *, FfiStatus, int32_t), void *);",
            "void (*point)(uint64_t, ___Point, void (*)(void *, FfiStatus, ___Point), void *);",
            "void (*maybe)(uint64_t, int32_t, void (*)(void *, FfiStatus, FfiOption_int64_t), void *);",
            "void (*numbers)(uint64_t, int32_t, void (*)(void *, FfiStatus, FfiBuf_u8), void *);",
            "typedef struct {\n    uint8_t outcome;\n    FfiBuf_u8 success;\n    FfiBuf_u8 error;\n} FfiFallible_FfiBuf_u8;",
            "void (*fallible)(uint64_t, int32_t, void (*)(void *, FfiStatus, FfiFallible_FfiBuf_u8), void *);",
        ]
        .into_iter()
        .for_each(|signature| assert!(header.contains(signature), "{signature}\n{header}"));
    }

    #[test]
    fn c_header_lends_a_writable_byte_slice_as_one_span() {
        let header = header(
            r#"
            #[export]
            pub fn fill(out: &mut [u8]) -> u32 { out.len() as u32 }
            "#,
        );

        assert!(
            header.contains("uint32_t boltffi_function_4demo4fill(FfiSpanMut out);"),
            "{header}"
        );
    }

    #[test]
    fn c_contract_passes_a_closure_parameter_as_one_carrier() {
        let contract = contract(
            r#"
            #[export]
            pub fn install(callback: impl Fn(u32) -> u32) {}
            "#,
        );
        let function = contract
            .functions()
            .iter()
            .find(|function| function.name() == "boltffi_function_4demo7install")
            .expect("exported function");
        let [ParameterGroup::Closure(closure)] = function.parameter_groups() else {
            panic!("expected one closure parameter group");
        };

        assert_eq!(closure.name(), "callback");
        assert_eq!(closure.call().signature().as_str(), "U32ToU32");
        assert_eq!(function.parameter(closure.index()).name(), "callback");
        assert_eq!(
            function.parameter(closure.index()).ty(),
            closure.call().carrier()
        );
    }

    #[test]
    fn c_header_declares_one_closure_carrier_per_signature() {
        let header = header(
            r#"
            #[export]
            pub fn install(callback: impl Fn(u32) -> u32) {}

            #[export]
            pub fn replace(callback: impl Fn(u32) -> u32) {}
            "#,
        );

        assert_eq!(
            header.matches("} FfiClosure_U32ToU32;").count(),
            1,
            "{header}"
        );
        assert!(
            header.contains(
                "FfiStatus boltffi_function_4demo7install(FfiClosure_U32ToU32 callback);"
            ),
            "{header}"
        );
        assert!(
            header.contains(
                "FfiStatus boltffi_function_4demo7replace(FfiClosure_U32ToU32 callback);"
            ),
            "{header}"
        );
    }

    #[test]
    fn c_contract_lends_a_closure_call_string_argument_as_one_span() {
        let contract = contract(
            r#"
            #[export]
            pub fn install(callback: impl Fn(String) -> String) {}
            "#,
        );
        let function = contract
            .functions()
            .iter()
            .find(|function| function.name() == "boltffi_function_4demo7install")
            .expect("exported function");
        let [ParameterGroup::Closure(closure)] = function.parameter_groups() else {
            panic!("expected one closure parameter group");
        };
        let [ParameterGroup::Value(argument)] = closure.call().parameter_groups() else {
            panic!("expected closure span argument");
        };

        assert_eq!(closure.call().parameter(*argument).name(), "arg0");
        assert_eq!(closure.call().parameter(*argument).ty(), &Type::Span);
    }

    #[test]
    fn c_contract_lends_a_closure_call_vector_argument_as_one_span() {
        let contract = contract(
            r#"
            #[export]
            pub fn install(callback: impl Fn(Vec<u32>) -> u32) {}
            "#,
        );
        let function = contract
            .functions()
            .iter()
            .find(|function| function.name() == "boltffi_function_4demo7install")
            .expect("exported function");
        let [ParameterGroup::Closure(closure)] = function.parameter_groups() else {
            panic!("expected one closure parameter group");
        };
        let [ParameterGroup::DirectVectorSpan(argument)] = closure.call().parameter_groups() else {
            panic!("expected closure direct-vector span argument");
        };

        assert_eq!(argument.name(), "arg0");
        assert_eq!(closure.call().parameter(argument.span()).ty(), &Type::Span);
        assert_eq!(argument.element(), &Type::Uint32);
    }

    #[test]
    fn c_contract_passes_a_callback_method_closure_as_one_carrier() {
        let contract = contract(
            r#"
            #[export]
            pub trait Listener {
                fn on_event(&self, callback: impl Fn(u32) -> u32);
            }
            "#,
        );
        let callback = contract
            .callbacks()
            .iter()
            .find(|callback| {
                callback.create_handle().name() == "boltffi_create_callback_4demo8Listener"
            })
            .expect("callback declaration");
        let slot = callback
            .methods()
            .iter()
            .find(|slot| slot.name().as_str() == "on_event")
            .expect("callback method slot");
        let [
            ParameterGroup::Value(handle),
            ParameterGroup::Closure(closure),
        ] = slot.parameter_groups()
        else {
            panic!("expected handle plus closure parameter group");
        };

        assert_eq!(slot.parameter(*handle).name(), "handle");
        assert_eq!(closure.name(), "callback");
        assert_eq!(closure.call().signature().as_str(), "U32ToU32");
        assert_eq!(slot.parameter(closure.index()).name(), "callback");
        assert_eq!(
            slot.parameter(closure.index()).ty(),
            closure.call().carrier()
        );
    }

    #[test]
    fn c_contract_preserves_callback_handle_identity() {
        let contract = contract(
            r#"
            #[export]
            pub trait Listener {
                fn on_value(&self, value: u32) -> u32;
            }

            #[export]
            pub fn install(listener: impl Listener) {}
            "#,
        );
        let callback = contract
            .callbacks()
            .iter()
            .find(|callback| {
                callback.create_handle().name() == "boltffi_create_callback_4demo8Listener"
            })
            .expect("callback declaration");
        let function = contract
            .functions()
            .iter()
            .find(|function| function.name() == "boltffi_function_4demo7install")
            .expect("exported function");
        let [ParameterGroup::Value(listener)] = function.parameter_groups() else {
            panic!("expected one callback-handle parameter");
        };

        assert_eq!(
            function.parameter(*listener).ty(),
            &Type::CallbackHandle(callback.id())
        );
        assert_eq!(
            callback.create_handle().returns(),
            &Type::CallbackHandle(callback.id())
        );
    }

    #[test]
    fn c_contract_passes_encoded_parameters_as_one_span() {
        let contract = contract(
            r#"
            #[export]
            pub fn greet(name: String) -> String {
                name
            }
            "#,
        );
        let function = contract
            .functions()
            .iter()
            .find(|function| function.name() == "boltffi_function_4demo5greet")
            .expect("exported function");
        let [ParameterGroup::Value(name)] = function.parameter_groups() else {
            panic!("expected one span parameter");
        };

        assert_eq!(function.parameter(*name).name(), "name");
        assert_eq!(function.parameter(*name).ty(), &Type::Span);
    }

    #[test]
    fn c_contract_direct_record_params_are_receive_aware() {
        let contract = contract(
            r#"
            #[repr(C)]
            #[data]
            pub struct Point {
                pub x: f64,
                pub y: f64,
            }

            #[export]
            pub fn distance(point: &Point) -> f64 {
                0.0
            }

            #[export]
            pub fn scale(point: &mut Point, factor: f64) {
                point.x *= factor;
            }

            #[export]
            pub fn echo(point: Point) -> Point {
                point
            }
            "#,
        );
        let distance = contract
            .functions()
            .iter()
            .find(|function| function.name() == "boltffi_function_4demo8distance")
            .expect("shared direct record parameter function");
        let scale = contract
            .functions()
            .iter()
            .find(|function| function.name() == "boltffi_function_4demo5scale")
            .expect("mutable direct record parameter function");
        let echo = contract
            .functions()
            .iter()
            .find(|function| function.name() == "boltffi_function_4demo4echo")
            .expect("by-value direct record parameter function");

        let [ParameterGroup::Value(distance_point)] = distance.parameter_groups() else {
            panic!("expected one direct-record parameter");
        };
        let [
            ParameterGroup::Value(scale_point),
            ParameterGroup::Value(scale_factor),
        ] = scale.parameter_groups()
        else {
            panic!("expected direct-record pointer and scalar parameter");
        };
        let [ParameterGroup::Value(echo_point)] = echo.parameter_groups() else {
            panic!("expected one direct-record parameter");
        };

        assert_eq!(
            distance.parameter(*distance_point).ty(),
            &Type::ConstPointer(Box::new(Type::DirectRecord(
                Identifier::parse("___Point").expect("identifier")
            )))
        );
        assert_eq!(
            scale.parameter(*scale_point).ty(),
            &Type::MutPointer(Box::new(Type::DirectRecord(
                Identifier::parse("___Point").expect("identifier")
            )))
        );
        assert_eq!(scale.parameter(*scale_factor).name(), "factor");
        assert_eq!(
            echo.parameter(*echo_point).ty(),
            &Type::DirectRecord(Identifier::parse("___Point").expect("identifier"))
        );
    }

    #[test]
    fn c_contract_passes_encoded_receivers_as_one_span() {
        let contract = contract(
            r#"
            #[data]
            pub struct Person {
                pub name: String,
            }

            #[data(impl)]
            impl Person {
                pub fn rename(&self, name: String) -> String {
                    name
                }
            }
            "#,
        );
        let function = contract
            .functions()
            .iter()
            .find(|function| function.name() == "boltffi_method_data_4demo6Person6rename")
            .expect("encoded record method");
        let [ParameterGroup::Value(receiver), ParameterGroup::Value(name)] =
            function.parameter_groups()
        else {
            panic!("expected receiver and name span parameters");
        };

        assert_eq!(function.parameter(*receiver).name(), "receiver");
        assert_eq!(function.parameter(*receiver).ty(), &Type::Span);
        assert_eq!(function.parameter(*name).name(), "name");
        assert_eq!(function.parameter(*name).ty(), &Type::Span);
    }

    #[test]
    fn c_contract_passes_a_mutable_direct_record_receiver_as_one_pointer() {
        let contract = contract(
            r#"
            #[repr(C)]
            #[data]
            pub struct Point {
                pub x: f64,
                pub y: f64,
            }

            #[data(impl)]
            impl Point {
                pub fn move_by(&mut self, dx: f64) {
                    self.x += dx;
                }
            }
            "#,
        );
        let function = contract
            .functions()
            .iter()
            .find(|function| function.name() == "boltffi_method_data_4demo5Point7move_by")
            .expect("mutable direct record method");
        let [
            ParameterGroup::Value(receiver),
            ParameterGroup::Value(delta),
        ] = function.parameter_groups()
        else {
            panic!("expected one receiver pointer and one value parameter");
        };

        assert_eq!(function.parameter(*receiver).name(), "receiver");
        assert!(matches!(
            function.parameter(*receiver).ty(),
            Type::MutPointer(record) if matches!(record.as_ref(), Type::DirectRecord(_))
        ));
        assert_eq!(function.parameter(*delta).name(), "dx");
    }

    #[test]
    fn c_contract_groups_async_poll_continuations() {
        let contract = contract(
            r#"
            #[export]
            pub async fn fetch_count() -> u32 {
                7
            }
            "#,
        );
        let function = contract
            .functions()
            .iter()
            .find(|function| function.name() == "boltffi_async_function_4demo11fetch_count_poll")
            .expect("async poll function");
        let [
            ParameterGroup::Value(_),
            ParameterGroup::Continuation(continuation),
        ] = function.parameter_groups()
        else {
            panic!("expected handle plus continuation parameter groups");
        };

        assert_eq!(continuation.name(), "callback");
        assert_eq!(
            function.parameter(continuation.data()).name(),
            "callback_data"
        );
        assert_eq!(
            function.parameter(continuation.callback()).name(),
            "callback"
        );
    }

    #[test]
    fn c_contract_groups_async_callback_completions() {
        let contract = contract(
            r#"
            #[export]
            pub trait Listener {
                async fn load(&self, key: u32) -> String;
            }
            "#,
        );
        let callback = contract
            .callbacks()
            .iter()
            .find(|callback| callback.vtable().name() == "___ListenerVTable")
            .expect("callback vtable");
        let method = callback
            .methods()
            .iter()
            .find(|method| method.name().as_str() == "load")
            .expect("async callback method");

        assert!(matches!(method.returns(), Type::Void));
        let [
            ParameterGroup::Value(_),
            ParameterGroup::Value(_),
            ParameterGroup::CallbackCompletion(completion),
        ] = method.parameter_groups()
        else {
            panic!("expected handle, key, and callback completion groups");
        };

        assert_eq!(completion.name(), "complete");
        assert_eq!(method.parameter(completion.callback()).name(), "complete");
        assert_eq!(
            method.parameter(completion.context()).name(),
            "complete_context"
        );
    }
}
