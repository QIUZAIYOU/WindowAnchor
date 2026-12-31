use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_EVENTS: usize = 500;
static SEQUENCE: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Restored at the exact saved geometry.
    Placed,
    /// The display layout or DPI changed; the rule was scaled to fit.
    Adapted,
    /// The target display was offline, so the window went to the primary display.
    Degraded,
    /// Could not place the window after the bounded retries.
    Failed,
    /// A WeChat mini-program ad was skipped or closed.
    Skipped,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ActivityEvent {
    pub id: String,
    pub at_ms: u64,
    pub exe: String,
    pub name: String,
    pub outcome: Outcome,
    pub monitor_label: Option<String>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub message: String,
}

impl ActivityEvent {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        at_ms: u64,
        exe: &str,
        name: &str,
        outcome: Outcome,
        monitor_label: Option<String>,
        width: Option<i32>,
        height: Option<i32>,
        message: String,
    ) -> Self {
        let seq = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(at_ms);
        Self {
            id: format!("{stamp:x}-{seq:x}"),
            at_ms,
            exe: exe.to_string(),
            name: name.to_string(),
            outcome,
            monitor_label,
            width,
            height,
            message,
        }
    }
}
