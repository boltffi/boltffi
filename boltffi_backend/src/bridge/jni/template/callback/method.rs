//! Final source view for one callback vtable slot.
//!
//! A callback method contract describes a C function that Rust will call and the
//! static JVM method that should receive the call. The C template needs those
//! facts flattened into a function body: C parameters, byte-array locals,
//! direct-vector locals, callback and closure handle setup, completion objects,
//! JVM call arguments, return conversion, failure value, and cleanup state.
//!
//! This module performs that flattening. It does not decide the callback
//! protocol or return shape; those decisions are already present in
//! `CallbackMethod`.

use crate::bridge::{
    c::{ArgumentList, Expression, Identifier, Literal, TypeFragment},
    jni::{
        CallbackCParameter, CallbackMethod,
        name::LookupText,
        template::option::{OptionArgumentView, OptionReturnView},
    },
};

use super::{
    CallbackBytesArgumentView, CallbackClosureArgumentView, CallbackClosureReturnView,
    CallbackCompletionArgumentView, CallbackDirectVectorArgumentView, CallbackHandleArgumentView,
    CallbackRecordArgumentView,
};

pub struct CallbackMethodView {
    pub function: Identifier,
    pub vtable_slot: Identifier,
    pub method_name: LookupText,
    pub method_id: Identifier,
    pub signature: LookupText,
    pub c_return_type: TypeFragment,
    pub c_value_type: TypeFragment,
    pub fallible: Option<TypeFragment>,
    pub returns_void: bool,
    pub returns_byte_array: bool,
    pub returns_bytes: bool,
    pub returns_error: bool,
    pub returns_record: bool,
    pub option_return: Option<OptionReturnView>,
    pub returns_callback_handle: bool,
    pub returns_closure: bool,
    pub callback_handle_constructor: Option<Identifier>,
    pub closure_return: Option<CallbackClosureReturnView>,
    pub call_method_suffix: String,
    pub failure_value: Expression,
    pub c_parameters: Vec<CallbackCParameter>,
    pub transfers_classes: bool,
    pub byte_arrays: Vec<CallbackBytesArgumentView>,
    pub direct_vectors: Vec<CallbackDirectVectorArgumentView>,
    pub record_arrays: Vec<CallbackRecordArgumentView>,
    pub option_arrays: Vec<OptionArgumentView>,
    pub callback_handles: Vec<CallbackHandleArgumentView>,
    pub closure_handles: Vec<CallbackClosureArgumentView>,
    pub completions: Vec<CallbackCompletionArgumentView>,
    pub jni_arguments: ArgumentList,
}

impl CallbackMethodView {
    pub fn from_method(method: &CallbackMethod) -> Self {
        Self {
            function: method.function().clone(),
            vtable_slot: method.method().clone(),
            method_name: LookupText::new(method.method().as_str()),
            method_id: method.method_id().clone(),
            signature: LookupText::new(method.signature()),
            c_return_type: method.c_return_type().clone(),
            c_value_type: method.c_value_type().clone(),
            fallible: method.fallible().cloned(),
            returns_void: method.returns_void(),
            returns_byte_array: method.returns_byte_array(),
            returns_bytes: method.returns_bytes(),
            returns_error: method.returns_error(),
            returns_record: method.returns_record(),
            option_return: method.option_return().map(OptionReturnView::from_option),
            returns_callback_handle: method.returns_callback_handle(),
            returns_closure: method.returns_closure(),
            callback_handle_constructor: method.callback_handle_constructor().cloned(),
            closure_return: method
                .closure_return()
                .map(CallbackClosureReturnView::from_return),
            call_method_suffix: method.call_method_suffix().unwrap_or_default().to_owned(),
            failure_value: method
                .failure_value()
                .unwrap_or_else(|| Expression::literal(Literal::integer_zero())),
            c_parameters: method.c_parameters(),
            transfers_classes: method.transfers_classes(),
            byte_arrays: method
                .byte_arrays()
                .iter()
                .map(CallbackBytesArgumentView::from_argument)
                .collect(),
            direct_vectors: method
                .direct_vectors()
                .iter()
                .map(CallbackDirectVectorArgumentView::from_argument)
                .collect(),
            record_arrays: method
                .record_arrays()
                .iter()
                .map(CallbackRecordArgumentView::from_argument)
                .collect(),
            option_arrays: method
                .option_arrays()
                .iter()
                .map(|option| {
                    OptionArgumentView::new(option.array(), option.parameter(), option.value())
                })
                .collect(),
            callback_handles: method
                .callback_handles()
                .iter()
                .map(CallbackHandleArgumentView::from_argument)
                .collect(),
            closure_handles: method
                .closure_handles()
                .iter()
                .map(CallbackClosureArgumentView::from_argument)
                .collect(),
            completions: method
                .completions()
                .iter()
                .map(CallbackCompletionArgumentView::from_argument)
                .collect(),
            jni_arguments: method.jni_arguments(),
        }
    }
}
