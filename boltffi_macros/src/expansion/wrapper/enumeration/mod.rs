use boltffi_ast::{EnumDef, FieldDef, TypeExpr, VariantDef, VariantPayload};
use boltffi_binding::{CStyleEnumDecl, DataEnumDecl, DataVariantDecl, EncodedFieldDecl, EnumDecl};
use proc_macro2::TokenStream;
use quote::quote;
use syn::{Ident, Type};

use crate::expansion::{
    contract::{DeclarationPair, Expansion},
    error::Error,
    rust_api,
    wrapper::{self, export::Export, names, target::Target},
};

pub struct Enumeration<'expansion, 'lowered, S: boltffi_binding::SurfaceLower> {
    pair: DeclarationPair<'lowered, EnumDef, EnumDecl<S>>,
    expansion: &'expansion Expansion<'lowered, S>,
}

#[derive(Clone, Copy)]
struct CStyle<'lowered, S: boltffi_binding::SurfaceLower> {
    source: &'lowered EnumDef,
    binding: &'lowered CStyleEnumDecl<S>,
}

#[derive(Clone, Copy)]
struct Data<'lowered, S: boltffi_binding::SurfaceLower> {
    source: &'lowered EnumDef,
    binding: &'lowered DataEnumDecl<S>,
}

impl<'expansion, 'lowered, S: boltffi_binding::SurfaceLower> Enumeration<'expansion, 'lowered, S> {
    pub fn new(
        pair: DeclarationPair<'lowered, EnumDef, EnumDecl<S>>,
        expansion: &'expansion Expansion<'lowered, S>,
    ) -> Self {
        Self { pair, expansion }
    }

    pub fn render_runtime(self) -> Result<TokenStream, Error> {
        match self.pair.binding() {
            EnumDecl::CStyle(binding) => CStyle {
                source: self.pair.source(),
                binding,
            }
            .runtime(),
            EnumDecl::Data(binding) => Data {
                source: self.pair.source(),
                binding: binding.as_ref(),
            }
            .runtime(),
        }
    }
}

impl<'expansion, 'lowered, S: Target> Enumeration<'expansion, 'lowered, S> {
    pub fn render_exports(self, rust_type: Type) -> Result<TokenStream, Error> {
        let (initializers, methods) = match self.pair.binding() {
            EnumDecl::CStyle(binding) => (binding.initializers(), binding.methods()),
            EnumDecl::Data(binding) => (binding.initializers(), binding.methods()),
        };
        Export::associated(
            rust_api::CallableOwner::Enum(self.pair.source()),
            rust_type,
            initializers,
            methods,
            self.expansion,
        )
    }
}

impl<'lowered, S: boltffi_binding::SurfaceLower> CStyle<'lowered, S> {
    fn runtime(self) -> Result<TokenStream, Error> {
        let enumeration = names::source(
            &self.source.name,
            "source enum name is not a Rust identifier",
        )?;
        let repr = wrapper::type_ref::primitive(self.binding.repr().primitive());
        let variants = self
            .source
            .variants
            .iter()
            .map(|source| {
                names::source(
                    &source.name,
                    "source enum variant name is not a Rust identifier",
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        let crossing = quote! { ::boltffi::__private::crossing };
        let wire = quote! { ::boltffi::__private::wire };
        let discriminant = quote! { <Self as #crossing::Discriminated>::discriminant(self) };
        Ok(quote! {
            unsafe impl #crossing::Discriminated for #enumeration {
                type Discriminant = #repr;

                fn discriminant(&self) -> #repr {
                    match self {
                        #(#enumeration::#variants => #enumeration::#variants as #repr,)*
                    }
                }

                fn from_discriminant(discriminant: #repr) -> ::core::option::Option<Self> {
                    match discriminant {
                        #(
                            value if value == #enumeration::#variants as #repr => {
                                ::core::option::Option::Some(#enumeration::#variants)
                            }
                        )*
                        _ => ::core::option::Option::None,
                    }
                }
            }

            impl #wire::WireEncode for #enumeration {
                fn is_fixed_size() -> bool {
                    <#repr as #wire::WireEncode<_>>::is_fixed_size()
                }

                fn fixed_size() -> Option<usize> {
                    <#repr as #wire::WireEncode<_>>::fixed_size()
                }

                fn wire_size(&self) -> usize {
                    <#repr as #wire::WireEncode<_>>::wire_size(&#discriminant)
                }

                fn encode_to(&self, buffer: &mut [u8]) -> usize {
                    <#repr as #wire::WireEncode<_>>::encode_to(&#discriminant, buffer)
                }
            }

            impl #wire::WireDecode for #enumeration {
                fn decode_from(buffer: &[u8]) -> #wire::DecodeResult<Self> {
                    let (value, used) = <#repr as #wire::WireDecode<_>>::decode_from(buffer)?;
                    <Self as #crossing::Discriminated>::from_discriminant(value)
                        .map(|value| (value, used))
                        .ok_or(#wire::DecodeError::InvalidValue(
                            #wire::InvalidWireValue::EnumTag,
                        ))
                }
            }
        })
    }
}

