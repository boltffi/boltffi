{%- if let Some(fallible) = method.fallible %}
    if (__boltffi_fallible.outcome != 0) {
        boltffi_jni_throw_outcome(env, __boltffi_fallible.outcome, __boltffi_fallible.error);
{%- include "bridge/jni/method/error_return_nested.c" %}
    }
{%- if !method.returns_void %}
    {{ method.c_result_type }} __boltffi_result = __boltffi_fallible.success;
{%- endif %}
{%- endif %}
