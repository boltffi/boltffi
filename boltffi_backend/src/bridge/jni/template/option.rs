use crate::bridge::{
    c::{Identifier, TypeFragment},
    jni::OptionArray,
};

/// The conversion helpers declared for one option type.
pub struct OptionHelpersView {
    pub c_type: TypeFragment,
    pub value_type: TypeFragment,
    pub array: TypeFragment,
    pub element: TypeFragment,
    pub from_java: Identifier,
    pub to_java: Identifier,
    pub get_region: &'static str,
    pub set_region: &'static str,
    pub new_array: &'static str,
}

/// An optional scalar converted into a local JVM array before a static JVM call.
pub struct OptionArgumentView {
    pub array: Identifier,
    pub array_type: TypeFragment,
    pub parameter: Identifier,
    pub to_java: Identifier,
}

/// An optional scalar returned by a static JVM method.
pub struct OptionReturnView {
    pub from_java: Identifier,
    pub array_type: TypeFragment,
}

impl OptionHelpersView {
    pub fn from_option(option: &OptionArray) -> Self {
        let element = option.element();
        Self {
            c_type: option.c_type().clone(),
            value_type: option.value_type().clone(),
            array: option.jni_type(),
            element: element.as_type_fragment(),
            from_java: option.from_java().clone(),
            to_java: option.to_java().clone(),
            get_region: element.array_region_getter(),
            set_region: element.set_array_region(),
            new_array: element.new_array(),
        }
    }
}

impl OptionArgumentView {
    pub fn new(array: &Identifier, parameter: &Identifier, option: &OptionArray) -> Self {
        Self {
            array: array.clone(),
            array_type: option.jni_type(),
            parameter: parameter.clone(),
            to_java: option.to_java().clone(),
        }
    }
}

impl OptionReturnView {
    pub fn from_option(option: &OptionArray) -> Self {
        Self {
            from_java: option.from_java().clone(),
            array_type: option.jni_type(),
        }
    }
}
