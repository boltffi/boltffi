final class {{ option.native() }} extends $$ffi.Struct {
  @$$ffi.Bool()
  external bool isSome;

  @{{ value.native() }}()
  external {{ value.dart() }} value;
}
