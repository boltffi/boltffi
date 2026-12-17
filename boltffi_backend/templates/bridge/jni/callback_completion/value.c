{%- if payload.is_bytes() %}
    {{ payload.c_type() }} payload = boltffi_jni_byte_array_to_buffer(env, result);
    if ((*env)->ExceptionCheck(env)) {
        {{ free_buffer }}(payload);
        goto __boltffi_payload_failed;
    }
{%- else if let Some(option) = payload.option() %}
    {{ payload.c_type() }} payload = {{ option.from_java() }}(env, result);
{%- else if payload.is_record() %}
    {{ payload.c_type() }} payload = {0};
    if (!boltffi_jni_read_record(env, result, (uintptr_t)sizeof(payload), &payload)) {
        goto __boltffi_payload_failed;
    }
{%- else if let Some(create_handle) = payload.callback_handle_constructor() %}
    {{ payload.c_type() }} payload = {{ create_handle }}((uint64_t)result);
{%- else %}
    (void)env;
    {{ payload.c_type() }} payload = ({{ payload.c_type() }})result;
{%- endif %}
