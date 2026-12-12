//! Interpreting per-invocation source records into one aggregated [`SourceContract`].
//!
//! A record's JSON payload is one [`SourceFragment`]: the `boltffi_ast` declaration the
//! macro invocation saw, with two kinds of placeholder the macro cannot fill in itself.
//! Ids are written `$self::Name` and minted here against the record's `module_path!()`. Named type references are provisional [`TypeExpr::Record`] leaves
//! whose id is `$slot:N`, replaced here by the type node the referenced type's own
//! definition site resolved through rustc.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use boltffi_ast::{
    BuiltinType, ClassDef, ClassId, CompiledRecord, ConstantDef, ConstantOwner, CustomRemotePath,
    CustomRemoteType, CustomTypeConverter, CustomTypeDef, DocComment, EnumDef, EnumId, FieldDef,
    FunctionDef, MethodDef, NamePart, PackageInfo, ParameterDef, Path, PathRoot, PathSegment,
    Primitive, RecordDef, RecordId, ReturnDef, SourceContract, StreamDef, TraitDef, TypeExpr,
    VariantPayload,
};
use serde::{Deserialize, Serialize};

use crate::ir::source_record::RawSourceRecord;

mod stand_in;

pub use stand_in::MethodsTarget;
use stand_in::StandIns;

/// Id prefix marking a declaration's own identity, minted from the record's module path.
pub const SELF_ID: &str = "$self";

/// Id prefix marking a slot-deferred type reference inside a fragment.
pub const SLOT_ID_PREFIX: &str = "$slot:";

/// One declaration captured by one macro invocation.
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceFragment {
    /// A `#[data]` struct.
    Record(RecordDef),
    /// A `#[data]` enum.
    Enum(EnumDef),
    /// An `#[export]` free function.
    Function(FunctionDef),
    /// An `#[export]`ed class-style object.
    Class(ClassDef),
    /// An `#[export]`ed callback trait.
    Trait(TraitDef),
    /// A stream export.
    Stream(StreamDef),
    /// An `#[export]`ed constant.
    Constant(ConstantDef),
    /// A `custom_type!` registration.
    Custom(CustomTypeDef),
    /// An `interned_string_pool!` declaration; its values inline at every use site.
    InternedStringPool {
        /// Canonical pool id, written `$self::Name` until minting.
        id: String,
        /// Static values addressable by wire id, in declaration order.
        values: Vec<String>,
    },
    /// A `#[data(impl)]` or `#[export] impl` block, merged into its target declaration.
    Methods {
        /// The impl target, as a slot-deferred reference until resolution.
        target: TypeExpr,
        /// The impl target's written spelling, part of the dedup key.
        spelling: String,
        /// Methods to merge, with ids nested under the target's placeholder.
        methods: Vec<MethodDef>,
        /// Associated constants, owned by the target once it resolves.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        constants: Vec<ConstantDef>,
        /// Streams of a class block, owned by the target once it resolves.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        streams: Vec<StreamDef>,
        /// A class block's doc comment, for a class whose struct has none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        doc: Option<DocComment>,
    },
    /// How rustc compiled a `#[data]` struct to cross, joined onto that record.
    RecordCrossing {
        /// The record, written `$self::Name` until minting.
        record: RecordId,
        /// Its memory, when it crosses as its memory, or its encoding.
        compiled: CompiledRecord,
    },
    /// An invocation the per-invocation capture cannot describe yet.
    ///
    /// Its presence means the crate's source records are incomplete; aggregation refuses
    /// the whole set instead of shipping a silently partial contract.
    Unsupported {
        /// Item name at the invocation site.
        name: String,
        /// Why the capture could not describe the item.
        reason: String,
    },
}

fn checks_alone(type_expr: &TypeExpr) -> bool {
    match type_expr {
        TypeExpr::Option(inner) => checks_alone(inner),
        TypeExpr::Primitive(_) | TypeExpr::String | TypeExpr::Str => true,
        _ => false,
    }
}

impl SourceFragment {
    fn discard_defaults(&mut self) {
        let fields = |fields: &mut [FieldDef]| {
            fields
                .iter_mut()
                .filter(|field| !checks_alone(&field.type_expr))
                .for_each(|field| field.default = None);
        };
        let parameters = |parameters: &mut [ParameterDef]| {
            parameters
                .iter_mut()
                .filter(|parameter| !checks_alone(&parameter.type_expr))
                .for_each(|parameter| parameter.default = None);
        };
        let methods = |methods: &mut [MethodDef]| {
            methods
                .iter_mut()
                .for_each(|method| parameters(&mut method.parameters));
        };
        match self {
            Self::Record(def) => {
                fields(&mut def.fields);
                methods(&mut def.methods);
            }
            Self::Enum(def) => {
                def.variants
                    .iter_mut()
                    .for_each(|variant| match &mut variant.payload {
                        VariantPayload::Struct(variant_fields) => fields(variant_fields),
                        VariantPayload::Unit | VariantPayload::Tuple(_) => {}
                    });
                methods(&mut def.methods);
            }
            Self::Function(def) => parameters(&mut def.parameters),
            Self::Class(def) => methods(&mut def.methods),
            Self::Trait(def) => methods(&mut def.methods),
            Self::Methods {
                methods: block_methods,
                ..
            } => methods(block_methods),
            Self::Stream(_)
            | Self::Constant(_)
            | Self::Custom(_)
            | Self::InternedStringPool { .. }
            | Self::RecordCrossing { .. }
            | Self::Unsupported { .. } => {}
        }
    }

    fn member_types(&mut self) -> Vec<&mut TypeExpr> {
        match self {
            Self::Record(def) => def
                .fields
                .iter_mut()
                .map(|field| &mut field.type_expr)
                .chain(Self::method_types(&mut def.methods))
                .collect(),
            Self::Enum(def) => def
                .variants
                .iter_mut()
                .flat_map(|variant| match &mut variant.payload {
                    VariantPayload::Unit => Vec::new(),
                    VariantPayload::Tuple(types) => types.iter_mut().collect(),
                    VariantPayload::Struct(fields) => fields
                        .iter_mut()
                        .map(|field| &mut field.type_expr)
                        .collect(),
                })
                .chain(Self::method_types(&mut def.methods))
                .collect(),
            Self::Function(def) => {
                Self::callable_types(&mut def.parameters, &mut def.returns).collect()
            }
            Self::Class(def) => Self::method_types(&mut def.methods).collect(),
            Self::Trait(def) => Self::method_types(&mut def.methods).collect(),
            Self::Stream(def) => vec![&mut def.item_type],
            Self::Constant(def) => vec![&mut def.type_expr],
            Self::Custom(def) => vec![&mut def.repr],
            Self::Methods {
                methods,
                constants,
                streams,
                ..
            } => Self::method_types(methods)
                .chain(constants.iter_mut().map(|constant| &mut constant.type_expr))
                .chain(streams.iter_mut().map(|stream| &mut stream.item_type))
                .collect(),
            Self::InternedStringPool { .. }
            | Self::RecordCrossing { .. }
            | Self::Unsupported { .. } => Vec::new(),
        }
    }

    fn method_types(methods: &mut [MethodDef]) -> impl Iterator<Item = &mut TypeExpr> {
        methods
            .iter_mut()
            .flat_map(|method| Self::callable_types(&mut method.parameters, &mut method.returns))
    }

    fn callable_types<'def>(
        parameters: &'def mut [boltffi_ast::ParameterDef],
        returns: &'def mut ReturnDef,
    ) -> impl Iterator<Item = &'def mut TypeExpr> {
        let returned = match returns {
            ReturnDef::Value(type_expr) => Some(type_expr),
            ReturnDef::Void => None,
        };
        parameters
            .iter_mut()
            .map(|parameter| &mut parameter.type_expr)
            .chain(returned)
    }
}

/// One resolved type node from a slot descriptor.
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TypeNode {
    /// A named declaration, by canonical id.
    Id {
        /// Canonical id of the referenced declaration.
        id: String,
    },
    /// A primitive or builtin leaf.
    Prim {
        /// Rust spelling of the leaf type.
        prim: String,
    },
    /// A container shape with type arguments.
    Shape {
        /// Shape name, such as `Vec` or `HashMap`.
        shape: String,
        /// Type arguments in declaration order.
        args: Vec<TypeNode>,
    },
}

impl TypeNode {
    fn crate_scoped(self) -> Self {
        match self {
            Self::Id { id } => Self::Id {
                id: crate_scoped(&id),
            },
            Self::Prim { prim } => Self::Prim { prim },
            Self::Shape { shape, args } => Self::Shape {
                shape,
                args: args.into_iter().map(Self::crate_scoped).collect(),
            },
        }
    }
}

/// Aggregates decoded source records into one source contract.
///
/// The contract's declarations are sorted by id within each family, so the result does
/// not depend on link order.
pub fn aggregate_records(
    records: &[RawSourceRecord],
    package: PackageInfo,
) -> Result<SourceContract, SourceFragmentError> {
    assemble(decode(records)?, package)
}

