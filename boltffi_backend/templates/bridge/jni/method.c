JNIEXPORT {{ method.jni_type() }} JNICALL {{ method.symbol() }}(JNIEnv *env, jclass cls{% for parameter in method.jni_parameters() %}, {{ parameter.declaration() }}{% endfor %}) {
    (void)cls;
{% include "bridge/jni/method/locals.c" %}
{%- if method.checks_completion_status() %}
    FfiStatus __boltffi_status = (FfiStatus){0};
{%- endif %}
{% include "bridge/jni/method/borrowed_arrays.c" %}
{% include "bridge/jni/method/direct_buffers.c" %}
{% include "bridge/jni/method/records.c" %}
{% include "bridge/jni/method/call.c" %}
{%- if method.has_error_label() %}
__boltffi_error:
{%- for cleanup in method.owned_class_cleanup()? %}
    {{ cleanup }};
{%- endfor %}
{%- include "bridge/jni/method/cleanup_arrays.c" %}
{%- include "bridge/jni/method/error_return.c" %}
{%- endif %}
}
