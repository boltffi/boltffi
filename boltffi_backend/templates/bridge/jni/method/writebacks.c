{%- for parameter in method.record_buffers %}
{%- if parameter.mutated %}
    memcpy({{ parameter.pointer }}, &{{ parameter.local }}, sizeof({{ parameter.c_type }}));
{%- endif %}
{%- endfor %}
