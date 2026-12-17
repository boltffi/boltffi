{%- for parameter in method.parameters() %}
{%- if let NativeParameterKind::Record(record) = parameter.kind() %}
    if (!boltffi_jni_direct_buffer_address(env, {{ record.name() }}, (jlong)sizeof({{ record.c_type() }}), &{{ record.pointer() }})) {
        goto __boltffi_error;
    }
    memcpy(&{{ record.local() }}, {{ record.pointer() }}, sizeof({{ record.c_type() }}));
{%- endif %}
{%- endfor %}
