JNIEXPORT void JNICALL {{ invoker.success().as_identifier() }}(JNIEnv *env, jclass cls, jlong callback, jlong context{% if let Some(payload) = invoker.payload() %}, {{ payload.jni_type() }} result{% endif %}) {
    (void)cls;
    void (*complete)(void *, FfiStatus{% if let Some(payload) = invoker.payload() %}, {{ payload.c_type() }}{% endif %}) = (void (*)(void *, FfiStatus{% if let Some(payload) = invoker.payload() %}, {{ payload.c_type() }}{% endif %}))callback;
{%- if let Some(payload) = invoker.payload() %}
{% include "bridge/jni/callback_completion/value.c" %}
    complete((void *)context, (FfiStatus){.code = 0}, payload);
{%- if payload.is_bytes() || payload.is_record() %}
    return;
__boltffi_payload_failed:
{%- if payload.is_bytes() %}
    complete((void *)context, (FfiStatus){.code = 1}, boltffi_jni_callback_error(env));
{%- else %}
    boltffi_jni_clear_exception(env);
    complete((void *)context, (FfiStatus){.code = 1}, ({{ payload.c_type() }}){0});
{%- endif %}
{%- endif %}
{%- else %}
    (void)env;
    complete((void *)context, (FfiStatus){.code = 0});
{%- endif %}
}

JNIEXPORT void JNICALL {{ invoker.failure().as_identifier() }}(JNIEnv *env, jclass cls, jlong callback, jlong context, jthrowable exception) {
    (void)cls;
    void (*complete)(void *, FfiStatus{% if let Some(payload) = invoker.payload() %}, {{ payload.c_type() }}{% endif %}) = (void (*)(void *, FfiStatus{% if let Some(payload) = invoker.payload() %}, {{ payload.c_type() }}{% endif %}))callback;
{%- match invoker.payload() %}
{%- when Some with (payload) %}
{%- if payload.is_bytes() %}
    complete((void *)context, (FfiStatus){.code = 1}, boltffi_jni_encode_callback_error(env, exception));
{%- else %}
    (void)env;
    (void)exception;
    complete((void *)context, (FfiStatus){.code = 1}, ({{ payload.c_type() }}){0});
{%- endif %}
{%- when None %}
    (void)env;
    (void)exception;
    complete((void *)context, (FfiStatus){.code = 1});
{%- endmatch %}
}
