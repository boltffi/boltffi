{%- import "target/kotlin/function.kt" as functions %}
{%- match constant.body() %}
{%- when Body::Inline with (inline) %}
{%- match inline %}
{%- when Inline::Stored with (value) %}
{{ constant.documentation() }}val {{ value.name() }}: {{ value.ty() }} = {{ value.value() }}
{%- when Inline::Computed with (value) %}
{{ constant.documentation() }}val {{ value.name() }}: {{ value.ty() }}
    get() = {{ value.value() }}
{%- endmatch %}
{%- when Body::Accessor with (accessor) %}
{{ constant.documentation() }}val {{ accessor.name() }}{% if let Some(return_type) = accessor.returns() %}: {{ return_type }}{% endif %}
    get() {
{%- call functions::body(accessor, "    ") %}{% endcall %}
    }
{%- endmatch %}
