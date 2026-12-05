use boltffi_ast::{FieldDef, RecordDef, ReprItem};
use boltffi_binding::{CanonicalName, EncodedFieldDecl, FieldKey, RecordDecl, SourcePosition};
use proc_macro2::TokenStream;
use quote::quote;
use syn::Type;

use crate::expansion::{
    contract::{DeclarationPair, Expansion},
    crossing::{record_fields, record_repr},
    error::Error,
    rust_api,
    wrapper::{
        encoded,
        export::{Export, ExportSurface},
        names,
    },
};

pub struct Record<'expansion, 'lowered, S: boltffi_binding::SurfaceLower> {
    pair: DeclarationPair<'lowered, RecordDef, RecordDecl<S>>,
    expansion: &'expansion Expansion<'lowered, S>,
}

struct EncodedField<'lowered> {
    source: &'lowered FieldDef,
    binding: &'lowered EncodedFieldDecl,
}

impl<'expansion, 'lowered, S: boltffi_binding::SurfaceLower> Record<'expansion, 'lowered, S> {
    pub fn new(
        pair: DeclarationPair<'lowered, RecordDef, RecordDecl<S>>,
        expansion: &'expansion Expansion<'lowered, S>,
    ) -> Self {
        Self { pair, expansion }
    }

    pub fn render_runtime(self) -> Result<TokenStream, Error> {
        self.require_supported_fields()?;
        let source = self.pair.source();
        let record = names::source(&source.name, "source record name is not a Rust identifier")?;
        let crossing = quote! { ::boltffi::__private::crossing };
        let wire = quote! { ::boltffi::__private::wire };
        let repr = record_repr(source);
        let field_layouts = record_fields(source)?;
        let packed = source
            .repr
            .items
            .iter()
            .any(|item| matches!(item, ReprItem::Packed(_)))
            .then(|| {
                quote! {
                    const _: () = ::core::assert!(
                        <#record as #crossing::DeclaredRecord>::CROSSES_AS_MEMORY,
                        "#[data] supports repr(packed) only when packing leaves the repr(C) layout unchanged; remove the packed modifier"
                    );
                }
            });
        let field_idents = source
            .fields
            .iter()
            .map(|field| names::source(&field.name, "source field name is not a Rust identifier"))
            .collect::<Result<Vec<_>, Error>>()?;
        let field_types = source
            .fields
            .iter()
            .map(|field| {
                rust_api::IncomingEncodedType::new(&field.type_expr).require_supported()?;
                Ok(rust_api::TypeTokens::new(&field.type_expr)?.into_type())
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let decoded_lengths = field_idents
            .iter()
            .map(|field| names::derived(field, "used"))
            .collect::<Vec<_>>();
        let field_positions = 0..field_idents.len();
        let declared = quote! { <#record as #crossing::DeclaredRecord> };
        Ok(quote! {
            unsafe impl #crossing::DeclaredRecord for #record {
                const REPR: &'static [#crossing::Repr] = #repr;
                const FIELDS: &'static [::core::option::Option<#crossing::FieldLayout>] =
                    #field_layouts;
            }

            const _: () = {
                fn copied<Record, Decision: #crossing::Copied<Record>>() {}
                let _ = copied::<#record, #crossing::Decided<{ #declared::CROSSES_AS_MEMORY }>>;
            };

            #packed

            const _: () = if let ::core::option::Option::Some(memory) = #declared::MEMORY {
                ::core::assert!(
                    ::core::mem::size_of::<#record>() as u64 == memory.size(),
                    "BoltFFI: the record's memory is not the size foreign code reads"
                );
                ::core::assert!(
                    memory.alignment() % ::core::mem::align_of::<#record>() as u64 == 0,
                    "BoltFFI: the record's memory is not aligned the way foreign code reads it"
                );
                #(
                    ::core::assert!(
                        ::core::matches!(
                            memory.offset(#field_positions),
                            ::core::option::Option::Some(offset)
                                if offset == ::core::mem::offset_of!(#record, #field_idents) as u64
                        ),
                        "BoltFFI: a field of the record is not where foreign code reads it"
                    );
                )*
            };

            impl #wire::WireEncode for #record {
                const ENCODING_KIND: #wire::WireEncodingKind = if #declared::CROSSES_AS_MEMORY {
                    #wire::WireEncodingKind::Blittable
                } else {
                    #wire::WireEncodingKind::General
                };

                fn is_fixed_size() -> bool {
                    #declared::CROSSES_AS_MEMORY
                        || (true #(&& <#field_types as #wire::WireEncode<_>>::is_fixed_size())*)
                }

                fn fixed_size() -> Option<usize> {
                    if #declared::CROSSES_AS_MEMORY {
                        return Some(::core::mem::size_of::<Self>());
                    }
                    <Self as #wire::WireEncode>::is_fixed_size().then(|| {
                        0 #(+ <#field_types as #wire::WireEncode<_>>::fixed_size().unwrap_or(0))*
                    })
                }

                fn wire_size(&self) -> usize {
                    <Self as #wire::WireEncode>::fixed_size().unwrap_or_else(|| {
                        0 #(+ #wire::WireEncode::<_>::wire_size(&self.#field_idents))*
                    })
                }

