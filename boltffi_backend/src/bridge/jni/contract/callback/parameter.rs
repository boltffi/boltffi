use crate::{
    bridge::c::{self, ArgumentList, Expression, Identifier, TypeFragment},
    core::{Error, Result},
};

use crate::bridge::jni::JNI_BRIDGE;

/// JNI callback handle parameter mapped through a C callback constructor.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CallbackParameter {
    name: Identifier,
    create_handle: Identifier,
    resolve_handle: Identifier,
}

impl CallbackParameter {
    /// Returns the generated JNI callback-handle parameter name.
    pub fn name(&self) -> &Identifier {
        &self.name
    }

    /// Returns the JNI parameter type.
    pub fn ty(&self) -> TypeFragment {
        TypeFragment::new("jlong")
    }

    /// Returns the expression passed to the C bridge function.
    pub fn c_argument(&self) -> Expression {
        Expression::call(
            self.resolve_handle.clone(),
            ArgumentList::from_iter([
                Expression::cast(
                    TypeFragment::new("uint64_t"),
                    Expression::identifier(self.name.clone()),
                ),
                Expression::identifier(self.create_handle.clone()),
            ]),
        )
    }

    /// Creates the callback parameter `name` for its C callback-handle type.
    pub fn new(name: &str, ty: &c::Type, callbacks: &[c::Callback]) -> Result<Self> {
        let c::Type::CallbackHandle(callback) = ty else {
            return Err(Error::BrokenBridgeContract {
                bridge: JNI_BRIDGE,
                invariant: "callback parameter has no callback handle type",
            });
        };
        let declaration = callbacks
            .iter()
            .find(|declaration| declaration.id() == *callback)
            .ok_or(Error::BrokenBridgeContract {
                bridge: JNI_BRIDGE,
                invariant: "callback handle parameter has no C callback declaration",
            })?;
        Ok(Self {
            name: Identifier::escape(name)?,
            create_handle: Identifier::parse(declaration.create_handle().name())?,
            resolve_handle: Identifier::parse("boltffi_jni_callback_parameter")?,
        })
    }
}
