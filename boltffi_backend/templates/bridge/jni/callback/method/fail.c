{% for completion in method.completions() %}
    {{ completion.callback() }}({{ completion.failure_arguments() }});
{% endfor -%}
{% if let Some(fallible) = method.fallible() %}
    return ({{ fallible }}){ .outcome = 1, .error = callback_error };
{%- else if let JvmMethodReturn::Void { .. } = method.returns() %}
    return;
{%- else %}
    return {{ method.returns().failure_value() }};
{%- endif %}
