    if ({{ argument.length() }} > (uintptr_t)INT32_MAX) {
        boltffi_jni_throw_runtime(env, "BoltFFI vector argument too large for Java array");
        goto __boltffi_fail;
    }
    {{ array }} = (*env)->{{ vector.jni_type().new_array() }}(env, (jsize){{ argument.length() }});
    if ({{ array }} == NULL) {
        goto __boltffi_fail;
    }
    (*env)->{{ vector.jni_type().set_array_region() }}(env, {{ array }}, 0, (jsize){{ argument.length() }}, (const {{ vector.jni_type().as_type_fragment() }} *){{ argument.pointer() }});
    if ((*env)->ExceptionCheck(env)) {
        goto __boltffi_fail;
    }
