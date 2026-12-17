{%- match method.returns().success() %}
{%- when NativeReturn::Void %}
    return;
{%- when NativeReturn::Bytes %}
    return boltffi_jni_buffer_to_byte_array(env, __boltffi_result);
{%- when NativeReturn::Record(_) %}
    return boltffi_jni_record_to_byte_array(env, &__boltffi_result, (uintptr_t)sizeof(__boltffi_result));
{%- else %}
    return {{ method.returned()? }};
{%- endmatch %}
