static {{ closure.c_return_type() }} {{ closure.call() }}(void *user_data{% for parameter in closure.c_parameters() %}, {{ parameter.declaration() }}{% endfor %}) {
    JNIEnv *env = NULL;
    int attached = 0;
{%- let returns = closure.returns() %}
{%- let class = closure.global_class() %}
{%- let method_id = closure.call_method() %}
{%- let arguments = closure.jni_arguments() %}
    if (!boltffi_jni_enter(&env, &attached)) {
{%- if let Some(fallible) = closure.fallible() %}
        return ({{ fallible }}){ .outcome = 1, .error = {{ callback_error }}(NULL, 0) };
{%- else if let JvmMethodReturn::Void { .. } = returns %}
        return;
{%- else %}
        return {{ returns.failure_value() }};
{%- endif %}
    }
    jlong handle = (jlong)(uintptr_t)user_data;
{% include "bridge/jni/closure/locals.c" %}
{% include "bridge/jni/closure/setup.c" %}
{%- if let JvmMethodReturn::Void { .. } = returns %}
    (*env)->CallStaticVoidMethod(env, {{ class }}, {{ method_id }}, {{ arguments }});
{%- if closure.fallible().is_some() %}
    if ((*env)->ExceptionCheck(env)) {
        goto __boltffi_fail;
    }
{%- else %}
    boltffi_jni_clear_exception(env);
{%- endif %}
{% include "bridge/jni/closure/cleanup.c" %}
    boltffi_jni_exit(env, attached);
{%- else %}
{%- include "bridge/jni/upcall_raw_return.c" %}
    if ((*env)->ExceptionCheck(env)) {
        goto __boltffi_fail;
    }
{%- include "bridge/jni/upcall_return.c" %}
{% include "bridge/jni/closure/cleanup.c" %}
    boltffi_jni_exit(env, attached);
{%- if let Some(fallible) = closure.fallible() %}
    return ({{ fallible }}){ .outcome = 0, .success = result };
{%- else %}
    return result;
{%- endif %}
{%- endif %}
{%- if let Some(fallible) = closure.fallible() %}
{%- if let JvmMethodReturn::Void { .. } = returns %}
    return ({{ fallible }}){ .outcome = 0 };
{%- endif %}
{%- else if let JvmMethodReturn::Void { .. } = returns %}
    return;
{%- endif %}
__boltffi_fail:;
{%- if closure.fallible().is_some() %}
    FfiBuf_u8 callback_error = boltffi_jni_callback_error(env);
{%- endif %}
{% include "bridge/jni/closure/cleanup.c" %}
    boltffi_jni_clear_exception(env);
    boltffi_jni_exit(env, attached);
{% include "bridge/jni/closure/fail.c" %}
}
