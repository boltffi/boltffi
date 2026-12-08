static {{ closure.c_return_type }} {{ closure.call }}(void *user_data{% for parameter in closure.c_parameters %}, {{ parameter.declaration() }}{% endfor %}) {
    JNIEnv *env = NULL;
    int attached = 0;
    if (!boltffi_jni_enter(&env, &attached)) {
{%- if let Some(fallible) = closure.fallible %}
        return ({{ fallible }}){ .outcome = 1, .error = {{ callback_error }}(NULL, 0) };
{%- else if closure.returns_void %}
        return;
{%- else %}
        return {{ closure.failure_value }};
{%- endif %}
    }
    jlong handle = (jlong)(uintptr_t)user_data;
{% include "bridge/jni/closure/byte_array_declarations.c" %}
{% include "bridge/jni/closure/closure_handle_declarations.c" %}
{% include "bridge/jni/closure/direct_vector_declarations.c" %}
{% include "bridge/jni/closure/record_declarations.c" %}
{% include "bridge/jni/closure/option_array_declarations.c" %}
{% include "bridge/jni/closure/byte_arrays.c" %}
{% include "bridge/jni/closure/direct_vectors.c" %}
{% include "bridge/jni/closure/records.c" %}
{% include "bridge/jni/closure/option_arrays.c" %}
{% include "bridge/jni/closure/closure_handles.c" %}
{%- if closure.returns_void %}
    (*env)->CallStaticVoidMethod(env, {{ closure.global_class }}, {{ closure.call_method }}, handle{% if closure.has_jni_arguments %}, {{ closure.jni_arguments }}{% endif %});
{%- if closure.fallible.is_some() %}
    if ((*env)->ExceptionCheck(env)) {
        goto __boltffi_fail;
    }
{%- else %}
    boltffi_jni_clear_exception(env);
{%- endif %}
{% include "bridge/jni/closure/cleanup.c" %}
    boltffi_jni_exit(env, attached);
{%- else %}
{%- if closure.option_return.is_some() %}
    jobject __boltffi_return_array = (*env)->CallStaticObjectMethod(env, {{ closure.global_class }}, {{ closure.call_method }}, handle{% if closure.has_jni_arguments %}, {{ closure.jni_arguments }}{% endif %});
{%- else if closure.returns_byte_array %}
    jbyteArray __boltffi_return_array = (jbyteArray)(*env)->CallStaticObjectMethod(env, {{ closure.global_class }}, {{ closure.call_method }}, handle{% if closure.has_jni_arguments %}, {{ closure.jni_arguments }}{% endif %});
{%- else if closure.returns_callback_handle %}
    jlong __boltffi_return_handle = (*env)->CallStaticLongMethod(env, {{ closure.global_class }}, {{ closure.call_method }}, handle{% if closure.has_jni_arguments %}, {{ closure.jni_arguments }}{% endif %});
{%- else %}
    {{ closure.c_value_type }} result = ({{ closure.c_value_type }})(*env)->CallStatic{{ closure.call_method_suffix }}Method(env, {{ closure.global_class }}, {{ closure.call_method }}, handle{% if closure.has_jni_arguments %}, {{ closure.jni_arguments }}{% endif %});
{%- endif %}
    if ((*env)->ExceptionCheck(env)) {
        goto __boltffi_fail;
    }
{%- if let Some(option) = closure.option_return %}
    {{ closure.c_value_type }} result = {{ option.from_java }}(env, ({{ option.array_type }})__boltffi_return_array);
    (*env)->DeleteLocalRef(env, __boltffi_return_array);
{%- else if closure.returns_bytes %}
    {{ closure.c_value_type }} result = boltffi_jni_byte_array_to_buffer(env, __boltffi_return_array);
    (*env)->DeleteLocalRef(env, __boltffi_return_array);
    if ((*env)->ExceptionCheck(env)) {
        {{ free_buffer }}(result);
        goto __boltffi_fail;
    }
{%- else if closure.returns_record %}
    {{ closure.c_value_type }} result = {0};
    if (!boltffi_jni_read_record(env, __boltffi_return_array, (uintptr_t)sizeof(result), &result)) {
        (*env)->DeleteLocalRef(env, __boltffi_return_array);
        goto __boltffi_fail;
    }
    (*env)->DeleteLocalRef(env, __boltffi_return_array);
{%- else if closure.returns_callback_handle %}
    {%- match closure.callback_handle_constructor %}
    {%- when Some with (create_handle) %}
    {{ closure.c_value_type }} result = {{ create_handle }}((uint64_t)__boltffi_return_handle);
    {%- when None %}
    {{ closure.c_value_type }} result = {{ closure.failure_value }};
    {%- endmatch %}
{%- endif %}
{% include "bridge/jni/closure/cleanup.c" %}
    boltffi_jni_exit(env, attached);
{%- if let Some(fallible) = closure.fallible %}
    return ({{ fallible }}){ .outcome = 0, .success = result };
{%- else %}
    return result;
{%- endif %}
{%- endif %}
{%- if let Some(fallible) = closure.fallible %}
{%- if closure.returns_void %}
    return ({{ fallible }}){ .outcome = 0 };
{%- endif %}
{%- else if closure.returns_void %}
    return;
{%- endif %}
__boltffi_fail:;
{%- if closure.returns_error %}
    FfiBuf_u8 callback_error = boltffi_jni_callback_error(env);
{%- endif %}
{% include "bridge/jni/closure/cleanup.c" %}
    boltffi_jni_clear_exception(env);
    boltffi_jni_exit(env, attached);
{% include "bridge/jni/closure/fail.c" %}
}
