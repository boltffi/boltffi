use std::collections::BTreeSet;

use boltffi_binding::{Bindings, DeclarationId, Native};

use crate::{
    bridge::c::CBridgeContract,
    core::{
        FileLayout, FilePath, FilePlan, GeneratedFile, GeneratedOutput, RenderedDeclaration, Result,
    },
};

use super::super::{DartHost, native};

const PRELUDE: &str = include_str!("../../../../templates/target/dart/prelude.dart");
const PUBSPEC: &str = include_str!("../../../../templates/target/dart/pubspec.yaml");
const BUILD_HOOK: &str = include_str!("../../../../templates/target/dart/build.dart");

pub struct Module<'host, 'bridge, 'decl> {
    host: &'host DartHost,
    bridge: &'bridge CBridgeContract,
    declarations: Vec<RenderedDeclaration<'decl, Native>>,
}

impl<'host, 'bridge, 'decl> Module<'host, 'bridge, 'decl> {
    pub fn new(
        host: &'host DartHost,
        bridge: &'bridge CBridgeContract,
        declarations: Vec<RenderedDeclaration<'decl, Native>>,
    ) -> Self {
        Self {
            host,
            bridge,
            declarations,
        }
    }

    pub fn render(self, bindings: &Bindings<Native>) -> Result<GeneratedOutput> {
        let rendered_declarations = self
            .declarations
            .iter()
            .map(|declaration| declaration.declaration().id())
            .collect::<BTreeSet<DeclarationId>>();
        let native_functions = self
            .bridge
            .support()
            .functions()
            .iter()
            .chain(self.bridge.functions().iter().filter(|function| {
                function
                    .source_declaration()
                    .is_some_and(|id| rendered_declarations.contains(&id))
            }))
            .map(native::declaration)
            .collect::<Result<Vec<_>>>()?
            .join("\n");
        let carriers = self
            .bridge
            .options()
            .map(native::option_struct)
            .chain(self.bridge.fallibles().map(native::fallible_struct))
            .collect::<Result<Vec<_>>>()?;
        let mut preamble = PRELUDE
            .trim_end()
            .replace(
                "{% include \"target/dart/shared_values.dart\" %}",
                include_str!("../../../../templates/target/dart/shared_values.dart"),
            )
            .replace(
                "{% include \"target/dart/shared_compare.dart\" %}",
                include_str!("../../../../templates/target/dart/shared_compare.dart"),
            );
        preamble.push_str("\n\n");
        carriers.iter().for_each(|carrier| {
            preamble.push_str(carrier);
            preamble.push('\n');
        });
        preamble.push_str(&native_functions);
        preamble.push('\n');

        let package = self.host.package_for(bindings)?;
        let source_path = FilePath::new(format!("{package}/lib/{package}.dart"))?;
        let source = FileLayout::new()
            .with_file(FilePlan::all(source_path).with_preamble(preamble))
            .assemble_declarations(self.declarations)?;
        let artifact = self.host.artifact_for(bindings);
        let resolution = match self.host.is_standalone_pubspec() {
            true => "\n",
            false => "\nresolution: workspace\n\n",
        };
        let package_generated_files = vec![
            GeneratedFile::new(
                FilePath::new(format!("{package}/pubspec.yaml"))?,
                PUBSPEC
                    .replace("{{ artifact_name }}", &package)
                    .replace("{{ resolution }}", resolution),
            ),
            GeneratedFile::new(
                FilePath::new(format!("{package}/hook/build.dart"))?,
                BUILD_HOOK.replace("{{ artifact_name }}", &artifact),
            ),
        ];
        let package_files = GeneratedOutput::new(package_generated_files, Vec::new());
        Ok(GeneratedOutput::combine([source, package_files]))
    }
}
