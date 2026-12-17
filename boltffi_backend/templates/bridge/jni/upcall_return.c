{%- match returns %}
{%- when JvmMethodReturn::Option { c_type, value } %}
    {{ c_type }} result = {{ value.from_java() }}(env, ({{ value.jni_type() }})__boltffi_return_array);
    (*env)->DeleteLocalRef(env, __boltffi_return_array);
{%- when JvmMethodReturn::Bytes { c_type } %}
    {{ c_type }} result = boltffi_jni_byte_array_to_buffer(env, __boltffi_return_array);
    (*env)->DeleteLocalRef(env, __boltffi_return_array);
    if ((*env)->ExceptionCheck(env)) {
        {{ free_buffer }}(result);
        goto __boltffi_fail;
    }
{%- when JvmMethodReturn::Record { c_type } %}
    {{ c_type }} result = {0};
    if (!boltffi_jni_read_record(env, __boltffi_return_array, (uintptr_t)sizeof(result), &result)) {
        (*env)->DeleteLocalRef(env, __boltffi_return_array);
        goto __boltffi_fail;
    }
    (*env)->DeleteLocalRef(env, __boltffi_return_array);
{%- when JvmMethodReturn::CallbackHandle { c_type, create_handle } %}
    {{ c_type }} result = {{ create_handle }}((uint64_t)__boltffi_return_handle);
{%- when JvmMethodReturn::Closure { c_type, call, release } %}
    {{ c_type }} result = ({{ c_type }}){
        .call = {{ call }},
        .context = (void *)(uintptr_t)__boltffi_return_handle,
        .release = {{ release }},
    };
{%- when JvmMethodReturn::Value { .. } | JvmMethodReturn::Void { .. } %}
{%- endmatch %}