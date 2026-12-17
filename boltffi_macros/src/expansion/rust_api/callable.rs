use std::borrow::Cow;

use boltffi_ast::{
    BaseTrait, ClassDef, ConstantDef, EnumDef, FnSig, FunctionDef, MapKind, MethodDef,
    ParameterDef, ParameterPassing, Path as SourcePath, RecordDef, ReturnDef, TraitBounds,
    TypeExpr,
};
use boltffi_binding::{CanonicalName, HandlePresence};
use syn::{Ident, Type, parse_str};

use super::{Closure, IncomingEncodedType, TypeTokens};
use crate::expansion::error::Error;

#[derive(Clone, Copy)]
pub struct Callable<'source> {
    parameters: &'source [ParameterDef],
    returns: CallableReturn<'source>,
    owner: Option<CallableOwner<'source>>,
}

#[derive(Clone, Copy)]
pub enum CallableOwner<'source> {
    Record(&'source RecordDef),
    Enum(&'source EnumDef),
    Class(&'source ClassDef),
}

#[derive(Clone, Copy)]
enum CallableReturn<'source> {
    Declaration(&'source ReturnDef),
    Value(&'source TypeExpr),
}

pub struct MethodDeclarations<'source> {
    owner: CallableOwner<'source>,
}

impl<'source> Callable<'source> {
    pub fn function(function: &'source FunctionDef) -> Self {
        Self {
            parameters: &function.parameters,
            returns: CallableReturn::Declaration(&function.returns),
            owner: None,
        }
    }

    pub fn constant(constant: &'source ConstantDef) -> Self {
        Self {
            parameters: &[],
            returns: CallableReturn::Value(&constant.type_expr),
            owner: None,
        }
    }

    pub fn associated_constant(
        constant: &'source ConstantDef,
        owner: CallableOwner<'source>,
    ) -> Self {
        Self {
            parameters: &[],
            returns: CallableReturn::Value(&constant.type_expr),
            owner: Some(owner),
        }
    }

    pub fn method(method: &'source MethodDef, owner: CallableOwner<'source>) -> Self {
        Self {
            parameters: &method.parameters,
            returns: CallableReturn::Declaration(&method.returns),
            owner: Some(owner),
        }
    }

    pub fn parameters(&self) -> impl Iterator<Item = Parameter<'source>> + '_ {
        self.parameters
            .iter()
            .map(|definition| Parameter::with_owner(definition, self.owner))
    }

    pub fn returns(&self) -> Return<'source> {
        Return::with_owner(self.returns, self.owner)
    }
}

impl<'source> MethodDeclarations<'source> {
    pub fn of(owner: CallableOwner<'source>) -> Self {
        Self { owner }
    }

    pub fn resolve(&self, name: &CanonicalName) -> Result<&'source MethodDef, Error> {
        let binding_name = name.as_path_string();
        let mut matches = self
            .owner
            .methods()
            .iter()
            .filter(|method| method.name.as_path_string() == binding_name);
        match (matches.next(), matches.next()) {
            (Some(method), None) => Ok(method),
            (None, _) => Err(Error::message(self.owner.missing_message())),
            (Some(_), Some(_)) => Err(Error::message(self.owner.ambiguous_message())),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Parameter<'source> {
    definition: &'source ParameterDef,
    owner: Option<CallableOwner<'source>>,
}

impl<'source> Parameter<'source> {
    pub fn new(definition: &'source ParameterDef) -> Self {
        Self {
            definition,
            owner: None,
        }
    }

    fn with_owner(
        definition: &'source ParameterDef,
        owner: Option<CallableOwner<'source>>,
    ) -> Self {
        Self { definition, owner }
    }

    pub fn ident(self) -> Result<Ident, Error> {
        parse_str(self.definition.name.spelling())
            .map_err(|_| Error::message("source parameter name is not a Rust identifier"))
    }

    pub fn written_type(self) -> Result<Type, Error> {
        TypeTokens::new(self.type_expr().as_ref()).map(TypeTokens::into_type)
    }

    pub fn incoming_encoded_type(self) -> IncomingEncodedType {
        IncomingEncodedType::new(self.type_expr().as_ref())
    }

    pub fn closure(self) -> Result<Closure, Error> {
        Closure::new(&self.definition.type_expr)
    }

    pub fn callback_object(self, presence: HandlePresence) -> Result<CallbackObject, Error> {
        let source_type = self.type_expr();
        CallbackObject::new(presence, handle_source(source_type.as_ref(), presence)?)
    }

    fn type_expr(&self) -> Cow<'source, TypeExpr> {
        SelfTypeSubstitution::from_owner(self.owner).type_expr(&self.definition.type_expr)
    }
}

#[derive(Clone, Copy)]
pub enum CallbackCarrier {
    BoxedDyn,
    ArcDyn,
    ImplTrait,
}

impl CallbackCarrier {
    fn named(type_expr: &TypeExpr) -> Result<(Self, &SourcePath), Error> {
        let found = match type_expr {
            TypeExpr::Boxed(inner) => match inner.as_ref() {
                TypeExpr::Dyn(bounds) => Self::with_path(Self::BoxedDyn, bounds),
                _ => None,
            },
            TypeExpr::Arc(inner) => match inner.as_ref() {
                TypeExpr::Dyn(bounds) => Self::with_path(Self::ArcDyn, bounds),
                _ => None,
            },
            TypeExpr::ImplTrait(bounds) => Self::with_path(Self::ImplTrait, bounds),
            _ => None,
        };
        found.ok_or(Error::message("source type is not a callback handle"))
    }

    fn with_path(form: Self, bounds: &TraitBounds) -> Option<(Self, &SourcePath)> {
        match &bounds.base {
            BaseTrait::Named { path, .. } => Some((form, path)),
            BaseTrait::Function(_) => None,
        }
    }

    fn value_type(self, source: &TypeExpr) -> Result<Type, Error> {
        match self {
            Self::BoxedDyn | Self::ArcDyn => TypeTokens::new(source).map(TypeTokens::into_type),
            Self::ImplTrait => Ok(syn::parse_quote!(_)),
        }
    }

    fn proxy_type(path: &SourcePath) -> Result<Type, Error> {
        if path
            .last()
            .is_some_and(|segment| !segment.arguments.is_empty())
        {
            return Err(Error::UnsupportedExpansion(
                "generic impl-trait callback handle",
            ));
        }
        syn::parse2(TypeTokens::path_tokens(path)?)
            .map_err(|_| Error::message("callback trait path is not Rust syntax"))
    }

    fn trait_object(path: &SourcePath) -> Result<Type, Error> {
        let path = TypeTokens::path_tokens(path)?;
        syn::parse2(quote::quote! { dyn #path })
            .map_err(|_| Error::message("callback trait path is not Rust syntax"))
    }
}

pub struct CallbackObject {
    value: Type,
    proxy: Type,
    form: CallbackCarrier,
    presence: HandlePresence,
}

impl CallbackObject {
    fn new(presence: HandlePresence, type_expr: &TypeExpr) -> Result<Self, Error> {
        let (form, path) = CallbackCarrier::named(type_expr)?;
        Ok(Self {
            value: form.value_type(type_expr)?,
            proxy: CallbackCarrier::proxy_type(path)?,
            form,
            presence,
        })
    }

    pub fn value(&self) -> &Type {
        &self.value
    }

    pub fn proxy(&self) -> &Type {
        &self.proxy
    }

    pub const fn form(&self) -> CallbackCarrier {
        self.form
    }

    pub const fn presence(&self) -> HandlePresence {
        self.presence
    }
}

pub struct CallbackReturn {
    form: CallbackCarrier,
    presence: HandlePresence,
    proxy: Type,
    trait_object: Type,
}

impl CallbackReturn {
    fn new(presence: HandlePresence, type_expr: &TypeExpr) -> Result<Self, Error> {
        let (form, path) = CallbackCarrier::named(type_expr)?;
        Ok(Self {
            form,
            presence,
            proxy: CallbackCarrier::proxy_type(path)?,
            trait_object: CallbackCarrier::trait_object(path)?,
        })
    }

    pub fn local_handle(&self) -> proc_macro2::TokenStream {
        let trait_object = &self.trait_object;
        quote::quote! {
            <#trait_object as ::boltffi::__private::CallbackLocalHandle>::local_callback_handle
        }
    }

    pub const fn form(&self) -> CallbackCarrier {
        self.form
    }

    pub const fn presence(&self) -> HandlePresence {
        self.presence
    }

    pub fn proxy(&self) -> &Type {
        &self.proxy
    }
}

#[derive(Clone, Copy)]
pub struct Return<'source> {
    definition: CallableReturn<'source>,
    owner: Option<CallableOwner<'source>>,
}

impl<'source> Return<'source> {
    pub fn new(definition: &'source ReturnDef) -> Self {
        Self {
            definition: CallableReturn::Declaration(definition),
            owner: None,
        }
    }

    fn with_owner(
        definition: CallableReturn<'source>,
        owner: Option<CallableOwner<'source>>,
    ) -> Self {
        Self { definition, owner }
    }

    pub fn written_type(self) -> Result<Option<Type>, Error> {
        if matches!(
            self.definition,
            CallableReturn::Declaration(ReturnDef::Void)
        ) {
            return Ok(None);
        }
        self.value_written_type().map(Some)
    }

    pub fn value_written_type(self) -> Result<Type, Error> {
        let type_expr = self.value_type()?;
        match self.borrowed_value() {
            true => TypeTokens::parameter(ParameterPassing::Ref, type_expr.as_ref()),
            false => TypeTokens::new(type_expr.as_ref()),
        }
        .map(TypeTokens::into_type)
    }

    pub fn borrowed_value(self) -> bool {
        matches!(
            self.definition,
            CallableReturn::Declaration(ReturnDef::Value(TypeExpr::Str | TypeExpr::Slice(_)))
                | CallableReturn::Value(TypeExpr::Str | TypeExpr::Slice(_))
        )
    }

    pub fn value_type(self) -> Result<Cow<'source, TypeExpr>, Error> {
        let substitution = SelfTypeSubstitution::from_owner(self.owner);
        match self.definition {
            CallableReturn::Declaration(ReturnDef::Value(type_expr)) => {
                Ok(substitution.type_expr(type_expr))
            }
            CallableReturn::Declaration(ReturnDef::Void) => {
                Err(Error::message("source return does not have a value type"))
            }
            CallableReturn::Value(type_expr) => Ok(substitution.type_expr(type_expr)),
        }
    }

    pub fn closure(self) -> Result<Closure, Error> {
        match self.value_type()? {
            Cow::Borrowed(type_expr) => Closure::new(type_expr),
            Cow::Owned(_) => Err(Error::UnsupportedExpansion(
                "self-referential closure return",
            )),
        }
    }

    pub fn callback_return(self, presence: HandlePresence) -> Result<CallbackReturn, Error> {
        let value = self.value_type()?;
        CallbackReturn::new(presence, handle_source(value.as_ref(), presence)?)
    }

    pub fn direct_vec_element_type(self) -> Result<Type, Error> {
        let type_expr = self.value_type()?;
        let TypeExpr::Vec(element) = type_expr.as_ref() else {
            return Err(Error::message(
                "source direct-vector return is missing element type",
            ));
        };
        TypeTokens::new(element.as_ref()).map(TypeTokens::into_type)
    }

    pub fn ok(self) -> Result<Self, Error> {
        match self.definition {
            CallableReturn::Declaration(ReturnDef::Value(TypeExpr::Result { ok, .. }))
            | CallableReturn::Value(TypeExpr::Result { ok, .. }) => {
                Ok(Self::with_owner(CallableReturn::Value(ok), self.owner))
            }
            _ => Err(Error::message("source return is not a Result")),
        }
    }

    pub fn error(self) -> Result<Cow<'source, TypeExpr>, Error> {
        match self.value_type()? {
            Cow::Borrowed(TypeExpr::Result { err, .. }) => Ok(Cow::Borrowed(err)),
            Cow::Owned(TypeExpr::Result { err, .. }) => Ok(Cow::Owned(*err)),
            _ => Err(Error::message("source return is not a Result")),
        }
    }
}

