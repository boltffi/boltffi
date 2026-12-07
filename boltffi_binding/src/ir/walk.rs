use std::collections::BTreeSet;

use crate::{
    BuiltinType, CallbackDecl, CallbackProtocolIntrospect, ClassDecl, CodecNode, ConstantDecl,
    ConstantValueDecl, Crossing, CustomTypeDecl, CustomTypeId, DataVariantPayload, Decl,
    DeclarationId, DeclarationRef, DirectValueType, DirectVectorElementType, Encoded,
    EncodedFieldDecl, EnumDecl, FunctionDecl, HandleTarget, InitializerDecl, MethodDecl,
    RecordDecl, Signature, StreamDecl, StreamItemPlan, Surface, TypeRef,
};

/// One crossing fact inside a binding node: a type, a codec, or a reference to another declaration.
#[derive(Clone, Copy, Debug)]
pub enum Leaf<'ir> {
    /// A source-level type that crosses.
    Type(&'ir TypeRef),
    /// A codec tree some crossing encodes or decodes with.
    Codec(&'ir CodecNode),
    /// A value copied in its native layout.
    Direct(&'ir DirectValueType),
    /// Values copied in their native layout and delivered in batches, as stream items are.
    Batch(&'ir DirectValueType),
    /// A vector whose elements are copied in their native layout.
    Vector(&'ir DirectVectorElementType),
    /// The target of a class, callback or stream handle.
    Handle(&'ir HandleTarget),
    /// A custom type whose representation crosses in its place.
    Custom(CustomTypeId),
}

impl Leaf<'_> {
    fn uses_result(self) -> bool {
        matches!(self, Self::Codec(codec) if codec.uses_result())
    }

    fn uses_builtin(self, kind: BuiltinType) -> bool {
        match self {
            Self::Type(ty) => ty.uses_builtin(kind),
            Self::Codec(codec) => codec.uses_builtin(kind),
            _ => false,
        }
    }

    fn contains_interned_string(self) -> bool {
        match self {
            Self::Type(ty) => ty.contains_interned_string(),
            Self::Codec(codec) => codec.contains_interned_string(),
            _ => false,
        }
    }

    fn is_direct_record_vector(self) -> bool {
        matches!(
            self,
            Self::Vector(DirectVectorElementType::Record(_))
                | Self::Batch(DirectValueType::Record(_))
        )
    }

    fn append_references(self, references: &mut BTreeSet<DeclarationId>) {
        match self {
            Self::Type(ty) => ty.append_referenced_declarations(references),
            Self::Codec(codec) => codec.append_referenced_declarations(references),
            Self::Direct(ty) | Self::Batch(ty) => match ty {
                DirectValueType::Record(id) => {
                    references.insert(DeclarationId::Record(*id));
                }
                DirectValueType::Enum(id) => {
                    references.insert(DeclarationId::Enum(*id));
                }
                DirectValueType::Primitive(_) => {}
            },
            Self::Vector(DirectVectorElementType::Record(id)) => {
                references.insert(DeclarationId::Record(*id));
            }
            Self::Vector(DirectVectorElementType::Primitive(_)) => {}
            Self::Handle(target) => {
                references.insert(match target {
                    HandleTarget::Class(id) => DeclarationId::Class(*id),
                    HandleTarget::Callback(id) => DeclarationId::Callback(*id),
                    HandleTarget::Stream(id) => DeclarationId::Stream(*id),
                });
            }
            Self::Custom(id) => {
                references.insert(DeclarationId::CustomType(id));
            }
        }
    }
}

/// A binding node that can list every crossing fact under it, so a query is written once instead of once per node type.
pub trait Walk {
    /// Every crossing fact under the node, including those of nested callables and closures.
    fn leaves(&self) -> Vec<Leaf<'_>>;

    /// Returns whether any codec in the node encodes a `Result`.
    fn uses_result_codec(&self) -> bool {
        self.leaves().into_iter().any(Leaf::uses_result)
    }

    /// Returns whether a type or codec under the node uses the given builtin.
    fn uses_builtin_codec(&self, kind: BuiltinType) -> bool {
        self.leaves()
            .into_iter()
            .any(|leaf| leaf.uses_builtin(kind))
    }

    /// Returns whether a type or codec under the node holds an interned string.
    fn contains_interned_string(&self) -> bool {
        self.leaves()
            .into_iter()
            .any(Leaf::contains_interned_string)
    }

    /// Returns whether the node passes records as a native-layout vector or stream batch.
    fn uses_direct_record_vector(&self) -> bool {
        self.leaves().into_iter().any(Leaf::is_direct_record_vector)
    }

    /// Every declaration a type, codec or handle under the node refers to.
    fn referenced_declarations(&self) -> BTreeSet<DeclarationId> {
        self.leaves()
            .into_iter()
            .fold(BTreeSet::new(), |mut references, leaf| {
                leaf.append_references(&mut references);
                references
            })
    }

    /// Returns whether anything under the node refers to `declaration`.
    fn references_declaration(&self, declaration: DeclarationId) -> bool {
        self.referenced_declarations().contains(&declaration)
    }
}

fn all<'ir, T: Walk + 'ir>(nodes: impl IntoIterator<Item = &'ir T>) -> Vec<Leaf<'ir>> {
    nodes.into_iter().flat_map(Walk::leaves).collect()
}

fn declaration_leaves<S: Surface>(declaration: DeclarationRef<'_, S>) -> Vec<Leaf<'_>> {
    match declaration {
        DeclarationRef::Record(record) => record.leaves(),
        DeclarationRef::Enum(enumeration) => enumeration.leaves(),
        DeclarationRef::Function(function) => function.leaves(),
        DeclarationRef::Class(class) => class.leaves(),
        DeclarationRef::Callback(callback) => callback.leaves(),
        DeclarationRef::Stream(stream) => stream.leaves(),
        DeclarationRef::Constant(constant) => constant.leaves(),
        DeclarationRef::CustomType(custom) => custom.leaves(),
    }
}

impl<S: Surface> Walk for Decl<S> {
    fn leaves(&self) -> Vec<Leaf<'_>> {
        declaration_leaves(DeclarationRef::from(self))
    }
}

impl<S: Surface> Walk for DeclarationRef<'_, S> {
    fn leaves(&self) -> Vec<Leaf<'_>> {
        declaration_leaves(*self)
    }
}

impl<S: Surface> Walk for RecordDecl<S> {
    fn leaves(&self) -> Vec<Leaf<'_>> {
        let fields = match self {
            Self::Direct(_) => Vec::new(),
            Self::Encoded(record) => all(record.fields()),
        };
        fields
            .into_iter()
            .chain(all(self.initializers()))
            .chain(all(self.methods()))
            .collect()
    }
}

impl<S: Surface> Walk for EnumDecl<S> {
    fn leaves(&self) -> Vec<Leaf<'_>> {
        let variants = match self {
            Self::CStyle(_) => Vec::new(),
            Self::Data(enumeration) => enumeration
                .variants()
                .iter()
                .flat_map(|variant| match variant.payload() {
                    DataVariantPayload::Unit => Vec::new(),
                    DataVariantPayload::Tuple(fields) | DataVariantPayload::Struct(fields) => {
                        all(fields)
                    }
                })
                .collect(),
        };
        variants
            .into_iter()
            .chain(all(self.initializers()))
            .chain(all(self.methods()))
            .collect()
    }
}

impl Walk for EncodedFieldDecl {
    fn leaves(&self) -> Vec<Leaf<'_>> {
        vec![Leaf::Type(self.ty()), Leaf::Codec(self.read().root())]
    }
}

