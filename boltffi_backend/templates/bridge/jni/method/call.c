{%- if let Some(fallible) = method.fallible %}
    {{ fallible.c_type() }} __boltffi_fallible = {{ method.c_function }}({{ method.arguments }});
{%- else if method.returns_void %}
    (void)env;
    {{ method.c_function }}({{ method.arguments }});
{%- else if method.checks_status %}
    {{ method.c_result_type }} __boltffi_status = {{ method.c_function }}({{ method.arguments }});
{%- else %}
    (void)env;
    {{ method.c_result_type }} __boltffi_result = {{ method.c_function }}({{ method.arguments }});
{%- endif %}
{% include "bridge/jni/method/cleanup_arrays.c" %}
{%- if method.checks_status || method.checks_completion_status %}
    if (__boltffi_status.code != 0) {
        boltffi_jni_throw_status(env, __boltffi_status);
{%- include "bridge/jni/method/error_return_nested.c" %}
    }
{%- endif %}
{% include "bridge/jni/method/outcome.c" %}
{% include "bridge/jni/method/writebacks.c" %}
{%- if method.checks_status && method.returns_bytes %}
    return boltffi_jni_buffer_to_byte_array(env, {{ method.return_value }});
{%- else if method.checks_status %}
    return;
{%- else %}
{% include "bridge/jni/method/return.c" %}
{%- endif %}
