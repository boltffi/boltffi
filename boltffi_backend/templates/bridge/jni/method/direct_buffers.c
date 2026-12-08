{%- for parameter in method.direct_buffers %}
    if (!boltffi_jni_direct_buffer_address(env, {{ parameter.name }}, (jlong){{ parameter.length }}, &{{ parameter.pointer }})) {
        goto __boltffi_error;
    }
{%- if let Some(writeback) = parameter.writeback %}
    {{ writeback.local }}.input = boltffi_span((const uint8_t *){{ parameter.pointer }}, (uintptr_t){{ parameter.length }});
{%- endif %}
{%- endfor %}
