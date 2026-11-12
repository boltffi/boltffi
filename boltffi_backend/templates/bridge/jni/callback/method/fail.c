{% for completion in method.completions %}
    {{ completion.callback }}({{ completion.failure_arguments }});
{% endfor -%}
{% if let Some(fallible) = method.fallible %}
    return ({{ fallible }}){ .outcome = 1, .error = callback_error };
{%- else if method.returns_void %}
    return;
{%- else %}
    return {{ method.failure_value }};
{%- endif %}
