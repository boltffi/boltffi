static JavaVM *boltffi_jni_vm = NULL;
static jclass boltffi_jni_native_class = NULL;
static jclass boltffi_jni_error_buffer_class = NULL;

#define BOLTFFI_JNI_LOCAL_FRAME_CAPACITY 64
