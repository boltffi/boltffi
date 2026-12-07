{%- if let Some(fallible) = completion.fallible() %}
static void {{ completion.function() }}(void *context, FfiStatus status, {{ fallible }} __boltffi_completed) {
    if (status.code == 0 && __boltffi_completed.outcome != 0) {
        {{ free_buffer }}(__boltffi_completed.error);
        status.code = 1;
    }
{%- if let Some(payload) = completion.payload() %}
    {{ payload.c_type() }} result = __boltffi_completed.success;
{%- endif %}
{%- else %}
static void {{ completion.function() }}(void *context, FfiStatus status{% if let Some(payload) = completion.payload() %}, {{ payload.c_type() }} result{% endif %}) {
{%- endif %}
    JNIEnv *env = NULL;
    int attached = 0;
    if (!boltffi_jni_enter(&env, &attached)) {
{%- if let Some(payload) = completion.payload() %}
{%- if payload.is_bytes() %}
        if (status.code == 0) {
            {{ free_buffer }}(result);
        }
{%- else if payload.callback_handle_constructor().is_some() %}
        if (status.code == 0) {
            boltffi_jni_release_callback_value(result);
        }
{%- endif %}
{%- endif %}
        return;
    }
    if (status.code != 0) {
        (*env)->CallStaticVoidMethod(env, {{ callback.global_class() }}, {{ completion.failure_method_id() }}, (jlong)(uintptr_t)context);
        boltffi_jni_clear_exception(env);
        boltffi_jni_exit(env, attached);
        return;
    }
{%- match completion.payload() %}
{%- when Some with (payload) %}
{%- if payload.is_bytes() %}
    jbyteArray payload = boltffi_jni_buffer_to_byte_array(env, result);
    if ((*env)->ExceptionCheck(env)) {
        boltffi_jni_clear_exception(env);
        (*env)->CallStaticVoidMethod(env, {{ callback.global_class() }}, {{ completion.failure_method_id() }}, (jlong)(uintptr_t)context);
    } else {
        (*env)->CallStaticVoidMethod(env, {{ callback.global_class() }}, {{ completion.success_method_id() }}, (jlong)(uintptr_t)context, payload);
    }
    if (payload != NULL) {
        (*env)->DeleteLocalRef(env, payload);
    }
{%- else if payload.is_record() %}
    jbyteArray payload = boltffi_jni_record_to_byte_array(env, &result, (uintptr_t)sizeof(result));
    if ((*env)->ExceptionCheck(env)) {
        boltffi_jni_clear_exception(env);
        (*env)->CallStaticVoidMethod(env, {{ callback.global_class() }}, {{ completion.failure_method_id() }}, (jlong)(uintptr_t)context);
    } else {
        (*env)->CallStaticVoidMethod(env, {{ callback.global_class() }}, {{ completion.success_method_id() }}, (jlong)(uintptr_t)context, payload);
    }
    if (payload != NULL) {
        (*env)->DeleteLocalRef(env, payload);
    }
{%- else if payload.callback_handle_constructor().is_some() %}
    jlong payload = boltffi_jni_callback_handle_new_owned(env, result);
    if ((*env)->ExceptionCheck(env)) {
        boltffi_jni_clear_exception(env);
        (*env)->CallStaticVoidMethod(env, {{ callback.global_class() }}, {{ completion.failure_method_id() }}, (jlong)(uintptr_t)context);
    } else {
        (*env)->CallStaticVoidMethod(env, {{ callback.global_class() }}, {{ completion.success_method_id() }}, (jlong)(uintptr_t)context, payload);
    }
{%- else %}
    (*env)->CallStaticVoidMethod(env, {{ callback.global_class() }}, {{ completion.success_method_id() }}, (jlong)(uintptr_t)context, ({{ payload.jni_type() }})result);
{%- endif %}
{%- when None %}
    (*env)->CallStaticVoidMethod(env, {{ callback.global_class() }}, {{ completion.success_method_id() }}, (jlong)(uintptr_t)context);
{%- endmatch %}
    boltffi_jni_clear_exception(env);
    boltffi_jni_exit(env, attached);
}
