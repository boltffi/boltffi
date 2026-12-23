{%- import "target/kotlin/function.kt" as functions %}
{%- if enumeration.c_style() %}
{%- if let Some(value_type) = enumeration.value_type() %}
{%- if enumeration.error() %}
{{ enumeration.documentation() }}sealed class {{ enumeration.name() }}(val value: {{ value_type }}) : Exception() {
{%- else %}
{{ enumeration.documentation() }}enum class {{ enumeration.name() }}(val value: {{ value_type }}) {
{%- endif %}
{%- for variant in enumeration.c_style_variants() %}
{%- if enumeration.error() %}
{{ variant.documentation().indented("    ") }}    object {{ variant.name() }} : {{ enumeration.name() }}({{ variant.value() }})
{%- else %}
{{ variant.documentation().indented("    ") }}    {{ variant.name() }}({{ variant.value() }}){% if !loop.last %},{% else %};{% endif %}
{%- endif %}
{%- endfor %}

    companion object {
        fun fromValue(value: {{ value_type }}): {{ enumeration.name() }} =
{%- if enumeration.error() %}
            when (value) {
{%- for variant in enumeration.c_style_variants() %}
                {{ variant.value() }} -> {{ variant.name() }}
{%- endfor %}
                else -> throw IllegalArgumentException("unknown {{ enumeration.name() }} value: $value")
            }
{%- else %}
            entries.first { it.value == value }
{%- endif %}
{%- for constant in constants %}

{{ constant }}
{%- endfor %}
{%- for initializer in enumeration.initializers() %}

{% call functions::exported_call(initializer, "        ") %}{% endcall %}
{%- endfor %}
{%- for method in enumeration.static_methods() %}

{% call functions::exported_call(method, "        ") %}{% endcall %}
{%- endfor %}
    }
{%- for method in enumeration.instance_methods() %}

{% call functions::exported_call(method, "    ") %}{% endcall %}
{%- endfor %}
}
{%- endif %}
{%- else if enumeration.data() %}
{{ enumeration.documentation() }}sealed class {{ enumeration.name() }}{% if enumeration.error() %} : Exception(){% endif %} {
    internal abstract fun wireSize(): {{ enumeration.wire_size_type() }}

    internal abstract fun writeTo(writer: WireWriter)

    internal fun toByteArray(): ByteArray {
        val buffer = WireWriterPool.acquire(wireSize())
        val writer = buffer.writer
        try {
            writeTo(writer)
            return buffer.bytes()
        } finally {
            buffer.close()
        }
    }

{% for variant in enumeration.data_variants() %}
{%- if variant.unit() %}
{{ variant.documentation().indented("    ") }}    object {{ variant.name() }} : {{ enumeration.name() }}() {
        internal override fun wireSize(): {{ enumeration.wire_size_type() }} {
            return {{ variant.size() }}
        }

        internal override fun writeTo(writer: WireWriter) {
            {{ variant.tag_write() }}
        }
    }
{%- else %}
{{ variant.documentation().indented("    ") }}    data class {{ variant.name() }}(
{%- for field in variant.fields() %}
{{ field.documentation().indented("        ") }}        {% if variant.overrides_message(field.name()) %}override {% endif %}val {{ field.name() }}: {{ field.ty() }}{% if !loop.last %},{% endif %}
{%- endfor %}
    ) : {{ enumeration.name() }}() {
        internal override fun wireSize(): {{ enumeration.wire_size_type() }} {
            return {{ variant.size() }}
        }

        internal override fun writeTo(writer: WireWriter) {
            {{ variant.tag_write() }}
{%- for field in variant.fields() %}
            {{ field.write() }}
{%- endfor %}
        }
{%- if let Some(equality) = variant.equality() %}

{{ equality }}
{%- endif %}
    }
{%- endif %}
{%- endfor %}

    companion object {
        internal fun fromReader(reader: WireReader): {{ enumeration.name() }} {
            val tag = reader.readU32()
            return when (tag) {
{%- for variant in enumeration.data_variants() %}
                {{ variant.tag() }} -> {{ variant.read() }}
{%- endfor %}
                else -> {{ enumeration.unknown_tag() }}
            }
        }

        internal fun fromByteArray(bytes: ByteArray): {{ enumeration.name() }} {
            val reader = WireReader(bytes)
            return fromReader(reader)
        }
{%- for constant in constants %}

{{ constant }}
{%- endfor %}
{%- for initializer in enumeration.initializers() %}

{% call functions::exported_call(initializer, "        ") %}{% endcall %}
{%- endfor %}
{%- for method in enumeration.static_methods() %}

{% call functions::exported_call(method, "        ") %}{% endcall %}
{%- endfor %}
    }
{%- for method in enumeration.instance_methods() %}

{% call functions::exported_call(method, "    ") %}{% endcall %}
{%- endfor %}
}
{%- endif %}
