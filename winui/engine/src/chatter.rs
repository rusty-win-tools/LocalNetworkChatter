use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

#[path = r"..\..\..\src\network.rs"]
pub mod network;
#[path = r"..\..\..\src\protocol.rs"]
pub mod protocol;
#[path = r"..\..\..\src\room.rs"]
pub mod room;

// Adapt the classic worker's repaint mailbox to a WinUI poll revision. No GUI runtime.
extern crate self as pulse_ui;
pub mod egui {
    pub type Context = std::sync::Arc<std::sync::atomic::AtomicU64>;
}

struct Latest<T> {
    next: Mutex<Option<T>>,
    revision: Arc<AtomicU64>,
}

impl<T> Latest<T> {
    fn new(revision: &Arc<AtomicU64>) -> Arc<Self> {
        Arc::new(Self {
            next: Mutex::default(),
            revision: revision.clone(),
        })
    }

    fn post(&self, value: T) {
        *self.next.lock().unwrap() = Some(value);
    }

    fn take(&self) -> Option<T> {
        let value = self.next.lock().unwrap().take();
        if value.is_some() {
            self.revision.fetch_add(1, Ordering::Relaxed);
        }
        value
    }
}
