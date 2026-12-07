{%- for callback in contract.callbacks() %}
{% include "bridge/jni/callback/registration.c" %}
{%- endfor %}
