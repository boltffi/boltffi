{%- match method.completion %}
{%- when Some with (completion) %}
{% include "bridge/jni/callback/handle_method/completion.c" %}
{%- when None %}
{%- endmatch %}

JNIEXPORT {{ method.return_type }} JNICALL {{ method.symbol }}(JNIEnv *env, jclass cls, jlong __boltffi_callback{% for parameter in method.parameters %}, {{ parameter.ty }} {{ parameter.name }}{% endfor %}
{%- match method.completion %}
{%- when Some with (completion) %}, jlong {{ completion.context }}
{%- when None %}
{%- endmatch %}) {
    (void)cls;
{% include "bridge/jni/method/locals.c" %}
    BoltFFICallbackHandle *callback_handle = boltffi_jni_callback_handle_ref(__boltffi_callback);
    const {{ method.vtable_type }} *vtable = callback_handle == NULL ? NULL : (const {{ method.vtable_type }} *)callback_handle->vtable;
    if (callback_handle == NULL || callback_handle->handle == 0 || vtable == NULL || vtable->{{ method.slot }} == NULL) {
        boltffi_jni_throw_runtime(env, "BoltFFI callback handle was null or invalid");
        goto __boltffi_error;
    }
{% include "bridge/jni/method/borrowed_arrays.c" %}
{% include "bridge/jni/method/direct_buffers.c" %}
{% include "bridge/jni/method/records.c" %}
{%- if method.returns_closure %}
{%- match method.closure_return %}
{%- when Some with (closure_return) %}
    {{ closure_return.carrier }} {{ closure_return.local }} = vtable->{{ method.slot }}({{ method.arguments }});
{% include "bridge/jni/method/cleanup_arrays.c" %}
{% include "bridge/jni/method/writebacks.c" %}
    return {{ method.return_value }};
{%- when None %}
{%- endmatch %}
{%- else if let Some(fallible) = method.fallible %}
    {{ fallible.c_type() }} __boltffi_fallible = vtable->{{ method.slot }}({{ method.arguments }});
{% include "bridge/jni/method/cleanup_arrays.c" %}
{% include "bridge/jni/method/outcome.c" %}
{% include "bridge/jni/method/writebacks.c" %}
{% include "bridge/jni/method/return.c" %}
{%- else if method.returns_void %}
    vtable->{{ method.slot }}({{ method.arguments }});
{% include "bridge/jni/method/cleanup_arrays.c" %}
{% include "bridge/jni/method/writebacks.c" %}
    return;
{%- else if method.checks_status %}
    {{ method.c_result_type }} status = vtable->{{ method.slot }}({{ method.arguments }});
{% include "bridge/jni/method/cleanup_arrays.c" %}
    if (status.code != 0) {
        boltffi_jni_throw_status(env, status);
{%- include "bridge/jni/method/error_return_nested.c" %}
    }
{% include "bridge/jni/method/writebacks.c" %}
    return;
{%- else %}
    {{ method.c_result_type }} __boltffi_result = vtable->{{ method.slot }}({{ method.arguments }});
{% include "bridge/jni/method/cleanup_arrays.c" %}
{% include "bridge/jni/method/writebacks.c" %}
{% include "bridge/jni/method/return.c" %}
{%- endif %}
__boltffi_error:
{%- include "bridge/jni/method/cleanup_arrays.c" %}
{%- include "bridge/jni/method/error_return.c" %}
}
