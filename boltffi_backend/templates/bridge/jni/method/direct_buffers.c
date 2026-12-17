{%- for parameter in method.parameters() %}
{%- if let NativeParameterKind::Bytes(bytes) = parameter.kind() %}
    if (!boltffi_jni_direct_buffer_address(env, {{ bytes.name() }}, (jlong){{ bytes.length() }}, &{{ bytes.pointer() }})) {
        goto __boltffi_error;
    }
{%- if let Some(writeback) = bytes.writeback() %}
    {{ writeback.local() }}.input = boltffi_span((const uint8_t *){{ bytes.pointer() }}, (uintptr_t){{ bytes.length() }});
{%- endif %}
{%- endif %}
{%- endfor %}
