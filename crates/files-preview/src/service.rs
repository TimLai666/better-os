//! Running previews somewhere other than the render thread.
//!
//! One worker thread, one request at a time, newest wins. That is the whole
//! policy, and it is the right one for a preview pane: holding arrow-down for a
//! second produces sixty requests and the user wants the sixtieth. A queue
//! would spend the thread on fifty-nine previews nobody will see, and a thread
//! pool would spend fifty-nine threads on them.
//!
//! The window never blocks. [`PreviewService::request`] returns immediately
//! after cancelling whatever was in flight, and [`PreviewService::poll`] takes
//! whatever has arrived. A result whose id is not the current one is dropped by
//! the caller, because a preview of the previous selection is not a preview.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::{CancelToken, Preview, PreviewEngine, PreviewRequest};

/// Identifies one request, so a late answer to an abandoned question is
/// recognizable rather than merely stale.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct RequestId(u64);

impl RequestId {
    pub fn value(self) -> u64 {
        self.0
    }
}

/// One finished generation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreviewOutcome {
    pub id: RequestId,
    pub request: PreviewRequest,
    /// `None` when the generation was cancelled. A cancelled preview has no
    /// content and no reason: the question was withdrawn, not answered.
    pub preview: Option<Preview>,
}

struct Job {
    id: RequestId,
    request: PreviewRequest,
    cancel: CancelToken,
}

/// A worker that has been inside one job this long, with that job already
/// withdrawn, is taken to be held in a read that does not return (a remote
/// folder whose server went away). The next request gets a new worker.
pub const STUCK_AFTER: Duration = Duration::from_secs(2);

/// At most this many workers at once, stuck ones included, so a folder of
/// files on a dead server costs a bounded number of threads.
pub const MAX_WORKERS: usize = 4;

/// One worker: where to send it jobs, and since when it has been busy.
struct Worker {
    jobs: Sender<Job>,
    busy_since: Arc<Mutex<Option<Instant>>>,
    handle: Option<JoinHandle<()>>,
}

/// The worker, its channels, and the token for whatever is in flight.
pub struct PreviewService {
    engine: Arc<PreviewEngine>,
    next_id: AtomicU64,
    results_tx: Sender<PreviewOutcome>,
    results: Mutex<Receiver<PreviewOutcome>>,
    /// The token of the newest request. Held so a new request can cancel it.
    in_flight: Mutex<Option<CancelToken>>,
    worker: Mutex<Worker>,
    /// Workers alive, the current one and any left in a stuck read.
    live: Arc<AtomicUsize>,
}

impl Default for PreviewService {
    fn default() -> Self {
        Self::new(Arc::new(PreviewEngine::default()))
    }
}

impl PreviewService {
    pub fn new(engine: Arc<PreviewEngine>) -> Self {
        let (results_tx, results) = channel::<PreviewOutcome>();
        let live = Arc::new(AtomicUsize::new(0));
        let worker = spawn_worker(Arc::clone(&engine), results_tx.clone(), Arc::clone(&live));
        Self {
            engine,
            next_id: AtomicU64::new(1),
            results_tx,
            results: Mutex::new(results),
            in_flight: Mutex::new(None),
            worker: Mutex::new(worker),
            live,
        }
    }

    /// How many workers are alive: one, unless reads that do not return left
    /// others behind. Tests and diagnostics.
    pub fn live_workers(&self) -> usize {
        self.live.load(Ordering::SeqCst)
    }

