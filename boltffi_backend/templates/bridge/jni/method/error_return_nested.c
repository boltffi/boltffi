{%- match method.returns().success() %}
{%- when NativeReturn::Bytes | NativeReturn::StatusWriteback(_) | NativeReturn::Record(_) %}
        return NULL;
{%- when NativeReturn::Void | NativeReturn::Status | NativeReturn::Deferred(_) %}
        return;
{%- when NativeReturn::Value(scalar) %}
{%- if scalar.jni_type().is_boolean() %}
        return JNI_FALSE;
{%- else %}
        return 0;
{%- endif %}
{%- else %}
        return 0;
{%- endmatch %}
