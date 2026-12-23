//! Letting go of what takes much memory once nothing uses it any more.

use std::{
    sync::{Arc, Weak},
    time::Duration,
};

use tokio::{runtime::Handle, sync::Notify};

/// Something that can be loaded again when it is needed.
pub trait Idle: Send + Sync + 'static {
    /// How long it is kept after it was last used.
    const KEEP: Duration;

    /// Let go of what was not used for that long. Returns whether nothing is left.
    fn release(&self) -> bool;
}

/// Look after `owner` for as long as it exists. The result is to be told about every load.
pub fn watch<T: Idle>(owner: Weak<T>, runtime: &Handle) -> Arc<Notify> {
    let loaded = Arc::new(Notify::new());
    let told = loaded.clone();
    runtime.spawn(async move {
        while let Some(empty) = owner.upgrade().map(|owner| owner.release()) {
            if empty {
                told.notified().await;
            }
            tokio::time::sleep(T::KEEP / 4).await;
        }
    });
    loaded
}
