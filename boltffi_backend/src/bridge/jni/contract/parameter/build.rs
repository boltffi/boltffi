use crate::{
    bridge::{
        c,
        jni::{
            BytesParameter, CallbackParameter, ClosureParameter, ClosureRegistration,
            ContinuationParameter, DirectVectorParameter, NativeParameter, NativeParameterKind,
            OptionParameter, RecordParameter, ScalarParameter,
        },
    },
    core::{Error, Result},
};

use crate::bridge::jni::JNI_BRIDGE;

impl NativeParameter {
    /// Creates JNI parameters from C ABI parameters.
    pub fn from_c_function(
        function: &c::Function,
        callbacks: &[c::Callback],
        closures: &[ClosureRegistration],
    ) -> Result<Vec<Self>> {
        function
            .params()
            .iter()
            .filter_map(|parameter| {
                Self::from_c_parameter(parameter, callbacks, closures).transpose()
            })
            .collect()
    }

    fn from_c_parameter(
        parameter: &c::Parameter,
        callbacks: &[c::Callback],
        closures: &[ClosureRegistration],
    ) -> Result<Option<Self>> {
        let name = parameter.name();
        let kind = match parameter.kind() {
            c::ParameterKind::Scalar(ty) | c::ParameterKind::Class { ty, .. } => {
                NativeParameterKind::Scalar(ScalarParameter::new(name, ty)?)
            }
            c::ParameterKind::Record(ty) => {
                NativeParameterKind::Record(RecordParameter::new(name, ty)?)
            }
            c::ParameterKind::Encoded(ty) => {
                NativeParameterKind::Bytes(BytesParameter::from_c_encoded(name, ty)?)
            }
            c::ParameterKind::Option(ty) => {
                NativeParameterKind::Option(OptionParameter::new(name, ty)?)
            }
            c::ParameterKind::Callback(ty) => {
                NativeParameterKind::Callback(CallbackParameter::new(name, ty, callbacks)?)
            }
            c::ParameterKind::DirectVector { span, element } => {
                NativeParameterKind::DirectVector(DirectVectorParameter::new(name, span, element)?)
            }
            c::ParameterKind::Closure { presence, call } => NativeParameterKind::Closure(
                ClosureParameter::new(name, *presence, call, closures)?,
            ),
            c::ParameterKind::Continuation { .. } => NativeParameterKind::Continuation(
                ContinuationParameter::from_c_parameter(parameter)?,
            ),
            c::ParameterKind::StatusOut => return Ok(None),
            c::ParameterKind::CallbackCompletion { .. } => {
                return Err(Error::BrokenBridgeContract {
                    bridge: JNI_BRIDGE,
                    invariant: "callback completion parameter cannot appear on a JNI native method",
                });
            }
        };
        Ok(Some(Self::new(kind)))
    }
}

#[cfg(test)]
mod tests {
    use crate::bridge::c::{Function, Identifier, Parameter, ParameterKind, Type};

    use super::*;

    fn point_type() -> Type {
        Type::DirectRecord(Identifier::parse("___Point").expect("record identifier"))
    }

    fn native_parameters_for(point: Type) -> Vec<NativeParameter> {
        let function = Function::new(
            "boltffi_function_4demo8distance",
            vec![Parameter::new("point", ParameterKind::Record(point)).expect("parameter")],
            Type::Float64,
        )
        .expect("function");
        NativeParameter::from_c_function(&function, &[], &[]).expect("jni parameters")
    }

    #[test]
    fn borrowed_direct_record_parameter_remains_record_shaped_for_jni() {
        let params = native_parameters_for(Type::ConstPointer(Box::new(point_type())));

        assert_eq!(params.len(), 1);
        assert!(
            params[0].record().is_some(),
            "borrowed direct records must stay record-shaped instead of falling through to jlong"
        );
    }

    #[test]
    fn borrowed_direct_record_jni_call_argument_addresses_local_copy() {
        let params = native_parameters_for(Type::ConstPointer(Box::new(point_type())));
        let arguments = params[0]
            .c_arguments()
            .expect("record parameter call arguments");

        assert_eq!(arguments.len(), 1);
        assert_eq!(arguments[0].to_string(), "&__boltffi_point_value");
    }

    #[test]
    fn by_value_direct_record_jni_call_argument_stays_local_value() {
        let params = native_parameters_for(point_type());
        let arguments = params[0]
            .c_arguments()
            .expect("record parameter call arguments");

        assert_eq!(arguments.len(), 1);
        assert_eq!(arguments[0].to_string(), "__boltffi_point_value");
    }
}
