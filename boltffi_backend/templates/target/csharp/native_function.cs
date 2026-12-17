        [DllImport(LibName, EntryPoint = {{ function.entry_point }}, CallingConvention = global::System.Runtime.InteropServices.CallingConvention.Cdecl)]
{% if function.return_marshal_i1 %}        [return: MarshalAs(UnmanagedType.I1)]
{% endif %}        internal static extern {{ function.native_return_type }} {{ function.native_name }}({% for parameter in function.native_parameters %}{{ parameter }}{% if !loop.last %}, {% endif %}{% endfor %});{% if function.pins_arguments() %}

        internal static unsafe {{ function.native_return_type }} {{ function.native_name }}({% for parameter in function.native_parameters %}{{ parameter.managed_declaration(loop.index0) }}{% if !loop.last %}, {% endif %}{% endfor %})
        {
{% for parameter in function.native_parameters %}{% if let Some(fixed) = parameter.fixed_statement(loop.index0) %}            {{ fixed }}
{% endif %}{% endfor %}            {
{% for parameter in function.native_parameters %}{% if parameter.writes_back() %}                argument{{ loop.index0 }}.input = {{ NativeParameter::pinned_span(loop.index0) }};
{% endif %}{% endfor %}                {% if function.returns_native_value() %}return {% endif %}{{ function.native_name }}({% for parameter in function.native_parameters %}{{ parameter.native_argument(loop.index0) }}{% if !loop.last %}, {% endif %}{% endfor %});
            }
        }{% endif %}