impl<'lowered, S: boltffi_binding::SurfaceLower> Data<'lowered, S> {
    fn runtime(self) -> Result<TokenStream, Error> {
        let enumeration = names::source(
            &self.source.name,
            "source enum name is not a Rust identifier",
        )?;
        let arms = self
            .variants()
            .iter()
            .map(|variant| variant.arms(&enumeration))
            .collect::<Result<Vec<_>, _>>()?;
        let wire_size_arms = arms.iter().map(|(wire_size, _, _)| wire_size);
        let encode_arms = arms.iter().map(|(_, encode, _)| encode);
        let decode_arms = arms.iter().map(|(_, _, decode)| decode);
        Ok(quote! {
            impl ::boltffi::__private::wire::WireEncode for #enumeration {
                fn is_fixed_size() -> bool {
                    false
                }

                fn fixed_size() -> Option<usize> {
                    None
                }

                fn wire_size(&self) -> usize {
                    match self {
                        #(#wire_size_arms,)*
                    }
                }

                fn encode_to(&self, buffer: &mut [u8]) -> usize {
                    match self {
                        #(#encode_arms,)*
                    }
                }
            }

            impl ::boltffi::__private::wire::WireDecode for #enumeration {
                fn decode_from(buffer: &[u8]) -> ::boltffi::__private::wire::DecodeResult<Self> {
                    let tag_bytes: [u8; 4] = buffer
                        .get(0..4)
                        .ok_or(::boltffi::__private::wire::DecodeError::BufferTooSmall)?
                        .try_into()
                        .map_err(|_| ::boltffi::__private::wire::DecodeError::BufferTooSmall)?;
                    let tag = i32::from_le_bytes(tag_bytes);
                    match tag {
                        #(#decode_arms,)*
                        _ => Err(::boltffi::__private::wire::DecodeError::InvalidValue(
                            ::boltffi::__private::wire::InvalidWireValue::EnumTag
                        )),
                    }
                }
            }


        })
    }

    fn variants(&self) -> Vec<DataVariant<'lowered>> {
        self.source
            .variants
            .iter()
            .zip(self.binding.variants())
            .map(|(source, binding)| DataVariant {
                source,
                binding,
                fields: DataVariant::fields(source, binding),
            })
            .collect()
    }
}

struct DataVariant<'lowered> {
    source: &'lowered VariantDef,
    binding: &'lowered DataVariantDecl,
    fields: Vec<DataField<'lowered>>,
}

struct DataField<'lowered> {
    source: FieldSource<'lowered>,
    binding: &'lowered EncodedFieldDecl,
}

struct DataFieldTokens {
    binding: Ident,
    wire_size: TokenStream,
    encode_to: TokenStream,
    decode_from: TokenStream,
}

#[derive(Clone, Copy)]
enum FieldSource<'lowered> {
    Tuple {
        index: usize,
        type_expr: &'lowered TypeExpr,
    },
    Struct(&'lowered FieldDef),
}

