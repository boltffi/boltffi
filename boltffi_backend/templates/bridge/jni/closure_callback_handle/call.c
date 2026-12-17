{%- let returns = closure.returns() %}
JNIEXPORT {{ returns.jni_type() }} JNICALL {{ handle.call_symbol() }}(JNIEnv *env, jclass cls, jlong value{% for parameter in closure.handle_parameters() %}, {{ parameter.declaration() }}{% endfor %}) {
    (void)env;
    (void)cls;
    {{ handle.ty() }} *closure = {{ handle.ref_function() }}(value);
    if (closure == NULL || closure->call == NULL) {
{%- if let JvmMethodReturn::Void { .. } = returns %}
        return;
{%- else %}
        return {{ returns.jni_failure_value() }};
{%- endif %}
    }
{% include "bridge/jni/closure/handle_setup.c" %}
{%- if let Some(fallible) = closure.fallible() %}
    {{ fallible }} __boltffi_fallible = closure->call(closure->context{% if !closure.arguments().is_empty() %}, {{ closure.rust_arguments() }}{% endif %});
{% include "bridge/jni/closure/handle_cleanup.c" %}
    if (__boltffi_fallible.outcome != 0) {
        boltffi_jni_throw_outcome(env, __boltffi_fallible.outcome, __boltffi_fallible.error);
{%- include "bridge/jni/closure/handle_fail.c" %}
    }
{%- if let JvmMethodReturn::Void { .. } = returns %}
{%- else %}
    {{ returns.c_type() }} result = __boltffi_fallible.success;
{%- endif %}
{%- else if let JvmMethodReturn::Void { .. } = returns %}
    closure->call(closure->context{% if !closure.arguments().is_empty() %}, {{ closure.rust_arguments() }}{% endif %});
{% include "bridge/jni/closure/handle_cleanup.c" %}
{%- else %}
    {{ returns.c_type() }} result = closure->call(closure->context{% if !closure.arguments().is_empty() %}, {{ closure.rust_arguments() }}{% endif %});
{% include "bridge/jni/closure/handle_cleanup.c" %}
{%- endif %}
{%- match returns %}
{%- when JvmMethodReturn::Void { .. } %}
    return;
{%- when JvmMethodReturn::Bytes { .. } %}
    return boltffi_jni_buffer_to_byte_array(env, result);
{%- when JvmMethodReturn::Record { .. } %}
    return boltffi_jni_record_to_byte_array(env, &result, (uintptr_t)sizeof(result));
{%- when JvmMethodReturn::CallbackHandle { .. } %}
    return boltffi_jni_callback_handle_new_owned(env, result);
{%- else %}
    return ({{ returns.jni_type() }})result;
{%- endmatch %}
}
