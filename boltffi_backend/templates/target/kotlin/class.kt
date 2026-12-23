{%- import "target/kotlin/function.kt" as functions -%}
{{ class.documentation() }}class {{ class.name() }} internal constructor(private val __boltffi_handle: java.util.concurrent.atomic.AtomicLong) : AutoCloseable {

    override fun close() {
        val handle = __boltffi_handle.getAndSet(0L)
        if (handle != 0L) {
            Native.{{ class.release() }}(handle)
        }
    }

    internal fun __boltffiTakeHandle(): Long {
        val handle = __boltffi_handle.getAndSet(0L)
        check(handle != 0L) { "{{ class.name() }} is closed" }
        return handle
    }

    internal fun boltffiHandle(): Long {
        val handle = __boltffi_handle.get()
        check(handle != 0L) { "{{ class.name() }} is closed" }
        return handle
    }
{%- for initializer in class.initializers() %}
{%- if initializer.constructor() %}

{{ initializer.call().documentation().indented("    ") }}    constructor({% for parameter in initializer.call().parameters() %}{{ parameter.declaration() }}{% if !loop.last %}, {% endif %}{% endfor %}) : this({{ initializer.call().name() }}({% for parameter in initializer.call().parameters() %}{{ parameter.name() }}{% if !loop.last %}, {% endif %}{% endfor %}).__boltffi_handle)
{%- endif %}
{%- endfor %}
{%- if !class.initializers().is_empty() || !class.static_methods().is_empty() || !constants.is_empty() %}

    companion object {
{%- for constant in constants %}

{{ constant }}
{%- endfor %}
{%- for initializer in class.initializers() %}
{{ initializer.call().documentation().indented("        ") }}        {% if initializer.constructor() %}private {% endif %}{% if initializer.call().async_call().is_some() %}suspend {% endif %}fun {{ initializer.call().name() }}({% for parameter in initializer.call().parameters() %}{% if initializer.constructor() %}{{ parameter.name() }}: {{ parameter.ty() }}{% else %}{{ parameter.declaration() }}{% endif %}{% if !loop.last %}, {% endif %}{% endfor %}){% if let Some(return_type) = initializer.call().returns() %}: {{ return_type }}{% endif %} {
{%- call functions::body(initializer.call(), "        ") %}{% endcall %}
        }
{%- endfor %}
{%- for method in class.static_methods() %}
{% call functions::exported_call(method, "        ") %}{% endcall %}
{%- endfor %}
    }
{%- endif %}
{%- for method in class.instance_methods() %}

{% call functions::exported_call(method, "    ") %}{% endcall %}
{%- endfor %}
}
