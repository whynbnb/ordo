//! 长任务（复制 / 移动 / 压缩 / 分析等）的进度与取消。
//!
//! 任务进度用通用单位表示（传输类为字节，分析类为条目数），`total` 为 0 时表示
//! 总量未知（界面显示不确定进度）。上层通过 `ordo_job_status` 轮询、`ordo_job_cancel`
//! 请求取消；执行方需周期性检查 [`Job::is_cancelled`]。

use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Default)]
pub struct Job {
    id: u64,
    progress: AtomicU64,
    total: AtomicU64,
    total_known: AtomicBool,
    cancel: AtomicBool,
    done: AtomicBool,
}

impl Job {
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn add(&self, units: u64) {
        self.progress.fetch_add(units, Ordering::Relaxed);
    }

    /// 当前已完成的进度。
    pub fn progress(&self) -> u64 {
        self.progress.load(Ordering::Relaxed)
    }

    /// 直接设置已完成的进度（用于分块传输的累计字节数）。
    pub fn set_progress(&self, value: u64) {
        self.progress.store(value, Ordering::Relaxed);
    }

    pub fn set_total(&self, total: u64) {
        self.total.store(total, Ordering::Relaxed);
        self.total_known.store(true, Ordering::Relaxed);
    }

    /// 仅在总量尚未确定时设置（避免覆盖上层按目录统计的总量）。
    pub fn set_total_if_unknown(&self, total: u64) {
        if total > 0 && !self.total_known.load(Ordering::Relaxed) {
            self.total.store(total, Ordering::Relaxed);
            self.total_known.store(true, Ordering::Relaxed);
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn complete(&self) {
        self.done.store(true, Ordering::Relaxed);
    }
}

static JOBS: OnceLock<Mutex<HashMap<u64, Arc<Job>>>> = OnceLock::new();
static NEXT: AtomicU64 = AtomicU64::new(1);

fn jobs() -> &'static Mutex<HashMap<u64, Arc<Job>>> {
    JOBS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn create() -> (u64, Arc<Job>) {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let job = Arc::new(Job {
        id,
        ..Default::default()
    });
    if let Ok(mut guard) = jobs().lock() {
        guard.insert(id, job.clone());
    }
    (id, job)
}

pub fn get(id: u64) -> Option<Arc<Job>> {
    jobs().lock().ok()?.get(&id).cloned()
}

pub fn snapshot(id: u64) -> Value {
    match get(id) {
        Some(job) => json!({
            "progress": job.progress.load(Ordering::Relaxed),
            "total": job.total.load(Ordering::Relaxed),
            "cancelled": job.cancel.load(Ordering::Relaxed),
            "done": job.done.load(Ordering::Relaxed),
        }),
        None => json!({
            "progress": 0,
            "total": 0,
            "cancelled": false,
            "done": true,
        }),
    }
}

pub fn cancel(id: u64) {
    if let Some(job) = get(id) {
        job.cancel();
    }
}

pub fn cleanup(id: u64) {
    if let Ok(mut guard) = jobs().lock() {
        guard.remove(&id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn total_if_unknown_and_set_progress() {
        let (id, job) = create();
        assert_eq!(job.id(), id);

        job.set_total_if_unknown(100);
        // 已知总量后不再被覆盖（避免目录传输时被单个文件大小改写）。
        job.set_total_if_unknown(200);
        assert_eq!(snapshot(id)["total"], 100);

        job.set_progress(42);
        assert_eq!(snapshot(id)["progress"], 42);

        // 显式设置总量始终生效。
        job.set_total(300);
        assert_eq!(snapshot(id)["total"], 300);
        cleanup(id);
    }

    #[test]
    fn progress_cancel_and_cleanup() {
        let (id, job) = create();
        job.set_total(1000);
        job.add(250);
        let snap = snapshot(id);
        assert_eq!(snap["progress"], 250);
        assert_eq!(snap["total"], 1000);
        assert_eq!(snap["cancelled"], false);

        cancel(id);
        assert!(job.is_cancelled());
        assert_eq!(snapshot(id)["cancelled"], true);

        job.complete();
        assert_eq!(snapshot(id)["done"], true);

        cleanup(id);
        // 清理后按未知任务处理。
        assert_eq!(snapshot(id)["total"], 0);
    }
}
