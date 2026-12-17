use crate::bridge::jni::contract::{UpcallArgument, UpcallKind};
use std::collections::BTreeSet;

use crate::bridge::jni::{
    CallbackCompletionInvoker, CallbackHandleMethod, CallbackMethod, CallbackRegistration,
    ClosureRegistration, JniBridgeContract, JvmMethodReturn, NativeMethod, NativeParameter,
    NativeReturn,
};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Helper {
    Limits,
    Status,
    ErrorBuffer,
    CaughtErrors,
    ByteArrays,
    RecordArrays,
    DirectBuffers,
    Exceptions,
    Lifecycle,
    Continuations,
    CallbackHandles,
    ClosureHandles,
}

impl JniBridgeContract {
    /// Every optional support section the generated source needs, so that each is emitted
    /// only when some method, callback, closure or stream references it.
    pub fn helpers(&self) -> BTreeSet<Helper> {
        self.methods()
            .iter()
            .chain(self.streams().iter().flat_map(|stream| stream.methods()))
            .flat_map(method_helpers)
            .chain(self.callbacks().iter().flat_map(callback_helpers))
            .chain(self.closures().iter().flat_map(closure_helpers))
            .chain(
                self.callback_completions()
                    .iter()
                    .flat_map(completion_helpers),
            )
            .chain(
                self.streams()
                    .iter()
                    .filter(|stream| !stream.direct_batches().is_empty())
                    .flat_map(|_| [Helper::ByteArrays, Helper::Limits, Helper::Exceptions]),
            )
            .collect()
    }
}

