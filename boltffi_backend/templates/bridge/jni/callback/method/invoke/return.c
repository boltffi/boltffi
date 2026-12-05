{%- if let Some(option) = method.option_return %}
    {{ method.c_value_type }} result = {{ option.from_java }}(env, ({{ option.array_type }})__boltffi_return_array);
    (*env)->DeleteLocalRef(env, __boltffi_return_array);
{%- else if method.returns_bytes %}
{% include "bridge/jni/callback/method/invoke/return/bytes.c" %}
{%- else if method.returns_record %}
{% include "bridge/jni/callback/method/invoke/return/record.c" %}
{%- else if method.returns_callback_handle %}
{% include "bridge/jni/callback/method/invoke/return/callback_handle.c" %}
{%- else if method.returns_closure %}
{% include "bridge/jni/callback/method/invoke/return/closure.c" %}
{%- endif %}
