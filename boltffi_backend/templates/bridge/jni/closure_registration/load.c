static bool {{ closure.load() }}(JNIEnv *env) {
    if (!boltffi_jni_lookup_global_class_with_diagnostic(env, {{ ModifiedUtf8::new(closure.class().as_jni_class_name().as_str()).lookup() }}, {{ ModifiedUtf8::new(closure.class().as_jni_class_name().as_str()).diagnostic() }}, &{{ closure.global_class() }})) {
        return false;
    }
    if (!boltffi_jni_lookup_static_method_with_diagnostic(env, {{ closure.global_class() }}, {{ ModifiedUtf8::new(closure.class().as_jni_class_name().as_str()).diagnostic() }}, "call", "call", {{ ModifiedUtf8::new(closure.method_signature().as_str()).lookup() }}, {{ ModifiedUtf8::new(closure.method_signature().as_str()).diagnostic() }}, &{{ closure.call_method() }})) {
        goto fail;
    }
    if (!boltffi_jni_lookup_static_method_with_diagnostic(env, {{ closure.global_class() }}, {{ ModifiedUtf8::new(closure.class().as_jni_class_name().as_str()).diagnostic() }}, "free", "free", "(J)V", "(J)V", &{{ closure.free_method() }})) {
        goto fail;
    }
    return true;
fail:
    (*env)->DeleteGlobalRef(env, {{ closure.global_class() }});
    {{ closure.global_class() }} = NULL;
    return false;
}
