{%- for argument in UpcallArgument::in_phase_order(closure.arguments()) %}
{%- match argument.kind() %}
{%- when UpcallKind::Closure { handle, release, .. } %}
    {{ release }}({{ handle }});
{%- else %}
{%- if let Some(array) = argument.array() %}
    if ({{ array }} != NULL) {
        (*env)->DeleteLocalRef(env, {{ array }});
    }
{%- endif %}
{%- endmatch %}
{%- endfor %}
