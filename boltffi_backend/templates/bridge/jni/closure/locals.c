{%- for argument in UpcallArgument::in_phase_order(closure.arguments()) %}
{%- match argument.kind() %}
{%- when UpcallKind::Bytes { array, .. } %}
    jbyteArray {{ array }} = NULL;
{%- else %}
{%- endmatch %}
{%- endfor %}
{%- for argument in UpcallArgument::in_phase_order(closure.arguments()) %}
{%- match argument.kind() %}
{%- when UpcallKind::Closure { handle, .. } %}
    jlong {{ handle }} = 0;
{%- else %}
{%- endmatch %}
{%- endfor %}
{%- for argument in UpcallArgument::in_phase_order(closure.arguments()) %}
{%- match argument.kind() %}
{%- when UpcallKind::Vector { array, vector, .. } %}
    {{ vector.jni_type().as_array_type_fragment() }} {{ array }} = NULL;
{%- when UpcallKind::Record { array, .. } %}
    jbyteArray {{ array }} = NULL;
{# #}
{%- when UpcallKind::Option { array, option } %}
    {{ option.jni_type() }} {{ array }} = NULL;
{# #}
{%- else %}
{%- endmatch %}
{%- endfor %}
