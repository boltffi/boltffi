use askama::Template as AskamaTemplate;

use crate::core::{Error, Result};

use super::identifier::Identifier;
use super::syntax::{Statement, TypeFragment};
use super::{C_BRIDGE_CONTRACT, CBridgeContract, Callback, Enum, Field, Function, Record, Type};

#[derive(AskamaTemplate)]
#[template(path = "bridge/c/header.h", escape = "none")]
struct HeaderTemplate {
    support_functions: Vec<FunctionView>,
    options: Vec<OptionView>,
    direct_records: Vec<RecordView>,
    enums: Vec<EnumView>,
    carriers: Vec<CarrierView>,
    callback_vtables: Vec<RecordView>,
    callback_functions: Vec<FunctionView>,
    functions: Vec<FunctionView>,
}

struct RecordView {
    name: Identifier,
    fields: Vec<FieldView>,
}

struct FieldView {
    declaration: Statement,
}

struct EnumView {
    name: Identifier,
    repr: TypeFragment,
    variants: Vec<EnumVariantView>,
}

struct EnumVariantView {
    name: Identifier,
    ty: Identifier,
    value: i128,
}

struct FunctionView {
    declaration: Statement,
}

struct OptionView {
    name: TypeFragment,
    value: TypeFragment,
}

struct CarrierView {
    name: TypeFragment,
    fields: Vec<Statement>,
}

pub struct Header;

impl Header {
    pub fn render(abi: &CBridgeContract) -> Result<String> {
        Ok(HeaderTemplate {
            support_functions: abi
                .support()
                .functions()
                .iter()
                .map(FunctionView::from_function)
                .collect::<Result<_>>()?,
            options: abi
                .options()
                .map(OptionView::from_option)
                .collect::<Result<_>>()?,
            direct_records: abi
                .direct_records()
                .iter()
                .map(RecordView::from_record)
                .collect::<Result<_>>()?,
            enums: abi
                .enums()
                .iter()
                .map(EnumView::from_enum)
                .collect::<Result<_>>()?,
            carriers: abi
                .composite_carriers()
                .into_iter()
                .map(CarrierView::from_carrier)
                .collect::<Result<_>>()?,
            callback_vtables: abi
                .callbacks()
                .iter()
                .map(Callback::vtable)
                .map(RecordView::from_record)
                .collect::<Result<_>>()?,
            callback_functions: abi
                .callbacks()
                .iter()
                .flat_map(|callback| [callback.register(), callback.create_handle()])
                .map(FunctionView::from_function)
                .collect::<Result<_>>()?,
            functions: abi
                .functions()
                .iter()
                .map(FunctionView::from_function)
                .collect::<Result<_>>()?,
        }
        .render()?)
    }
}

impl RecordView {
    fn from_record(record: &Record) -> Result<Self> {
        Ok(Self {
            name: Identifier::parse(record.name())?,
            fields: record
                .fields()
                .iter()
                .map(FieldView::from_field)
                .collect::<Result<_>>()?,
        })
    }
}

impl FieldView {
    fn from_field(field: &Field) -> Result<Self> {
        Ok(Self {
            declaration: TypeFragment::declaration(field.ty(), field.name())?,
        })
    }
}

impl EnumView {
    fn from_enum(enumeration: &Enum) -> Result<Self> {
        Ok(Self {
            name: Identifier::parse(enumeration.name())?,
            repr: TypeFragment::anonymous(enumeration.repr())?,
            variants: enumeration
                .variants()
                .iter()
                .map(|variant| {
                    Ok(EnumVariantView {
                        name: Identifier::parse(variant.name())?,
                        ty: Identifier::parse(enumeration.name())?,
                        value: variant.value(),
                    })
                })
                .collect::<Result<_>>()?,
        })
    }
}

impl OptionView {
    fn from_option(option: &Type) -> Result<Self> {
        let Type::Option(value) = option else {
            return Err(Error::BrokenBridgeContract {
                bridge: C_BRIDGE_CONTRACT,
                invariant: "option set holds a type that is not an option",
            });
        };
        Ok(Self {
            name: TypeFragment::anonymous(option)?,
            value: TypeFragment::anonymous(value)?,
        })
    }
}

impl CarrierView {
    fn from_carrier(carrier: &Type) -> Result<Self> {
        let fields = match carrier {
            Type::Fallible(success) => [
                Some(TypeFragment::declaration(&Type::Uint8, "outcome")?),
                match success.as_ref() {
                    Type::Void => None,
                    success => Some(TypeFragment::declaration(success, "success")?),
                },
                Some(TypeFragment::declaration(&Type::Buffer, "error")?),
            ]
            .into_iter()
            .flatten()
            .collect(),
            Type::Closure { call, .. } => vec![
                TypeFragment::declaration(call, "call")?,
                TypeFragment::declaration(&Type::MutPointer(Box::new(Type::Void)), "context")?,
                TypeFragment::declaration(
                    &Type::FunctionPointer {
                        returns: Box::new(Type::Void),
                        params: vec![Type::MutPointer(Box::new(Type::Void))],
                    },
                    "release",
                )?,
            ],
            _ => {
                return Err(Error::BrokenBridgeContract {
                    bridge: C_BRIDGE_CONTRACT,
                    invariant: "composite carrier is neither fallible nor a closure",
                });
            }
        };
        Ok(Self {
            name: TypeFragment::anonymous(carrier)?,
            fields,
        })
    }
}

impl FunctionView {
    fn from_function(function: &Function) -> Result<Self> {
        Ok(Self {
            declaration: Statement::function_declaration(function)?,
        })
    }
}
