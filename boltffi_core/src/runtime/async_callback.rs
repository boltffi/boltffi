use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, Waker};

/// Callback ABI for async completions that carry a result payload.
///
/// `user_data` is an opaque caller-owned context pointer.
/// `status` reports whether the operation succeeded.
/// `result` carries the completed payload when the status allows one.
pub type AsyncCallback<Result> =
    extern "C" fn(user_data: *mut core::ffi::c_void, status: crate::FfiStatus, result: Result);

/// Callback ABI for async completions that only report status.
///
/// `user_data` is an opaque caller-owned context pointer.
/// `status` reports whether the operation succeeded.
pub type AsyncCallbackVoid =
    extern "C" fn(user_data: *mut core::ffi::c_void, status: crate::FfiStatus);

/// Callback ABI for async completions that return an owned FFI string.
///
/// `user_data` is an opaque caller-owned context pointer.
/// `status` reports whether the operation succeeded.
/// `result` carries the returned string payload.
pub type AsyncCallbackString = extern "C" fn(
    user_data: *mut core::ffi::c_void,
    status: crate::FfiStatus,
    result: crate::FfiString,
);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct AsyncCallbackRequestId(u32);

impl AsyncCallbackRequestId {
    pub fn as_u32(self) -> u32 {
        self.0
    }
}

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AsyncCallbackCompletionCode {
    Completed = 0,
    Cancelled = -1,
    Panicked = -2,
}

impl From<i32> for AsyncCallbackCompletionCode {
    fn from(value: i32) -> Self {
        match value {
            0 => Self::Completed,
            -1 => Self::Cancelled,
            _ => Self::Panicked,
        }
    }
}

impl AsyncCallbackCompletionCode {
    pub fn is_success(self) -> bool {
        matches!(self, Self::Completed)
    }
}

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AsyncCallbackCompletionResult {
    Accepted = 0,
    UnknownOrAlreadyCompleted = -1,
}

pub struct AsyncCallbackCompletion {
    pub code: AsyncCallbackCompletionCode,
    pub data: Vec<u8>,
}

struct PendingAsyncCallbackRequest {
    waker: Option<Waker>,
    completion: Option<AsyncCallbackCompletion>,
}

struct AsyncCallbackRegistryState {
    next_request_id: u32,
    pending_requests: HashMap<u32, PendingAsyncCallbackRequest>,
}

impl AsyncCallbackRegistryState {
    fn new() -> Self {
        Self {
            next_request_id: 1,
            pending_requests: HashMap::new(),
        }
    }

    fn next_non_zero_id(id: u32) -> u32 {
        match id.wrapping_add(1) {
            0 => 1,
            next => next,
        }
    }

    fn allocate(&mut self) -> AsyncCallbackRequestId {
        let start_id = self.next_request_id;
        let mut request_id = start_id;
        while self.pending_requests.contains_key(&request_id) {
            request_id = Self::next_non_zero_id(request_id);
            assert!(
                request_id != start_id,
                "async callback request ID space exhausted"
            );
        }
        self.next_request_id = Self::next_non_zero_id(request_id);
        self.pending_requests.insert(
            request_id,
            PendingAsyncCallbackRequest {
                waker: None,
                completion: None,
            },
        );
        AsyncCallbackRequestId(request_id)
    }

    fn set_waker(&mut self, request_id: AsyncCallbackRequestId, waker: Waker) -> Option<Waker> {
        self.pending_requests
            .get_mut(&request_id.0)
            .and_then(|pending_request| pending_request.waker.replace(waker))
    }

    fn complete(
        &mut self,
        request_id: AsyncCallbackRequestId,
        completion_code: AsyncCallbackCompletionCode,
        data: Vec<u8>,
    ) -> (AsyncCallbackCompletionResult, Option<Waker>) {
        let Some(pending_request) = self.pending_requests.get_mut(&request_id.0) else {
            return (
                AsyncCallbackCompletionResult::UnknownOrAlreadyCompleted,
                None,
            );
        };

        if pending_request.completion.is_some() {
            return (
                AsyncCallbackCompletionResult::UnknownOrAlreadyCompleted,
                None,
            );
        }

        pending_request.completion = Some(AsyncCallbackCompletion {
            code: completion_code,
            data,
        });

        let waker = pending_request.waker.take();
        (AsyncCallbackCompletionResult::Accepted, waker)
    }

    fn take_completion(
        &mut self,
        request_id: AsyncCallbackRequestId,
    ) -> Option<AsyncCallbackCompletion> {
        self.pending_requests
            .get_mut(&request_id.0)?
            .completion
            .take()
    }

    fn remove(
        &mut self,
        request_id: AsyncCallbackRequestId,
    ) -> Option<PendingAsyncCallbackRequest> {
        self.pending_requests.remove(&request_id.0)
    }

