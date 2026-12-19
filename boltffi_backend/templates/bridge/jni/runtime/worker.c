#if defined(BOLTFFI_JNI_WORKER_SCOPES) && !defined(__ANDROID__)
// Keep the per-call ABI and behavior unless the generated bridge and
// application both opt in. Android already owns its thread attachment cache.
extern bool boltffi_jni_worker_acquire_v1(void);
extern bool boltffi_jni_worker_register_v1(void (*detach)(void));
extern void boltffi_jni_worker_release_v1(void);

#define BOLTFFI_JNI_SCOPED_FRAME 2

static void boltffi_jni_worker_detach(void) {
    if (boltffi_jni_vm != NULL) {
        (*boltffi_jni_vm)->DetachCurrentThread(boltffi_jni_vm);
    }
}

static bool boltffi_jni_worker_enter(JNIEnv **env, jint status, int *attached) {
    JavaVM *vm = boltffi_jni_vm;
    if (status == JNI_EDETACHED) {
        if ((*vm)->AttachCurrentThreadAsDaemon(vm, (void **)env, NULL) != JNI_OK) {
            boltffi_jni_worker_release_v1();
            return false;
        }
        if (!boltffi_jni_worker_register_v1(boltffi_jni_worker_detach)) {
            // No cached ownership. Use the default per-call detach path.
            *attached = 1;
            boltffi_jni_worker_release_v1();
            return true;
        }
    }
    JNIEnv *current = *env;
    if ((*current)->PushLocalFrame(current, BOLTFFI_JNI_LOCAL_FRAME_CAPACITY) != JNI_OK) {
        boltffi_jni_clear_exception(current);
        boltffi_jni_worker_release_v1();
        return false;
    }
    *attached = BOLTFFI_JNI_SCOPED_FRAME;
    return true;
}
#endif
