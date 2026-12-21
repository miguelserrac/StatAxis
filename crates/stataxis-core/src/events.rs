//! Broadcast channel connecting the engine with the interface.

use crate::Origin;
use serde::Serialize;
use tokio::sync::broadcast;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AppEvent {
    /// A client called an MCP tool.
    McpCall {
        tool: String,
        arguments: serde_json::Value,
        ok: bool,
        message: String,
        result_id: Option<String>,
        at: i64,
        duration_ms: u64,
    },
    ResultAdded {
        result_id: String,
        kind: String,
        title: String,
        origin: Origin,
    },
    ProjectChanged,
    DatasetsChanged,
    FocusResult {
        result_id: String,
    },
    Progress {
        job_id: String,
        fraction: f64,
        message: String,
    },
    Log {
        level: String,
        message: String,
        at: i64,
    },
}

#[derive(Clone)]
pub struct EventBus {
    sender: broadcast::Sender<AppEvent>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self {
            sender: broadcast::channel(512).0,
        }
    }
}

impl EventBus {
    pub fn subscribe(&self) -> broadcast::Receiver<AppEvent> {
        self.sender.subscribe()
    }

    /// Publishes an event. It is dropped when nobody is listening.
    pub fn publish(&self, event: AppEvent) {
        let _ = self.sender.send(event);
    }

    pub fn has_listeners(&self) -> bool {
        self.sender.receiver_count() > 0
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivers_to_subscribers() {
        let bus = EventBus::default();
        bus.publish(AppEvent::DatasetsChanged);
        let mut rx = bus.subscribe();
        bus.publish(AppEvent::FocusResult { result_id: "r1".into() });
        assert!(matches!(rx.try_recv(), Ok(AppEvent::FocusResult { .. })));
        assert!(rx.try_recv().is_err());
    }
}
