use std::{
    collections::BTreeSet,
    hash::{Hash, Hasher},
};

use boltffi_binding::{
    Bindings, Body, Crossing, Decl, DeclarationRef, Encoded, Native, ReadPlan, Signature,
    ValueRoot, WritePlan,
};

use crate::{
    bridge::c::{Identifier as CIdentifier, Literal as CLiteral},
    core::Result,
    target::python::{
        codec::Expression,
        name_style::Name,
        render::Package,
        syntax::{
            Expression as PythonExpression, Identifier as PythonIdentifier,
            Literal as PythonLiteral,
        },
    },
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CodecAdapters<'binding> {
    decoders: Vec<ReadAdapter<'binding>>,
    encoders: Vec<WriteAdapter<'binding>>,
}

impl<'binding> CodecAdapters<'binding> {
    pub fn from_declarations(
        bindings: &'binding Bindings<Native>,
        declarations: &[DeclarationRef<'binding, Native>],
    ) -> Self {
        let collected = bindings
            .decls()
            .iter()
            .filter(|declaration| declarations.contains(&DeclarationRef::from(*declaration)))
            .fold(
                CollectedAdapters::default(),
                CollectedAdapters::collect_decl,
            );
        Self {
            decoders: collected.decoders,
            encoders: collected.encoders,
        }
    }

    pub fn decoders(&self) -> &[ReadAdapter<'binding>] {
        &self.decoders
    }

    pub fn encoders(&self) -> &[WriteAdapter<'binding>] {
        &self.encoders
    }

    pub fn is_empty(&self) -> bool {
        self.decoders.is_empty() && self.encoders.is_empty()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReadAdapter<'binding> {
    key: AdapterKey,
    plan: &'binding ReadPlan,
}

impl<'binding> ReadAdapter<'binding> {
    pub fn new(plan: &'binding ReadPlan) -> Self {
        Self {
            key: AdapterKey::read(plan),
            plan,
        }
    }

    pub fn key(&self) -> &AdapterKey {
        &self.key
    }

    pub fn plan(&self) -> &'binding ReadPlan {
        self.plan
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WriteAdapter<'binding> {
    key: AdapterKey,
    plan: &'binding WritePlan,
}

impl<'binding> WriteAdapter<'binding> {
    pub fn new(plan: &'binding WritePlan) -> Self {
        Self {
            key: AdapterKey::write(plan),
            plan,
        }
    }

    pub fn key(&self) -> &AdapterKey {
        &self.key
    }

    pub fn plan(&self) -> &'binding WritePlan {
        self.plan
    }
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AdapterKey {
    stem: String,
}

impl AdapterKey {
    pub fn read(plan: &ReadPlan) -> Self {
        Self::from_hash("read", plan)
    }

    pub fn write(plan: &WritePlan) -> Self {
        Self::from_hash("write", plan)
    }

    pub fn python_literal(&self) -> PythonLiteral {
        PythonLiteral::string(&self.stem)
    }

    pub fn c_literal(&self) -> CLiteral {
        CLiteral::string(&self.stem)
    }

    pub fn python_function(&self) -> Result<PythonIdentifier> {
        PythonIdentifier::parse(format!("_boltffi_{}", self.stem))
    }

    pub fn c_decoder(&self) -> Result<CIdentifier> {
        CIdentifier::parse(format!("boltffi_python_decode_{}", self.stem))
    }

    pub fn c_encoder(&self) -> Result<CIdentifier> {
        CIdentifier::parse(format!("boltffi_python_encode_{}", self.stem))
    }

    fn from_hash(prefix: &str, value: impl Hash) -> Self {
        let mut hasher = StableHasher::default();
        value.hash(&mut hasher);
        Self {
            stem: format!("{prefix}_{:016x}", hasher.finish()),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReadFunction {
    key: PythonLiteral,
    name: PythonIdentifier,
    expression: PythonExpression,
}

impl ReadFunction {
    pub fn from_adapter<'adapter, 'package>(
        adapter: &ReadAdapter<'adapter>,
        package: &Package<'package>,
    ) -> Result<Self> {
        Ok(Self {
            key: adapter.key().python_literal(),
            name: adapter.key().python_function()?,
            expression: Expression::read(adapter.plan(), package)?.into_expression(),
        })
    }

    pub fn key(&self) -> &PythonLiteral {
        &self.key
    }

    pub fn name(&self) -> &PythonIdentifier {
        &self.name
    }

    pub fn expression(&self) -> &PythonExpression {
        &self.expression
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WriteFunction {
    key: PythonLiteral,
    name: PythonIdentifier,
    argument: PythonIdentifier,
    expression: PythonExpression,
}

impl WriteFunction {
    pub fn from_adapter<'adapter, 'package>(
        adapter: &WriteAdapter<'adapter>,
        package: &Package<'package>,
    ) -> Result<Self> {
        Ok(Self {
            key: adapter.key().python_literal(),
            name: adapter.key().python_function()?,
            argument: Self::plan_argument(adapter.plan())?,
            expression: Expression::write(adapter.plan(), package)?.into_expression(),
        })
    }

    pub fn key(&self) -> &PythonLiteral {
        &self.key
    }

    pub fn name(&self) -> &PythonIdentifier {
        &self.name
    }

    pub fn argument(&self) -> &PythonIdentifier {
        &self.argument
    }

    pub fn expression(&self) -> &PythonExpression {
        &self.expression
    }

    fn plan_argument(plan: &WritePlan) -> Result<PythonIdentifier> {
        match plan.value().root() {
            ValueRoot::SelfValue => PythonIdentifier::parse("self"),
            ValueRoot::Named(name) => Name::new(name).function(),
            ValueRoot::Binder(binder) => {
                PythonIdentifier::parse(format!("__boltffi_value_{}", binder.raw()))
            }
        }
    }
}

#[derive(Default)]
struct CollectedAdapters<'binding> {
    decoder_keys: BTreeSet<AdapterKey>,
    encoder_keys: BTreeSet<AdapterKey>,
    decoders: Vec<ReadAdapter<'binding>>,
    encoders: Vec<WriteAdapter<'binding>>,
}

impl<'binding> CollectedAdapters<'binding> {
    fn collect_decl(self, decl: &'binding Decl<Native>) -> Self {
        decl.exported_callables()
            .chain(decl.imported_callables())
            .fold(self, |mut adapters, signature| {
                adapters.collect_signature(signature);
                adapters
            })
    }

    fn collect_signature(&mut self, signature: &'binding Signature<Native>) {
        let foreign = signature.body() == Body::Foreign;
        signature
            .params()
            .iter()
            .for_each(|param| self.collect_crossing(param.crossing(), !foreign));
        signature
            .returns()
            .into_iter()
            .for_each(|crossing| self.collect_crossing(crossing, foreign));
        signature
            .error()
            .into_iter()
            .for_each(|encoded| self.collect_encoded(encoded, foreign));
    }

    fn collect_crossing(&mut self, crossing: &'binding Crossing<Native>, encodes: bool) {
        match crossing {
            Crossing::Encoded(encoded) => self.collect_encoded(encoded, encodes),
            Crossing::Closure(closure) => self.collect_signature(closure.invoke()),
            Crossing::Custom { representation, .. } => {
                self.collect_crossing(representation, encodes)
            }
            Crossing::Direct(_)
            | Crossing::Handle { .. }
            | Crossing::ScalarOption { .. }
            | Crossing::DirectVec { .. } => {}
        }
    }

    fn collect_encoded(&mut self, encoded: &'binding Encoded<Native>, encodes: bool) {
        if encodes {
            self.insert_encoder(encoded.write());
        } else {
            self.insert_decoder(encoded.read());
        }
    }

    fn insert_decoder(&mut self, plan: &'binding ReadPlan) {
        let adapter = ReadAdapter::new(plan);
        if self.decoder_keys.insert(adapter.key().clone()) {
            self.decoders.push(adapter);
        }
    }

    fn insert_encoder(&mut self, plan: &'binding WritePlan) {
        let adapter = WriteAdapter::new(plan);
        if self.encoder_keys.insert(adapter.key().clone()) {
            self.encoders.push(adapter);
        }
    }
}

struct StableHasher {
    hash: u64,
}

impl Default for StableHasher {
    fn default() -> Self {
        Self {
            hash: 0xcbf2_9ce4_8422_2325,
        }
    }
}

impl Hasher for StableHasher {
    fn finish(&self) -> u64 {
        self.hash
    }

    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|byte| {
            self.hash ^= u64::from(*byte);
            self.hash = self.hash.wrapping_mul(0x0000_0100_0000_01b3);
        });
    }

    fn write_u8(&mut self, value: u8) {
        self.write(&[value]);
    }

    fn write_u16(&mut self, value: u16) {
        self.write(&value.to_le_bytes());
    }

    fn write_u32(&mut self, value: u32) {
        self.write(&value.to_le_bytes());
    }

    fn write_u64(&mut self, value: u64) {
        self.write(&value.to_le_bytes());
    }

    fn write_u128(&mut self, value: u128) {
        self.write(&value.to_le_bytes());
    }

    fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }

    fn write_i8(&mut self, value: i8) {
        self.write(&value.to_le_bytes());
    }

    fn write_i16(&mut self, value: i16) {
        self.write(&value.to_le_bytes());
    }

    fn write_i32(&mut self, value: i32) {
        self.write(&value.to_le_bytes());
    }

    fn write_i64(&mut self, value: i64) {
        self.write(&value.to_le_bytes());
    }

    fn write_i128(&mut self, value: i128) {
        self.write(&value.to_le_bytes());
    }

    fn write_isize(&mut self, value: isize) {
        self.write_i64(value as i64);
    }
}
