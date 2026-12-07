static {{ handle.ty() }} *{{ handle.ref_function() }}(jlong value) {
    return value == 0 ? NULL : ({{ handle.ty() }} *)(uintptr_t)value;
}
