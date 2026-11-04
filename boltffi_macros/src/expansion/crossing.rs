use boltffi_ast::{
    BuiltinType, MapKind, PackageInfo, Path, Primitive, RecordDef, RecordId, ReprItem,
    SourceContract, SourceName, TypeExpr,
};
use boltffi_binding::{
    DirectValueType, HandlePresence, HandleTarget, IntoRust, Native, OutOfRust, ParamPlan, Receive,
    RecordCrossing, ReturnPlan, StreamItemPlan, SurfaceLower, Wasm32, lower_param, lower_return,
    lower_stream_item,
};
use std::fmt::Display;

use proc_macro2::{Ident, TokenStream};
use quote::{ToTokens, format_ident, quote};

use super::error::Error;
use super::rust_api;
use super::wrapper::{encoded::require_runtime_wire, names};
use crate::capture;

const TUPLE_ELEMENTS: [&str; 8] = ["A", "B", "C", "D", "E", "F", "G", "H"];

#[derive(Clone, Copy, Eq, PartialEq)]
enum Role {
    Itself,
    InSequence,
    InOption,
    InSlice,
    InSliceMut,
    ByRef,
    ByMut,
}

enum Builtin {
    Number(Primitive),
    Text,
    Str,
    Unit,
    Library(BuiltinType),
}

enum GenericBuiltin {
    Vec,
    Option,
    Slice,
    Result,
    Map(MapKind),
    Tuple(usize),
    InternedString,
}

impl Role {
    const ALL: [Self; 7] = [
        Self::Itself,
        Self::InSequence,
        Self::InOption,
        Self::InSlice,
        Self::InSliceMut,
        Self::ByRef,
        Self::ByMut,
    ];

    fn crosses(self) -> Ident {
        format_ident!(
            "{}",
            match self {
                Self::Itself => "Crosses",
                Self::InSequence => "CrossesInSequence",
                Self::InOption => "CrossesInOption",
                Self::InSlice => "CrossesInSlice",
                Self::InSliceMut => "CrossesInSliceMut",
                Self::ByRef => "CrossesByRef",
                Self::ByMut => "CrossesByMut",
            }
        )
    }

    fn question(self, subject: &TypeExpr) -> (TypeExpr, Receive) {
        let subject = subject.clone();
        match self {
            Self::Itself => (subject, Receive::ByValue),
            Self::InSequence => (TypeExpr::Vec(Box::new(subject)), Receive::ByValue),
            Self::InOption => (TypeExpr::Option(Box::new(subject)), Receive::ByValue),
            Self::InSlice => (TypeExpr::Slice(Box::new(subject)), Receive::ByRef),
            Self::InSliceMut => (TypeExpr::Slice(Box::new(subject)), Receive::ByMutRef),
            Self::ByRef => (subject, Receive::ByRef),
            Self::ByMut => (subject, Receive::ByMutRef),
        }
    }

