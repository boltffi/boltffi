{%- if method.returns_void %}
    return;
{%- else if method.returns_bytes %}
    return boltffi_jni_buffer_to_byte_array(env, __boltffi_result);
{%- else if method.returns_record %}
    return boltffi_jni_record_to_byte_array(env, &__boltffi_result, (uintptr_t)sizeof(__boltffi_result));
{%- else %}
    return {{ method.return_value }};
{%- endif %}
