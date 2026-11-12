{%- for option in closure.option_arrays %}
    {{ option.array_type }} {{ option.array }} = NULL;
{% endfor %}