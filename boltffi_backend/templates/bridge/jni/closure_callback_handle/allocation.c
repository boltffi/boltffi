static void {{ handle.release_function() }}(jlong value) {
    {{ handle.ty() }} *closure = {{ handle.ref_function() }}(value);
    if (closure == NULL) {
        return;
    }
    if (closure->release != NULL) {
        closure->release(closure->context);
    }
    free(closure);
}

static jlong {{ handle.new_function() }}(JNIEnv *env, {{ handle.ty() }} value) {
    {{ handle.ty() }} *closure = ({{ handle.ty() }} *)malloc(sizeof({{ handle.ty() }}));
    if (closure == NULL) {
        if (value.release != NULL) {
            value.release(value.context);
        }
        boltffi_jni_throw_runtime(env, "failed to allocate BoltFFI closure handle");
        return 0;
    }
    *closure = value;
    return (jlong)(uintptr_t)closure;
}
