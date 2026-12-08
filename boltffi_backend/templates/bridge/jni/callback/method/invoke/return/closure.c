    {%- match method.closure_return %}
    {%- when Some with (closure_return) %}
    {{ method.c_value_type }} result = ({{ method.c_value_type }}){
        .call = {{ closure_return.invoke }},
        .context = (void *)(uintptr_t)__boltffi_return_handle,
        .release = {{ closure_return.release }},
    };
    {%- when None %}
    {{ method.c_value_type }} result = {{ method.failure_value }};
    {%- endmatch %}