    /// Asks for a preview, cancelling whatever was in flight.
    ///
    /// Returns the id the answer will carry. This does no I/O and takes no
    /// lock the worker holds while it reads, so calling it from a frame is
    /// free. When the worker has been held in one withdrawn job for
    /// [`STUCK_AFTER`], it is left to finish on its own and a new worker takes
    /// this request.
    pub fn request(&self, request: PreviewRequest) -> RequestId {
        let id = RequestId(self.next_id.fetch_add(1, Ordering::SeqCst));
        let cancel = CancelToken::new();
        {
            let mut in_flight = self.in_flight.lock().expect("preview token lock");
            if let Some(previous) = in_flight.replace(cancel.clone()) {
                previous.cancel();
            }
        }
        let mut worker = self.worker.lock().expect("preview worker lock");
        let stuck = worker
            .busy_since
            .lock()
            .ok()
            .and_then(|since| *since)
            .is_some_and(|since| since.elapsed() >= STUCK_AFTER);
        if stuck && self.live.load(Ordering::SeqCst) < MAX_WORKERS {
            // Dropping the old sender lets the old worker end once its read
            // returns; its late answer carries an id nobody wants.
            let mut old = std::mem::replace(
                &mut *worker,
                spawn_worker(
                    Arc::clone(&self.engine),
                    self.results_tx.clone(),
                    Arc::clone(&self.live),
                ),
            );
            drop(old.handle.take());
        }
        // A closed channel means the worker died, which the next poll reports
        // as no results rather than as a panic in a frame.
        let _ = worker.jobs.send(Job {
            id,
            request,
            cancel,
        });
        id
    }

    /// Cancels whatever is in flight without asking for anything new. This is
    /// what closing the preview pane does.
    pub fn cancel_in_flight(&self) {
        if let Some(token) = self.in_flight.lock().expect("preview token lock").take() {
            token.cancel();
        }
    }

    /// Takes every finished outcome. Never blocks.
    pub fn poll(&self) -> Vec<PreviewOutcome> {
        let results = self.results.lock().expect("preview result lock");
        let mut outcomes = Vec::new();
        // `try_recv` answers `Disconnected` when the worker has gone, which is
        // the same "nothing more is coming" as `Empty` from a caller's side.
        while let Ok(outcome) = results.try_recv() {
            outcomes.push(outcome);
        }
        outcomes
    }

    /// Blocks until one outcome arrives. Tests only: no frame calls this.
    pub fn wait(&self) -> Option<PreviewOutcome> {
        let results = self.results.lock().expect("preview result lock");
        results.recv().ok()
    }
}

impl Drop for PreviewService {
    fn drop(&mut self) {
        self.cancel_in_flight();
        let Ok(worker) = self.worker.get_mut() else {
            return;
        };
        // Dropping the job sender ends the worker's loop. Joining keeps a
        // half-finished decode from outliving the engine it borrows, unless
        // the worker is held in a read that does not return: closing the
        // window must not wait on a dead server.
        let (dead, _) = channel();
        drop(std::mem::replace(&mut worker.jobs, dead));
        let stuck = worker
            .busy_since
            .lock()
            .ok()
            .and_then(|since| *since)
            .is_some_and(|since| since.elapsed() >= STUCK_AFTER);
        if let Some(handle) = worker.handle.take()
            && !stuck
        {
            let _ = handle.join();
        }
    }
}

/// Starts a worker. It ends when its job sender is dropped.
fn spawn_worker(
    engine: Arc<PreviewEngine>,
    result_tx: Sender<PreviewOutcome>,
    live: Arc<AtomicUsize>,
) -> Worker {
    let (jobs, job_rx) = channel::<Job>();
    let busy_since = Arc::new(Mutex::new(None));
    let busy = Arc::clone(&busy_since);
    live.fetch_add(1, Ordering::SeqCst);
    let handle = std::thread::Builder::new()
        .name("files-preview".to_string())
        .spawn(move || {
            struct Alive(Arc<AtomicUsize>);
            impl Drop for Alive {
                fn drop(&mut self) {
                    self.0.fetch_sub(1, Ordering::SeqCst);
                }
            }
            let _alive = Alive(live);
            while let Ok(job) = job_rx.recv() {
                if job.cancel.is_cancelled() {
                    // Superseded while it was queued. Nothing is read.
                    let _ = result_tx.send(PreviewOutcome {
                        id: job.id,
                        request: job.request,
                        preview: None,
                    });
                    continue;
                }
                if let Ok(mut since) = busy.lock() {
                    *since = Some(Instant::now());
                }
                let preview = engine.preview(&job.request, &job.cancel).ok();
                if let Ok(mut since) = busy.lock() {
                    *since = None;
                }
                if result_tx
                    .send(PreviewOutcome {
                        id: job.id,
                        request: job.request,
                        preview,
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .expect("preview worker thread");
    Worker {
        jobs,
        busy_since,
        handle: Some(handle),
    }
}
