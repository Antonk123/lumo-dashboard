//! Watch operator publications once per process. SSE carries invalidations only.
//! Admission of a Hermes request always reopens the original, uncached snapshot.
use crate::discovery;
use serde_json::Value;
use std::{
    os::unix::fs::MetadataExt,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{Mutex, watch};

#[derive(Clone, Copy, PartialEq, Default)]
struct Stamp(u64, u64, i64, i64);
fn stamp(dir: &std::path::Path) -> Stamp {
    std::fs::symlink_metadata(dir.join("discovery.json"))
        .map(|m| Stamp(m.ino(), m.size(), m.mtime(), m.mtime_nsec()))
        .unwrap_or_default()
}
pub struct Updates {
    dir: PathBuf,
    latest: Mutex<Option<(Stamp, Instant, Value)>>,
    changed: watch::Sender<()>,
}
impl Updates {
    pub fn start(dir: PathBuf) -> Arc<Self> {
        let this = Arc::new(Self {
            dir,
            latest: Mutex::new(None),
            changed: watch::channel(()).0,
        });
        let weak = Arc::downgrade(&this);
        let first = stamp(&this.dir);
        tokio::spawn(async move {
            let mut last = Some(first);
            loop {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let Some(u) = weak.upgrade() else { break };
                let current = stamp(&u.dir);
                if last.replace(current).is_some_and(|prev| prev != current) {
                    u.changed.send_replace(());
                }
            }
        });
        this
    }
    pub fn subscribe(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }
    pub async fn feed(&self) -> Value {
        let mut cached = self.latest.lock().await;
        let current = stamp(&self.dir);
        if let Some((old, at, value)) = &*cached
            && *old == current
            && at.elapsed() < Duration::from_secs(1)
        {
            return value.clone();
        }
        let dir = self.dir.clone();
        let data = tokio::task::spawn_blocking(move || discovery::read(&dir).feed)
            .await
            .unwrap_or_else(|_| serde_json::json!({"state":"invalid","apps":[]}));
        *cached = Some((current, Instant::now(), data.clone()));
        data
    }
}
