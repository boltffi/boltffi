{%- for parameter in method.parameters() %}
{%- if let NativeParameterKind::DirectVector(vector) = parameter.kind() %}
    if ({{ vector.pointer() }} != NULL) {
{%- if let Some(_) = vector.stack_copy() %}
        if (__boltffi_{{ vector.name() }}_needs_release) {
            (*env)->{{ vector.releaser() }}(env, {{ vector.name() }}, {{ vector.pointer() }}, {{ vector.release_mode() }});
        }
{%- else %}
        (*env)->{{ vector.releaser() }}(env, {{ vector.name() }}, {{ vector.pointer() }}, {{ vector.release_mode() }});
{%- endif %}
        {{ vector.pointer() }} = NULL;
    }
{%- endif %}
{%- endfor %}
