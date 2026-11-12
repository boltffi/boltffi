{%- for closure_handle in method.closure_handles %}
    {{ closure_handle.handle }} = {{ closure_handle.handle_new }}(env, {{ closure_handle.closure }});
    if ((*env)->ExceptionCheck(env)) {
        goto __boltffi_fail;
    }
{%- endfor %}
