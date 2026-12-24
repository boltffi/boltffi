static inline void boltffi_jni_exit(JNIEnv *env, int attached) {
#if defined(__ANDROID__)
    if (env != NULL) {
        (*env)->PopLocalFrame(env, NULL);
        boltffi_jni_clear_exception(env);
    }
#elif defined(BOLTFFI_JNI_WORKER_SCOPES)
    if (attached == BOLTFFI_JNI_SCOPED_FRAME) {
        (*env)->PopLocalFrame(env, NULL);
        boltffi_jni_worker_release_v1();
        return;
    }
#else
    (void)env;
#endif
    if (attached) {
        (*boltffi_jni_vm)->DetachCurrentThread(boltffi_jni_vm);
    }
}
