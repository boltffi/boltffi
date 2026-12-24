use std::collections::BTreeSet;

use askama::Template as AskamaTemplate;

use crate::bridge::jni::contract::{Helper, UpcallArgument, UpcallKind};
use crate::{
    bridge::{
        c::{Identifier, Literal},
        jni::{
            CallbackHandleLifecycle, JniBridgeContract, JniHeaderStyle, JvmMethodReturn,
            NativeParameterKind, NativeReturn, name::ModifiedUtf8,
        },
    },
    core::Result,
};

#[derive(AskamaTemplate)]
#[template(path = "bridge/jni/source.c", escape = "none")]
struct SourceFileTemplate<'contract> {
    contract: &'contract JniBridgeContract,
    worker_scopes: bool,
    helpers: BTreeSet<Helper>,
    c_header: String,
    class_name: ModifiedUtf8,
    error_buffer_exception_class: Literal,
    free_buffer: &'contract Identifier,
    buffer_with_len: &'contract Identifier,
    callback_error: &'contract Identifier,
    callback_clone_symbol: Identifier,
    callback_release_symbol: Identifier,
}

/// JNI C source rendered from a JNI bridge contract.
pub struct SourceFile;

impl SourceFile {
    /// Renders the generated JNI C source file.
    pub fn render(contract: &JniBridgeContract, worker_scopes: bool) -> Result<String> {
        let lifecycle = match contract.callback_handle_lifecycle() {
            Some(lifecycle) => lifecycle.clone(),
            None => CallbackHandleLifecycle::new(contract.class())?,
        };
        let rendered = SourceFileTemplate {
            contract,
            worker_scopes,
            helpers: contract.helpers(),
            c_header: match contract.header_style() {
                JniHeaderStyle::Quoted => Literal::string(contract.c_header().as_str()).to_string(),
                JniHeaderStyle::SearchPath => format!("<{}>", contract.c_header().as_str()),
            },
            class_name: ModifiedUtf8::new(&contract.class().as_jni_class_name()),
            error_buffer_exception_class: ModifiedUtf8::new(
                &contract
                    .class()
                    .sibling_class("BoltFfiErrorBufferException")?
                    .as_jni_class_name(),
            )
            .lookup(),
            free_buffer: contract.free_buffer(),
            buffer_with_len: contract.buffer_with_len(),
            callback_error: contract.callback_error(),
            callback_clone_symbol: lifecycle.clone_symbol().clone(),
            callback_release_symbol: lifecycle.release_symbol().clone(),
        }
        .render()?;

        Ok(Self::format_source(rendered))
    }

    fn format_source(rendered: String) -> String {
        let mut previous_blank = false;
        let mut source = rendered
            .lines()
            .fold(Vec::new(), |mut lines, line| {
                let blank = line.trim().is_empty();
                if blank {
                    if !previous_blank {
                        lines.push(line);
                    }
                    previous_blank = true;
                    return lines;
                }

                if lines
                    .last()
                    .is_some_and(|previous| Self::needs_section_break(previous, line))
                {
                    lines.push("");
                }

                previous_blank = blank;
                lines.push(line);
                lines
            })
            .join("\n");

        source.push('\n');
        source
    }

    fn needs_section_break(previous: &str, current: &str) -> bool {
        !previous.trim().is_empty()
            && !current.starts_with(' ')
            && !current.starts_with('\t')
            && matches!(previous, "}" | "};" | "#endif")
            && Self::starts_top_level_declaration(current)
    }

    fn starts_top_level_declaration(line: &str) -> bool {
        line.starts_with("JNIEXPORT")
            || line.starts_with("static ")
            || line.starts_with("typedef ")
            || line.starts_with("Ffi")
            || line.starts_with("Bolt")
    }
}