fn implied(facts: impl IntoIterator<Item = (bool, &'static [Helper])>) -> Vec<Helper> {
    facts
        .into_iter()
        .filter(|(present, _)| *present)
        .flat_map(|(_, helpers)| helpers.iter().copied())
        .collect()
}

fn any_parameter(
    parameters: &[NativeParameter],
    predicate: impl Fn(&NativeParameter) -> bool,
) -> bool {
    parameters.iter().any(predicate)
}

fn any_kind(arguments: &[UpcallArgument], kind: fn(&UpcallKind) -> bool) -> bool {
    arguments.iter().any(|argument| kind(argument.kind()))
}

fn method_helpers(method: &NativeMethod) -> Vec<Helper> {
    use Helper::*;
    let parameters = method.parameters();
    let returns = method.returns();
    let value = returns.success();
    let status = returns.checks_status() || method.checks_completion_status();
    let bytes = matches!(
        value,
        NativeReturn::Bytes | NativeReturn::StatusWriteback(_)
    );
    let callback = matches!(value, NativeReturn::Callback(_));
    implied([
        (status, &[Status, Exceptions][..]),
        (
            matches!(returns, NativeReturn::Fallible(_)),
            &[ErrorBuffer, Limits, Exceptions],
        ),
        (
            any_parameter(parameters, NativeParameter::is_continuation),
            &[Continuations, Lifecycle],
        ),
        (bytes, &[ByteArrays, Limits, Exceptions]),
        (
            matches!(value, NativeReturn::Record(_)),
            &[RecordArrays, Limits, Exceptions],
        ),
        (callback, &[CallbackHandles, Exceptions]),
        (
            any_parameter(parameters, |parameter| parameter.direct_vector().is_some()),
            &[Exceptions],
        ),
        (
            NativeParameter::borrows_direct(parameters),
            &[DirectBuffers, Exceptions],
        ),
        (
            any_parameter(parameters, NativeParameter::is_callback),
            &[CallbackHandles, Exceptions],
        ),
    ])
}

fn callback_method_helpers(method: &CallbackMethod) -> Vec<Helper> {
    use Helper::*;
    implied([
        (
            any_kind(method.arguments(), |kind| {
                matches!(kind, UpcallKind::Bytes { .. })
            }),
            &[ByteArrays, Limits, Exceptions][..],
        ),
        (
            matches!(
                method.returns(),
                JvmMethodReturn::Bytes { .. } | JvmMethodReturn::Record { .. }
            ),
            &[ByteArrays, Limits, Exceptions],
        ),
        (
            any_kind(method.arguments(), |kind| {
                matches!(kind, UpcallKind::Vector { .. })
            }),
            &[Limits, Exceptions],
        ),
        (
            any_kind(method.arguments(), |kind| {
                matches!(kind, UpcallKind::Record { .. })
            }),
            &[RecordArrays, Limits, Exceptions],
        ),
        (
            matches!(method.returns(), JvmMethodReturn::Record { .. }),
            &[RecordArrays, Limits],
        ),
        (
            any_kind(method.arguments(), |kind| {
                matches!(kind, UpcallKind::Callback { .. })
            }) || matches!(method.returns(), JvmMethodReturn::CallbackHandle { .. }),
            &[CallbackHandles, Exceptions],
        ),
        (method.fallible().is_some(), &[CaughtErrors]),
    ])
}

fn handle_method_helpers(method: &CallbackHandleMethod) -> Vec<Helper> {
    use Helper::*;
    let returns = method.returns();
    let value = returns.success();
    let payload = method
        .completion()
        .and_then(|completion| completion.payload());
    let record = matches!(value, NativeReturn::Record(_))
        || payload.is_some_and(|payload| payload.is_record());
    let bytes = matches!(value, NativeReturn::Bytes)
        || record
        || payload.is_some_and(|payload| payload.is_bytes());
    let parameters = method.parameters();
    implied([
        (bytes, &[ByteArrays, Limits, Exceptions][..]),
        (
            any_parameter(parameters, |parameter| {
                parameter
                    .direct_vector()
                    .is_some_and(|vector| vector.stack_copy().is_some())
            }),
            &[Limits, Exceptions],
        ),
        (record, &[RecordArrays, Limits, Exceptions]),
        (
            NativeParameter::borrows_direct(parameters),
            &[DirectBuffers, Exceptions],
        ),
        (
            matches!(value, NativeReturn::Callback(_))
                || payload.is_some_and(|payload| payload.callback_handle_constructor().is_some()),
            &[CallbackHandles, Exceptions],
        ),
        (
            matches!(returns, NativeReturn::Closure(_)) || returns.checks_status(),
            &[Status],
        ),
        (
            matches!(returns, NativeReturn::Fallible(_)),
            &[ErrorBuffer, Limits, Exceptions],
        ),
    ])
}

fn callback_helpers(callback: &CallbackRegistration) -> Vec<Helper> {
    use Helper::*;
    implied([
        (true, &[Lifecycle][..]),
        (
            !callback.handle_methods().is_empty(),
            &[Exceptions, CallbackHandles],
        ),
    ])
    .into_iter()
    .chain(callback.methods().iter().flat_map(callback_method_helpers))
    .chain(
        callback
            .handle_methods()
            .iter()
            .flat_map(handle_method_helpers),
    )
    .collect()
}

fn closure_helpers(closure: &ClosureRegistration) -> Vec<Helper> {
    use Helper::*;
    let arguments = closure.arguments();
    implied([
        (true, &[Lifecycle][..]),
        (
            any_kind(arguments, |kind| matches!(kind, UpcallKind::Bytes { .. })),
            &[ByteArrays, Limits, Exceptions],
        ),
        (
            any_kind(arguments, |kind| matches!(kind, UpcallKind::Vector { .. })),
            &[Limits, Exceptions],
        ),
        (
            any_kind(arguments, |kind| matches!(kind, UpcallKind::Record { .. })),
            &[RecordArrays, Limits],
        ),
        (
            closure.fallible().is_some(),
            &[ErrorBuffer, Limits, Exceptions, CaughtErrors],
        ),
        (
            matches!(
                closure.returns(),
                JvmMethodReturn::Bytes { .. } | JvmMethodReturn::Record { .. }
            ),
            &[ByteArrays, Limits, Exceptions],
        ),
        (
            matches!(closure.returns(), JvmMethodReturn::Record { .. }),
            &[RecordArrays, Limits],
        ),
        (
            matches!(closure.returns(), JvmMethodReturn::CallbackHandle { .. }),
            &[CallbackHandles, Exceptions],
        ),
        (
            closure.callback_handle().is_some(),
            &[ClosureHandles, Exceptions],
        ),
    ])
}

fn completion_helpers(completion: &CallbackCompletionInvoker) -> Vec<Helper> {
    use Helper::*;
    let payload = completion.payload();
    let record = payload.is_some_and(|payload| payload.is_record());
    implied([
        (
            record
                || completion.fallible().is_some()
                || payload.is_some_and(|payload| payload.is_bytes()),
            &[ByteArrays, Limits, Exceptions][..],
        ),
        (record, &[RecordArrays, Limits]),
        (completion.fallible().is_some(), &[CaughtErrors]),
    ])
}
