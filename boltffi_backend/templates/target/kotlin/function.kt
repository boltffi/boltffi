{%- macro invocation(call, indent, padding) -%}
{%- let base %}{{ indent }}{{ padding }}{% endlet %}
{%- let writers = call.writers() %}
{%- if let Some(statement) = call.setup() %}
{{ base }}{{ statement }}
{%- endif %}
{%- for writer in writers.iter() %}
{%- let nesting = "    ".repeat(*loop.index0) %}
{{ base }}{{ nesting }}val {{ writer.buffer() }} = {{ writer.acquire() }}
{{ base }}{{ nesting }}try {
{%- for statement in writer.writes() %}
{{ base }}{{ nesting }}    {{ statement }}
{%- endfor %}
{%- endfor %}
{%- let nesting = "    ".repeat(writers.len()) %}
{%- for statement in call.call() %}
{{ base }}{{ nesting }}{{ statement }}
{%- endfor %}
{%- for writer in writers.iter().rev() %}
{%- let nesting = "    ".repeat(writers.len() - loop.index) %}
{{ base }}{{ nesting }}} finally {
{{ base }}{{ nesting }}    {{ writer.buffer() }}.close()
{{ base }}{{ nesting }}}
{%- endfor %}
{%- endmacro -%}
{%- macro body(call, indent) -%}
{%- if let Some(async_call) = call.async_call() %}
{%- if async_call.returns_value() %}
{{ indent }}    return boltffiCallAsync(
{%- else %}
{{ indent }}    boltffiCallAsync(
{%- endif %}
{{ indent }}        createFuture = {
{%- call invocation(call, indent, "            ") %}{% endcall %}
{{ indent }}        },
{{ indent }}        poll = { future, contHandle -> Native.{{ async_call.poll() }}(future, contHandle) },
{{ indent }}        complete = { future ->
{%- for statement in async_call.complete_body() %}
{{ indent }}            {{ statement }}
{%- endfor %}
{{ indent }}        },
{{ indent }}        free = { future -> Native.{{ async_call.free() }}(future) },
{{ indent }}        cancel = { future -> Native.{{ async_call.cancel() }}(future) },
{{ indent }}    )
{%- else %}
{%- call invocation(call, indent, "    ") %}{% endcall %}
{%- endif %}
{%- endmacro -%}
{%- macro exported_call(call, indent) -%}
{{ call.documentation().indented(indent) }}{{ indent }}{% if call.async_call().is_some() %}suspend {% endif %}fun {{ call.name() }}({% for parameter in call.parameters() %}{{ parameter.declaration() }}{% if !loop.last %}, {% endif %}{% endfor %}){% if let Some(return_type) = call.returns() %}: {{ return_type }}{% endif %} {
{%- call body(call, indent) %}{% endcall %}
{{ indent }}}
{%- endmacro -%}
{% call exported_call(function, "") %}{% endcall %}
