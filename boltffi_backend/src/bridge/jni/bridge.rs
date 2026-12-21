use std::path::PathBuf;

use boltffi_binding::Native;

use crate::{
    bridge::{
        c::CBridgeContract,
        jni::{JniBridgeContract, JvmClassPath, template},
    },
    core::{Emitted, FileLayout, FilePath, GeneratedOutput, Result, bridge, contract::sealed},
};

/// A JNI bridge backend layered above the C ABI bridge.
///
/// The bridge produces one C source file for a JVM owner class. It expects the
/// lower bridge to provide the C ABI contract and only adds the JNI adaptation:
/// `Java_*` symbols, JVM descriptors, callback dispatch, closure trampolines,
/// stream helpers, and lifecycle registration.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub struct JniBridge {
    class: JvmClassPath,
    path: FilePath,
    header_style: JniHeaderStyle,
    worker_scopes: bool,
}

/// C-header include spelling used by generated JNI translation units.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum JniHeaderStyle {
    /// Includes the generated header relative to the JNI source file.
    #[default]
    Quoted,
    /// Includes the generated header through the compiler's include search path.
    SearchPath,
}

impl JniBridge {
    /// Creates a JNI bridge.
    pub fn new(
        package: impl Into<String>,
        class: impl Into<String>,
        path: impl Into<PathBuf>,
    ) -> Result<Self> {
        Ok(Self {
            class: JvmClassPath::new(package, class)?,
            path: FilePath::new(path)?,
            header_style: JniHeaderStyle::default(),
            worker_scopes: false,
        })
    }

    /// Creates a JNI bridge that writes `jni_glue.c` for a `Native` JVM class.
    pub fn native_class(package: impl Into<String>) -> Result<Self> {
        Self::new(package, "Native", "jni_glue.c")
    }

    /// Returns the JVM class that owns native methods.
    pub fn class(&self) -> &JvmClassPath {
        &self.class
    }

    /// Returns the generated JNI source path.
    pub fn path(&self) -> &FilePath {
        &self.path
    }

    /// Enables desktop JNI attachment reuse for threads using Rust WorkerScope hooks.
    pub fn worker_scopes(mut self, enabled: bool) -> Self {
        self.worker_scopes = enabled;
        self
    }

    /// Selects how the generated C header is included by the JNI source.
    pub fn header_style(mut self, style: JniHeaderStyle) -> Self {
        self.header_style = style;
        self
    }
}

impl bridge::BridgeBackend for JniBridge {
    type Surface = Native;
    type Input = CBridgeContract;
    type Contract = JniBridgeContract;

    fn build_contract(&self, input: &Self::Input) -> Result<Self::Contract> {
        JniBridgeContract::from_c_bridge(
            self.class.clone(),
            self.path.clone(),
            self.header_style,
            input,
        )
    }

    fn render_bridge(
        &self,
        _input: &Self::Input,
        contract: &Self::Contract,
    ) -> Result<GeneratedOutput> {
        let source = template::SourceFile::render(contract, self.worker_scopes)?;
        FileLayout::single(self.path.clone()).assemble([Emitted::primary(source)])
    }
}

impl sealed::BridgeBackend for JniBridge {}
