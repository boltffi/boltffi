use crate::target::java::{
    JavaVersion,
    primitive::Primitive,
    render::type_name::JavaType,
    syntax::{ArgumentList, Expression, Identifier, TypeName},
};

pub struct ScalarOption {
    primitive: Primitive,
    version: JavaVersion,
}

impl ScalarOption {
    pub fn new(primitive: Primitive, version: JavaVersion) -> Self {
        Self { primitive, version }
    }

    pub fn ty(&self) -> TypeName {
        JavaType::optional_primitive(self.primitive, self.version)
    }

    pub fn carrier(&self) -> TypeName {
        TypeName::array(TypeName::primitive(self.primitive))
    }

    pub fn argument(&self, value: Identifier) -> Expression {
        let value = Expression::identifier(value);
        value
            .clone()
            .call(Identifier::known("isPresent"), ArgumentList::default())
            .conditional(
                Expression::array_of(
                    TypeName::primitive(self.primitive),
                    [value.call(Identifier::known("get"), ArgumentList::default())]
                        .into_iter()
                        .collect(),
                ),
                Expression::null(),
            )
    }

    pub fn value(&self, array: Identifier) -> Expression {
        let optional = JavaType::optional_type(self.version);
        let array = Expression::identifier(array);
        array.clone().equal(Expression::null()).conditional(
            Expression::static_call(
                optional.clone(),
                Identifier::known("empty"),
                ArgumentList::default(),
            ),
            Expression::static_call(
                optional,
                Identifier::known("of"),
                [array.element(0)].into_iter().collect(),
            ),
        )
    }
}