impl<'lowered> DataVariant<'lowered> {
    fn arms(&self, enumeration: &Ident) -> Result<(TokenStream, TokenStream, TokenStream), Error> {
        let variant = names::source(
            &self.source.name,
            "source enum variant name is not a Rust identifier",
        )?;
        let tag = self.tag()?;
        let fields = self
            .fields
            .iter()
            .map(DataField::tokens)
            .collect::<Result<Vec<_>, _>>()?;
        let bindings = fields.iter().map(|field| &field.binding);
        let wire_sizes = fields.iter().map(|field| &field.wire_size);
        let encoders = fields.iter().map(|field| &field.encode_to);
        let decoders = fields.iter().map(|field| &field.decode_from);
        let shape = match &self.source.payload {
            VariantPayload::Unit => quote! { #enumeration::#variant },
            VariantPayload::Tuple(_) => quote! { #enumeration::#variant(#(#bindings),*) },
            VariantPayload::Struct(_) => quote! { #enumeration::#variant { #(#bindings),* } },
        };
        let mutable = (!fields.is_empty()).then(|| quote! { mut });
        Ok((
            quote! { #shape => 4usize #(+ #wire_sizes)* },
            quote! {
                #shape => {
                    buffer[0..4].copy_from_slice(&(#tag as i32).to_le_bytes());
                    let #mutable __boltffi_offset = 4usize;
                    #(#encoders)*
                    __boltffi_offset
                }
            },
            quote! {
                #tag => {
                    let #mutable __boltffi_offset = 4usize;
                    #(#decoders)*
                    Ok((#shape, __boltffi_offset))
                }
            },
        ))
    }

    fn tag(&self) -> Result<i32, Error> {
        i32::try_from(self.binding.tag().get())
            .map_err(|_| Error::UnsupportedExpansion("data enum tag overflow"))
    }

    fn fields(
        source: &'lowered VariantDef,
        binding: &'lowered DataVariantDecl,
    ) -> Vec<DataField<'lowered>> {
        let sources = match &source.payload {
            VariantPayload::Unit => Vec::new(),
            VariantPayload::Tuple(types) => types
                .iter()
                .enumerate()
                .map(|(index, type_expr)| FieldSource::Tuple { index, type_expr })
                .collect(),
            VariantPayload::Struct(fields) => fields.iter().map(FieldSource::Struct).collect(),
        };
        sources
            .into_iter()
            .zip(binding.payload().fields())
            .map(|(source, binding)| DataField { source, binding })
            .collect()
    }
}

impl<'lowered> DataField<'lowered> {
    fn tokens(&self) -> Result<DataFieldTokens, Error> {
        let binding = self.source.binding()?;
        let used = names::derived(&binding, "used");
        let rust_type = rust_api::TypeTokens::new(self.source.type_expr())?.into_type();
        wrapper::encoded::require_runtime_wire(self.binding.codec().write().root())?;
        rust_api::IncomingEncodedType::new(self.source.type_expr()).require_supported()?;
        let wire = quote! { ::boltffi::__private::wire };
        Ok(DataFieldTokens {
            wire_size: quote! {
                #wire::WireEncode::<_>::wire_size(#binding)
            },
            encode_to: quote! {
                __boltffi_offset += #wire::WireEncode::<_>::encode_to(
                    #binding,
                    &mut buffer[__boltffi_offset..]
                );
            },
            decode_from: quote! {
                let (#binding, #used) = <#rust_type as #wire::WireDecode<_>>::decode_from(
                    &buffer[__boltffi_offset..]
                )?;
                __boltffi_offset += #used;
            },
            binding,
        })
    }
}

impl<'lowered> FieldSource<'lowered> {
    fn binding(self) -> Result<Ident, Error> {
        match self {
            Self::Tuple { index, .. } => Ok(names::indexed("payload", index)),
            Self::Struct(field) => names::source(
                &field.name,
                "source enum payload field name is not a Rust identifier",
            ),
        }
    }

    fn type_expr(self) -> &'lowered TypeExpr {
        match self {
            Self::Tuple { type_expr, .. } => type_expr,
            Self::Struct(field) => &field.type_expr,
        }
    }
}