impl<S: Surface> Walk for FunctionDecl<S> {
    fn leaves(&self) -> Vec<Leaf<'_>> {
        self.callable().leaves()
    }
}

impl<S: Surface> Walk for ClassDecl<S> {
    fn leaves(&self) -> Vec<Leaf<'_>> {
        all(self.initializers())
            .into_iter()
            .chain(all(self.methods()))
            .collect()
    }
}

impl<S: Surface> Walk for CallbackDecl<S> {
    fn leaves(&self) -> Vec<Leaf<'_>> {
        all(self.protocol().method_callables())
            .into_iter()
            .chain(
                self.local_protocol()
                    .into_iter()
                    .flat_map(|protocol| protocol.methods())
                    .flat_map(|method| method.callable().leaves()),
            )
            .collect()
    }
}

impl<S: Surface> Walk for StreamDecl<S> {
    fn leaves(&self) -> Vec<Leaf<'_>> {
        match self.item() {
            StreamItemPlan::Direct { ty, .. } => vec![Leaf::Batch(ty)],
            StreamItemPlan::Encoded { ty, read, .. } => {
                vec![Leaf::Type(ty), Leaf::Codec(read.root())]
            }
        }
    }
}

impl<S: Surface> Walk for ConstantDecl<S> {
    fn leaves(&self) -> Vec<Leaf<'_>> {
        match self.value() {
            ConstantValueDecl::Inline { ty, .. } => vec![Leaf::Type(ty)],
            ConstantValueDecl::Accessor { callable, .. } => callable.leaves(),
        }
    }
}

impl Walk for CustomTypeDecl {
    fn leaves(&self) -> Vec<Leaf<'_>> {
        vec![Leaf::Type(self.representation())]
    }
}

impl<S: Surface> Walk for InitializerDecl<S> {
    fn leaves(&self) -> Vec<Leaf<'_>> {
        self.callable().leaves()
    }
}

impl<S: Surface, T> Walk for MethodDecl<S, T> {
    fn leaves(&self) -> Vec<Leaf<'_>> {
        self.callable().leaves()
    }
}

impl<S: Surface> Walk for Signature<S> {
    fn leaves(&self) -> Vec<Leaf<'_>> {
        self.params()
            .iter()
            .flat_map(|param| param.crossing().leaves())
            .chain(self.returns().into_iter().flat_map(Walk::leaves))
            .chain(self.error().into_iter().flat_map(Walk::leaves))
            .collect()
    }
}

impl<S: Surface> Walk for Crossing<S> {
    fn leaves(&self) -> Vec<Leaf<'_>> {
        match self {
            Self::Direct(ty) => vec![Leaf::Direct(ty)],
            Self::Encoded(encoded) => encoded.leaves(),
            Self::Handle { target, .. } => vec![Leaf::Handle(target)],
            Self::ScalarOption { .. } => Vec::new(),
            Self::DirectVec { element, .. } => vec![Leaf::Vector(element)],
            Self::Closure(closure) => closure.invoke().leaves(),
            Self::Custom { id, representation } => std::iter::once(Leaf::Custom(*id))
                .chain(representation.leaves())
                .collect(),
        }
    }
}

impl<S: Surface> Walk for Encoded<S> {
    fn leaves(&self) -> Vec<Leaf<'_>> {
        vec![Leaf::Type(self.ty()), Leaf::Codec(self.read().root())]
    }
}