    fn cancel(&mut self, request_id: AsyncCallbackRequestId) -> (bool, Option<Waker>) {
        let Some(pending_request) = self.pending_requests.get_mut(&request_id.0) else {
            return (false, None);
        };

        if pending_request.completion.is_some() {
            return (false, None);
        }

        pending_request.completion = Some(AsyncCallbackCompletion {
            code: AsyncCallbackCompletionCode::Cancelled,
            data: Vec::new(),
        });

        let waker = pending_request.waker.take();
        (true, waker)
    }
}

thread_local! {
    static REGISTRY: RefCell<AsyncCallbackRegistryState> = RefCell::new(AsyncCallbackRegistryState::new());
}

pub struct AsyncCallbackRegistry;

impl AsyncCallbackRegistry {
    pub fn current() -> Self {
        Self
    }

    pub fn allocate(&self) -> AsyncCallbackRequestId {
        self.with_state(AsyncCallbackRegistryState::allocate)
    }

    pub fn set_waker(&self, request_id: AsyncCallbackRequestId, waker: Waker) {
        let replaced_waker =
            self.with_state(|registry_state| registry_state.set_waker(request_id, waker));
        drop(replaced_waker);
    }

    pub fn complete(
        &self,
        request_id: AsyncCallbackRequestId,
        completion_code: AsyncCallbackCompletionCode,
        data: Vec<u8>,
    ) -> AsyncCallbackCompletionResult {
        let (result, waker) = self.with_state(|registry_state| {
            registry_state.complete(request_id, completion_code, data)
        });
        if let Some(waker) = waker {
            waker.wake();
        }
        result
    }

    pub fn take_completion(
        &self,
        request_id: AsyncCallbackRequestId,
    ) -> Option<AsyncCallbackCompletion> {
        self.with_state(|registry_state| registry_state.take_completion(request_id))
    }

    pub fn remove(&self, request_id: AsyncCallbackRequestId) {
        let removed_request = self.with_state(|registry_state| registry_state.remove(request_id));
        drop(removed_request);
    }

    pub fn cancel(&self, request_id: AsyncCallbackRequestId) -> bool {
        let (cancelled, waker) =
            self.with_state(|registry_state| registry_state.cancel(request_id));
        if let Some(waker) = waker {
            waker.wake();
        }
        cancelled
    }

