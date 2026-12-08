{%- if let Some(fallible) = closure.fallible %}
        return ({{ fallible }}){ .outcome = 1, .error = callback_error };
{%- else if closure.returns_void %}
        return;
{%- else %}
        return {{ closure.failure_value }};
{%- endif %}
