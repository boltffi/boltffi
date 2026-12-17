{%- let returns = method.returns() %}
{%- let class = callback.global_class() %}
{%- let method_id = method.method_id() %}
{%- let arguments = method.jni_arguments() %}
{%- include "bridge/jni/upcall_raw_return.c" %}
    if ((*env)->ExceptionCheck(env)) {
        goto __boltffi_fail;
    }
{% include "bridge/jni/upcall_return.c" %}
{% include "bridge/jni/callback/method/cleanup.c" %}
    boltffi_jni_exit(env, attached);
{%- if let Some(fallible) = method.fallible() %}
    return ({{ fallible }}){ .outcome = 0, .success = result };
{%- else %}
    return result;
{%- endif %}
