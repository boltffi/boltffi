mod crate_check;

macro_rules! timestamp {
    () => {
        r#"
        #[derive(Clone)]
        pub struct Timestamp(i64);
        pub fn timestamp_into_ffi(value: &Timestamp) -> i64 { value.0 }
        pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> { Ok(Timestamp(value)) }
        ::boltffi::custom_type!(
            Timestamp,
            remote = Timestamp,
            repr = i64,
            error = (),
            into_ffi = timestamp_into_ffi,
            try_from_ffi = timestamp_try_from_ffi,
        );
        "#
    };
}
pub(crate) use timestamp;

use boltffi_ast::{PackageInfo, SourceContract};
use boltffi_binding::{Native, Wasm32, lower_with_declarations};
use proc_macro2::TokenStream;
use quote::{ToTokens, quote};

use super::{
    contract::Expansion, error::Error, expander::Expander, wrapper::target::Target as SurfaceTarget,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Target {
    Native,
    Wasm32,
}

pub enum Expect {
    Contains(&'static str),
    Lacks(&'static str),
    Count(&'static str, usize),
    Equals(&'static str),
    Includes(&'static str),
    Order(&'static [&'static str]),
    Rejects(&'static str),
    MatchesNative,
    Compiles,
}

pub struct Case {
    pub name: &'static str,
    pub source: &'static str,
    pub target: Target,
    pub expect: &'static [Expect],
}

pub fn contract(source: &str, package: &str) -> Result<SourceContract, Error> {
    let file = syn::parse_str(source)
        .map_err(|error| Error::message(format!("source does not parse: {error}")))?;
    boltffi_test_source::scan_file(file, PackageInfo::new(package, None))
        .map(boltffi_testing::compiled)
        .map_err(|error| Error::message(format!("source does not scan: {error}")))
}

pub fn declared_ids(contract: &SourceContract) -> Vec<String> {
    contract
        .traits
        .iter()
        .map(|declaration| declaration.id.as_str())
        .chain(
            contract
                .records
                .iter()
                .map(|declaration| declaration.id.as_str()),
        )
        .chain(
            contract
                .enums
                .iter()
                .map(|declaration| declaration.id.as_str()),
        )
        .chain(
            contract
                .classes
                .iter()
                .map(|declaration| declaration.id.as_str()),
        )
        .chain(
            contract
                .streams
                .iter()
                .map(|declaration| declaration.id.as_str()),
        )
        .chain(
            contract
                .constants
                .iter()
                .map(|declaration| declaration.id.as_str()),
        )
        .chain(
            contract
                .functions
                .iter()
                .map(|declaration| declaration.id.as_str()),
        )
        .map(str::to_owned)
        .collect()
}

fn generate<S: SurfaceTarget>(contract: &SourceContract) -> Result<TokenStream, Error> {
    let lowered = lower_with_declarations::<S>(contract)?;
    let expansion = Expansion::new(&lowered);
    let expander = Expander::invocation(contract, declared_ids(contract));
    let records = contract
        .records
        .iter()
        .map(|record| expander.record_runtime(&record.id, &expansion))
        .collect::<Result<Vec<_>, _>>()?;
    let enumerations = contract
        .enums
        .iter()
        .map(|enumeration| expander.enumeration_runtime(&enumeration.id, &expansion))
        .collect::<Result<Vec<_>, _>>()?;
    let surface = expander.surface(&expansion)?;
    Ok(quote! {
        #(#records)*
        #(#enumerations)*
        #surface
    })
}

pub fn expand_contract(contract: &SourceContract, target: Target) -> Result<TokenStream, Error> {
    match target {
        Target::Native => generate::<Native>(contract),
        Target::Wasm32 => generate::<Wasm32>(contract),
    }
}

pub fn check_compiles(target: Target, name: &'static str, code: TokenStream) {
    crate_check::check(
        target,
        vec![(name, {
            let code = crate::capture::with_trait_identities(code);
            quote! { pub mod hand_built { #code } }
        })],
    );
}

pub fn expand(source: &str, target: Target) -> Result<TokenStream, Error> {
    expand_contract(&contract(source, "demo")?, target)
}

pub fn user_items(source: &str) -> TokenStream {
    let mut file: syn::File = syn::parse_str(source).expect("case source parses");
    file.items.iter_mut().for_each(|item| {
        let attrs = match item {
            syn::Item::Struct(item) => &mut item.attrs,
            syn::Item::Enum(item) => &mut item.attrs,
            syn::Item::Fn(item) => &mut item.attrs,
            syn::Item::Impl(item) => {
                item.items.iter_mut().for_each(|member| {
                    if let syn::ImplItem::Fn(member) = member {
                        member
                            .attrs
                            .retain(|attr| !attr.path().is_ident("ffi_stream"));
                    }
                });
                &mut item.attrs
            }
            syn::Item::Trait(item) => &mut item.attrs,
            syn::Item::Const(item) => &mut item.attrs,
            _ => return,
        };
        attrs.retain(|attr| {
            !["export", "data", "error", "custom_ffi"]
                .iter()
                .any(|marker| attr.path().is_ident(marker))
        });
    });
    file.to_token_stream()
}

const GUARD: &str = "# [allow (unexpected_cfgs)] let _boltffi_dart_sync_ffi = (# [cfg (boltffi_dart)] :: boltffi :: __dart_runtime :: SyncFfiScope :: enter () ,) ; ";

fn render(tokens: &TokenStream) -> String {
    tokens.to_string().replace(GUARD, "")
}

pub fn normalized(tokens: &TokenStream) -> String {
    render(tokens).split_whitespace().collect()
}

fn rejection(error: &Error) -> String {
    let location = error.location();
    let position = location
        .and_then(|location| location.position())
        .map(|position| format!(" @ {position:?}"))
        .unwrap_or_default();
    let declaration = location
        .and_then(|location| location.declaration())
        .map(|declaration| format!(" in {declaration}"))
        .unwrap_or_default();
    format!("{error}{position}{declaration}")
}

fn selected(case: &Case) -> bool {
    std::env::var("BOLTFFI_CASES").map_or(true, |filter| {
        filter.split(',').any(|name| case.name.contains(name))
    })
}

fn verdict(
    case: &Case,
    expectation: &Expect,
    result: &Result<TokenStream, Error>,
) -> Option<String> {
    let tokens = match (expectation, result) {
        (Expect::Rejects(message), Err(error)) => {
            return (!rejection(error).contains(message))
                .then(|| format!("rejected with `{}`, wanted `{message}`", rejection(error)));
        }
        (Expect::Rejects(message), Ok(_)) => {
            return Some(format!("expanded, wanted rejection `{message}`"));
        }
        (_, Err(error)) => return Some(format!("failed to expand: {}", rejection(error))),
        (_, Ok(tokens)) => tokens,
    };
    let rendered = render(tokens);
    match expectation {
        Expect::Contains(needle) => {
            (!rendered.contains(needle)).then(|| format!("lacks `{needle}`"))
        }
        Expect::Lacks(needle) => rendered
            .contains(needle)
            .then(|| format!("contains `{needle}`")),
        Expect::Count(needle, count) => {
            let found = rendered.matches(needle).count();
            (found != *count).then(|| format!("`{needle}` occurs {found} times, wanted {count}"))
        }
        Expect::Equals(expected) => {
            let expected = expected
                .parse::<TokenStream>()
                .expect("expected tokens parse");
            (normalized(tokens) != normalized(&expected)).then(|| {
                format!(
                    "expansion differs\n  got: {}\n  want: {}",
                    normalized(tokens),
                    normalized(&expected)
                )
            })
        }
        Expect::Includes(expected) => {
            let expected = normalized(
                &expected
                    .parse::<TokenStream>()
                    .expect("expected tokens parse"),
            );
            (!normalized(tokens).contains(&expected))
                .then(|| format!("expansion lacks\n  {expected}"))
        }
        Expect::Order(needles) => needles
            .iter()
            .try_fold(0usize, |offset, needle| {
                rendered[offset..]
                    .find(needle)
                    .map(|at| offset + at + needle.len())
                    .ok_or(needle)
            })
            .err()
            .map(|needle| format!("`{needle}` is missing or out of order")),
        Expect::MatchesNative => {
            let native = match expand(case.source, Target::Native) {
                Ok(native) => native,
                Err(error) => {
                    return Some(format!("native failed to expand: {}", rejection(&error)));
                }
            };
            let native_cfg =
                quote! { #[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))] }.to_string();
            let wasm_cfg = quote! { #[cfg(target_arch = "wasm32")] }.to_string();
            (normalized(tokens) != normalized(&native).replace(&native_cfg, &wasm_cfg))
                .then(|| "wasm expansion differs from native".to_owned())
        }
        Expect::Rejects(_) | Expect::Compiles => None,
    }
}

pub fn run(groups: &[&[Case]]) {
    let failures = groups
        .iter()
        .flat_map(|group| group.iter())
        .filter(|case| selected(case))
        .flat_map(|case| {
            let result = expand(case.source, case.target);
            let parses = result.as_ref().ok().and_then(|tokens| {
                let whole = TokenStream::from_iter([user_items(case.source), tokens.clone()]);
                syn::parse2::<syn::File>(whole)
                    .err()
                    .map(|error| format!("does not parse: {error}"))
            });
            case.expect
                .iter()
                .filter_map(|expectation| verdict(case, expectation, &result))
                .chain(parses)
                .map(|failure| format!("{}: {failure}", case.name))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

pub fn compiles(groups: &[&[Case]], target: Target) {
    let modules = groups
        .iter()
        .flat_map(|group| group.iter())
        .filter(|case| selected(case) && case.target == target)
        .filter(|case| {
            case.expect
                .iter()
                .any(|expectation| matches!(expectation, Expect::Compiles))
        })
        .enumerate()
        .map(|(index, case)| {
            let name = quote::format_ident!("case_{index}");
            let source = case
                .source
                .replace("Timestamp", &format!("Timestamp{index}"));
            let generated = expand(&source, case.target).expect("compiled case expands");
            let user = user_items(&source);
            let code = crate::capture::with_trait_identities(quote! { #user #generated });
            (case.name, quote! { pub mod #name { #code } })
        })
        .collect::<Vec<_>>();
    crate_check::check(target, modules);
}