impl<'source> CallableOwner<'source> {
    fn methods(self) -> &'source [MethodDef] {
        match self {
            Self::Record(record) => &record.methods,
            Self::Enum(enumeration) => &enumeration.methods,
            Self::Class(class) => &class.methods,
        }
    }

    fn missing_message(self) -> &'static str {
        match self {
            Self::Record(_) => "source record method is missing for binding method",
            Self::Enum(_) => "source enum method is missing for binding method",
            Self::Class(_) => "source class method is missing for binding method",
        }
    }

    fn ambiguous_message(self) -> &'static str {
        match self {
            Self::Record(_) => "source record method name is ambiguous",
            Self::Enum(_) => "source enum method name is ambiguous",
            Self::Class(_) => "source class method name is ambiguous",
        }
    }

    fn self_type(self) -> TypeExpr {
        match self {
            Self::Record(record) => TypeExpr::record(
                record.id.clone(),
                SourcePath::single(record.name.spelling()),
            ),
            Self::Enum(enumeration) => TypeExpr::enumeration(
                enumeration.id.clone(),
                SourcePath::single(enumeration.name.spelling()),
            ),
            Self::Class(class) => {
                TypeExpr::class(class.id.clone(), SourcePath::single(class.name.spelling()))
            }
        }
    }
}

