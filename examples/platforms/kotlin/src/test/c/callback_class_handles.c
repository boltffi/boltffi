#include <jni.h>
#include <pthread.h>
#include <stdlib.h>
#include "demo.h"

typedef struct {
    BoltFFICallbackHandle callback;
    uint64_t first;
    uint64_t second;
    bool failed;
} CallbackDelivery;

static void *deliver_malformed_pair(void *argument) {
    CallbackDelivery *delivery = argument;
    const uint8_t truncated_label[] = {4, 0, 0, 0, 'p'};
    const ___FallibleMessageReceiverVTable *vtable = delivery->callback.vtable;
    FfiFallible_int32_t paired = vtable->pair(
        delivery->callback.handle, delivery->first,
        boltffi_span(truncated_label, sizeof(truncated_label)), delivery->second
    );
    vtable->free(delivery->callback.handle);
    delivery->failed = paired.outcome != 0;
    if (paired.outcome != 0) boltffi_free_buf(paired.error);
    return NULL;
}

JNIEXPORT jboolean JNICALL
Java_com_boltffi_demo_CallbackClassHandleFaults_deliverMalformedPair(
    JNIEnv *environment, jclass declaring_class, jlong identity, jlong first, jlong second
) {
    (void)environment;
    (void)declaring_class;
    CallbackDelivery delivery = {
        .callback = boltffi_create_callback_4demo23FallibleMessageReceiver((uint64_t)identity),
        .first = (uint64_t)first,
        .second = (uint64_t)second,
        .failed = false
    };
    pthread_t worker;
    if (pthread_create(&worker, NULL, deliver_malformed_pair, &delivery) != 0) {
        const ___FallibleMessageReceiverVTable *vtable = delivery.callback.vtable;
        vtable->free(delivery.callback.handle);
        boltffi_release_class_4demo12OwnedMessage(delivery.first);
        boltffi_release_class_4demo12OwnedMessage(delivery.second);
        return JNI_FALSE;
    }
    if (pthread_join(worker, NULL) != 0) abort();
    return delivery.failed ? JNI_TRUE : JNI_FALSE;
}
