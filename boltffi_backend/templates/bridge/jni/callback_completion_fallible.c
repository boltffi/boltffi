JNIEXPORT void JNICALL {{ invoker.success().as_identifier() }}(JNIEnv *env, jclass cls, jlong callback, jlong context{% if let Some(payload) = invoker.payload() %}, {{ payload.jni_type() }} result{% endif %}) {
    (void)cls;
    void (*complete)(void *, FfiStatus, {{ fallible }}) = (void (*)(void *, FfiStatus, {{ fallible }}))callback;
{%- if let Some(payload) = invoker.payload() %}
{% include "bridge/jni/callback_completion/value.c" %}
    complete((void *)context, (FfiStatus){.code = 0}, ({{ fallible }}){ .outcome = 0, .success = payload });
{%- if payload.is_bytes() || payload.is_record() %}
    return;
__boltffi_payload_failed:
    complete((void *)context, (FfiStatus){.code = 0}, ({{ fallible }}){ .outcome = 1, .error = boltffi_jni_callback_error(env) });
{%- endif %}
{%- else %}
    (void)env;
    complete((void *)context, (FfiStatus){.code = 0}, ({{ fallible }}){ .outcome = 0 });
{%- endif %}
}

JNIEXPORT void JNICALL {{ invoker.failure().as_identifier() }}(JNIEnv *env, jclass cls, jlong callback, jlong context, jthrowable exception) {
    (void)cls;
    void (*complete)(void *, FfiStatus, {{ fallible }}) = (void (*)(void *, FfiStatus, {{ fallible }}))callback;
    FfiBuf_u8 error = {0};
    if (!boltffi_jni_declared_callback_error(env, exception, &error)) {
        error = boltffi_jni_encode_callback_error(env, exception);
    }
    complete((void *)context, (FfiStatus){.code = 0}, ({{ fallible }}){ .outcome = 1, .error = error });
}
