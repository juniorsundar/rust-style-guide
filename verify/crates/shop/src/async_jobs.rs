use std::sync::Mutex;

pub async fn pending_snapshot(counter: &Mutex<u64>) -> u64 {
    let snapshot = {
        let guard = counter.lock().expect("counter mutex poisoned");
        *guard
    };
    std::future::ready(snapshot).await
}
