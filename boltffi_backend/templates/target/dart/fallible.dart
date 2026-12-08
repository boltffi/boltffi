final class {{ fallible.native() }} extends $$ffi.Struct {
  @$$ffi.Uint8()
  external int outcome;
{%- if let Some(success) = success %}
{% if success.native() != success.dart() %}
  @{{ success.native() }}()
{%- endif %}
  external {{ success.dart() }} success;
{%- endif %}

  external _$$BoltFFIBuf error;
}
