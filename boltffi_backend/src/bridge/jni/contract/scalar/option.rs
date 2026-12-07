use crate::{
    bridge::{
        c::{self, ArgumentList, Expression, Identifier, TypeFragment},
        jni::JniType,
    },
    core::{Error, Result},
};

use crate::bridge::jni::JNI_BRIDGE;

/// An `FfiOption_T` carried through JNI as a nullable one-element primitive array.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub struct OptionArray {
    c_type: TypeFragment,
    value_type: TypeFragment,
    element: JniType,
    from_java: Identifier,
    to_java: Identifier,
}

/// A native method parameter carrying one optional scalar.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct OptionParameter {
    name: Identifier,
    value: OptionArray,
}

impl OptionArray {
    /// Creates the JNI carrier of a C option type, or `None` for any other type.
    pub fn from_c_type(ty: &c::Type) -> Result<Option<Self>> {
        match ty {
            c::Type::Option(_) => Self::of(ty).map(Some),
            _ => Ok(None),
        }
    }

    /// Creates the JNI carrier of a C option type.
    pub fn of(ty: &c::Type) -> Result<Self> {
        let c::Type::Option(value) = ty else {
            return Err(Error::BrokenBridgeContract {
                bridge: JNI_BRIDGE,
                invariant: "C option type has no JNI option carrier",
            });
        };
        let c_type = TypeFragment::anonymous(ty)?;
        Ok(Self {
            from_java: Identifier::parse(format!("boltffi_jni_{c_type}_from_java"))?,
            to_java: Identifier::parse(format!("boltffi_jni_{c_type}_to_java"))?,
            value_type: TypeFragment::anonymous(value)?,
            element: JniType::from_c_type(value)?,
            c_type,
        })
    }

    /// Returns the JNI primitive held at index zero.
    pub fn element(&self) -> JniType {
        self.element
    }

    /// Returns the C option type.
    pub fn c_type(&self) -> &TypeFragment {
        &self.c_type
    }

    /// Returns the C type of the present value.
    pub fn value_type(&self) -> &TypeFragment {
        &self.value_type
    }

    /// Returns the JNI array type.
    pub fn jni_type(&self) -> TypeFragment {
        self.element.as_array_type_fragment()
    }

    /// Returns the JVM descriptor of the array.
    pub fn signature(&self) -> &'static str {
        self.element.array_signature()
    }

    /// Returns the helper that reads a JVM array into the C option.
    pub fn from_java(&self) -> &Identifier {
        &self.from_java
    }

    /// Returns the helper that turns the C option into a JVM array.
    pub fn to_java(&self) -> &Identifier {
        &self.to_java
    }

    /// Returns the C option read from `array`.
    pub fn received(&self, array: Expression) -> Expression {
        Expression::call(
            self.from_java.clone(),
            ArgumentList::from_iter([Expression::new("env"), array]),
        )
    }

    /// Returns the JVM array holding `option`.
    pub fn sent(&self, option: Expression) -> Expression {
        Expression::call(
            self.to_java.clone(),
            ArgumentList::from_iter([Expression::new("env"), option]),
        )
    }
}

impl OptionParameter {
    /// Creates the parameter named `name` for a C option type.
    pub fn new(name: &str, ty: &c::Type) -> Result<Self> {
        Ok(Self {
            name: Identifier::escape(name)?,
            value: OptionArray::of(ty)?,
        })
    }

    /// Returns the generated JNI parameter name.
    pub fn name(&self) -> &Identifier {
        &self.name
    }

    /// Returns the option carrier.
    pub fn value(&self) -> &OptionArray {
        &self.value
    }

    /// Returns the C option passed to the C bridge.
    pub fn c_argument(&self) -> Expression {
        self.value
            .received(Expression::identifier(self.name.clone()))
    }
}
