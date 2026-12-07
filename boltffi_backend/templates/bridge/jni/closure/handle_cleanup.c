{%- for argument in UpcallArgument::in_phase_order(closure.arguments()) %}
{%- match argument.kind() %}
{%- when UpcallKind::Bytes { buffer, .. } %}
    {{ free_buffer }}({{ buffer }});
{%- when UpcallKind::Vector { array, vector, pointer, .. } %}
    if ({{ pointer }} != NULL) {
{%- if vector.stack_copy().is_some() %}
        if ({{ array }}_needs_release) {
            (*env)->{{ vector.jni_type().array_elements_releaser() }}(env, {{ array }}, {{ pointer }}, JNI_ABORT);
        }
{%- else %}
        (*env)->{{ vector.jni_type().array_elements_releaser() }}(env, {{ array }}, {{ pointer }}, JNI_ABORT);
{%- endif %}
    }
{%- else %}
{%- endmatch %}
{%- endfor %}
