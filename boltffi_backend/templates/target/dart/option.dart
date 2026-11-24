final class {{ option.native() }} extends $$ffi.Struct {
  @$$ffi.Bool()
  external bool isSome;

  @{{ value.native() }}()
  external {{ value.dart() }} value;

  @pragma('vm:prefer-inline')
  static {{ option.native() }} lent(int slot, {{ value.dart() }}? value) {
    final option = _k$lent{{ option.native() }}[slot];
    if (value == null) {
      option.isSome = false;
    } else {
      option
        ..isSome = true
        ..value = value;
    }
    return option;
  }
}

final _k$lent{{ option.native() }} = _$$BoltLent(() => $$ffi.Struct.create<{{ option.native() }}>());
