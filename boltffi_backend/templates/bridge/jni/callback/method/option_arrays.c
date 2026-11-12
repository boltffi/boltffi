{%- for option in method.option_arrays %}
    {{ option.array }} = {{ option.to_java }}(env, {{ option.parameter }});
    if ((*env)->ExceptionCheck(env)) {
        goto __boltffi_fail;
    }
{%- endfor %}
