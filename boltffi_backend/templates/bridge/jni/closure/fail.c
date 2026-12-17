{%- if let Some(fallible) = closure.fallible() %}
        return ({{ fallible }}){ .outcome = 1, .error = callback_error };
{%- else if let JvmMethodReturn::Void { .. } = closure.returns() %}
        return;
{%- else %}
        return {{ closure.returns().failure_value() }};
{%- endif %}