    pub fn wait(&self, request_id: AsyncCallbackRequestId) -> AsyncCallbackWait {
        AsyncCallbackWait {
            request_id,
            guard: Some(AsyncCallbackRequestGuard::new(request_id)),
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub unsafe fn complete_from_ffi(
        &self,
        request_id: u32,
        completion_code: i32,
        data_ptr: u32,
        data_len: u32,
        data_cap: u32,
    ) -> i32 {
        let request_id = AsyncCallbackRequestId(request_id);
        let completion_code = AsyncCallbackCompletionCode::from(completion_code);

        let data = if data_ptr != 0 && data_len > 0 {
            unsafe {
                let data_slice =
                    std::slice::from_raw_parts(data_ptr as *const u8, data_len as usize);
                data_slice.to_vec()
            }
        } else {
            Vec::new()
        };

        if data_ptr != 0 && data_cap > 0 {
            crate::wasm::boltffi_wasm_free_impl(data_ptr as *mut u8, data_cap as usize);
        }

        self.complete(request_id, completion_code, data) as i32
    }

    fn with_state<Result>(
        &self,
        registry_access: impl FnOnce(&mut AsyncCallbackRegistryState) -> Result,
    ) -> Result {
        REGISTRY.with(|registry| registry_access(&mut registry.borrow_mut()))
    }
}

pub struct AsyncCallbackRequestGuard {
    request_id: AsyncCallbackRequestId,
}

impl AsyncCallbackRequestGuard {
    pub fn new(request_id: AsyncCallbackRequestId) -> Self {
        Self { request_id }
    }
}

impl Drop for AsyncCallbackRequestGuard {
    fn drop(&mut self) {
        AsyncCallbackRegistry::current().remove(self.request_id);
    }
}

pub struct AsyncCallbackWait {
    request_id: AsyncCallbackRequestId,
    guard: Option<AsyncCallbackRequestGuard>,
}

impl Future for AsyncCallbackWait {
    type Output = AsyncCallbackCompletion;

    fn poll(self: Pin<&mut Self>, task: &mut Context<'_>) -> Poll<Self::Output> {
        let wait = self.get_mut();
        let registry = AsyncCallbackRegistry::current();
        registry.set_waker(wait.request_id, task.waker().clone());
        match registry.take_completion(wait.request_id) {
            Some(completion) => {
                drop(wait.guard.take());
                Poll::Ready(completion)
            }
            None => Poll::Pending,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::pin::Pin;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Context, Poll, Wake, Waker};

    use super::{
        AsyncCallbackCompletionCode, AsyncCallbackCompletionResult, AsyncCallbackRegistry,
    };

    struct WakeCounter(AtomicUsize);

    impl Wake for WakeCounter {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn wait_resolves_completed_request() {
        let registry = AsyncCallbackRegistry::current();
        let request = registry.allocate();
        let mut wait = registry.wait(request);
        let waker = Waker::noop();
        let mut task = Context::from_waker(waker);

        assert!(Pin::new(&mut wait).poll(&mut task).is_pending());
        assert_eq!(
            registry.complete(
                request,
                AsyncCallbackCompletionCode::Completed,
                vec![1, 2, 3],
            ),
            AsyncCallbackCompletionResult::Accepted
        );

        let Poll::Ready(completion) = Pin::new(&mut wait).poll(&mut task) else {
            panic!("completed request is ready")
        };
        assert_eq!(completion.code, AsyncCallbackCompletionCode::Completed);
        assert_eq!(completion.data, [1, 2, 3]);
    }

    #[test]
    fn completion_wakes_waiter() {
        let registry = AsyncCallbackRegistry::current();
        let request = registry.allocate();
        let mut wait = registry.wait(request);
        let wake_counter = Arc::new(WakeCounter(AtomicUsize::new(0)));
        let waker = Waker::from(Arc::clone(&wake_counter));
        let mut task = Context::from_waker(&waker);

        assert!(Pin::new(&mut wait).poll(&mut task).is_pending());
        assert_eq!(
            registry.complete(request, AsyncCallbackCompletionCode::Completed, Vec::new()),
            AsyncCallbackCompletionResult::Accepted
        );
        assert_eq!(wake_counter.0.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn dropping_wait_removes_request() {
        let registry = AsyncCallbackRegistry::current();
        let request = registry.allocate();
        let wait = registry.wait(request);

        drop(wait);

        assert_eq!(
            registry.complete(request, AsyncCallbackCompletionCode::Completed, Vec::new()),
            AsyncCallbackCompletionResult::UnknownOrAlreadyCompleted
        );
    }

    #[test]
    fn complete_releases_borrow_before_waking() {
        use std::sync::Mutex;

        struct ReentrantPollWaker {
            request_id: super::AsyncCallbackRequestId,
            observed_data: Mutex<Option<Vec<u8>>>,
        }

        impl Wake for ReentrantPollWaker {
            fn wake(self: Arc<Self>) {
                let completion = AsyncCallbackRegistry::current().take_completion(self.request_id);
                *self.observed_data.lock().unwrap() = completion.map(|c| c.data);
            }
        }

        let registry = AsyncCallbackRegistry::current();
        let request = registry.allocate();
        let _guard = super::AsyncCallbackRequestGuard::new(request);
        let reentrant_waker = Arc::new(ReentrantPollWaker {
            request_id: request,
            observed_data: Mutex::new(None),
        });
        registry.set_waker(request, Waker::from(Arc::clone(&reentrant_waker)));

        assert_eq!(
            registry.complete(
                request,
                AsyncCallbackCompletionCode::Completed,
                vec![7, 8, 9],
            ),
            AsyncCallbackCompletionResult::Accepted
        );
        assert_eq!(
            *reentrant_waker.observed_data.lock().unwrap(),
            Some(vec![7, 8, 9])
        );
    }

    #[test]
    fn cancel_releases_borrow_before_waking() {
        use std::sync::Mutex;

        struct ReentrantCancelWaker {
            request_id: super::AsyncCallbackRequestId,
            observed_code: Mutex<Option<AsyncCallbackCompletionCode>>,
        }

        impl Wake for ReentrantCancelWaker {
            fn wake(self: Arc<Self>) {
                let completion = AsyncCallbackRegistry::current().take_completion(self.request_id);
                *self.observed_code.lock().unwrap() = completion.map(|c| c.code);
            }
        }

        let registry = AsyncCallbackRegistry::current();
        let request = registry.allocate();
        let _guard = super::AsyncCallbackRequestGuard::new(request);
        let reentrant_waker = Arc::new(ReentrantCancelWaker {
            request_id: request,
            observed_code: Mutex::new(None),
        });
        registry.set_waker(request, Waker::from(Arc::clone(&reentrant_waker)));

        assert!(registry.cancel(request));
        assert_eq!(
            *reentrant_waker.observed_code.lock().unwrap(),
            Some(AsyncCallbackCompletionCode::Cancelled)
        );
    }

    #[test]
    fn allocate_skips_in_use_request_ids_after_wraparound() {
        let mut state = super::AsyncCallbackRegistryState::new();
        let long_lived = state.allocate();
        assert_eq!(long_lived.as_u32(), 1);
        state.set_waker(long_lived, Waker::noop().clone());

        state.next_request_id = u32::MAX;
        let max_id = state.allocate();
        let wrapped_id = state.allocate();

        assert_eq!(max_id.as_u32(), u32::MAX);
        assert_eq!(wrapped_id.as_u32(), 2);
        assert!(state.pending_requests[&1].waker.is_some());
    }
}
