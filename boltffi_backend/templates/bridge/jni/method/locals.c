{%- for parameter in method.parameters() %}
{%- if let NativeParameterKind::DirectVector(vector) = parameter.kind() %}
    {{ vector.element_type() }} *{{ vector.pointer() }} = NULL;
    jsize {{ vector.length() }} = 0;
{%- if let Some(stack) = vector.stack_copy() %}
    {{ vector.element_type() }} __boltffi_{{ vector.name() }}_stack[{{ stack.max_len() }}];
    bool __boltffi_{{ vector.name() }}_needs_release = false;
{%- endif %}
{%- endif %}
{%- endfor %}
{%- for parameter in method.parameters() %}
{%- if let NativeParameterKind::Bytes(bytes) = parameter.kind() %}
    void *{{ bytes.pointer() }} = NULL;
{%- if let Some(writeback) = bytes.writeback() %}
    FfiWriteback {{ writeback.local() }} = {0};
{%- endif %}
{%- endif %}
{%- endfor %}
{%- for parameter in method.parameters() %}
{%- if let NativeParameterKind::Record(record) = parameter.kind() %}
    void *{{ record.pointer() }} = NULL;
    {{ record.c_type() }} {{ record.local() }};
{%- endif %}
{%- endfor %}
