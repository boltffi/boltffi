{%- for parameter in method.parameters() %}
{%- if let NativeParameterKind::DirectVector(vector) = parameter.kind() %}
    if ({{ vector.name() }} == NULL) {
        boltffi_jni_throw_illegal_argument(env, "BoltFFI array argument was null");
        goto __boltffi_error;
    }
    {{ vector.length() }} = (*env)->GetArrayLength(env, {{ vector.name() }});
{%- if let Some(stack) = vector.stack_copy() %}
    if ({{ vector.length() }} <= (jsize){{ stack.max_len() }}) {
        (*env)->{{ stack.region_getter() }}(env, {{ vector.name() }}, 0, {{ vector.length() }}, __boltffi_{{ vector.name() }}_stack);
        if ((*env)->ExceptionCheck(env)) {
            goto __boltffi_error;
        }
        {{ vector.pointer() }} = __boltffi_{{ vector.name() }}_stack;
    } else {
        {{ vector.pointer() }} = (*env)->{{ vector.getter() }}(env, {{ vector.name() }}, NULL);
        if ({{ vector.pointer() }} == NULL) {
            goto __boltffi_error;
        }
        __boltffi_{{ vector.name() }}_needs_release = true;
    }
{%- else %}
    {{ vector.pointer() }} = (*env)->{{ vector.getter() }}(env, {{ vector.name() }}, NULL);
    if ({{ vector.pointer() }} == NULL) {
        goto __boltffi_error;
    }
{%- endif %}
{%- endif %}
{%- endfor %}
