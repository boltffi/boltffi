{%- match method.returns() %}
{%- when NativeReturn::Fallible with (fallible) %}
    {{ fallible.c_type() }} __boltffi_fallible = {{ method.c_function().name() }}({{ method.arguments()? }});
{%- when NativeReturn::Void %}
    (void)env;
    {{ method.c_function().name() }}({{ method.arguments()? }});
{%- when NativeReturn::Status | NativeReturn::StatusWriteback(_) %}
    {{ method.c_result_type()? }} __boltffi_status = {{ method.c_function().name() }}({{ method.arguments()? }});
{%- else %}
    (void)env;
    {{ method.c_result_type()? }} __boltffi_result = {{ method.c_function().name() }}({{ method.arguments()? }});
{%- endmatch %}
{% include "bridge/jni/method/cleanup_arrays.c" %}
{%- if method.returns().checks_status() || method.checks_completion_status() %}
    if (__boltffi_status.code != 0) {
        boltffi_jni_throw_status(env, __boltffi_status);
{%- include "bridge/jni/method/error_return_nested.c" %}
    }
{%- endif %}
{% include "bridge/jni/method/outcome.c" %}
{% include "bridge/jni/method/writebacks.c" %}
{%- match method.returns() %}
{%- when NativeReturn::StatusWriteback(_) %}
    return boltffi_jni_buffer_to_byte_array(env, {{ method.returned()? }});
{%- when NativeReturn::Status %}
    return;
{%- else %}
{% include "bridge/jni/method/return.c" %}
{%- endmatch %}
