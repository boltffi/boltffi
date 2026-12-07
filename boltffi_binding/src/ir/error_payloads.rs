use std::collections::BTreeSet;

use super::{
    BuiltinType, ByteSize, CallbackId, ClassId, CodecPlan, CodecRead, Crossing, CustomTypeId,
    DataVariantPayload, Decl, DeclarationRef, DirectValueType, EncodedFieldDecl, EnumDecl, EnumId,
    MapKind, Primitive, ReadPlan, RecordDecl, RecordId, Signature, StreamItemPlanRender, Surface,
    TypeRef, TypeRefRender,
};

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ErrorPayloadReference {
    Record(RecordId),
    Enumeration(EnumId),
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ErrorPayloadTypes {
    records: BTreeSet<RecordId>,
    enumerations: BTreeSet<EnumId>,
    codec_records: BTreeSet<RecordId>,
}

impl ErrorPayloadTypes {
    pub fn from_decls<S: Surface>(decls: &[Decl<S>]) -> Self {
        decls
            .iter()
            .fold(Self::default(), |mut payloads, declaration| {
                payloads.insert_declaration_shape(DeclarationRef::from(declaration));
                declaration
                    .exported_callables()
                    .chain(declaration.imported_callables())
                    .for_each(|signature| payloads.insert_signature(signature));
                payloads
            })
    }

    pub fn apply_decls<S: Surface>(&self, decls: &mut [Decl<S>]) {
        decls.iter_mut().for_each(|decl| match decl {
            Decl::Record(record) => {
                record.set_codec_payload(self.codec_records.contains(&record.id()));
                record.set_error_payload(self.records.contains(&record.id()));
            }
            Decl::Enum(enumeration) => {
                enumeration.set_error_payload(self.enumerations.contains(&enumeration.id()));
            }
            _ => {}
        });
    }

    fn insert_declaration_shape<S: Surface>(&mut self, declaration: DeclarationRef<'_, S>) {
        match declaration {
            DeclarationRef::Record(RecordDecl::Encoded(record)) => {
                self.insert_encoded_fields(record.fields());
                self.insert_codec_plan(record.codec());
            }
            DeclarationRef::Enum(EnumDecl::Data(enumeration)) => {
                enumeration
                    .variants()
                    .iter()
                    .for_each(|variant| match variant.payload() {
                        DataVariantPayload::Tuple(fields) | DataVariantPayload::Struct(fields) => {
                            self.insert_encoded_fields(fields)
                        }
                        DataVariantPayload::Unit => {}
                    });
                self.insert_codec_plan(enumeration.codec());
            }
            DeclarationRef::Stream(stream) => {
                stream.item().render_with(self);
            }
            DeclarationRef::Record(RecordDecl::Direct(_))
            | DeclarationRef::Enum(EnumDecl::CStyle(_))
            | DeclarationRef::Function(_)
            | DeclarationRef::Class(_)
            | DeclarationRef::Callback(_)
            | DeclarationRef::Constant(_)
            | DeclarationRef::CustomType(_) => {}
        }
    }

    fn insert_encoded_fields(&mut self, fields: &[EncodedFieldDecl]) {
        fields.iter().for_each(|field| {
            self.insert_result_errors(field.ty());
            self.insert_codec_plan(field.codec());
        });
    }

    fn insert_signature<S: Surface>(&mut self, signature: &Signature<S>) {
        signature
            .params()
            .iter()
            .for_each(|param| self.insert_crossing(param.crossing()));
        signature
            .returns()
            .into_iter()
            .for_each(|crossing| self.insert_crossing(crossing));
        if let Some(error) = signature.error() {
            self.insert_error_payload(error.ty());
            self.insert_read_plan(error.read());
        }
    }

    fn insert_crossing<S: Surface>(&mut self, crossing: &Crossing<S>) {
        match crossing {
            Crossing::Encoded(encoded) => {
                self.insert_result_errors(encoded.ty());
                self.insert_read_plan(encoded.read());
            }
            Crossing::Closure(closure) => self.insert_signature(closure.invoke()),
            Crossing::Custom { representation, .. } => self.insert_crossing(representation),
            Crossing::Direct(_)
            | Crossing::Handle { .. }
            | Crossing::ScalarOption { .. }
            | Crossing::DirectVec { .. } => {}
        }
    }

    fn insert_error_payload(&mut self, ty: &TypeRef) {
        ty.render_with(self)
            .into_iter()
            .for_each(|reference| self.insert_payload(reference));
    }

    fn insert_result_errors(&mut self, ty: &TypeRef) {
        let _ = ty.render_with(self);
    }

    fn insert_payload(&mut self, reference: ErrorPayloadReference) {
        match reference {
            ErrorPayloadReference::Record(record) => {
                self.records.insert(record);
            }
            ErrorPayloadReference::Enumeration(enumeration) => {
                self.enumerations.insert(enumeration);
            }
        }
    }

    fn insert_codec_plan(&mut self, plan: &CodecPlan) {
        self.insert_read_plan(plan.read());
    }

    fn insert_read_plan(&mut self, plan: &ReadPlan) {
        plan.render_with(self);
    }
}

impl TypeRefRender for ErrorPayloadTypes {
    type Output = Option<ErrorPayloadReference>;

    fn primitive(&mut self, _: Primitive) -> Self::Output {
        None
    }

    fn string(&mut self) -> Self::Output {
        None
    }

    fn interned_string(&mut self, _: &[String]) -> Self::Output {
        None
    }

    fn bytes(&mut self) -> Self::Output {
        None
    }

    fn record(&mut self, id: RecordId) -> Self::Output {
        Some(ErrorPayloadReference::Record(id))
    }

    fn enumeration(&mut self, id: EnumId) -> Self::Output {
        Some(ErrorPayloadReference::Enumeration(id))
    }

    fn class(&mut self, _: ClassId) -> Self::Output {
        None
    }

    fn callback(&mut self, _: CallbackId) -> Self::Output {
        None
    }

    fn custom(&mut self, _: CustomTypeId) -> Self::Output {
        None
    }

    fn builtin(&mut self, _: BuiltinType) -> Self::Output {
        None
    }

    fn optional(&mut self, _: Self::Output) -> Self::Output {
        None
    }

    fn sequence(&mut self, _: Self::Output) -> Self::Output {
        None
    }

    fn tuple(&mut self, _: Vec<Self::Output>) -> Self::Output {
        None
    }

    fn result(&mut self, _: Self::Output, error: Self::Output) -> Self::Output {
        error
            .into_iter()
            .for_each(|reference| self.insert_payload(reference));
        None
    }

    fn map(&mut self, _: Self::Output, _: Self::Output) -> Self::Output {
        None
    }
}

impl CodecRead for ErrorPayloadTypes {
    type Expr = ();

    fn primitive(&mut self, _: Primitive) {}

    fn string(&mut self) {}

    fn interned_string(&mut self, _: &[String]) {}

    fn bytes(&mut self) {}

    fn direct_record(&mut self, id: RecordId) {
        self.codec_records.insert(id);
    }

    fn encoded_record(&mut self, _: RecordId) {}

    fn c_style_enum(&mut self, _: EnumId) {}

    fn data_enum(&mut self, _: EnumId) {}

    fn class_handle(&mut self, _: ClassId) {}

    fn callback_handle(&mut self, _: CallbackId) {}

    fn custom(&mut self, _: CustomTypeId, _: Self::Expr) {}

    fn builtin(&mut self, _: BuiltinType) {}

    fn optional(&mut self, _: Self::Expr) {}

    fn sequence(&mut self, _: Self::Expr) {}

    fn tuple(&mut self, _: Vec<Self::Expr>) {}

    fn result(&mut self, _: Self::Expr, _: Self::Expr) {}

    fn map(&mut self, _: MapKind, _: Self::Expr, _: Self::Expr) {}
}

impl<'plan, S: Surface> StreamItemPlanRender<'plan, S> for ErrorPayloadTypes {
    type Output = ();

    fn direct(&mut self, _: &'plan DirectValueType, _: ByteSize) {}

    fn encoded(&mut self, ty: &'plan TypeRef, read: &'plan ReadPlan, _: S::BufferShape) {
        self.insert_result_errors(ty);
        self.insert_read_plan(read);
    }
}
