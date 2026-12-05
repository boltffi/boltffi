use boltffi_binding::Primitive;

use crate::{
    bridge::{c, jni::JniType},
    core::Result,
    target::kotlin::{
        primitive::KotlinPrimitive,
        render::KotlinType,
        syntax::{ArgumentList, Expression, Identifier, TypeName},
    },
};

pub struct ScalarOption {
    primitive: Primitive,
}

impl ScalarOption {
    pub fn new(primitive: Primitive) -> Self {
        Self { primitive }
    }

    pub fn ty(&self) -> Result<TypeName> {
        KotlinPrimitive::new(self.primitive)
            .api_type()
            .map(TypeName::nullable)
    }

    pub fn carrier(&self) -> Result<TypeName> {
        KotlinType::jni_array(self.element()?).map(TypeName::nullable)
    }

    pub fn argument(&self, value: Expression) -> Result<Expression> {
        let present = Identifier::parse("present")?;
        let carried = Expression::invoke(
            KotlinType::jni_array_of(self.element()?)?,
            [KotlinPrimitive::new(self.primitive)
                .native_argument(Expression::identifier(present.clone()))?]
            .into_iter()
            .collect::<ArgumentList>(),
        );
        Self::let_present(value, present, carried)
    }

    pub fn value(&self, array: Expression) -> Result<Expression> {
        let carried = Identifier::parse("carried")?;
        let element = Expression::identifier(carried.clone()).element(0);
        Self::let_present(
            array,
            carried,
            KotlinPrimitive::new(self.primitive).public_return(element)?,
        )
    }

    fn element(&self) -> Result<JniType> {
        JniType::from_c_type(&c::Type::primitive(self.primitive)?)
    }

    fn let_present(
        value: Expression,
        parameter: Identifier,
        body: Expression,
    ) -> Result<Expression> {
        Ok(Expression::safe_call(
            value,
            Identifier::parse("let")?,
            [Expression::lambda_expression(vec![parameter], body)]
                .into_iter()
                .collect::<ArgumentList>(),
        ))
    }
}