    fn trait_path(self, crossing: &TokenStream) -> TokenStream {
        let crosses = self.crosses();
        quote! { #crossing::#crosses }
    }

    fn returned<S: SurfaceLower>(
        self,
        contract: &SourceContract,
        question: &TypeExpr,
    ) -> Option<ReturnPlan<S, OutOfRust>> {
        match self {
            Self::InOption => lower_return::<S>(contract, question).ok(),
            _ => None,
        }
    }

    fn way<S: SurfaceLower>(
        self,
        plan: &ParamPlan<S, IntoRust>,
        returned: Option<&ReturnPlan<S, OutOfRust>>,
        rust_type: &TokenStream,
        crossing: &TokenStream,
    ) -> Result<TokenStream, String> {
        Ok(match (self, plan) {
            (Self::Itself | Self::ByRef | Self::ByMut, ParamPlan::Direct { ty, .. }) => {
                direct_way(ty, rust_type, crossing)
            }
            (Self::InSequence, ParamPlan::DirectVec { .. }) => {
                quote! { #crossing::DirectVec<#rust_type> }
            }
            (Self::InSlice, ParamPlan::DirectVec { .. }) => {
                quote! { #crossing::DirectSlice<#rust_type> }
            }
            (Self::InSliceMut, ParamPlan::DirectVec { .. }) => {
                quote! { #crossing::DirectSliceMut<#rust_type> }
            }
            (Self::InOption, ParamPlan::ScalarOption { .. }) => {
                quote! { #crossing::ScalarOption<#rust_type> }
            }
            (
                Self::Itself | Self::ByRef | Self::ByMut,
                ParamPlan::Handle {
                    target: HandleTarget::Class(_),
                    presence: HandlePresence::Required,
                    ..
                },
            ) => quote! { #crossing::InstanceHandle<#rust_type> },
            (
                Self::InOption,
                ParamPlan::Handle {
                    target: HandleTarget::Class(_),
                    presence: HandlePresence::Nullable,
                    ..
                },
            ) => quote! { #crossing::OptionalInstanceHandle<#rust_type> },
            (Self::InOption, ParamPlan::Encoded { .. })
                if matches!(
                    returned,
                    Some(ReturnPlan::ScalarOptionViaReturnSlot {
                        enum_target: Some(_),
                        ..
                    })
                ) =>
            {
                quote! { #crossing::OptionalEnum<#rust_type> }
            }
            (role, ParamPlan::Encoded { .. }) => {
                role.encoded_way(rust_type, crossing, &quote! { () })
            }
            _ => {
                return Err(format!(
                    "BoltFFI has no way of crossing for `{rust_type}` as a `{}` that matches its plan",
                    self.crosses()
                ));
            }
        })
    }

    fn encoded_way(
        self,
        rust_type: &TokenStream,
        crossing: &TokenStream,
        codec_home: &TokenStream,
    ) -> TokenStream {
        match self {
            Self::Itself | Self::ByMut => quote! { #crossing::Encoded<#rust_type, #codec_home> },
            Self::ByRef => quote! {
                #crossing::Received<#crossing::Encoded<#rust_type, #codec_home>, #codec_home>
            },
            Self::InSequence => {
                quote! { #crossing::Encoded<::std::vec::Vec<#rust_type>, #codec_home> }
            }
            Self::InOption => {
                quote! { #crossing::Encoded<::core::option::Option<#rust_type>, #codec_home> }
            }
            Self::InSlice | Self::InSliceMut => {
                quote! { #crossing::EncodedSlice<#rust_type, #codec_home> }
            }
        }
    }
}

impl Builtin {
    fn all() -> impl Iterator<Item = Self> {
        Primitive::ALL
            .into_iter()
            .map(Self::Number)
            .chain([Self::Text, Self::Str, Self::Unit])
            .chain(BuiltinType::ALL.into_iter().map(Self::Library))
    }

    fn type_expr(&self) -> TypeExpr {
        match self {
            Self::Number(primitive) => TypeExpr::Primitive(*primitive),
            Self::Text => TypeExpr::String,
            Self::Str => TypeExpr::Str,
            Self::Unit => TypeExpr::Unit,
            Self::Library(builtin) => TypeExpr::Builtin(*builtin),
        }
    }

    fn rust_type(&self, root: &TokenStream) -> TokenStream {
        match self {
            Self::Number(primitive) => {
                let primitive = format_ident!("{}", primitive.rust_name());
                quote! { #primitive }
            }
            Self::Text => quote! { ::std::string::String },
            Self::Str => quote! { str },
            Self::Unit => quote! { () },
            Self::Library(BuiltinType::Duration) => quote! { ::core::time::Duration },
            Self::Library(BuiltinType::SystemTime) => quote! { ::std::time::SystemTime },
            Self::Library(BuiltinType::Uuid) => quote! { #root::crossing::uuid::Uuid },
            Self::Library(BuiltinType::Url) => quote! { #root::crossing::url::Url },
        }
    }

    fn gate(&self, root: &TokenStream) -> Option<TokenStream> {
        match self {
            Self::Library(BuiltinType::Uuid) => Some(quote! { #root::if_uuid }),
            Self::Library(BuiltinType::Url) => Some(quote! { #root::if_url }),
            Self::Library(BuiltinType::Duration) => Some(quote! { #root::if_duration }),
            Self::Library(BuiltinType::SystemTime) => Some(quote! { #root::if_system_time }),
            _ => None,
        }
    }

    fn roles(&self) -> &'static [Role] {
        match self {
            Self::Str => &[Role::ByRef, Role::ByMut],
            _ => &Role::ALL,
        }
    }

    fn impls(
        &self,
        no_declarations: &SourceContract,
        root: &TokenStream,
    ) -> Result<TokenStream, String> {
        let rust_type = self.rust_type(root);
        let crossing = quote! { #root::crossing };
        let impls = self
            .roles()
            .iter()
            .map(|role| {
                let native = self.way::<Native>(no_declarations, *role, &rust_type, &crossing)?;
                let wasm32 = self.way::<Wasm32>(no_declarations, *role, &rust_type, &crossing)?;
                Ok(surface_impls(
                    &role.trait_path(&crossing),
                    &rust_type,
                    native,
                    wasm32,
                ))
            })
            .collect::<Result<TokenStream, String>>()?;
        let stream = surface_impls(
            &quote! { #crossing::CrossesInStream },
            &rust_type,
            self.stream_way::<Native>(no_declarations, &rust_type, &crossing)?,
            self.stream_way::<Wasm32>(no_declarations, &rust_type, &crossing)?,
        );
        let impls = quote! {
            #impls
            #stream
        };
        Ok(match self.gate(root) {
            Some(gate) => quote! { #gate! { #impls } },
            None => impls,
        })
    }

    fn stream_way<S: SurfaceLower>(
        &self,
        no_declarations: &SourceContract,
        rust_type: &TokenStream,
        crossing: &TokenStream,
    ) -> Result<Option<TokenStream>, String> {
        if !self.roles().contains(&Role::Itself) {
            return Ok(None);
        }
        Ok(lower_stream_item::<S>(no_declarations, &self.type_expr())
            .ok()
            .map(|plan| stream_way(&plan, rust_type, crossing)))
    }

    fn way<S: SurfaceLower>(
        &self,
        no_declarations: &SourceContract,
        role: Role,
        rust_type: &TokenStream,
        crossing: &TokenStream,
    ) -> Result<Option<TokenStream>, String> {
        let (question, receive) = role.question(&self.type_expr());
        let plan = match lower_param::<S>(no_declarations, &[], &question, receive) {
            Ok(plan) => plan,
            Err(_) if role == Role::Itself => {
                return Ok(match lower_return::<S>(no_declarations, &question) {
                    Ok(ReturnPlan::Void) => Some(quote! { #crossing::Void }),
                    _ => None,
                });
            }
            Err(_) => return Ok(None),
        };
        let mechanism = match (role, &plan, self) {
            (Role::Itself, ParamPlan::Encoded { .. }, Self::Text)
            | (Role::ByRef | Role::ByMut, ParamPlan::Encoded { .. }, Self::Str) => {
                Some(quote! { #crossing::Text })
            }
            (Role::ByRef, ParamPlan::Encoded { .. }, Self::Text) => {
                Some(quote! { #crossing::Received<#crossing::Text> })
            }
            (
                Role::InSequence | Role::InSlice | Role::InSliceMut,
                ParamPlan::Encoded { .. },
                Self::Number(Primitive::U8),
            ) => Some(quote! { #crossing::Bytes }),
            _ => None,
        };
        let returned = role.returned::<S>(no_declarations, &question);
        mechanism
            .map(Ok)
            .unwrap_or_else(|| role.way(&plan, returned.as_ref(), rust_type, crossing))
            .map(Some)
    }
}

impl GenericBuiltin {
    fn all() -> impl Iterator<Item = Self> {
        [
            Self::Vec,
            Self::Option,
            Self::Slice,
            Self::Result,
            Self::Map(MapKind::Hash),
            Self::Map(MapKind::BTree),
            Self::InternedString,
        ]
        .into_iter()
        .chain((1..=TUPLE_ELEMENTS.len()).map(Self::Tuple))
    }

    fn parameters(&self) -> Vec<Ident> {
        let names: &[&str] = match self {
            Self::Vec | Self::Slice => &["Element"],
            Self::Option => &["Value"],
            Self::Result => &["Success", "Error"],
            Self::Map(_) => &["Key", "Value"],
            Self::Tuple(arity) => &TUPLE_ELEMENTS[..*arity],
            Self::InternedString => &["Pool"],
        };
        names.iter().map(|name| format_ident!("{name}")).collect()
    }

    fn rust_type(&self, root: &TokenStream) -> TokenStream {
        let parameters = self.parameters();
        match self {
            Self::Vec => quote! { ::std::vec::Vec<#(#parameters)*> },
            Self::Option => quote! { ::core::option::Option<#(#parameters)*> },
            Self::Slice => quote! { [#(#parameters)*] },
            Self::Result => quote! { ::core::result::Result<#(#parameters),*> },
            Self::Map(MapKind::Hash) => quote! { ::std::collections::HashMap<#(#parameters),*> },
            Self::Map(MapKind::BTree) => quote! { ::std::collections::BTreeMap<#(#parameters),*> },
            Self::Tuple(_) => quote! { (#(#parameters,)*) },
            Self::InternedString => {
                quote! { #root::InternedString<#(#parameters)*> }
            }
        }
    }

    fn type_expr(&self, element: &TypeExpr) -> TypeExpr {
        let element = Box::new(element.clone());
        match self {
            Self::Vec => TypeExpr::Vec(element),
            Self::Option => TypeExpr::Option(element),
            Self::Slice => TypeExpr::Slice(element),
            Self::Result => TypeExpr::Result {
                ok: element.clone(),
                err: element,
            },
            Self::Map(kind) => TypeExpr::Map {
                kind: *kind,
                key: element.clone(),
                value: element,
            },
            Self::Tuple(arity) => TypeExpr::Tuple(vec![*element; *arity]),
            Self::InternedString => TypeExpr::InternedString {
                path: Path::single("InternedString"),
                pool_id: "Pool".to_owned(),
                pool: Path::single("Pool"),
                static_values: Vec::new(),
            },
        }
    }

    fn roles(&self) -> &'static [Role] {
        match self {
            Self::Slice => &[Role::ByRef, Role::ByMut],
            _ => &Role::ALL,
        }
    }

    fn element_role(&self, role: Role) -> Option<Role> {
        match (self, role) {
            (Self::Vec, Role::Itself) => Some(Role::InSequence),
            (Self::Option, Role::Itself) => Some(Role::InOption),
            (Self::Slice, Role::ByRef) => Some(Role::InSlice),
            (Self::Slice, Role::ByMut) => Some(Role::InSliceMut),
            _ => None,
        }
    }

    fn impls(
        &self,
        no_declarations: &SourceContract,
        leaves: &[TypeExpr],
        root: &TokenStream,
    ) -> Result<TokenStream, String> {
        let rust_type = self.rust_type(root);
        let parameters = self.parameters();
        let crossing = quote! { #root::crossing };
        self.roles()
            .iter()
            .map(|role| {
                let crosses = role.trait_path(&crossing);
                let rendered = match self.element_role(*role) {
                    Some(element_role) => {
                        let element = &parameters[0];
                        let element_crosses = element_role.trait_path(&crossing);
                        Some(HomedWay {
                            home: quote! { Home },
                            home_parameters: vec![format_ident!("Home")],
                            way: quote! { <#element as #element_crosses<Home>>::As },
                            bounds: quote! { #element: #element_crosses<Home> },
                        })
                    }
                    None => self.encoded_way(no_declarations, *role, &rust_type, leaves, root)?,
                };
                Ok(rendered.map(
                    |HomedWay {
                         home,
                         home_parameters,
                         way,
                         bounds,
                     }| {
                        quote! {
                            impl<#(#parameters,)* #(#home_parameters),*> #crosses<#home> for #rust_type
                            where
                                #bounds
                            {
                                type As = #way;
                            }
                        }
                    },
                ))
            })
            .filter_map(Result::transpose)
            .chain(self.stream(no_declarations, &rust_type, leaves, root).transpose())
            .collect()
    }

    fn stream(
        &self,
        no_declarations: &SourceContract,
        rust_type: &TokenStream,
        leaves: &[TypeExpr],
        root: &TokenStream,
    ) -> Result<Option<TokenStream>, String> {
        let streamed = leaves
            .iter()
            .flat_map(|leaf| {
                let item = self.type_expr(leaf);
                [
                    lower_stream_item::<Native>(no_declarations, &item)
                        .map(|plan| matches!(plan, StreamItemPlan::Encoded { .. })),
                    lower_stream_item::<Wasm32>(no_declarations, &item)
                        .map(|plan| matches!(plan, StreamItemPlan::Encoded { .. })),
                ]
            })
            .collect::<Vec<_>>();
        if !encoded_whatever_it_holds(&streamed, || {
            format!(
                "BoltFFI expects a stream of `{rust_type}` to cross encoded whatever it holds, but its plan depends on what it holds"
            )
        })? {
            return Ok(None);
        }
        let parameters = self.parameters();
        let crossing = quote! { #root::crossing };
        let wire = quote! { #root::wire };
        Ok(Some(quote! {
            impl<#(#parameters,)* Home> #crossing::CrossesInStream<Home> for #rust_type
            where
                #rust_type: #wire::WireEncode<Home> + #wire::WireDecode<Home>
            {
                type As = #crossing::Encoded<#rust_type, Home>;
            }
        }))
    }

    fn encoded_way(
        &self,
        no_declarations: &SourceContract,
        role: Role,
        rust_type: &TokenStream,
        leaves: &[TypeExpr],
        root: &TokenStream,
    ) -> Result<Option<HomedWay>, String> {
        let answers = leaves
            .iter()
            .flat_map(|leaf| {
                let (question, receive) = role.question(&self.type_expr(leaf));
                [
                    lower_param::<Native>(no_declarations, &[], &question, receive)
                        .map(|plan| is_encoded(&plan)),
                    lower_param::<Wasm32>(no_declarations, &[], &question, receive)
                        .map(|plan| is_encoded(&plan)),
                ]
            })
            .collect::<Vec<_>>();
        if !encoded_whatever_it_holds(&answers, || {
            format!(
                "BoltFFI expects `{rust_type}` to cross encoded as a `{}` whatever it holds, but its plan depends on what it holds",
                role.crosses()
            )
        })? {
            return Ok(None);
        }
        let crossing = quote! { #root::crossing };
        let wire = quote! { #root::wire };
        Ok(Some(match (self, role) {
            (Self::Result, Role::Itself) => HomedWay {
                home: quote! { (Home, (SuccessHome, ErrorHome)) },
                home_parameters: vec![
                    format_ident!("Home"),
                    format_ident!("SuccessHome"),
                    format_ident!("ErrorHome"),
                ],
                way: quote! {
                    #crossing::Fallible<
                        Success,
                        Error,
                        <Success as #crossing::Crosses<Home>>::As,
                        (SuccessHome, ErrorHome),
                    >
                },
                bounds: quote! {
                    Success: #crossing::Crosses<Home>
                        + #wire::WireEncode<SuccessHome>
                        + #wire::WireDecode<SuccessHome>,
                    Error: #wire::WireEncode<ErrorHome> + #wire::WireDecode<ErrorHome>,
                },
            },
            _ => HomedWay {
                home: quote! { Home },
                home_parameters: vec![format_ident!("Home")],
                way: role.encoded_way(rust_type, &crossing, &quote! { Home }),
                bounds: quote! { #rust_type: #wire::WireEncode<Home> + #wire::WireDecode<Home> },
            },
        }))
    }
}

struct HomedWay {
    home: TokenStream,
    home_parameters: Vec<Ident>,
    way: TokenStream,
    bounds: TokenStream,
}

fn moves_through_runtime_wire<S: SurfaceLower>(plan: &ParamPlan<S, IntoRust>) -> bool {
    match plan {
        ParamPlan::Encoded { codec, .. } => require_runtime_wire(codec.root()).is_ok(),
        ParamPlan::Direct { .. }
        | ParamPlan::Handle { .. }
        | ParamPlan::ScalarOption { .. }
        | ParamPlan::DirectVec { .. }
        | ParamPlan::Custom { .. } => true,
    }
}

fn stream_way<S: SurfaceLower>(
    plan: &StreamItemPlan<S>,
    rust_type: &TokenStream,
    crossing: &TokenStream,
) -> TokenStream {
    match plan {
        StreamItemPlan::Direct { ty, .. } => direct_way(ty, rust_type, crossing),
        StreamItemPlan::Encoded { .. } => quote! { #crossing::Encoded<#rust_type, ()> },
    }
}

fn declared_stream_way<S: SurfaceLower>(
    plan: &ParamPlan<S, IntoRust>,
    rust_type: &TokenStream,
    crossing: &TokenStream,
) -> Option<TokenStream> {
    match plan {
        ParamPlan::Direct { ty, .. } => Some(direct_way(ty, rust_type, crossing)),
        ParamPlan::Encoded { .. } => Some(quote! { #crossing::Encoded<#rust_type, ()> }),
        ParamPlan::Handle { .. }
        | ParamPlan::ScalarOption { .. }
        | ParamPlan::DirectVec { .. }
        | ParamPlan::Custom { .. } => None,
    }
}

fn direct_way(
    ty: &DirectValueType,
    rust_type: &TokenStream,
    crossing: &TokenStream,
) -> TokenStream {
    match ty {
        DirectValueType::Primitive(_) => quote! { #crossing::Direct<#rust_type> },
        DirectValueType::Record(_) => quote! { #crossing::DirectRecord<#rust_type> },
        DirectValueType::Enum(_) => quote! { #crossing::DirectEnum<#rust_type> },
    }
}

fn encoded_whatever_it_holds<Unlowered>(
    answers: &[Result<bool, Unlowered>],
    depends: impl FnOnce() -> String,
) -> Result<bool, String> {
    if answers.iter().all(Result::is_err) {
        return Ok(false);
    }
    match answers.iter().all(|answer| matches!(answer, Ok(true))) {
        true => Ok(true),
        false => Err(depends()),
    }
}

fn is_encoded<S: SurfaceLower>(plan: &ParamPlan<S, IntoRust>) -> bool {
    matches!(plan, ParamPlan::Encoded { .. })
}

fn surface_impls(
    crosses: &TokenStream,
    rust_type: &TokenStream,
    native: Option<TokenStream>,
    wasm32: Option<TokenStream>,
) -> TokenStream {
    let rendered = |way: &TokenStream| {
        quote! {
            impl #crosses<()> for #rust_type {
                type As = #way;
            }
        }
    };
    match (native, wasm32) {
        (Some(native), Some(wasm32)) if native.to_string() == wasm32.to_string() => {
            rendered(&native)
        }
        (native, wasm32) => {
            let native = native.as_ref().map(rendered);
            let wasm32 = wasm32.as_ref().map(rendered);
            quote! {
                #[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))]
                const _: () = {
                    #native
                };
                #[cfg(all(target_arch = "wasm32", not(target_os = "wasi")))]
                const _: () = {
                    #wasm32
                };
            }
        }
    }
}

pub fn builtin_impls(root: &TokenStream) -> TokenStream {
    let no_declarations = SourceContract::new(PackageInfo::new("boltffi_core", None));
    let leaves = Builtin::all()
        .filter(|builtin| !matches!(builtin, Builtin::Str | Builtin::Unit))
        .map(|builtin| builtin.type_expr())
        .collect::<Vec<_>>();
    let builtins = Builtin::all()
        .map(|builtin| builtin.impls(&no_declarations, root))
        .collect::<Result<TokenStream, String>>();
    let generics = GenericBuiltin::all()
        .map(|generic| generic.impls(&no_declarations, &leaves, root))
        .collect::<Result<TokenStream, String>>();
    match (builtins, generics) {
        (Ok(builtins), Ok(generics)) => quote! {
            #builtins
            #generics
        },
        (Err(message), _) | (_, Err(message)) => quote! { ::core::compile_error!(#message); },
    }
}

pub fn encoded_roles(rust_type: &TokenStream, home: &TokenStream) -> TokenStream {
    let facade = capture::facade();
    let crossing = quote! { #facade::__private::crossing };
    let roles = Role::ALL
        .into_iter()
        .filter(|role| *role != Role::Itself)
        .map(|role| {
            let crosses = role.trait_path(&crossing);
            let way = role.encoded_way(rust_type, &crossing, home);
            quote! {
                impl #crosses<#home> for #rust_type {
                    type As = #way;
                }
            }
        });
    quote! {
        #(#roles)*

        impl #crossing::CrossesInStream<#home> for #rust_type {
            type As = #crossing::Encoded<#rust_type, #home>;
        }
    }
}

pub fn declared_impls<S: SurfaceLower>(
    contract: &SourceContract,
    subject: &TypeExpr,
    name: &SourceName,
) -> Result<TokenStream, Error> {
    let rust_type =
        names::source(name, "declared type name is not a Rust identifier")?.to_token_stream();
    let facade = capture::facade();
    let crossing = quote! { #facade::__private::crossing };
    let decided = DecidedWay {
        subject,
        rust_type: &rust_type,
        crossing: &crossing,
    };
    let roles = Role::ALL
        .into_iter()
        .filter_map(|role| {
            let (question, receive) = role.question(subject);
            let returned = role.returned::<S>(contract, &question);
            let crosses = role.trait_path(&crossing);
            decided
                .way(role.crosses(), |decisions| {
                    lower_param::<S>(contract, decisions, &question, receive)
                        .ok()
                        .filter(moves_through_runtime_wire)
                        .map(|plan| {
                            role.way(&plan, returned.as_ref(), &rust_type, &crossing)
                                .map_err(Error::UnmatchedCrossing)
                        })
                        .transpose()
                })
                .map(|chosen| chosen.map(|way| decided.implemented(&crosses, &way)))
        })
        .collect::<Result<TokenStream, Error>>()?;
    let stream_crosses = quote! { #crossing::CrossesInStream };
    let stream = decided
        .way("CrossesInStream", |decisions| {
            Ok(
                lower_param::<S>(contract, decisions, subject, Receive::ByValue)
                    .ok()
                    .and_then(|plan| declared_stream_way(&plan, &rust_type, &crossing)),
            )
        })
        .transpose()?
        .map(|way| decided.implemented(&stream_crosses, &way));
    let declaration = match subject {
        TypeExpr::Record { .. } | TypeExpr::Enum { .. } => quote! {
            impl #facade::__private::ClassifiedCallbackError for #rust_type {}
            impl #facade::__private::DeclaredData for #rust_type {}
        },
        _ => TokenStream::new(),
    };
    Ok(quote! {
        #roles
        #stream
        #declaration
    })
}

struct DecidedWay<'subject> {
    subject: &'subject TypeExpr,
    rust_type: &'subject TokenStream,
    crossing: &'subject TokenStream,
}

impl DecidedWay<'_> {
    fn way(
        &self,
        crosses: impl Display,
        way: impl Fn(&[(RecordId, RecordCrossing)]) -> Result<Option<TokenStream>, Error>,
    ) -> Option<Result<TokenStream, Error>> {
        let rust_type = self.rust_type;
        let crossing = self.crossing;
        let TypeExpr::Record { id, .. } = self.subject else {
            return way(&[]).transpose();
        };
        match (
            way(&[(id.clone(), RecordCrossing::Memory)]),
            way(&[(id.clone(), RecordCrossing::Encoded)]),
        ) {
            (Err(error), _) | (_, Err(error)) => Some(Err(error)),
            (Ok(None), Ok(None)) => None,
            (Ok(None), Ok(Some(encoded))) => Some(Ok(encoded)),
            (Ok(Some(in_memory)), Ok(Some(encoded)))
                if in_memory.to_string() == encoded.to_string() =>
            {
                Some(Ok(in_memory))
            }
            (Ok(Some(in_memory)), Ok(Some(encoded))) => Some(Ok(quote! {
                <#crossing::Decided<{
                    <#rust_type as #crossing::DeclaredRecord>::CROSSES_AS_MEMORY
                }> as #crossing::Choose<#in_memory, #encoded>>::Way
            })),
            (Ok(_), Ok(_)) => Some(Err(Error::UnmatchedCrossing(format!(
                "`{rust_type}` crosses as a `{crosses}` only in one of the ways a record can cross"
            )))),
        }
    }

    fn implemented(&self, crosses: &TokenStream, way: &TokenStream) -> TokenStream {
        let rust_type = self.rust_type;
        quote! {
            impl #crosses<#rust_type> for #rust_type {
                type As = #way;
            }
        }
    }
}

pub fn record_repr(record: &RecordDef) -> TokenStream {
    let facade = capture::facade();
    let crossing = quote! { #facade::__private::crossing };
    let items = record.repr.items.iter().map(|item| match item {
        ReprItem::C => quote! { #crossing::Repr::C },
        ReprItem::Align(bytes) => {
            let bytes = u64::from(*bytes);
            quote! { #crossing::Repr::Align(#bytes) }
        }
        ReprItem::Packed(bytes) => {
            let bytes = u64::from(bytes.unwrap_or(1));
            quote! { #crossing::Repr::Packed(#bytes) }
        }
        ReprItem::Transparent | ReprItem::Primitive(_) | ReprItem::Other(_) => {
            quote! { #crossing::Repr::Other }
        }
    });
    quote! { &[#(#items),*] }
}

pub fn record_fields(record: &RecordDef) -> Result<TokenStream, Error> {
    let facade = capture::facade();
    let fields = record
        .fields
        .iter()
        .map(|field| {
            let leaf = matches!(
                field.type_expr,
                TypeExpr::Primitive(_)
                    | TypeExpr::Record { .. }
                    | TypeExpr::Enum { .. }
                    | TypeExpr::Class { .. }
                    | TypeExpr::Custom { .. }
            );
            if !leaf {
                return Ok(quote! { ::core::option::Option::None });
            }
            let written = rust_api::TypeTokens::new(&field.type_expr)?.into_type();
            Ok(quote! { <#written as #facade::__private::capture::TypeDesc<_>>::FIELD })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    Ok(quote! { &[#(#fields),*] })
}