                fn encode_to(&self, buffer: &mut [u8]) -> usize {
                    if #declared::CROSSES_AS_MEMORY {
                        return #declared::encode_memory(self, buffer);
                    }
                    let mut __boltffi_offset = 0usize;
                    #(
                        __boltffi_offset += #wire::WireEncode::<_>::encode_to(
                            &self.#field_idents,
                            &mut buffer[__boltffi_offset..]
                        );
                    )*
                    __boltffi_offset
                }
            }

            impl #wire::WireDecode for #record {
                fn decode_from(buffer: &[u8]) -> #wire::DecodeResult<Self> {
                    if #declared::CROSSES_AS_MEMORY {
                        return #declared::decode_memory(buffer)
                            .map(|record| (record, ::core::mem::size_of::<Self>()))
                            .ok_or(#wire::DecodeError::BufferTooSmall);
                    }
                    let mut __boltffi_offset = 0usize;
                    #(
                        let (#field_idents, #decoded_lengths) =
                            <#field_types as #wire::WireDecode<_>>::decode_from(
                                &buffer[__boltffi_offset..]
                            )?;
                        __boltffi_offset += #decoded_lengths;
                    )*
                    Ok((Self { #(#field_idents),* }, __boltffi_offset))
                }
            }
        })
    }

    fn require_supported_fields(&self) -> Result<(), Error> {
        let source = self.pair.source();
        match self.pair.binding() {
            RecordDecl::Direct(_) => Ok(()),
            RecordDecl::Encoded(binding) => {
                if source.fields.len() != binding.fields().len() {
                    return Err(Error::SourceSyntaxMismatch(
                        "source and binding record field counts differ",
                    ));
                }
                source
                    .fields
                    .iter()
                    .zip(binding.fields())
                    .enumerate()
                    .try_for_each(|(position, (source, binding))| {
                        EncodedField { source, binding }
                            .require_supported()
                            .map_err(|error| error.at(SourcePosition::Field(position)))
                    })
            }
        }
    }
}

impl<'expansion, 'lowered, S: ExportSurface> Record<'expansion, 'lowered, S> {
    pub fn render_exports(self, rust_type: Type) -> Result<TokenStream, Error> {
        Export::associated(
            rust_api::CallableOwner::Record(self.pair.source()),
            rust_type,
            self.pair.binding().initializers(),
            self.pair.binding().methods(),
            self.expansion,
        )
    }
}

impl EncodedField<'_> {
    fn require_supported(self) -> Result<(), Error> {
        let expected = FieldKey::Named(CanonicalName::from(&self.source.name));
        if self.binding.key() != &expected {
            return Err(Error::SourceSyntaxMismatch(
                "source and binding record field keys differ",
            ));
        }
        encoded::require_runtime_wire(self.binding.codec().write().root())
    }
}
