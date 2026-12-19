use boltffi::{export, runtime::WorkerScope};
use std::sync::Arc;

boltffi::scaffolding!();

#[export]
pub trait Probe: Send + Sync {
    fn visit(&self, step: i32, payload: String) -> i32;
}

#[export]
pub fn on_caller(probe: Arc<dyn Probe>) -> i32 {
    let _scope = WorkerScope::enter();
    probe.visit(-1, "caller".into())
}

#[export]
pub fn on_worker(probe: Arc<dyn Probe>, count: i32) -> i32 {
    std::thread::spawn(move || {
        let mut total = 0;
        WorkerScope::on_thread_start();
        for i in 0..count {
            let _nested = WorkerScope::enter();
            total += probe.visit(i, "worker".into());
        }
        WorkerScope::on_thread_stop();
        total + probe.visit(count, "after".into())
    })
    .join()
    .unwrap()
}

// Force a pending native future. The Java probe waits until onWake has
// returned before allowing the worker to trigger its continuation.
#[export]
pub async fn on_wake(probe: Arc<dyn Probe>) -> i32 {
    let mut first = Some(probe);
    std::future::poll_fn(move |cx| {
        if let Some(probe) = first.take() {
            let waker = cx.waker().clone();
            std::thread::spawn(move || {
                let _scope = WorkerScope::enter();
                probe.visit(0, "before wake".into());
                waker.wake();
                probe.visit(1, "after wake".into());
            });
            std::task::Poll::Pending
        } else {
            std::task::Poll::Ready(42)
        }
    })
    .await
}
