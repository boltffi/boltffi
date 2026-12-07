{%- for argument in UpcallArgument::in_phase_order(closure.arguments()) %}
{%- if let UpcallKind::Bytes { array, .. } = argument.kind() %}
    {{ array }} = boltffi_jni_bytes_to_byte_array(env, {{ argument.pointer() }}, {{ argument.length() }});
    if ({{ array }} == NULL) {
        goto __boltffi_fail;
    }
{%- endif %}
{%- endfor %}

{# #}
{%- for argument in UpcallArgument::in_phase_order(closure.arguments()) %}
{%- if let UpcallKind::Vector { array, vector, .. } = argument.kind() %}
    if ({{ argument.length() }} > (uintptr_t)INT32_MAX) {
        boltffi_jni_throw_runtime(env, "BoltFFI vector argument too large for Java array");
        goto __boltffi_fail;
    }
    {{ array }} = (*env)->{{ vector.jni_type().new_array() }}(env, (jsize){{ argument.length() }});
    if ({{ array }} == NULL) {
        goto __boltffi_fail;
    }
    (*env)->{{ vector.jni_type().set_array_region() }}(env, {{ array }}, 0, (jsize){{ argument.length() }}, (const {{ vector.jni_type().as_type_fragment() }} *){{ argument.pointer() }});
    if ((*env)->ExceptionCheck(env)) {
        goto __boltffi_fail;
    }
{%- endif %}
{%- endfor %}

{# #}
{%- for argument in UpcallArgument::in_phase_order(closure.arguments()) %}
{%- if let UpcallKind::Record { array, .. } = argument.kind() %}
    {{ array }} = boltffi_jni_record_to_byte_array(env, &{{ argument.span() }}, (uintptr_t)sizeof({{ argument.span() }}));
    if ({{ array }} == NULL) {
        goto __boltffi_fail;
    }
{# #}
{%- endif %}
{%- endfor %}

{# #}
{%- for argument in UpcallArgument::in_phase_order(closure.arguments()) %}
{%- if let UpcallKind::Option { array, option } = argument.kind() %}
    {{ array }} = {{ option.to_java() }}(env, {{ argument.span() }});
    if ((*env)->ExceptionCheck(env)) {
        goto __boltffi_fail;
    }
{# #}
{%- endif %}
{%- endfor %}

{# #}
{%- for argument in UpcallArgument::in_phase_order(closure.arguments()) %}
{%- if let UpcallKind::Closure { handle, new, .. } = argument.kind() %}
    {{ handle }} = {{ new }}(env, {{ argument.span() }});
    if ((*env)->ExceptionCheck(env)) {
        goto __boltffi_fail;
    }
{%- endif %}
{%- endfor %}
