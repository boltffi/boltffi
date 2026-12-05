#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#if defined(_MSC_VER)
#include <intrin.h>
#elif !defined(__cplusplus)
#include <stdatomic.h>
#endif

#ifdef __cplusplus
extern "C" {
#endif

typedef struct {
    int32_t code;
} FfiStatus;

#ifdef __cplusplus
static inline FfiStatus boltffi_status_from_code(int32_t code) {
    FfiStatus status = { code };
    return status;
}
#define FFI_STATUS_OK boltffi_status_from_code(0)
#define FFI_STATUS_NULL_POINTER boltffi_status_from_code(1)
#define FFI_STATUS_BUFFER_TOO_SMALL boltffi_status_from_code(2)
#define FFI_STATUS_INVALID_ARG boltffi_status_from_code(3)
#define FFI_STATUS_CANCELLED boltffi_status_from_code(4)
#define FFI_STATUS_INTERNAL_ERROR boltffi_status_from_code(100)
#else
#define FFI_STATUS_OK ((FfiStatus){0})
#define FFI_STATUS_NULL_POINTER ((FfiStatus){1})
#define FFI_STATUS_BUFFER_TOO_SMALL ((FfiStatus){2})
#define FFI_STATUS_INVALID_ARG ((FfiStatus){3})
#define FFI_STATUS_CANCELLED ((FfiStatus){4})
#define FFI_STATUS_INTERNAL_ERROR ((FfiStatus){100})
#endif

typedef struct {
    uint8_t *ptr;
    uintptr_t len;
    uintptr_t cap;
    uintptr_t align;
} FfiBuf_u8;

typedef struct {
    uint8_t *ptr;
    uintptr_t len;
    uintptr_t cap;
} FfiString;

typedef struct {
    FfiString message;
} FfiError;

typedef struct {
    const uint8_t *ptr;
    uintptr_t len;
} FfiSpan;

static inline FfiSpan boltffi_span(const uint8_t *ptr, uintptr_t len) {
    FfiSpan span;
    span.ptr = ptr;
    span.len = len;
    return span;
}

typedef struct {
    uint8_t *ptr;
    uintptr_t len;
} FfiSpanMut;

static inline FfiSpanMut boltffi_span_mut(uint8_t *ptr, uintptr_t len) {
    FfiSpanMut span;
    span.ptr = ptr;
    span.len = len;
    return span;
}

typedef struct {
    FfiSpan input;
    FfiBuf_u8 output;
} FfiWriteback;

static inline FfiWriteback boltffi_writeback(const uint8_t *ptr, uintptr_t len) {
    FfiWriteback writeback;
    writeback.input = boltffi_span(ptr, len);
    writeback.output.ptr = NULL;
    writeback.output.len = 0;
    writeback.output.cap = 0;
    writeback.output.align = 0;
    return writeback;
}

typedef const void *RustFutureHandle;
typedef int8_t StreamPollResult;
typedef int32_t WaitResult;
typedef void (*RustFutureContinuationCallback)(uint64_t callback_data, int8_t poll_result);
typedef void (*StreamContinuationCallback)(uint64_t callback_data, StreamPollResult result);

#if defined(_MSC_VER)
static inline bool boltffi_atomic_u8_cas(uint8_t *state, uint8_t expected, uint8_t desired) {
    return _InterlockedCompareExchange8((volatile char *)state, (char)desired, (char)expected) == (char)expected;
}

static inline uint64_t boltffi_atomic_u64_exchange(uint64_t *slot, uint64_t value) {
    return (uint64_t)_InterlockedExchange64((volatile __int64 *)slot, (__int64)value);
}

static inline bool boltffi_atomic_u64_cas(uint64_t *slot, uint64_t expected, uint64_t desired) {
    return (uint64_t)_InterlockedCompareExchange64((volatile __int64 *)slot, (__int64)desired, (__int64)expected) == expected;
}

static inline uint64_t boltffi_atomic_u64_load(uint64_t *slot) {
    return (uint64_t)_InterlockedCompareExchange64((volatile __int64 *)slot, 0, 0);
}
#elif defined(__cplusplus) && (defined(__clang__) || defined(__GNUC__))
static inline bool boltffi_atomic_u8_cas(uint8_t *state, uint8_t expected, uint8_t desired) {
    return __atomic_compare_exchange_n(state, &expected, desired, false, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE);
}

static inline uint64_t boltffi_atomic_u64_exchange(uint64_t *slot, uint64_t value) {
    return __atomic_exchange_n(slot, value, __ATOMIC_ACQ_REL);
}

static inline bool boltffi_atomic_u64_cas(uint64_t *slot, uint64_t expected, uint64_t desired) {
    return __atomic_compare_exchange_n(slot, &expected, desired, false, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE);
}

static inline uint64_t boltffi_atomic_u64_load(uint64_t *slot) {
    return __atomic_load_n(slot, __ATOMIC_ACQUIRE);
}
#elif defined(__cplusplus)
#error "BoltFFI C++ atomics require GCC, Clang, or MSVC"
#else
static inline bool boltffi_atomic_u8_cas(uint8_t *state, uint8_t expected, uint8_t desired) {
    return atomic_compare_exchange_strong_explicit((_Atomic uint8_t *)state, &expected, desired, memory_order_acq_rel, memory_order_acquire);
}

static inline uint64_t boltffi_atomic_u64_exchange(uint64_t *slot, uint64_t value) {
    return atomic_exchange_explicit((_Atomic uint64_t *)slot, value, memory_order_acq_rel);
}

static inline bool boltffi_atomic_u64_cas(uint64_t *slot, uint64_t expected, uint64_t desired) {
    return atomic_compare_exchange_strong_explicit((_Atomic uint64_t *)slot, &expected, desired, memory_order_acq_rel, memory_order_acquire);
}

static inline uint64_t boltffi_atomic_u64_load(uint64_t *slot) {
    return atomic_load_explicit((_Atomic uint64_t *)slot, memory_order_acquire);
}
#endif

typedef struct {
    uint64_t handle;
    const void *vtable;
} BoltFFICallbackHandle;

void boltffi_free_string(FfiString string);
void boltffi_free_buf(FfiBuf_u8 buf);
FfiString boltffi_buf_into_string(FfiBuf_u8 buf);
FfiBuf_u8 boltffi_buf_from_bytes(const uint8_t *ptr, uintptr_t len);
FfiBuf_u8 boltffi_buf_with_len(uintptr_t len);
FfiBuf_u8 boltffi_callback_error(const uint8_t *message, uintptr_t length);
FfiStatus boltffi_last_error_message(FfiString *out);
void boltffi_clear_last_error(void);
typedef struct { bool is_some; int64_t value; } FfiOption_int64_t;
typedef struct {
    double x;
    double y;
} ___Point;
typedef uint8_t ___Mode;
#define MODE_FAST ((___Mode)1)
#define MODE_SLOW ((___Mode)2)
typedef uint32_t ___Shape;
#define SHAPE_DOT ((___Shape)0)
#define SHAPE_LABEL ((___Shape)1)
typedef struct {
    uint8_t outcome;
    FfiBuf_u8 success;
    FfiBuf_u8 error;
} FfiFallible_FfiBuf_u8;
typedef struct {
    void (*call)(void *, uint32_t);
    void *context;
    void (*release)(void *);
} FfiClosure_U32;
typedef struct {
    uint32_t (*call)(void *, uint32_t);
    void *context;
    void (*release)(void *);
} FfiClosure_U32ToU32;
typedef struct {
    void (*free)(uint64_t);
    uint64_t (*clone)(uint64_t);
    void (*notify)(uint64_t, uint32_t);
    int64_t (*on_value)(uint64_t, uint32_t);
    void (*load)(uint64_t, uint32_t, void (*)(void *, FfiStatus, FfiBuf_u8), void *);
    void (*locate)(uint64_t, ___Point, void (*)(void *, FfiStatus, ___Point), void *);
    void (*maybe_value)(uint64_t, uint32_t, void (*)(void *, FfiStatus, FfiOption_int64_t), void *);
    void (*values)(uint64_t, uint32_t, void (*)(void *, FfiStatus, FfiBuf_u8), void *);
    void (*try_load)(uint64_t, uint32_t, void (*)(void *, FfiStatus, FfiFallible_FfiBuf_u8), void *);
} ___ListenerVTable;
void boltffi_register_callback_4demo8Listener(const ___ListenerVTable *vtable);
BoltFFICallbackHandle boltffi_create_callback_4demo8Listener(uint64_t handle);
FfiBuf_u8 boltffi_method_data_4demo6Person6rename(FfiSpan receiver, FfiSpan name);
___Point boltffi_init_data_4demo5Point6origin(void);
double boltffi_method_data_4demo5Point8distance(___Point receiver, ___Point other);
___Mode boltffi_init_data_4demo4Mode7default(void);
uint8_t boltffi_method_data_4demo4Mode4code(___Mode receiver);
void boltffi_release_class_4demo6Engine(uint64_t handle);
uint64_t boltffi_init_class_4demo6Engine3new(uint64_t seed);
uint32_t boltffi_method_class_4demo6Engine7version(void);
uint32_t boltffi_method_class_4demo6Engine5score(uint64_t receiver, ___Point point);
FfiStatus boltffi_method_class_4demo6Engine7advance(uint64_t receiver, uint32_t delta);
int32_t boltffi_function_4demo3add(int32_t left, int32_t right);
RustFutureHandle boltffi_function_4demo11fetch_count(void);
int8_t boltffi_async_function_4demo11fetch_count_poll(RustFutureHandle handle, uint64_t callback_data, void (*callback)(uint64_t, int8_t));
uint32_t boltffi_async_function_4demo11fetch_count_complete(RustFutureHandle handle, FfiStatus *out_status);
FfiBuf_u8 boltffi_async_function_4demo11fetch_count_panic_message(RustFutureHandle handle);
void boltffi_async_function_4demo11fetch_count_cancel(RustFutureHandle handle);
void boltffi_async_function_4demo11fetch_count_free(RustFutureHandle handle);
FfiBuf_u8 boltffi_function_4demo5greet(FfiSpan name);
FfiStatus boltffi_function_4demo7install(BoltFFICallbackHandle listener, FfiClosure_U32ToU32 callback);
FfiStatus boltffi_function_4demo12install_void(FfiClosure_U32 callback);
FfiBuf_u8 boltffi_function_4demo10keep_shape(FfiSpan shape);
RustFutureHandle boltffi_function_4demo7refresh(void);
int8_t boltffi_async_function_4demo7refresh_poll(RustFutureHandle handle, uint64_t callback_data, void (*callback)(uint64_t, int8_t));
void boltffi_async_function_4demo7refresh_complete(RustFutureHandle handle, FfiStatus *out_status);
FfiBuf_u8 boltffi_async_function_4demo7refresh_panic_message(RustFutureHandle handle);
void boltffi_async_function_4demo7refresh_cancel(RustFutureHandle handle);
void boltffi_async_function_4demo7refresh_free(RustFutureHandle handle);
int64_t boltffi_function_4demo8remember(int64_t time);
intptr_t boltffi_function_4demo5shift(intptr_t offset);
uint64_t boltffi_stream_4demo6Engine5names_subscribe(uint64_t receiver);
FfiBuf_u8 boltffi_stream_4demo6Engine5names_pop_batch(uint64_t subscription, uintptr_t max_count);
WaitResult boltffi_stream_4demo6Engine5names_wait(uint64_t subscription, uint32_t timeout_milliseconds);
void boltffi_stream_4demo6Engine5names_poll(uint64_t subscription, uint64_t callback_data, void (*callback)(uint64_t, StreamPollResult));
void boltffi_stream_4demo6Engine5names_unsubscribe(uint64_t subscription);
void boltffi_stream_4demo6Engine5names_free(uint64_t subscription);
uint64_t boltffi_stream_4demo6Engine6points_subscribe(uint64_t receiver);
uintptr_t boltffi_stream_4demo6Engine6points_pop_batch(uint64_t subscription, FfiSpanMut output);
WaitResult boltffi_stream_4demo6Engine6points_wait(uint64_t subscription, uint32_t timeout_milliseconds);
void boltffi_stream_4demo6Engine6points_poll(uint64_t subscription, uint64_t callback_data, void (*callback)(uint64_t, StreamPollResult));
void boltffi_stream_4demo6Engine6points_unsubscribe(uint64_t subscription);
void boltffi_stream_4demo6Engine6points_free(uint64_t subscription);
FfiBuf_u8 boltffi_const_4demo5MAGIC(void);

#ifdef __cplusplus
}
#endif
