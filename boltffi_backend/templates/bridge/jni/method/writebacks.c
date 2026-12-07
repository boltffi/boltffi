{%- for parameter in method.parameters() %}
{%- if let NativeParameterKind::Record(record) = parameter.kind() %}
{%- if record.mutated() %}
    memcpy({{ record.pointer() }}, &{{ record.local() }}, sizeof({{ record.c_type() }}));
{%- endif %}
{%- endif %}
{%- endfor %}
