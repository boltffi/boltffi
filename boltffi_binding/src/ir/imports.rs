use crate::{
    Bindings, Closure, ClosureRegistration, ClosureSignature, Crossing, Decl, ImportSymbol,
    Signature, Wasm32, wasm32::IncomingClosureRegistration,
};

/// A foreign closure the wasm module calls through imports.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WasmIncomingClosure<'bindings> {
    closure: &'bindings Closure<Wasm32>,
    registration: &'bindings IncomingClosureRegistration,
}

impl<'bindings> WasmIncomingClosure<'bindings> {
    /// The closure's signature name.
    pub fn signature(self) -> &'bindings ClosureSignature {
        self.closure.signature()
    }

    /// The imports that call and free the closure.
    pub fn registration(self) -> &'bindings IncomingClosureRegistration {
        self.registration
    }

    /// How the closure is called.
    pub fn invoke(self) -> &'bindings Signature<Wasm32> {
        self.closure.invoke()
    }
}

/// Every import a wasm module needs, in first-use order.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WasmImports<'bindings> {
    symbols: Vec<&'bindings ImportSymbol>,
    closures: Vec<WasmIncomingClosure<'bindings>>,
}

impl<'bindings> WasmImports<'bindings> {
    /// Collects the imports of every declaration.
    pub fn from_bindings(bindings: &'bindings Bindings<Wasm32>) -> Self {
        bindings
            .decls()
            .iter()
            .fold(Self::default(), |mut imports, declaration| {
                declaration
                    .exported_callables()
                    .chain(declaration.imported_callables())
                    .for_each(|signature| imports.insert_signature(signature));
                if let Decl::Callback(callback) = declaration {
                    let protocol = callback.protocol();
                    imports.insert(protocol.free());
                    imports.insert(protocol.clone_import());
                    protocol
                        .methods()
                        .iter()
                        .for_each(|method| imports.insert(method.target()));
                }
                imports
            })
    }

    /// The import symbols.
    pub fn iter(&self) -> impl Iterator<Item = &'bindings ImportSymbol> + '_ {
        self.symbols.iter().copied()
    }

    /// The foreign closures, one per signature.
    pub fn closures(&self) -> impl Iterator<Item = WasmIncomingClosure<'bindings>> + '_ {
        self.closures.iter().copied()
    }

    fn insert_signature(&mut self, signature: &'bindings Signature<Wasm32>) {
        signature
            .params()
            .iter()
            .map(|param| param.crossing())
            .chain(signature.returns())
            .filter_map(Crossing::as_closure)
            .for_each(|closure| self.insert_closure(closure));
    }

    fn insert_closure(&mut self, closure: &'bindings Closure<Wasm32>) {
        if let ClosureRegistration::Incoming(registration) = closure.registration() {
            let incoming = WasmIncomingClosure {
                closure,
                registration,
            };
            if !self
                .closures
                .iter()
                .any(|existing| existing.signature() == incoming.signature())
            {
                self.closures.push(incoming);
            }
            self.insert(registration.call());
            self.insert(registration.free());
        }
        self.insert_signature(closure.invoke());
    }

    fn insert(&mut self, symbol: &'bindings ImportSymbol) {
        if !self.symbols.iter().any(|existing| {
            existing.module().as_str() == symbol.module().as_str()
                && existing.name().as_str() == symbol.name().as_str()
        }) {
            self.symbols.push(symbol);
        }
    }
}
