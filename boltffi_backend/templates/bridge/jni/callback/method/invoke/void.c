    (*env)->CallStaticVoidMethod(env, {{ callback.global_class() }}, {{ method.method_id() }}, {{ method.jni_arguments() }});
    if ((*env)->ExceptionCheck(env)) {
        goto __boltffi_fail;
    }
{% include "bridge/jni/callback/method/cleanup.c" %}
    boltffi_jni_exit(env, attached);
{%- if let Some(fallible) = method.fallible() %}
    return ({{ fallible }}){ .outcome = 0 };
{%- else %}
    return;
{%- endif %}
