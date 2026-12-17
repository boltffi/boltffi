{%- for closure in contract.closures() %}
{%- if let Some(handle) = closure.callback_handle() %}
{% include "bridge/jni/closure_callback_handle/pointer.c" %}
{% include "bridge/jni/closure_callback_handle/allocation.c" %}
{% include "bridge/jni/closure_callback_handle/release.c" %}
{% include "bridge/jni/closure_callback_handle/call.c" %}
{%- endif %}
{%- endfor %}
