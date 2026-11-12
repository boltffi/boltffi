JNIEXPORT void JNICALL {{ invoker.success }}(JNIEnv *env, jclass cls, jlong callback, jlong context{% if invoker.has_payload %}, {{ invoker.payload_jni_type }} result{% endif %}) {
    (void)cls;
    void (*complete)(void *, FfiStatus{% if invoker.has_payload %}, {{ invoker.payload_c_type }}{% endif %}) = (void (*)(void *, FfiStatus{% if invoker.has_payload %}, {{ invoker.payload_c_type }}{% endif %}))callback;
{%- if invoker.has_payload %}
{% include "bridge/jni/callback_completion/value.c" %}
    complete((void *)context, (FfiStatus){.code = 0}, payload);
{%- if invoker.payload_can_fail %}
    return;
__boltffi_payload_failed:
{%- if invoker.payload_bytes %}
    complete((void *)context, (FfiStatus){.code = 1}, boltffi_jni_callback_error(env));
{%- else %}
    boltffi_jni_clear_exception(env);
    complete((void *)context, (FfiStatus){.code = 1}, ({{ invoker.payload_c_type }}){0});
{%- endif %}
{%- endif %}
{%- else %}
    (void)env;
    complete((void *)context, (FfiStatus){.code = 0});
{%- endif %}
}

JNIEXPORT void JNICALL {{ invoker.failure }}(JNIEnv *env, jclass cls, jlong callback, jlong context, jthrowable exception) {
    (void)cls;
    void (*complete)(void *, FfiStatus{% if invoker.has_payload %}, {{ invoker.payload_c_type }}{% endif %}) = (void (*)(void *, FfiStatus{% if invoker.has_payload %}, {{ invoker.payload_c_type }}{% endif %}))callback;
{%- if invoker.payload_bytes %}
    complete((void *)context, (FfiStatus){.code = 1}, boltffi_jni_encode_callback_error(env, exception));
{%- else if invoker.has_payload %}
    (void)env;
    (void)exception;
    complete((void *)context, (FfiStatus){.code = 1}, ({{ invoker.payload_c_type }}){0});
{%- else %}
    (void)env;
    (void)exception;
    complete((void *)context, (FfiStatus){.code = 1});
{%- endif %}
}