/// Aggregates one invocation's own records without the declarations its slots
/// name.
///
/// Each name a slot spells is declared by a stand-in that is never lowered on
/// its own: a trait where the slot names a trait, a class where it is the
/// target of a class methods block or what an `Arc` holds, an interned string
/// pool where it names one, and a record anywhere else. The invocation's
/// wrappers reach a named type through that type's own crossing impls, so what
/// a stand-in would lower to never reaches the generated code.
///
/// Parameter and field defaults are left out: they are foreign-facing values
/// that only a full lowering, which declares the types they name, can judge.
pub fn aggregate_signature(
    own: &[RawSourceRecord],
    package: PackageInfo,
    methods_target: Option<MethodsTarget>,
) -> Result<SourceContract, SourceFragmentError> {
    let mut fragments = decode(own)?;
    fragments
        .iter_mut()
        .for_each(|(fragment, ..)| fragment.discard_defaults());
    let stand_ins = StandIns::of(&mut fragments, methods_target);
    assemble(
        fragments
            .into_iter()
            .chain(stand_ins.into_fragments())
            .collect(),
        package,
    )
}

fn decode(
    records: &[RawSourceRecord],
) -> Result<Vec<(SourceFragment, Vec<TypeNode>, String)>, SourceFragmentError> {
    let mut fragments = Vec::new();
    for record in records {
        let mut fragment: SourceFragment =
            serde_json::from_slice(&record.json).map_err(|error| SourceFragmentError::Decode {
                module: record.module.clone(),
                message: error.to_string(),
            })?;
        if let SourceFragment::Unsupported { name, reason } = &fragment {
            return Err(SourceFragmentError::UnsupportedCapture {
                module: record.module.clone(),
                name: name.clone(),
                reason: reason.clone(),
            });
        }
        if matches!(&fragment, SourceFragment::Methods { methods, constants, streams, .. }
            if methods.is_empty() && constants.is_empty() && streams.is_empty())
        {
            continue;
        }
        let slots = record
            .slots
            .iter()
            .map(|slot| {
                serde_json::from_str::<TypeNode>(slot)
                    .map(TypeNode::crate_scoped)
                    .map_err(|error| SourceFragmentError::SlotDescriptor {
                        module: record.module.clone(),
                        message: error.to_string(),
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        mint_self_ids(&mut fragment, &record.module);
        fragments.push((fragment, slots, record.module.clone()));
    }
    Ok(fragments)
}

fn assemble(
    fragments: Vec<(SourceFragment, Vec<TypeNode>, String)>,
    package: PackageInfo,
) -> Result<SourceContract, SourceFragmentError> {
    let mut declared = Declared::default();
    let mut unique: HashMap<String, (&SourceFragment, &[TypeNode])> = HashMap::new();
    fragments.iter().try_for_each(|(fragment, slots, module)| {
        let id = fragment_id(fragment, module);
        match unique.entry(id.clone()) {
            Entry::Vacant(entry) => {
                entry.insert((fragment, slots));
            }
            Entry::Occupied(entry) if *entry.get() == (fragment, slots.as_slice()) => {}
            Entry::Occupied(_) => {
                return Err(SourceFragmentError::DuplicateDeclaration { id });
            }
        }
        if let Some(name) = shadowed_builtin(fragment, &id) {
            declared
                .shadowed
                .entry(crate_segment(module).to_owned())
                .or_default()
                .insert(name);
        }
        if let Some(kind) = declared_kind(fragment) {
            declared.kinds.insert(id, kind);
        }
        if let SourceFragment::InternedStringPool { id, values } = fragment {
            declared.pools.insert(id.clone(), values.clone());
        }
        Ok(())
    })?;

    let mut contract = SourceContract::new(package);
    let mut seen = HashSet::new();
    let mut method_blocks = Vec::new();
    let mut compiled = HashMap::new();
    fragments
        .into_iter()
        .try_for_each(|(mut fragment, slots, module)| {
            let id = fragment_id(&fragment, &module);
            if !seen.insert(id.clone()) {
                return Ok(());
            }
            resolve_fragment(&mut fragment, &slots, &declared, crate_segment(&module))?;
            match fragment {
                SourceFragment::Record(def) => contract.records.push(def),
                SourceFragment::Enum(def) => contract.enums.push(def),
                SourceFragment::Function(def) => contract.functions.push(def),
                SourceFragment::Class(def) => contract.classes.push(def),
                SourceFragment::Trait(def) => contract.traits.push(def),
                SourceFragment::Stream(def) => contract.streams.push(def),
                SourceFragment::Constant(def) => contract.constants.push(def),
                SourceFragment::Custom(def) => contract.customs.push(def),
                block @ SourceFragment::Methods { .. } => method_blocks.push(((module, id), block)),
                SourceFragment::RecordCrossing {
                    record,
                    compiled: crossing,
                } => {
                    compiled.insert(record, crossing);
                }
                SourceFragment::InternedStringPool { .. } | SourceFragment::Unsupported { .. } => {}
            }
            Ok::<_, SourceFragmentError>(())
        })?;
    contract
        .records
        .iter_mut()
        .for_each(|record| record.compiled = compiled.remove(&record.id));

    method_blocks.sort_by(|(left, _), (right, _)| left.cmp(right));
    method_blocks
        .into_iter()
        .try_for_each(|(_, block)| merge_methods(&mut contract, block))?;

    contract.records.sort_by(|a, b| a.id.cmp(&b.id));
    contract.enums.sort_by(|a, b| a.id.cmp(&b.id));
    contract.functions.sort_by(|a, b| a.id.cmp(&b.id));
    contract.classes.sort_by(|a, b| a.id.cmp(&b.id));
    contract.traits.sort_by(|a, b| a.id.cmp(&b.id));
    contract.streams.sort_by(|a, b| a.id.cmp(&b.id));
    contract.constants.sort_by(|a, b| a.id.cmp(&b.id));
    contract.customs.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(contract)
}

/// Merges a methods block into its target, in the order its module and id sort.
fn merge_methods(
    contract: &mut SourceContract,
    block: SourceFragment,
) -> Result<(), SourceFragmentError> {
    let SourceFragment::Methods {
        target,
        spelling,
        methods,
        constants,
        streams,
        doc,
    } = block
    else {
        return Ok(());
    };
    let (target_id, owner, target_methods) = match &target {
        TypeExpr::Record { id, .. } => (
            id.as_str().to_owned(),
            ConstantOwner::Record(id.clone()),
            contract
                .records
                .iter_mut()
                .find(|record| &record.id == id)
                .map(|record| &mut record.methods),
        ),
        TypeExpr::Enum { id, .. } => (
            id.as_str().to_owned(),
            ConstantOwner::Enum(id.clone()),
            contract
                .enums
                .iter_mut()
                .find(|declared| &declared.id == id)
                .map(|declared| &mut declared.methods),
        ),
        TypeExpr::Class { id, .. } => (
            id.as_str().to_owned(),
            ConstantOwner::Class(id.clone()),
            contract
                .classes
                .iter_mut()
                .find(|class| &class.id == id)
                .map(|class| {
                    class.doc = class.doc.take().or(doc);
                    &mut class.methods
                }),
        ),
        _ => return Err(SourceFragmentError::MethodsTargetNotDeclared { spelling }),
    };
    if !streams.is_empty() && !matches!(owner, ConstantOwner::Class(_)) {
        return Err(SourceFragmentError::MethodsTargetNotDeclared { spelling });
    }
    let Some(target_methods) = target_methods else {
        return Err(SourceFragmentError::UnresolvedReference { id: target_id });
    };
    let written_owner = written_owner(&target_id, &spelling);
    target_methods.extend(methods.into_iter().map(|mut method| {
        rehome(&mut method.id, &written_owner);
        method
    }));
    contract
        .constants
        .extend(constants.into_iter().map(|mut constant| {
            rehome(&mut constant.id, &written_owner);
            constant.owner = Some(owner.clone());
            constant
        }));
    contract
        .streams
        .extend(streams.into_iter().map(|mut stream| {
            rehome(&mut stream.id, &written_owner);
            stream.owner = Some(ClassId::new(target_id.clone()));
            stream
        }));
    Ok(())
}

fn rehome<Id: std::fmt::Display + From<String>>(id: &mut Id, owner: &str) {
    let written = id.to_string();
    if let Some((_, member)) = written
        .strip_prefix(SLOT_ID_PREFIX)
        .and_then(|slot| slot.split_once("::"))
    {
        *id = Id::from(format!("{owner}::{member}"));
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DeclaredKind {
    Record,
    Enum,
    Class,
    Custom,
    Trait,
}

#[derive(Debug, Default)]
struct Declared {
    kinds: HashMap<String, DeclaredKind>,
    pools: HashMap<String, Vec<String>>,
    shadowed: HashMap<String, HashSet<String>>,
}

/// A declaration or custom remote whose unqualified name matches a builtin makes
/// that builtin's spelling ambiguous at every use site in its crate.
fn shadowed_builtin(fragment: &SourceFragment, id: &str) -> Option<String> {
    let name = match fragment {
        SourceFragment::Record(_) | SourceFragment::Enum(_) | SourceFragment::Class(_) => {
            id.rsplit("::").next().unwrap_or(id)
        }
        SourceFragment::Custom(def) => match &def.remote {
            CustomRemoteType::Path(path) if may_name_builtin(path) => {
                path.segments.last()?.name.as_str()
            }
            _ => return None,
        },
        _ => return None,
    };
    builtin_leaf(name).map(|_| name.to_owned())
}

/// A remote spelled bare or under a builtin's home crate may be the builtin itself;
/// one under any other module cannot.
fn may_name_builtin(path: &CustomRemotePath) -> bool {
    matches!(path.root, PathRoot::Relative | PathRoot::Absolute)
        && match path.segments.as_slice() {
            [_] => path.root == PathRoot::Relative,
            [home, ..] => ["std", "core", "uuid", "url"].contains(&home.name.as_str()),
            [] => false,
        }
}

fn declared_kind(fragment: &SourceFragment) -> Option<DeclaredKind> {
    match fragment {
        SourceFragment::Record(_) => Some(DeclaredKind::Record),
        SourceFragment::Enum(_) => Some(DeclaredKind::Enum),
        SourceFragment::Class(_) => Some(DeclaredKind::Class),
        SourceFragment::Custom(_) => Some(DeclaredKind::Custom),
        SourceFragment::Trait(_) => Some(DeclaredKind::Trait),
        SourceFragment::Function(_)
        | SourceFragment::Stream(_)
        | SourceFragment::Constant(_)
        | SourceFragment::InternedStringPool { .. }
        | SourceFragment::Methods { .. }
        | SourceFragment::RecordCrossing { .. }
        | SourceFragment::Unsupported { .. } => None,
    }
}

fn fragment_id(fragment: &SourceFragment, module: &str) -> String {
    match fragment {
        SourceFragment::Record(def) => def.id.as_str().to_owned(),
        SourceFragment::Enum(def) => def.id.as_str().to_owned(),
        SourceFragment::Function(def) => def.id.as_str().to_owned(),
        SourceFragment::Class(def) => def.id.as_str().to_owned(),
        SourceFragment::Trait(def) => def.id.as_str().to_owned(),
        SourceFragment::Stream(def) => def.id.as_str().to_owned(),
        SourceFragment::Constant(def) => def.id.as_str().to_owned(),
        SourceFragment::Custom(def) => def.id.as_str().to_owned(),
        SourceFragment::InternedStringPool { id, .. } => id.clone(),
        SourceFragment::Methods {
            spelling,
            methods,
            constants,
            streams,
            ..
        } => {
            let names = methods
                .iter()
                .map(|method| method.name.spelling())
                .chain(constants.iter().map(|constant| constant.name.spelling()))
                .chain(streams.iter().map(|stream| stream.name.spelling()))
                .collect::<Vec<_>>()
                .join(",");
            format!("{module}::impl {spelling}::{{{names}}}")
        }
        SourceFragment::RecordCrossing { record, .. } => format!("{record} crossing"),
        SourceFragment::Unsupported { name, .. } => name.clone(),
    }
}

fn minted(id: &str, module: &str) -> Option<String> {
    id.strip_prefix(SELF_ID)
        .filter(|rest| rest.is_empty() || rest.starts_with("::"))
        .map(|rest| format!("{}{rest}", crate_segment(module)))
}

/// Declarations are identified by crate and name alone, matching the flat foreign
/// namespace and leaving nothing a macro invocation cannot know itself.
fn written_owner(target_id: &str, spelling: &str) -> String {
    let path = spelling.split('<').next().unwrap_or(spelling);
    let name = path.rsplit("::").next().unwrap_or(path).trim();
    format!("{}::{name}", crate_segment(target_id))
}

fn crate_segment(module: &str) -> &str {
    module.split("::").next().unwrap_or(module)
}

fn crate_scoped(id: &str) -> String {
    match (id.split_once("::"), id.rsplit_once("::")) {
        (Some((krate, _)), Some((_, name))) => format!("{krate}::{name}"),
        _ => id.to_owned(),
    }
}

fn mint_self_ids(fragment: &mut SourceFragment, module: &str) {
    match fragment {
        SourceFragment::Record(def) => {
            mint(&mut def.id, module);
            mint_methods(&mut def.methods, module);
        }
        SourceFragment::Enum(def) => {
            mint(&mut def.id, module);
            mint_methods(&mut def.methods, module);
        }
        SourceFragment::Function(def) => mint(&mut def.id, module),
        SourceFragment::Class(def) => {
            mint(&mut def.id, module);
            mint_methods(&mut def.methods, module);
        }
        SourceFragment::Trait(def) => {
            mint(&mut def.id, module);
            mint_methods(&mut def.methods, module);
        }
        SourceFragment::Stream(def) => {
            mint(&mut def.id, module);
            if let Some(owner) = &mut def.owner {
                mint(owner, module);
            }
        }
        SourceFragment::Constant(def) => {
            mint(&mut def.id, module);
            if let Some(ConstantOwner::Class(owner)) = &mut def.owner {
                mint(owner, module);
            }
        }
        SourceFragment::Custom(def) => {
            mint(&mut def.id, module);
            mint_converter_module(&mut def.converters.into_ffi, module);
            mint_converter_module(&mut def.converters.try_from_ffi, module);
        }
        SourceFragment::InternedStringPool { id, .. } => mint(id, module),
        SourceFragment::RecordCrossing { record, .. } => mint(record, module),
        SourceFragment::Methods { .. } | SourceFragment::Unsupported { .. } => {}
    }
}

fn mint<Id: std::fmt::Display + From<String>>(id: &mut Id, module: &str) {
    if let Some(value) = minted(&id.to_string(), module) {
        *id = Id::from(value);
    }
}

fn mint_converter_module(converter: &mut CustomTypeConverter, module: &str) {
    if let CustomTypeConverter::Path(path) = converter
        && path
            .segments
            .first()
            .is_some_and(|segment| segment.name.as_str() == SELF_ID)
    {
        let mut segments = module
            .split("::")
            .skip(1)
            .map(PathSegment::new)
            .collect::<Vec<_>>();
        segments.extend(path.segments.drain(1..));
        path.segments = segments;
    }
}

fn mint_methods(methods: &mut [MethodDef], prefix: &str) {
    methods
        .iter_mut()
        .for_each(|method| mint(&mut method.id, prefix));
}

fn resolve_fragment(
    fragment: &mut SourceFragment,
    slots: &[TypeNode],
    declared: &Declared,
    krate: &str,
) -> Result<(), SourceFragmentError> {
    if let SourceFragment::Methods { target, .. } = fragment {
        resolve_expr(target, slots, declared, krate)?;
    }
    fragment
        .member_types()
        .into_iter()
        .try_for_each(|type_expr| resolve_expr(type_expr, slots, declared, krate))
}

fn resolve_expr(
    expr: &mut TypeExpr,
    slots: &[TypeNode],
    declared: &Declared,
    krate: &str,
) -> Result<(), SourceFragmentError> {
    if let TypeExpr::Record { id, path } = expr
        && let Some(index) = id.as_str().strip_prefix(SLOT_ID_PREFIX)
    {
        let node = slot_node(index, slots)?;
        *expr = node_expr(node, Some(path.clone()), declared)?;
        return Ok(());
    }
    if let TypeExpr::InternedString {
        pool_id,
        static_values,
        ..
    } = expr
        && let Some(index) = pool_id.strip_prefix(SLOT_ID_PREFIX)
    {
        let TypeNode::Id { id } = slot_node(index, slots)? else {
            return Err(SourceFragmentError::UnresolvedReference {
                id: pool_id.clone(),
            });
        };
        let values = declared
            .pools
            .get(id)
            .ok_or_else(|| SourceFragmentError::UnresolvedReference { id: id.clone() })?;
        *pool_id = id.clone();
        *static_values = values.clone();
        return Ok(());
    }

    match expr {
        TypeExpr::Boxed(inner)
        | TypeExpr::Arc(inner)
        | TypeExpr::Vec(inner)
        | TypeExpr::Slice(inner)
        | TypeExpr::Option(inner) => resolve_expr(inner, slots, declared, krate),
        TypeExpr::Result { ok, err } => {
            resolve_expr(ok, slots, declared, krate)?;
            resolve_expr(err, slots, declared, krate)
        }
        TypeExpr::Map { key, value, .. } => {
            resolve_expr(key, slots, declared, krate)?;
            resolve_expr(value, slots, declared, krate)
        }
        TypeExpr::Tuple(elements) => {
            for element in elements {
                resolve_expr(element, slots, declared, krate)?;
            }
            Ok(())
        }
        TypeExpr::FnPtr(signature) => resolve_fn_sig(signature, slots, declared, krate),
        TypeExpr::Builtin(builtin) => {
            let name = builtin.type_id();
            if declared
                .shadowed
                .get(krate)
                .is_some_and(|names| names.contains(name))
            {
                return Err(SourceFragmentError::ShadowedBuiltin {
                    name: name.to_owned(),
                    krate: krate.to_owned(),
                });
            }
            Ok(())
        }
        TypeExpr::Dyn(bounds) | TypeExpr::ImplTrait(bounds) => {
            match &mut bounds.base {
                boltffi_ast::BaseTrait::Function(function_trait) => {
                    resolve_fn_sig(&mut function_trait.signature, slots, declared, krate)?;
                }
                boltffi_ast::BaseTrait::Named { id, .. } => {
                    if let Some(index) = id.as_str().strip_prefix(SLOT_ID_PREFIX) {
                        let TypeNode::Id { id: resolved } = slot_node(index, slots)? else {
                            return Err(SourceFragmentError::UnresolvedReference {
                                id: id.as_str().to_owned(),
                            });
                        };
                        if declared.kinds.get(resolved) != Some(&DeclaredKind::Trait) {
                            return Err(SourceFragmentError::UnresolvedReference {
                                id: resolved.clone(),
                            });
                        }
                        *id = boltffi_ast::TraitId::new(resolved.clone());
                    }
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn slot_node<'slots>(
    index: &str,
    slots: &'slots [TypeNode],
) -> Result<&'slots TypeNode, SourceFragmentError> {
    let index: usize = index
        .parse()
        .map_err(|_| SourceFragmentError::UnknownSlot {
            slot: index.to_owned(),
        })?;
    slots.get(index).ok_or(SourceFragmentError::MissingSlot {
        index,
        available: slots.len(),
    })
}

fn resolve_fn_sig(
    signature: &mut boltffi_ast::FnSig,
    slots: &[TypeNode],
    declared: &Declared,
    krate: &str,
) -> Result<(), SourceFragmentError> {
    for parameter in &mut signature.parameters {
        resolve_expr(parameter, slots, declared, krate)?;
    }
    if let ReturnDef::Value(expr) = &mut signature.returns {
        resolve_expr(expr, slots, declared, krate)?;
    }
    Ok(())
}

fn node_expr(
    node: &TypeNode,
    spelling: Option<Path>,
    declared: &Declared,
) -> Result<TypeExpr, SourceFragmentError> {
    match node {
        TypeNode::Id { id } => {
            let kind = declared
                .kinds
                .get(id)
                .ok_or_else(|| SourceFragmentError::UnresolvedReference { id: id.clone() })?;
            let path = spelling.unwrap_or_else(|| synthesized_path(id));
            Ok(match kind {
                DeclaredKind::Record => TypeExpr::record(RecordId::new(id.clone()), path),
                DeclaredKind::Enum => TypeExpr::enumeration(EnumId::new(id.clone()), path),
                DeclaredKind::Class => TypeExpr::class(ClassId::new(id.clone()), path),
                DeclaredKind::Custom => {
                    TypeExpr::custom(boltffi_ast::CustomTypeId::new(id.clone()), path)
                }
                DeclaredKind::Trait => {
                    return Err(SourceFragmentError::UnresolvedReference { id: id.clone() });
                }
            })
        }
        TypeNode::Prim { prim } => leaf_expr(prim),
        TypeNode::Shape { shape, args } => {
            let mut resolved = args
                .iter()
                .map(|arg| node_expr(arg, None, declared))
                .collect::<Result<Vec<_>, _>>()?;
            shape_expr(shape, &mut resolved)
        }
    }
}

fn synthesized_path(id: &str) -> Path {
    let name = id.rsplit("::").next().unwrap_or(id);
    Path::new(
        boltffi_ast::PathRoot::Relative,
        vec![PathSegment::new(NamePart::new(name))],
    )
}

fn leaf_expr(name: &str) -> Result<TypeExpr, SourceFragmentError> {
    let primitive = Primitive::ALL
        .into_iter()
        .find(|primitive| primitive.rust_name() == name)
        .map(TypeExpr::Primitive);
    let string = (name == "String").then_some(TypeExpr::String);
    primitive
        .or(string)
        .or_else(|| builtin_leaf(name).map(TypeExpr::builtin))
        .ok_or_else(|| SourceFragmentError::UnknownLeaf {
            name: name.to_owned(),
        })
}

fn builtin_leaf(name: &str) -> Option<BuiltinType> {
    BuiltinType::ALL
        .into_iter()
        .find(|builtin| builtin.type_id() == name)
}

fn shape_expr(shape: &str, args: &mut Vec<TypeExpr>) -> Result<TypeExpr, SourceFragmentError> {
    let arity_error = |expected: usize, args: &Vec<TypeExpr>| SourceFragmentError::ShapeArity {
        shape: shape.to_owned(),
        expected,
        actual: args.len(),
    };
    match shape {
        "Vec" | "Option" | "Box" | "Arc" => {
            if args.len() != 1 {
                return Err(arity_error(1, args));
            }
            let inner = args.remove(0);
            Ok(match shape {
                "Vec" => TypeExpr::vec(inner),
                "Option" => TypeExpr::option(inner),
                "Box" => TypeExpr::boxed(inner),
                _ => TypeExpr::arc(inner),
            })
        }
        "HashMap" | "BTreeMap" | "Result" => {
            if args.len() != 2 {
                return Err(arity_error(2, args));
            }
            let second = args.remove(1);
            let first = args.remove(0);
            Ok(match shape {
                "HashMap" => TypeExpr::hash_map(first, second),
                "BTreeMap" => TypeExpr::btree_map(first, second),
                _ => TypeExpr::result(first, second),
            })
        }
        _ => Err(SourceFragmentError::UnknownShape {
            shape: shape.to_owned(),
        }),
    }
}

/// Failure while interpreting source records into a contract.
#[derive(Debug)]
pub enum SourceFragmentError {
    /// A record payload did not deserialize as a fragment.
    Decode {
        /// Module path of the emitting invocation.
        module: String,
        /// Deserialization error text.
        message: String,
    },
    /// A slot descriptor did not parse as a type node.
    SlotDescriptor {
        /// Module path of the emitting invocation.
        module: String,
        /// Parse error text.
        message: String,
    },
    /// A slot placeholder index is not a number.
    UnknownSlot {
        /// The malformed index text.
        slot: String,
    },
    /// A slot placeholder points past the record's slot table.
    MissingSlot {
        /// Placeholder index.
        index: usize,
        /// Number of slots the record carries.
        available: usize,
    },
    /// A referenced declaration is missing from the aggregated records.
    UnresolvedReference {
        /// Canonical id of the missing declaration.
        id: String,
    },
    /// A slot leaf names an unknown primitive or builtin.
    UnknownLeaf {
        /// The unknown leaf name.
        name: String,
    },
    /// A slot shape is not a known container.
    UnknownShape {
        /// The unknown shape name.
        shape: String,
    },
    /// A slot shape carries the wrong number of arguments.
    ShapeArity {
        /// Shape name.
        shape: String,
        /// Expected argument count.
        expected: usize,
        /// Actual argument count.
        actual: usize,
    },
    /// A methods block targets something other than a record, enum, or class.
    MethodsTargetNotDeclared {
        /// The impl target's written spelling.
        spelling: String,
    },
    /// Two records declare the same id with different content.
    DuplicateDeclaration {
        /// The conflicting canonical id.
        id: String,
    },
    /// A builtin-named leaf collides with a same-named declaration or custom remote.
    ///
    /// Spelling cannot tell the two apart at a use site in the declaring crate.
    ShadowedBuiltin {
        /// The contested builtin name.
        name: String,
        /// The crate whose declaration shadows it and whose signature spells it.
        krate: String,
    },
    /// A record marks an invocation the capture cannot describe yet.
    UnsupportedCapture {
        /// Module path of the emitting invocation.
        module: String,
        /// Item name at the invocation site.
        name: String,
        /// Why the capture could not describe the item.
        reason: String,
    },
}

impl std::fmt::Display for SourceFragmentError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Decode { module, message } => {
                write!(
                    formatter,
                    "source record in `{module}` failed to decode: {message}"
                )
            }
            Self::SlotDescriptor { module, message } => write!(
                formatter,
                "source record in `{module}` has an unreadable slot descriptor: {message}"
            ),
            Self::UnknownSlot { slot } => {
                write!(formatter, "slot placeholder `{slot}` is not an index")
            }
            Self::MissingSlot { index, available } => write!(
                formatter,
                "slot {index} is out of range for a record with {available} slots"
            ),
            Self::UnresolvedReference { id } => write!(
                formatter,
                "`{id}` is referenced but no aggregated record declares it"
            ),
            Self::UnknownLeaf { name } => {
                write!(formatter, "slot leaf `{name}` is not a known FFI type")
            }
            Self::UnknownShape { shape } => {
                write!(formatter, "slot shape `{shape}` is not a known container")
            }
            Self::ShapeArity {
                shape,
                expected,
                actual,
            } => write!(
                formatter,
                "slot shape `{shape}` expects {expected} arguments, found {actual}"
            ),
            Self::MethodsTargetNotDeclared { spelling } => write!(
                formatter,
                "a methods block targets `{spelling}`, which is not a data record, data enum, \
                 or exported class"
            ),
            Self::DuplicateDeclaration { id } => write!(
                formatter,
                "two records declare `{id}` with different content"
            ),
            Self::ShadowedBuiltin { name, krate } => write!(
                formatter,
                "builtin `{name}` is shadowed in crate `{krate}` by a declaration of the same \
                 name; name the custom type by its declared name in signatures"
            ),
            Self::UnsupportedCapture {
                module,
                name,
                reason,
            } => write!(
                formatter,
                "`{name}` in `{module}` is not captured per-invocation yet: {reason}"
            ),
        }
    }
}

impl std::error::Error for SourceFragmentError {}

#[cfg(test)]
mod tests {
    use boltffi_ast::{
        CanonicalName, CompiledRecord, ConstantId, CustomTypeId, RecordMemory, StreamId,
    };
    use boltffi_core::capture::DescBuf;
    use boltffi_core::crossing::{FieldLayout, MemoryLayout};

    use super::*;

    fn name(spelling: &str) -> boltffi_ast::SourceName {
        boltffi_ast::SourceName::new(spelling, CanonicalName::single(spelling.to_lowercase()))
    }

    fn slot_leaf(index: usize, written: &str) -> TypeExpr {
        TypeExpr::record(
            RecordId::new(format!("{SLOT_ID_PREFIX}{index}")),
            Path::single(written),
        )
    }

    fn record_fragment(fields: Vec<FieldDef>) -> Vec<u8> {
        let mut def = RecordDef::new(RecordId::new(format!("{SELF_ID}::Route")), name("Route"));
        def.fields = fields;
        serde_json::to_vec(&SourceFragment::Record(def)).expect("fragment serializes")
    }

    fn in_crate(record: RawSourceRecord, module: &str) -> RawSourceRecord {
        RawSourceRecord {
            package: PackageInfo::new(crate_segment(module), None),
            module: module.to_owned(),
            ..record
        }
    }

    fn raw(module: &str, slots: &[&str], json: Vec<u8>) -> RawSourceRecord {
        RawSourceRecord {
            package: PackageInfo::new("demo", None),
            module: module.to_owned(),
            slots: slots.iter().map(|slot| (*slot).to_owned()).collect(),
            json,
        }
    }

    fn point_record() -> RawSourceRecord {
        let mut def = RecordDef::new(RecordId::new(format!("{SELF_ID}::Point")), name("Point"));
        def.fields = vec![FieldDef::new(
            name("x"),
            TypeExpr::Primitive(Primitive::F64),
        )];
        raw(
            "demo::geometry",
            &[],
            serde_json::to_vec(&SourceFragment::Record(def)).expect("fragment serializes"),
        )
    }

    fn duration_field_record() -> RawSourceRecord {
        raw(
            "demo",
            &[],
            record_fragment(vec![FieldDef::new(
                name("wall"),
                TypeExpr::builtin(BuiltinType::Duration),
            )]),
        )
    }

    #[test]
    fn a_record_takes_the_crossing_rustc_compiled_for_it() {
        let compiled =
            DescBuf::<{ DescBuf::record_capacity("demo::geometry::Point", 1) }>::record_crossing(
                &format!("{SELF_ID}::Point"),
                MemoryLayout::of(&[], &[Some(FieldLayout::scalar(8))]),
            );
        let crossing = raw("demo::geometry", &[], compiled.as_bytes().to_vec());

        let contract =
            aggregate_records(&[point_record(), crossing], PackageInfo::new("demo", None))
                .expect("the record and its crossing aggregate");

        assert_eq!(
            contract.records[0].compiled,
            Some(CompiledRecord::Memory(RecordMemory {
                size: 8,
                alignment: 8,
                offsets: vec![0],
            }))
        );
    }

    #[test]
    fn a_record_field_slot_resolving_to_a_primitive_takes_the_primitive() {
        let aliased = raw(
            "demo",
            &[r#"{"prim":"f64"}"#],
            record_fragment(vec![FieldDef::new(name("meters"), slot_leaf(0, "Meters"))]),
        );

        let contract = aggregate_records(&[aliased], PackageInfo::new("demo", None))
            .expect("a primitive alias resolves");

        assert_eq!(
            contract.records[0].fields[0].type_expr,
            TypeExpr::Primitive(Primitive::F64)
        );
    }

    fn points_record() -> RawSourceRecord {
        raw(
            "demo",
            &[r#"{"shape":"Vec","args":[{"id":"demo::Point"}]}"#],
            record_fragment(vec![FieldDef::new(name("points"), slot_leaf(0, "Points"))]),
        )
    }

    #[test]
    fn bindgen_names_what_an_aliased_container_holds_by_its_declaration() {
        let contract = aggregate_records(
            &[points_record(), point_record()],
            PackageInfo::new("demo", None),
        )
        .expect("the records aggregate");

        assert_eq!(
            contract.records[1].fields[0].type_expr,
            TypeExpr::Vec(Box::new(TypeExpr::record(
                RecordId::new("demo::Point"),
                Path::single("Point")
            )))
        );
    }

    #[test]
    fn an_unshadowed_builtin_leaf_aggregates() {
        let contract =
            aggregate_records(&[duration_field_record()], PackageInfo::new("demo", None))
                .expect("records aggregate");

        assert!(matches!(
            contract.records[0].fields[0].type_expr,
            TypeExpr::Builtin(BuiltinType::Duration)
        ));
    }

    #[test]
    fn a_declared_type_shadowing_a_builtin_refuses_aggregation() {
        let mut shadow = RecordDef::new(
            RecordId::new(format!("{SELF_ID}::Duration")),
            name("Duration"),
        );
        shadow.fields = vec![FieldDef::new(
            name("millis"),
            TypeExpr::Primitive(Primitive::U64),
        )];
        let shadow = raw(
            "demo::timing",
            &[],
            serde_json::to_vec(&SourceFragment::Record(shadow)).expect("fragment serializes"),
        );

        let error = aggregate_records(
            &[shadow, duration_field_record()],
            PackageInfo::new("demo", None),
        )
        .expect_err("the builtin spelling is ambiguous");

        assert!(matches!(
            error,
            SourceFragmentError::ShadowedBuiltin { name, krate } if name == "Duration" && krate == "demo"
        ));
    }

    fn custom_with_remote(segments: &[&str]) -> RawSourceRecord {
        let converter = || CustomTypeConverter::path(boltffi_ast::Path::single("instant_into_ffi"));
        let custom = CustomTypeDef::new(
            CustomTypeId::new(format!("{SELF_ID}::FixtureInstant")),
            name("FixtureInstant"),
            CustomRemoteType::path(boltffi_ast::CustomRemotePath::new(
                boltffi_ast::PathRoot::Relative,
                segments
                    .iter()
                    .map(|segment| boltffi_ast::CustomRemotePathSegment::new(*segment))
                    .collect(),
            )),
            TypeExpr::Primitive(Primitive::I64),
            None,
            boltffi_ast::CustomTypeConverters::new(converter(), converter()),
        );
        raw(
            "demo::customs",
            &[],
            serde_json::to_vec(&SourceFragment::Custom(custom)).expect("fragment serializes"),
        )
    }

    #[test]
    fn a_custom_remote_shadowing_a_builtin_refuses_aggregation() {
        for remote in [&["std", "time", "Duration"][..], &["Duration"]] {
            let error = aggregate_records(
                &[custom_with_remote(remote), duration_field_record()],
                PackageInfo::new("demo", None),
            )
            .expect_err("the remote's builtin spelling is ambiguous");

            assert!(matches!(
                error,
                SourceFragmentError::ShadowedBuiltin { name, krate } if name == "Duration" && krate == "demo"
            ));
        }
    }

    #[test]
    fn a_custom_remote_in_another_crate_leaves_the_builtin_alone() {
        let custom = in_crate(
            custom_with_remote(&["std", "time", "Duration"]),
            "dependency::customs",
        );

        let contract = aggregate_records(
            &[custom, duration_field_record()],
            PackageInfo::new("demo", None),
        )
        .expect("a dependency's remote does not shadow the builtin in this crate");

        assert!(matches!(
            contract.records[0].fields[0].type_expr,
            TypeExpr::Builtin(BuiltinType::Duration)
        ));
    }

    #[test]
    fn a_custom_remote_refuses_the_builtin_only_in_its_own_crate() {
        let custom = || custom_with_remote(&["std", "time", "Duration"]);
        let dependency_duration = || in_crate(duration_field_record(), "dependency");

        aggregate_records(
            &[custom(), dependency_duration()],
            PackageInfo::new("demo", None),
        )
        .expect("the dependency's Duration is the builtin");
        let error = aggregate_records(
            &[custom(), dependency_duration(), duration_field_record()],
            PackageInfo::new("demo", None),
        )
        .expect_err("the declaring crate's Duration is ambiguous");

        assert!(matches!(
            error,
            SourceFragmentError::ShadowedBuiltin { name, krate } if name == "Duration" && krate == "demo"
        ));
    }

    #[test]
    fn a_custom_remote_outside_the_builtin_home_leaves_the_builtin_alone() {
        let contract = aggregate_records(
            &[
                custom_with_remote(&["other", "Duration"]),
                duration_field_record(),
            ],
            PackageInfo::new("demo", None),
        )
        .expect("a remote under another module is not the builtin");

        assert!(matches!(
            contract.records[0].fields[0].type_expr,
            TypeExpr::Builtin(BuiltinType::Duration)
        ));
    }

    #[test]
    fn mints_self_ids_and_resolves_slot_references() {
        let route = raw(
            "demo",
            &[r#"{"id":"demo::Point"}"#],
            record_fragment(vec![FieldDef::new(name("start"), slot_leaf(0, "Point"))]),
        );

        let contract = aggregate_records(&[route, point_record()], PackageInfo::new("demo", None))
            .expect("records aggregate");

        assert_eq!(
            contract.records.len(),
            2,
            "both records land in the contract"
        );
        let route = contract
            .records
            .iter()
            .find(|record| record.id == RecordId::new("demo::Route"))
            .expect("self id is minted from the record's crate");
        let field = &route.fields[0];
        match &field.type_expr {
            TypeExpr::Record { id, path } => {
                assert_eq!(id, &RecordId::new("demo::Point"));
                assert_eq!(
                    path.last().expect("written path kept").name.as_str(),
                    "Point",
                    "the spelling at the use site survives resolution"
                );
            }
            other => panic!("slot leaf did not resolve to a record: {other:?}"),
        }
    }

    #[test]
    fn resolves_a_nested_slot_to_a_record_named_after_its_crate() {
        let mut named_like_crate =
            RecordDef::new(RecordId::new(format!("{SELF_ID}::demo")), name("demo"));
        named_like_crate.fields = vec![FieldDef::new(
            name("x"),
            TypeExpr::Primitive(Primitive::F64),
        )];
        let named_like_crate = raw(
            "demo::inner",
            &[],
            serde_json::to_vec(&SourceFragment::Record(named_like_crate))
                .expect("fragment serializes"),
        );
        let route = raw(
            "demo",
            &[r#"{"id":"demo::inner::demo"}"#],
            record_fragment(vec![FieldDef::new(name("start"), slot_leaf(0, "demo"))]),
        );

        let contract =
            aggregate_records(&[route, named_like_crate], PackageInfo::new("demo", None))
                .expect("a record sharing its crate's name aggregates from a nested module");

        let route = contract
            .records
            .iter()
            .find(|record| record.id == RecordId::new("demo::Route"))
            .expect("route aggregates");
        assert!(matches!(
            &route.fields[0].type_expr,
            TypeExpr::Record { id, .. } if id == &RecordId::new("demo::demo")
        ));
    }

    #[test]
    fn resolves_a_container_alias_slot_to_its_structure() {
        let route = raw(
            "demo",
            &[r#"{"shape":"Vec","args":[{"id":"demo::Point"}]}"#],
            record_fragment(vec![FieldDef::new(name("points"), slot_leaf(0, "Points"))]),
        );

        let contract = aggregate_records(&[route, point_record()], PackageInfo::new("demo", None))
            .expect("records aggregate");

        let route = contract
            .records
            .iter()
            .find(|record| record.id == RecordId::new("demo::Route"))
            .expect("route aggregates");
        match &route.fields[0].type_expr {
            TypeExpr::Vec(inner) => match inner.as_ref() {
                TypeExpr::Record { id, .. } => {
                    assert_eq!(id, &RecordId::new("demo::Point"));
                }
                other => panic!("vec element did not resolve: {other:?}"),
            },
            other => panic!("alias slot did not resolve to a container: {other:?}"),
        }
    }

    #[test]
    fn classifies_references_by_the_defining_fragment() {
        let mut status = EnumDef::new(EnumId::new(format!("{SELF_ID}::Status")), name("Status"));
        status.variants = vec![];
        let status = raw(
            "demo",
            &[],
            serde_json::to_vec(&SourceFragment::Enum(status)).expect("fragment serializes"),
        );
        let holder = raw(
            "demo",
            &[r#"{"id":"demo::Status"}"#],
            record_fragment(vec![FieldDef::new(name("status"), slot_leaf(0, "Status"))]),
        );

        let contract = aggregate_records(&[holder, status], PackageInfo::new("demo", None))
            .expect("records aggregate");

        assert!(
            matches!(
                &contract.records[0].fields[0].type_expr,
                TypeExpr::Enum { id, .. } if id == &EnumId::new("demo::Status")
            ),
            "the reference takes the kind of its defining fragment"
        );
    }

    #[test]
    fn mints_stream_ids_and_owners() {
        let mut stream = StreamDef::new(
            StreamId::new(format!("{SELF_ID}::Engine::points")),
            name("points"),
            slot_leaf(0, "Point"),
        );
        stream.owner = Some(ClassId::new(format!("{SELF_ID}::Engine")));
        let stream = raw(
            "demo::runtime",
            &[r#"{"id":"demo::Point"}"#],
            serde_json::to_vec(&SourceFragment::Stream(stream)).expect("fragment serializes"),
        );

        let contract = aggregate_records(&[stream, point_record()], PackageInfo::new("demo", None))
            .expect("records aggregate");

        assert_eq!(contract.streams.len(), 1);
        assert_eq!(
            contract.streams[0].id,
            StreamId::new("demo::Engine::points"),
            "stream ids mint from the invocation's module path"
        );
        assert_eq!(
            contract.streams[0].owner,
            Some(ClassId::new("demo::Engine")),
            "the owner placeholder mints against the same module"
        );
        assert!(
            matches!(
                &contract.streams[0].item_type,
                TypeExpr::Record { id, .. } if id == &RecordId::new("demo::Point")
            ),
            "the item type resolves through its slot"
        );
    }

    #[test]
    fn merges_method_block_constants_into_their_resolved_owner() {
        let mut constant = ConstantDef::new(
            ConstantId::new(format!("{SLOT_ID_PREFIX}0::ORIGIN")),
            name("ORIGIN"),
            slot_leaf(0, "Point"),
            boltffi_ast::ConstExpr::Raw("Point { x : 0.0 }".to_owned()),
        );
        constant.owner = Some(ConstantOwner::Record(RecordId::new(format!(
            "{SLOT_ID_PREFIX}0"
        ))));
        let methods = raw(
            "demo",
            &[r#"{"id":"demo::Point"}"#],
            serde_json::to_vec(&SourceFragment::Methods {
                target: slot_leaf(0, "Point"),
                spelling: "Point".to_owned(),
                methods: Vec::new(),
                constants: vec![constant],
                streams: Vec::new(),
                doc: None,
            })
            .expect("fragment serializes"),
        );

        let contract =
            aggregate_records(&[methods, point_record()], PackageInfo::new("demo", None))
                .expect("records aggregate");

        assert_eq!(contract.constants.len(), 1);
        assert_eq!(
            contract.constants[0].id,
            ConstantId::new("demo::Point::ORIGIN"),
            "the constant id rebases onto the resolved target"
        );
        assert_eq!(
            contract.constants[0].owner,
            Some(ConstantOwner::Record(RecordId::new("demo::Point"))),
            "the provisional owner takes the resolved target's kind and id"
        );
        assert!(
            matches!(
                &contract.constants[0].type_expr,
                TypeExpr::Record { id, .. } if id == &RecordId::new("demo::Point")
            ),
            "the declared type resolves through its slot"
        );
    }

    fn class_method(id: String, spelling: &str, parameter: Option<TypeExpr>) -> MethodDef {
        let mut method = MethodDef::new(
            boltffi_ast::MethodId::new(id),
            name(spelling),
            boltffi_ast::Receiver::Shared,
        );
        method.parameters = parameter
            .into_iter()
            .map(|type_expr| boltffi_ast::ParameterDef::value(name("value"), type_expr))
            .collect();
        method
    }

    fn counter_class(methods: Vec<MethodDef>) -> Vec<u8> {
        let mut class = ClassDef::new(ClassId::new(format!("{SELF_ID}::Counter")), name("Counter"));
        class.methods = methods;
        serde_json::to_vec(&SourceFragment::Class(class)).expect("fragment serializes")
    }

    fn counter_methods_block() -> RawSourceRecord {
        let mut limit = ConstantDef::new(
            ConstantId::new(format!("{SLOT_ID_PREFIX}0::LIMIT")),
            name("LIMIT"),
            TypeExpr::Primitive(Primitive::I32),
            boltffi_ast::ConstExpr::Raw("9".to_owned()),
        );
        limit.owner = Some(ConstantOwner::Record(RecordId::new(format!(
            "{SLOT_ID_PREFIX}0"
        ))));
        let mut changes = StreamDef::new(
            StreamId::new(format!("{SLOT_ID_PREFIX}0::changes")),
            name("changes"),
            slot_leaf(1, "Point"),
        );
        changes.owner = Some(ClassId::new(format!("{SLOT_ID_PREFIX}0")));
        raw(
            "demo::extras",
            &[r#"{"id":"demo::Counter"}"#, r#"{"id":"demo::Point"}"#],
            serde_json::to_vec(&SourceFragment::Methods {
                target: slot_leaf(0, "Counter"),
                spelling: "Counter".to_owned(),
                methods: vec![class_method(
                    format!("{SLOT_ID_PREFIX}0::moved"),
                    "moved",
                    Some(slot_leaf(1, "Point")),
                )],
                constants: vec![limit],
                streams: vec![changes],
                doc: None,
            })
            .expect("fragment serializes"),
        )
    }

    #[test]
    fn a_name_an_invocation_spells_lowers_against_a_stand_in() {
        let route = raw(
            "demo",
            &[r#"{"id":"demo::Point"}"#],
            record_fragment(vec![FieldDef::new(name("start"), slot_leaf(0, "Point"))]),
        );

        let contract = aggregate_signature(&[route], PackageInfo::new("demo", None), None)
            .expect("signature aggregates");

        let stand_in = contract
            .records
            .iter()
            .find(|record| record.id == RecordId::new("demo::Point"))
            .expect("the spelled name has a stand-in record");
        assert!(stand_in.fields.is_empty());
        let route = contract
            .records
            .iter()
            .find(|record| record.id == RecordId::new("demo::Route"))
            .expect("the invocation's own record");
        assert!(matches!(
            &route.fields[0].type_expr,
            TypeExpr::Record { id, path } if id == &RecordId::new("demo::Point") && path == &Path::single("Point")
        ));
    }

    #[test]
    fn a_signature_leaves_defaults_to_the_full_lowering() {
        let mut limit = FieldDef::new(name("limit"), slot_leaf(0, "Limit"));
        limit.default = Some(boltffi_ast::DefaultValue::None);
        let route = raw(
            "demo",
            &[r#"{"id":"demo::Limit"}"#],
            record_fragment(vec![limit]),
        );

        let contract = aggregate_signature(&[route], PackageInfo::new("demo", None), None)
            .expect("signature aggregates");

        let route = contract
            .records
            .iter()
            .find(|record| record.id == RecordId::new("demo::Route"))
            .expect("the invocation's own record");
        assert_eq!(
            route.fields[0].default, None,
            "a stand-in cannot say whether `None` is a value of `Limit`"
        );
    }

    #[test]
    fn a_class_methods_block_merges_into_a_stand_in_class() {
        let contract = aggregate_signature(
            &[counter_methods_block()],
            PackageInfo::new("demo", None),
            Some(MethodsTarget::Class),
        )
        .expect("signature aggregates");

        let counter = contract
            .classes
            .iter()
            .find(|class| class.id == ClassId::new("demo::Counter"))
            .expect("the block's target stands in as a class");
        assert_eq!(counter.methods.len(), 1);
        assert_eq!(counter.methods[0].id.as_str(), "demo::Counter::moved");
        assert!(
            contract
                .records
                .iter()
                .any(|record| record.id == RecordId::new("demo::Point")),
            "the method's parameter type stands in as a record"
        );
    }

    #[test]
    fn a_name_the_invocation_declares_keeps_its_own_declaration() {
        let mut def = RecordDef::new(RecordId::new(format!("{SELF_ID}::Node")), name("Node"));
        def.fields = vec![FieldDef::new(
            name("next"),
            TypeExpr::Option(Box::new(TypeExpr::Vec(Box::new(slot_leaf(0, "Node"))))),
        )];
        let node = raw(
            "demo",
            &[r#"{"id":"demo::Node"}"#],
            serde_json::to_vec(&SourceFragment::Record(def)).expect("fragment serializes"),
        );

        let contract = aggregate_signature(&[node], PackageInfo::new("demo", None), None)
            .expect("signature aggregates");

        assert_eq!(contract.records.len(), 1);
        assert_eq!(contract.records[0].fields.len(), 1);
    }

    #[test]
    fn merges_a_methods_block_into_its_class() {
        let class = raw(
            "demo",
            &[],
            counter_class(vec![class_method(
                format!("{SELF_ID}::Counter::get"),
                "get",
                None,
            )]),
        );

        let contract = aggregate_records(
            &[counter_methods_block(), class, point_record()],
            PackageInfo::new("demo", None),
        )
        .expect("records aggregate");

        let methods = contract.classes[0]
            .methods
            .iter()
            .map(|method| method.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            methods,
            ["demo::Counter::get", "demo::Counter::moved"],
            "the block's methods follow the class's own under the class id"
        );
        assert!(
            matches!(
                &contract.classes[0].methods[1].parameters[0].type_expr,
                TypeExpr::Record { id, .. } if id == &RecordId::new("demo::Point")
            ),
            "the block's signatures resolve through its own slots"
        );
        assert_eq!(
            contract.constants[0].id,
            ConstantId::new("demo::Counter::LIMIT")
        );
        assert_eq!(
            contract.constants[0].owner,
            Some(ConstantOwner::Class(ClassId::new("demo::Counter"))),
            "the provisional owner becomes the class"
        );
        assert_eq!(
            contract.streams[0].id,
            StreamId::new("demo::Counter::changes")
        );
        assert_eq!(
            contract.streams[0].owner,
            Some(ClassId::new("demo::Counter")),
            "the stream is owned by the class it extends"
        );
        assert!(
            matches!(
                &contract.streams[0].item_type,
                TypeExpr::Record { id, .. } if id == &RecordId::new("demo::Point")
            ),
            "the stream item resolves through the block's slots"
        );
    }

    #[test]
    fn an_aliased_methods_block_names_its_members_by_the_owner_it_writes() {
        let class = raw("demo", &[], counter_class(Vec::new()));
        let block = raw(
            "demo::ffi",
            &[r#"{"id":"demo::Counter"}"#],
            serde_json::to_vec(&SourceFragment::Methods {
                target: slot_leaf(0, "Tally"),
                spelling: "Tally".to_owned(),
                methods: vec![class_method(
                    format!("{SLOT_ID_PREFIX}0::moved"),
                    "moved",
                    None,
                )],
                constants: Vec::new(),
                streams: Vec::new(),
                doc: None,
            })
            .expect("fragment serializes"),
        );

        let contract = aggregate_records(&[class, block], PackageInfo::new("demo", None))
            .expect("records aggregate");
        let bindings = crate::lower::<crate::Native>(&boltffi_testing::compiled(contract.clone()))
            .expect("contract lowers");

        assert_eq!(
            contract.classes[0].methods[0].id.as_str(),
            "demo::Tally::moved",
            "the block's method joins the class its alias names"
        );
        let symbols = bindings
            .symbols()
            .symbols()
            .iter()
            .map(|symbol| symbol.name().as_str())
            .collect::<Vec<_>>();
        assert!(
            symbols.contains(&"boltffi_method_class_4demo5Tally5moved")
                && symbols.contains(&"boltffi_release_class_4demo7Counter"),
            "the method's symbol spells the owner the way its block does, and the class keeps its own: {symbols:?}"
        );
    }

    #[test]
    fn merges_methods_blocks_in_module_order_whatever_order_they_arrive_in() {
        let block = |module: &str, method: &str| {
            raw(
                module,
                &[r#"{"id":"demo::Counter"}"#],
                serde_json::to_vec(&SourceFragment::Methods {
                    target: slot_leaf(0, "Counter"),
                    spelling: "Counter".to_owned(),
                    methods: vec![class_method(
                        format!("{SLOT_ID_PREFIX}0::{method}"),
                        method,
                        None,
                    )],
                    constants: Vec::new(),
                    streams: Vec::new(),
                    doc: None,
                })
                .expect("fragment serializes"),
            )
        };
        let class = || raw("demo", &[], counter_class(Vec::new()));
        let merged = |records: &[RawSourceRecord]| {
            aggregate_records(records, PackageInfo::new("demo", None))
                .expect("records aggregate")
                .classes[0]
                .methods
                .iter()
                .map(|method| method.id.as_str().to_owned())
                .collect::<Vec<_>>()
        };

        let forward = merged(&[
            class(),
            block("demo", "reset"),
            block("demo::extras", "bump"),
        ]);
        let reversed = merged(&[
            block("demo::extras", "bump"),
            block("demo", "reset"),
            class(),
        ]);

        assert_eq!(forward, ["demo::Counter::reset", "demo::Counter::bump"]);
        assert_eq!(reversed, forward, "a parent module's block merges first");
    }

    #[test]
    fn a_class_without_struct_docs_takes_the_first_documented_block_in_merge_order() {
        let block = |module: &str, method: &str, doc: Option<&str>| {
            raw(
                module,
                &[r#"{"id":"demo::Counter"}"#],
                serde_json::to_vec(&SourceFragment::Methods {
                    target: slot_leaf(0, "Counter"),
                    spelling: "Counter".to_owned(),
                    methods: vec![class_method(
                        format!("{SLOT_ID_PREFIX}0::{method}"),
                        method,
                        None,
                    )],
                    constants: Vec::new(),
                    streams: Vec::new(),
                    doc: doc.map(DocComment::new),
                })
                .expect("fragment serializes"),
            )
        };
        let documented = |struct_doc: Option<&str>| {
            let mut class =
                ClassDef::new(ClassId::new(format!("{SELF_ID}::Counter")), name("Counter"));
            class.doc = struct_doc.map(DocComment::new);
            raw(
                "demo",
                &[],
                serde_json::to_vec(&SourceFragment::Class(class)).expect("fragment serializes"),
            )
        };
        let doc = |struct_doc: Option<&str>| {
            aggregate_records(
                &[
                    block("demo::extras", "bump", Some("Extras docs.")),
                    block("demo", "new", None),
                    block("demo", "reset", Some("Counter docs.")),
                    documented(struct_doc),
                ],
                PackageInfo::new("demo", None),
            )
            .expect("records aggregate")
            .classes[0]
                .doc
                .as_ref()
                .map(|doc| doc.as_str().to_owned())
        };

        assert_eq!(doc(None).as_deref(), Some("Counter docs."));
        assert_eq!(
            doc(Some("Struct docs.")).as_deref(),
            Some("Struct docs."),
            "the struct's own doc wins over every block"
        );
    }

    #[test]
    fn a_methods_block_that_exports_nothing_contributes_nothing() {
        let empty = |doc: Option<&str>| {
            raw(
                "demo",
                &[r#"{"id":"demo::Counter"}"#],
                serde_json::to_vec(&SourceFragment::Methods {
                    target: slot_leaf(0, "Counter"),
                    spelling: "Counter".to_owned(),
                    methods: Vec::new(),
                    constants: Vec::new(),
                    streams: Vec::new(),
                    doc: doc.map(DocComment::new),
                })
                .expect("fragment serializes"),
            )
        };
        let class = raw(
            "demo",
            &[],
            serde_json::to_vec(&SourceFragment::Class(ClassDef::new(
                ClassId::new(format!("{SELF_ID}::Counter")),
                name("Counter"),
            )))
            .expect("fragment serializes"),
        );

        let contract = aggregate_records(
            &[
                empty(Some("Helpers.")),
                empty(Some("More helpers.")),
                empty(None),
                class,
            ],
            PackageInfo::new("demo", None),
        )
        .expect("empty blocks with different docs do not collide");

        assert_eq!(contract.classes[0].doc, None);
        assert!(contract.classes[0].methods.is_empty());
    }

    #[test]
    fn rejects_a_methods_block_on_a_custom_type() {
        let converter = || CustomTypeConverter::path(boltffi_ast::Path::single("convert"));
        let custom = CustomTypeDef::new(
            CustomTypeId::new(format!("{SELF_ID}::Counter")),
            name("Counter"),
            CustomRemoteType::path(boltffi_ast::CustomRemotePath::new(
                boltffi_ast::PathRoot::Relative,
                vec![boltffi_ast::CustomRemotePathSegment::new("Counter")],
            )),
            TypeExpr::Primitive(Primitive::I64),
            None,
            boltffi_ast::CustomTypeConverters::new(converter(), converter()),
        );
        let custom = raw(
            "demo",
            &[],
            serde_json::to_vec(&SourceFragment::Custom(custom)).expect("fragment serializes"),
        );

        let error = aggregate_records(
            &[counter_methods_block(), custom, point_record()],
            PackageInfo::new("demo", None),
        )
        .expect_err("a custom type takes no methods block");

        assert!(matches!(
            error,
            SourceFragmentError::MethodsTargetNotDeclared { spelling } if spelling == "Counter"
        ));
    }

    #[test]
    fn mints_class_constant_owners_from_the_crate() {
        let mut constant = ConstantDef::new(
            ConstantId::new(format!("{SELF_ID}::Counter::MAX")),
            name("MAX"),
            TypeExpr::Primitive(Primitive::I32),
            boltffi_ast::ConstExpr::Raw("9".to_owned()),
        );
        constant.owner = Some(ConstantOwner::Class(ClassId::new(format!(
            "{SELF_ID}::Counter"
        ))));
        let record = raw(
            "demo::api",
            &[],
            serde_json::to_vec(&SourceFragment::Constant(constant)).expect("fragment serializes"),
        );

        let contract = aggregate_records(&[record], PackageInfo::new("demo", None))
            .expect("records aggregate");

        assert_eq!(
            contract.constants[0].id,
            ConstantId::new("demo::Counter::MAX")
        );
        assert_eq!(
            contract.constants[0].owner,
            Some(ConstantOwner::Class(ClassId::new("demo::Counter"))),
            "the class owner mints against the record's module path"
        );
    }

    #[test]
    fn inlines_interned_string_pool_values_at_use_sites() {
        let pool = raw(
            "demo::pools",
            &[],
            serde_json::to_vec(&SourceFragment::InternedStringPool {
                id: format!("{SELF_ID}::Browser"),
                values: vec!["Chrome".to_owned(), "Firefox".to_owned()],
            })
            .expect("fragment serializes"),
        );
        let holder = raw(
            "demo",
            &[r#"{"id":"demo::Browser"}"#],
            record_fragment(vec![FieldDef::new(
                name("browser"),
                TypeExpr::interned_string(
                    Path::single("InternedString"),
                    format!("{SLOT_ID_PREFIX}0"),
                    Path::single("Browser"),
                    Vec::new(),
                ),
            )]),
        );

        let contract = aggregate_records(&[holder, pool], PackageInfo::new("demo", None))
            .expect("records aggregate");

        match &contract.records[0].fields[0].type_expr {
            TypeExpr::InternedString {
                pool_id,
                static_values,
                ..
            } => {
                assert_eq!(
                    pool_id, "demo::Browser",
                    "the pool reference resolves through its slot"
                );
                assert_eq!(
                    static_values,
                    &["Chrome".to_owned(), "Firefox".to_owned()],
                    "the declaring fragment's values inline at the use site"
                );
            }
            other => panic!("interned string did not resolve: {other:?}"),
        }
    }

    #[test]
    fn rejects_a_reference_no_record_declares() {
        let route = raw(
            "demo",
            &[r#"{"id":"demo::Missing"}"#],
            record_fragment(vec![FieldDef::new(name("gone"), slot_leaf(0, "Missing"))]),
        );

        let error = aggregate_records(&[route], PackageInfo::new("demo", None))
            .expect_err("missing declaration fails");
        assert!(
            matches!(error, SourceFragmentError::UnresolvedReference { id } if id == "demo::Missing"),
            "the missing id is named"
        );
    }

    #[test]
    fn rejects_conflicting_duplicate_declarations() {
        let first = point_record();
        let mut def = RecordDef::new(RecordId::new(format!("{SELF_ID}::Point")), name("Point"));
        def.fields = vec![FieldDef::new(
            name("x"),
            TypeExpr::Primitive(Primitive::F32),
        )];
        let second = raw(
            "demo::geometry",
            &[],
            serde_json::to_vec(&SourceFragment::Record(def)).expect("fragment serializes"),
        );

        let error = aggregate_records(&[first, second], PackageInfo::new("demo", None))
            .expect_err("conflicting duplicates fail");
        assert!(
            matches!(error, SourceFragmentError::DuplicateDeclaration { id } if id == "demo::Point")
        );
    }

    #[test]
    fn rejects_duplicate_declarations_whose_slots_differ() {
        let json = record_fragment(vec![FieldDef::new(name("start"), slot_leaf(0, "Alias"))]);
        let first = raw("demo", &[r#"{"prim":"f32"}"#], json.clone());
        let second = raw("demo", &[r#"{"prim":"f64"}"#], json);

        let error = aggregate_records(&[first, second], PackageInfo::new("demo", None))
            .expect_err("identical fragments with differing slots fail");
        assert!(
            matches!(error, SourceFragmentError::DuplicateDeclaration { id } if id == "demo::Route")
        );
    }

    #[test]
    fn refuses_a_set_with_an_unsupported_capture() {
        let unsupported = raw(
            "demo",
            &[],
            serde_json::to_vec(&SourceFragment::Unsupported {
                name: "Listener".to_owned(),
                reason: "callback traits are not captured yet".to_owned(),
            })
            .expect("fragment serializes"),
        );

        let error = aggregate_records(
            &[point_record(), unsupported],
            PackageInfo::new("demo", None),
        )
        .expect_err("incomplete capture refuses the whole set");
        assert!(
            matches!(error, SourceFragmentError::UnsupportedCapture { name, .. } if name == "Listener")
        );
    }

    #[test]
    fn collapses_identical_duplicate_declarations() {
        let contract = aggregate_records(
            &[point_record(), point_record()],
            PackageInfo::new("demo", None),
        )
        .expect("identical duplicates collapse");
        assert_eq!(contract.records.len(), 1, "one declaration survives");
    }
}
