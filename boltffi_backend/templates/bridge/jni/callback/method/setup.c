{%- for argument in UpcallArgument::in_phase_order(method.arguments()) %}
{%- match argument.kind() %}
{%- when UpcallKind::Bytes { array, .. } %}
    {{ array }} = boltffi_jni_bytes_to_byte_array(env, {{ argument.pointer() }}, {{ argument.length() }});
    if ({{ array }} == NULL) {
        goto __boltffi_fail;
    }
{%- when UpcallKind::Vector { array, vector, .. } %}
{% include "bridge/jni/callback/method/direct_vector.c" %}
{%- when UpcallKind::Record { array, .. } %}
    {{ array }} = boltffi_jni_record_to_byte_array(env, &{{ argument.span() }}, (uintptr_t)sizeof({{ argument.span() }}));
    if ({{ array }} == NULL) {
        goto __boltffi_fail;
    }
{%- when UpcallKind::Option { array, option } %}
    {{ array }} = {{ option.to_java() }}(env, {{ argument.span() }});
    if ((*env)->ExceptionCheck(env)) {
        goto __boltffi_fail;
    }
{%- when UpcallKind::Callback { handle } %}
    {{ handle }} = boltffi_jni_callback_handle_new_owned(env, {{ argument.span() }});
    if ((*env)->ExceptionCheck(env)) {
        goto __boltffi_fail;
    }
{%- when UpcallKind::Closure { handle, new, .. } %}
    {{ handle }} = {{ new }}(env, {{ argument.span() }});
    if ((*env)->ExceptionCheck(env)) {
        goto __boltffi_fail;
    }
{%- else %}
{%- endmatch %}
{%- endfor %}
