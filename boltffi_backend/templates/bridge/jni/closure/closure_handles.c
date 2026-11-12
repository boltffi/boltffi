{%- for handle in closure.closure_handles %}
    {{ handle.handle }} = {{ handle.handle_new }}(env, {{ handle.closure }});
    if ((*env)->ExceptionCheck(env)) {
        goto __boltffi_fail;
    }
{%- endfor %}
