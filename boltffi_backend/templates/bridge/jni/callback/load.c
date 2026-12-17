static bool {{ callback.load() }}(JNIEnv *env) {
    if (!boltffi_jni_lookup_global_class_with_diagnostic(env, {{ ModifiedUtf8::new(callback.class().as_jni_class_name().as_str()).lookup() }}, {{ ModifiedUtf8::new(callback.class().as_jni_class_name().as_str()).diagnostic() }}, &{{ callback.global_class() }})) {
        return false;
    }
    if (!boltffi_jni_lookup_static_method_with_diagnostic(env, {{ callback.global_class() }}, {{ ModifiedUtf8::new(callback.class().as_jni_class_name().as_str()).diagnostic() }}, "free", "free", "(J)V", "(J)V", &{{ callback.free_method() }})) {
        goto fail;
    }
    if (!boltffi_jni_lookup_static_method_with_diagnostic(env, {{ callback.global_class() }}, {{ ModifiedUtf8::new(callback.class().as_jni_class_name().as_str()).diagnostic() }}, "clone", "clone", "(J)J", "(J)J", &{{ callback.clone_method() }})) {
        goto fail;
    }
{%- for method in callback.methods() %}
    if (!boltffi_jni_lookup_static_method_with_diagnostic(env, {{ callback.global_class() }}, {{ ModifiedUtf8::new(callback.class().as_jni_class_name().as_str()).diagnostic() }}, {{ ModifiedUtf8::new(method.method().as_str()).lookup() }}, {{ ModifiedUtf8::new(method.method().as_str()).diagnostic() }}, {{ ModifiedUtf8::new(method.signature()).lookup() }}, {{ ModifiedUtf8::new(method.signature()).diagnostic() }}, &{{ method.method_id() }})) {
        goto fail;
    }
{%- endfor %}
{%- for method in callback.handle_methods() %}
{%- match method.completion() %}
{%- when Some with (completion) %}
    if (!boltffi_jni_lookup_static_method_with_diagnostic(env, {{ callback.global_class() }}, {{ ModifiedUtf8::new(callback.class().as_jni_class_name().as_str()).diagnostic() }}, {{ ModifiedUtf8::new(completion.success_method().as_str()).lookup() }}, {{ ModifiedUtf8::new(completion.success_method().as_str()).diagnostic() }}, {{ ModifiedUtf8::new(completion.success_signature()).lookup() }}, {{ ModifiedUtf8::new(completion.success_signature()).diagnostic() }}, &{{ completion.success_method_id() }})) {
        goto fail;
    }
    if (!boltffi_jni_lookup_static_method_with_diagnostic(env, {{ callback.global_class() }}, {{ ModifiedUtf8::new(callback.class().as_jni_class_name().as_str()).diagnostic() }}, {{ ModifiedUtf8::new(completion.failure_method().as_str()).lookup() }}, {{ ModifiedUtf8::new(completion.failure_method().as_str()).diagnostic() }}, {{ ModifiedUtf8::new("(J)V").lookup() }}, {{ ModifiedUtf8::new("(J)V").diagnostic() }}, &{{ completion.failure_method_id() }})) {
        goto fail;
    }
{%- when None %}
{%- endmatch %}
{%- endfor %}
    {{ callback.register() }}(&{{ callback.vtable() }});
    return true;
fail:
    (*env)->DeleteGlobalRef(env, {{ callback.global_class() }});
    {{ callback.global_class() }} = NULL;
    return false;
}
