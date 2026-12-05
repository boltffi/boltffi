use proc_macro2::TokenStream;
use quote::quote;
use syn::Type;

use crate::expansion::crossing::encoded_roles;

pub fn tokens(custom: &Type, repr: &Type) -> TokenStream {
    let crossing = quote! { ::boltffi::__private::crossing };
    let wire = quote! { ::boltffi::__private::wire };
    let tag = quote! { crate::BoltffiScaffolding };
    let encoded_roles = encoded_roles(&quote! { #custom }, &tag);
    let conversions = quote! { ::boltffi::__private::CustomType<#tag> };
    let repr_way = quote! { <#repr as #crossing::Crosses<ReprHome>>::As };
    let way = quote! { #crossing::CustomWayOf<#custom, #tag, #repr_way> };
    let way_bounds = quote! {
        #repr: #crossing::Crosses<ReprHome>,
        #repr_way: #crossing::Representation,
        <#repr_way as #crossing::Representation>::Custom: #crossing::Choose<
            #crossing::Converted<#custom, #tag, #repr_way>,
            #crossing::Encoded<#custom, #tag>,
        >,
        #way: #crossing::Crossing<Value = #custom>,
    };
    quote! {
        impl #wire::WireEncode<#tag> for #custom {
            fn wire_size(&self) -> usize {
                #wire::WireEncode::<_>::wire_size(
                    &<#custom as #conversions>::into_ffi(self),
                )
            }

            fn encode_to(&self, buffer: &mut [u8]) -> usize {
                #wire::WireEncode::<_>::encode_to(
                    &<#custom as #conversions>::into_ffi(self),
                    buffer,
                )
            }

            fn into_wire_bytes(self) -> ::std::vec::Vec<u8> {
                #wire::WireEncode::<_>::into_wire_bytes(
                    <#custom as #conversions>::into_ffi(&self),
                )
            }
        }

        impl #wire::WireDecode<#tag> for #custom {
            fn decode_from(buffer: &[u8]) -> #wire::DecodeResult<Self> {
                let (repr, used) = <#repr as #wire::WireDecode<_>>::decode_from(buffer)?;
                <#custom as #conversions>::try_from_ffi(repr)
                    .map(|custom| (custom, used))
                    .map_err(|_| {
                        #wire::DecodeError::InvalidValue(
                            #wire::InvalidWireValue::CustomConversion,
                        )
                    })
            }
        }

        impl<ReprHome> #crossing::Crosses<crate::__BoltffiCustom<ReprHome>> for #custom
        where
            #way_bounds
        {
            type As = #way;
        }

        #encoded_roles
    }
}
