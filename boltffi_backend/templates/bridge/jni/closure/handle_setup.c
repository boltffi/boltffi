{%- for argument in UpcallArgument::in_phase_order(closure.arguments()) %}
{%- if let UpcallKind::Bytes { buffer, .. } = argument.kind() %}
    FfiBuf_u8 {{ buffer }} = {0};
{%- endif %}
{%- endfor %}
{# #}
{%- for argument in UpcallArgument::in_phase_order(closure.arguments()) %}
{%- if let UpcallKind::Bytes { array, buffer } = argument.kind() %}
    {{ buffer }} = boltffi_jni_byte_array_to_buffer(env, {{ array }});
    if ((*env)->ExceptionCheck(env)) {
{% include "bridge/jni/closure/handle_cleanup.c" %}
{% include "bridge/jni/closure/handle_fail.c" %}
    }
{%- endif %}
{%- endfor %}
{# #}
{%- for argument in UpcallArgument::in_phase_order(closure.arguments()) %}
{%- if let UpcallKind::Vector { array, vector, pointer, length } = argument.kind() %}
    {{ vector.jni_type().as_type_fragment() }} *{{ pointer }} = NULL;
    jsize {{ length }} = 0;
{%- if let Some(stack) = vector.stack_copy() %}
    {{ vector.jni_type().as_type_fragment() }} {{ array }}_stack[{{ stack.max_len() }}];
    bool {{ array }}_needs_release = false;
{%- endif %}
{%- endif %}
{%- endfor %}
{# #}
{%- for argument in UpcallArgument::in_phase_order(closure.arguments()) %}
{%- if let UpcallKind::Vector { array, vector, pointer, length } = argument.kind() %}
    if ({{ array }} == NULL) {
        boltffi_jni_throw_illegal_argument(env, "BoltFFI array argument was null");
{% include "bridge/jni/closure/handle_cleanup.c" %}
{% include "bridge/jni/closure/handle_fail.c" %}
    }
    {{ length }} = (*env)->GetArrayLength(env, {{ array }});
{%- if let Some(stack) = vector.stack_copy() %}
    if ({{ length }} <= (jsize){{ stack.max_len() }}) {
        (*env)->{{ stack.region_getter() }}(env, {{ array }}, 0, {{ length }}, {{ array }}_stack);
        if ((*env)->ExceptionCheck(env)) {
{% include "bridge/jni/closure/handle_cleanup.c" %}
{% include "bridge/jni/closure/handle_fail.c" %}
        }
        {{ pointer }} = {{ array }}_stack;
    } else {
        {{ pointer }} = (*env)->{{ vector.jni_type().array_elements_getter() }}(env, {{ array }}, NULL);
        if ({{ pointer }} == NULL) {
{% include "bridge/jni/closure/handle_cleanup.c" %}
{% include "bridge/jni/closure/handle_fail.c" %}
        }
        {{ array }}_needs_release = true;
    }
{%- else %}
    {{ pointer }} = (*env)->{{ vector.jni_type().array_elements_getter() }}(env, {{ array }}, NULL);
    if ({{ pointer }} == NULL) {
{% include "bridge/jni/closure/handle_cleanup.c" %}
{% include "bridge/jni/closure/handle_fail.c" %}
    }
{%- endif %}
{%- endif %}
{%- endfor %}
{# #}
{%- for argument in UpcallArgument::in_phase_order(closure.arguments()) %}
{%- if let UpcallKind::Record { value, .. } = argument.kind() %}
    {{ argument.ty() }} {{ value }} = {0};
    if (!boltffi_jni_read_record(env, {{ argument.span() }}, (uintptr_t)sizeof({{ value }}), &{{ value }})) {
{%- if let JvmMethodReturn::Void { .. } = closure.returns() %}
        return;
{%- else %}
        return {{ closure.returns().jni_failure_value() }};
{%- endif %}
    }
{# #}
{%- endif %}
{%- endfor %}
