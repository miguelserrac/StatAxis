//! Execution context: cancellation, progress and bounded thread pools.

use crate::{Result, StatError, DEFAULT_SEED};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub type ProgressFn = Arc<dyn Fn(f64, &str) + Send + Sync>;

/// Carried by every long-running computation.
#[derive(Clone)]
pub struct RunContext {
    pub cancel: CancellationToken,
    pub seed: u64,
    progress: Option<ProgressFn>,
}

impl Default for RunContext {
    fn default() -> Self {
        Self::new(DEFAULT_SEED)
    }
}

impl RunContext {
    pub fn new(seed: u64) -> Self {
        Self {
            cancel: CancellationToken::new(),
            seed,
            progress: None,
        }
    }

    pub fn with_cancel(mut self, cancel: CancellationToken) -> Self {
        self.cancel = cancel;
        self
    }

    pub fn with_progress(mut self, progress: ProgressFn) -> Self {
        self.progress = Some(progress);
        self
    }

    /// Fails with [`StatError::Cancelled`] once cancellation is requested.
    pub fn check(&self) -> Result<()> {
        if self.cancel.is_cancelled() {
            Err(StatError::Cancelled)
        } else {
            Ok(())
        }
    }

    pub fn progress(&self, fraction: f64, message: &str) {
        if let Some(p) = &self.progress {
            p(fraction.clamp(0.0, 1.0), message);
        }
    }
}

pub fn default_threads() -> usize {
    std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(4)
}

/// Dedicated rayon pool so numeric work never saturates the machine.
pub fn build_pool(threads: usize) -> Result<rayon::ThreadPool> {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads.max(1))
        .thread_name(|i| format!("stataxis-{i}"))
        .build()
        .map_err(|e| StatError::Internal(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_is_reported() {
        let ctx = RunContext::default();
        assert!(ctx.check().is_ok());
        ctx.cancel.cancel();
        assert_eq!(ctx.check(), Err(StatError::Cancelled));
    }

    #[test]
    fn pool_is_bounded() {
        assert!(default_threads() <= 4);
        assert_eq!(build_pool(2).unwrap().current_num_threads(), 2);
    }
}
