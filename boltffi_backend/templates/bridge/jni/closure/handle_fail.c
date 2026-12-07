{%- if let JvmMethodReturn::Void { .. } = closure.returns() %}
        return;
{%- else %}
        return {{ closure.returns().jni_failure_value() }};
{%- endif %}