struct SelfTypeSubstitution {
    self_type: Option<TypeExpr>,
}

impl SelfTypeSubstitution {
    fn from_owner(owner: Option<CallableOwner<'_>>) -> Self {
        Self {
            self_type: owner.map(CallableOwner::self_type),
        }
    }

    fn type_expr<'source>(&self, type_expr: &'source TypeExpr) -> Cow<'source, TypeExpr> {
        let Some(self_type) = self.self_type.as_ref() else {
            return Cow::Borrowed(type_expr);
        };
        match type_expr {
            TypeExpr::SelfType => Cow::Owned(self_type.clone()),
            TypeExpr::Boxed(inner) => self.wrapped(TypeExpr::boxed, type_expr, inner),
            TypeExpr::Arc(inner) => self.wrapped(TypeExpr::arc, type_expr, inner),
            TypeExpr::Vec(element) => self.wrapped(TypeExpr::vec, type_expr, element),
            TypeExpr::Slice(element) => self.wrapped(TypeExpr::slice, type_expr, element),
            TypeExpr::Option(inner) => self.wrapped(TypeExpr::option, type_expr, inner),
            TypeExpr::Result { ok, err } => self.result(type_expr, ok, err),
            TypeExpr::Tuple(elements) => self.tuple(type_expr, elements),
            TypeExpr::Map { kind, key, value } => self.map(type_expr, *kind, key, value),
            TypeExpr::Dyn(bounds) => self.bounds(TypeExpr::Dyn, bounds, type_expr),
            TypeExpr::ImplTrait(bounds) => self.bounds(TypeExpr::ImplTrait, bounds, type_expr),
            TypeExpr::FnPtr(signature) => match self.signature(signature) {
                Some(signature) => Cow::Owned(TypeExpr::fn_ptr(signature)),
                None => Cow::Borrowed(type_expr),
            },
            _ => Cow::Borrowed(type_expr),
        }
    }

    fn return_def<'source>(&self, return_def: &'source ReturnDef) -> Cow<'source, ReturnDef> {
        let ReturnDef::Value(type_expr) = return_def else {
            return Cow::Borrowed(return_def);
        };
        match self.type_expr(type_expr) {
            Cow::Borrowed(_) => Cow::Borrowed(return_def),
            Cow::Owned(type_expr) => Cow::Owned(ReturnDef::Value(type_expr)),
        }
    }

    fn wrapped<'source>(
        &self,
        build: impl Fn(TypeExpr) -> TypeExpr,
        original: &'source TypeExpr,
        inner: &'source TypeExpr,
    ) -> Cow<'source, TypeExpr> {
        match self.type_expr(inner) {
            Cow::Borrowed(_) => Cow::Borrowed(original),
            Cow::Owned(inner) => Cow::Owned(build(inner)),
        }
    }

    fn result<'source>(
        &self,
        original: &'source TypeExpr,
        ok: &'source TypeExpr,
        err: &'source TypeExpr,
    ) -> Cow<'source, TypeExpr> {
        let ok = self.type_expr(ok);
        let err = self.type_expr(err);
        match (&ok, &err) {
            (Cow::Borrowed(_), Cow::Borrowed(_)) => Cow::Borrowed(original),
            _ => Cow::Owned(TypeExpr::result(ok.into_owned(), err.into_owned())),
        }
    }

    fn tuple<'source>(
        &self,
        original: &'source TypeExpr,
        elements: &'source [TypeExpr],
    ) -> Cow<'source, TypeExpr> {
        let elements = elements
            .iter()
            .map(|element| self.type_expr(element))
            .collect::<Vec<_>>();
        match elements
            .iter()
            .all(|element| matches!(element, Cow::Borrowed(_)))
        {
            true => Cow::Borrowed(original),
            false => Cow::Owned(TypeExpr::tuple(
                elements
                    .into_iter()
                    .map(Cow::into_owned)
                    .collect::<Vec<_>>(),
            )),
        }
    }

    fn map<'source>(
        &self,
        original: &'source TypeExpr,
        kind: MapKind,
        key: &'source TypeExpr,
        value: &'source TypeExpr,
    ) -> Cow<'source, TypeExpr> {
        let key = self.type_expr(key);
        let value = self.type_expr(value);
        match (&key, &value) {
            (Cow::Borrowed(_), Cow::Borrowed(_)) => Cow::Borrowed(original),
            _ => Cow::Owned(TypeExpr::map(kind, key.into_owned(), value.into_owned())),
        }
    }

    fn bounds<'source>(
        &self,
        build: impl Fn(TraitBounds) -> TypeExpr,
        bounds: &'source TraitBounds,
        original: &'source TypeExpr,
    ) -> Cow<'source, TypeExpr> {
        let BaseTrait::Function(function_trait) = &bounds.base else {
            return Cow::Borrowed(original);
        };
        let Some(signature) = self.signature(&function_trait.signature) else {
            return Cow::Borrowed(original);
        };
        let mut bounds = bounds.clone();
        let BaseTrait::Function(function_trait) = &mut bounds.base else {
            return Cow::Borrowed(original);
        };
        function_trait.signature = signature;
        Cow::Owned(build(bounds))
    }

    fn signature(&self, signature: &FnSig) -> Option<FnSig> {
        let parameters = signature
            .parameters
            .iter()
            .map(|parameter| self.type_expr(parameter))
            .collect::<Vec<_>>();
        let returns = self.return_def(&signature.returns);
        match (
            parameters
                .iter()
                .all(|parameter| matches!(parameter, Cow::Borrowed(_))),
            matches!(returns, Cow::Borrowed(_)),
        ) {
            (true, true) => None,
            _ => Some(FnSig::new(
                parameters
                    .into_iter()
                    .map(Cow::into_owned)
                    .collect::<Vec<_>>(),
                returns.into_owned(),
            )),
        }
    }
}

fn handle_source(type_expr: &TypeExpr, presence: HandlePresence) -> Result<&TypeExpr, Error> {
    match (presence, type_expr) {
        (HandlePresence::Required, _) => Ok(type_expr),
        (HandlePresence::Nullable, TypeExpr::Option(inner)) => Ok(inner),
        (HandlePresence::Nullable, _) => Err(Error::message("source type is not optional")),
    }
}
