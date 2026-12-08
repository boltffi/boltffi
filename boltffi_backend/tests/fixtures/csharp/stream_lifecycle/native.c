#include <pthread.h>
#include <stdint.h>
#include <time.h>

static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t changed = PTHREAD_COND_INITIALIZER;
static int32_t entered;
static int32_t close_returned;
static int32_t returned;
static int32_t freed;
static int32_t freed_during_call;
static int32_t unsubscribed;
static int32_t native_calls;

static int32_t await_flag(int32_t *flag) {
    struct timespec deadline;
    clock_gettime(CLOCK_REALTIME, &deadline);
    deadline.tv_sec += 5;
    pthread_mutex_lock(&lock);
    while (*flag == 0 && pthread_cond_timedwait(&changed, &lock, &deadline) == 0) {
    }
    int32_t value = *flag;
    pthread_mutex_unlock(&lock);
    return value;
}

static void bump(int32_t *counter) {
    pthread_mutex_lock(&lock);
    *counter += 1;
    pthread_cond_broadcast(&changed);
    pthread_mutex_unlock(&lock);
}

int32_t boltffi_stream_4demo6Engine6points_wait(uint64_t subscription, uint32_t timeout) {
    (void)subscription;
    (void)timeout;
    bump(&native_calls);
    bump(&entered);
    await_flag(&close_returned);
    pthread_mutex_lock(&lock);
    freed_during_call = freed;
    pthread_mutex_unlock(&lock);
    bump(&returned);
    return -1;
}

uintptr_t boltffi_stream_4demo6Engine6points_pop_batch(
    uint64_t subscription,
    void *output,
    uintptr_t capacity
) {
    (void)subscription;
    (void)output;
    (void)capacity;
    bump(&native_calls);
    return 0;
}

void boltffi_stream_4demo6Engine6points_unsubscribe(uint64_t subscription) {
    (void)subscription;
    bump(&unsubscribed);
}

void boltffi_stream_4demo6Engine6points_free(uint64_t subscription) {
    (void)subscription;
    bump(&freed);
}

int32_t probe_entered(void) { return await_flag(&entered); }
void probe_close_returned(void) { bump(&close_returned); }
int32_t probe_returned(void) { return await_flag(&returned); }
int32_t probe_freed(void) { return await_flag(&freed); }

int32_t probe_freed_during_call(void) {
    pthread_mutex_lock(&lock);
    int32_t value = freed_during_call;
    pthread_mutex_unlock(&lock);
    return value;
}

int32_t probe_unsubscribed(void) {
    pthread_mutex_lock(&lock);
    int32_t value = unsubscribed;
    pthread_mutex_unlock(&lock);
    return value;
}

int32_t probe_native_calls(void) {
    pthread_mutex_lock(&lock);
    int32_t value = native_calls;
    pthread_mutex_unlock(&lock);
    return value;
}
