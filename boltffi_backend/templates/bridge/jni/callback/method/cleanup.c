{%- if method.transfers_classes() %}
    if (!__boltffi_classes_delivered) {
        boltffi_jni_clear_exception(env);
{%- for parameter in method.c_parameters() %}
{%- if let Some(release) = parameter.class_release() %}
        {{ release }}({{ parameter.name() }});
{%- endif %}
{%- endfor %}
        __boltffi_classes_delivered = 1;
    }
    if (__boltffi_class_delivery != NULL) {
        (*env)->DeleteLocalRef(env, __boltffi_class_delivery);
        __boltffi_class_delivery = NULL;
    }
{%- endif %}
{%- for argument in UpcallArgument::in_phase_order(method.arguments()) %}
{%- match argument.kind() %}
{%- when UpcallKind::Callback { handle } %}
    if ({{ handle }} != 0) {
        boltffi_jni_callback_handle_release(boltffi_jni_callback_handle_ref({{ handle }}));
        {{ handle }} = 0;
    }
{# #}
{%- when UpcallKind::Closure { handle, release, .. } %}
    if ({{ handle }} != 0) {
        {{ release }}({{ handle }});
        {{ handle }} = 0;
    }
{# #}
{%- else %}
{%- if let Some(array) = argument.array() %}
    if ({{ array }} != NULL) {
        (*env)->DeleteLocalRef(env, {{ array }});
        {{ array }} = NULL;
    }
{# #}
{%- endif %}
{%- endmatch %}
{%- endfor %}
