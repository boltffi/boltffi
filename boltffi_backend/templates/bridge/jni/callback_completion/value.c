{%- if invoker.payload_bytes %}
    {{ invoker.payload_c_type }} payload = boltffi_jni_byte_array_to_buffer(env, result);
    if ((*env)->ExceptionCheck(env)) {
        {{ free_buffer }}(payload);
        goto __boltffi_payload_failed;
    }
{%- else if let Some(from_java) = invoker.payload_from_java %}
    {{ invoker.payload_c_type }} payload = {{ from_java }}(env, result);
{%- else if invoker.payload_record %}
    {{ invoker.payload_c_type }} payload = {0};
    if (!boltffi_jni_read_record(env, result, (uintptr_t)sizeof(payload), &payload)) {
        goto __boltffi_payload_failed;
    }
{%- else if invoker.payload_callback_handle %}
    {%- match invoker.payload_create_handle %}
    {%- when Some with (create_handle) %}
    {{ invoker.payload_c_type }} payload = {{ create_handle }}((uint64_t)result);
    {%- when None %}
    {{ invoker.payload_c_type }} payload = {0};
    {%- endmatch %}
{%- else %}
    (void)env;
    {{ invoker.payload_c_type }} payload = ({{ invoker.payload_c_type }})result;
{%- endif %}
