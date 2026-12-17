static {{ callback.vtable_type() }} {{ callback.vtable() }} = {
    .free = {{ callback.free() }},
    .clone = {{ callback.clone_callback() }},
{%- for method in callback.methods() %}
    .{{ method.method() }} = {{ method.function() }},
{%- endfor %}
};
