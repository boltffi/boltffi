
JNIEXPORT jbyteArray JNICALL {{ batch.symbol() }}(JNIEnv *env, jclass cls, jlong subscription, jlong max_count) {
    (void)cls;
    if (max_count < 0) {
        boltffi_jni_throw_illegal_argument(env, "BoltFFI stream batch size was negative");
        return NULL;
    }
    uintptr_t __boltffi_capacity = (uintptr_t)max_count;
    if (__boltffi_capacity != 0 && __boltffi_capacity > ((uintptr_t)SIZE_MAX / (uintptr_t){{ batch.item_size() }})) {
        boltffi_jni_throw_runtime(env, "BoltFFI stream batch allocation is too large");
        return NULL;
    }
    uintptr_t __boltffi_byte_capacity = __boltffi_capacity * (uintptr_t){{ batch.item_size() }};
    uint8_t *__boltffi_items = NULL;
    if (__boltffi_byte_capacity != 0) {
        __boltffi_items = (uint8_t *)malloc((size_t)__boltffi_byte_capacity);
        if (__boltffi_items == NULL) {
            boltffi_jni_throw_runtime(env, "failed to allocate BoltFFI stream batch buffer");
            return NULL;
        }
    }
    uintptr_t __boltffi_count = {{ batch.c_function().name() }}(({{ batch.subscription_type() }})subscription, boltffi_span_mut(__boltffi_items, __boltffi_capacity));
    if (__boltffi_count > __boltffi_capacity) {
        free(__boltffi_items);
        boltffi_jni_throw_runtime(env, "BoltFFI stream returned more items than requested");
        return NULL;
    }
    uintptr_t __boltffi_byte_len = __boltffi_count * (uintptr_t){{ batch.item_size() }};
    jbyteArray __boltffi_array = boltffi_jni_bytes_to_byte_array(env, __boltffi_items, __boltffi_byte_len);
    free(__boltffi_items);
    return __boltffi_array;
}
