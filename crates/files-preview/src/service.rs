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
//!
//! The policy itself is [`NewestWins`], which the large preview window uses
//! for its files too (ticket 331): one worker, the newest job cancelling the
//! one before, and a worker held in a read that never returns replaced, at
//! most [`MAX_WORKERS`] at once.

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

/// A worker that has been inside one job this long, with that job already
/// withdrawn, is taken to be held in a read that does not return (a remote
/// folder whose server went away). The next request gets a new worker.
pub const STUCK_AFTER: Duration = Duration::from_secs(2);

/// At most this many workers at once, stuck ones included, so a folder of
/// files on a dead server costs a bounded number of threads.
pub const MAX_WORKERS: usize = 4;

/// One finished job of a [`NewestWins`].
#[derive(Debug)]
pub struct Finished<J, O> {
    pub id: RequestId,
    pub job: J,
    /// `None` when the job was cancelled, or withdrawn before it started.
    pub output: Option<O>,
}

type Work<J, O> = dyn Fn(&J, &CancelToken) -> Option<O> + Send + Sync;

struct Job<J> {
    id: RequestId,
    job: J,
    cancel: CancelToken,
}

/// One worker: where to send it jobs, and since when it has been busy.
struct Worker<J> {
    jobs: Sender<Job<J>>,
    busy_since: Arc<Mutex<Option<Instant>>>,
    handle: Option<JoinHandle<()>>,
}

/// One job at a time, the newest cancelling the one before.
pub struct NewestWins<J: Send + 'static, O: Send + 'static> {
    name: &'static str,
    work: Arc<Work<J, O>>,
    next_id: AtomicU64,
    results_tx: Sender<Finished<J, O>>,
    results: Mutex<Receiver<Finished<J, O>>>,
    /// The token of the newest job. Held so a new job can cancel it.
    in_flight: Mutex<Option<CancelToken>>,
    worker: Mutex<Worker<J>>,
    /// Workers alive, the current one and any left in a stuck read.
    live: Arc<AtomicUsize>,
}

impl<J: Send + 'static, O: Send + 'static> NewestWins<J, O> {
    /// `work` does one job, checking the token between bounded steps;
    /// `None` means it was cancelled. `name` names the worker threads.
    pub fn new(
        name: &'static str,
        work: impl Fn(&J, &CancelToken) -> Option<O> + Send + Sync + 'static,
    ) -> Self {
        let work: Arc<Work<J, O>> = Arc::new(work);
        let (results_tx, results) = channel();
        let live = Arc::new(AtomicUsize::new(0));
        let worker = spawn_worker(
            name,
            Arc::clone(&work),
            results_tx.clone(),
            Arc::clone(&live),
        );
        Self {
            name,
            work,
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

    /// Hands a job over, cancelling whatever was in flight. Returns at once.
    /// When the worker has been held in one withdrawn job for
    /// [`STUCK_AFTER`], it is left to finish on its own and a new worker
    /// takes this job.
    pub fn request(&self, job: J) -> RequestId {
        let id = RequestId(self.next_id.fetch_add(1, Ordering::SeqCst));
        let cancel = CancelToken::new();
        {
            let mut in_flight = self.in_flight.lock().expect("job token lock");
            if let Some(previous) = in_flight.replace(cancel.clone()) {
                previous.cancel();
            }
        }
        let mut worker = self.worker.lock().expect("worker lock");
        if is_stuck(&worker) && self.live.load(Ordering::SeqCst) < MAX_WORKERS {
            // Dropping the old sender lets the old worker end once its read
            // returns; its late answer carries an id nobody wants.
            let mut old = std::mem::replace(
                &mut *worker,
                spawn_worker(
                    self.name,
                    Arc::clone(&self.work),
                    self.results_tx.clone(),
                    Arc::clone(&self.live),
                ),
            );
            drop(old.handle.take());
        }
        // A closed channel means the worker died, which the next poll reports
        // as no results rather than as a panic in a frame.
        let _ = worker.jobs.send(Job { id, job, cancel });
        id
    }

    /// Cancels whatever is in flight without asking for anything new.
    pub fn cancel_in_flight(&self) {
        if let Some(token) = self.in_flight.lock().expect("job token lock").take() {
            token.cancel();
        }
    }

    /// Takes every finished job. Never blocks.
    pub fn poll(&self) -> Vec<Finished<J, O>> {
        let results = self.results.lock().expect("result lock");
        let mut finished = Vec::new();
        while let Ok(one) = results.try_recv() {
            finished.push(one);
        }
        finished
    }

    /// Blocks until one job finishes. Tests only: no frame calls this.
    pub fn wait(&self) -> Option<Finished<J, O>> {
        self.results.lock().expect("result lock").recv().ok()
    }
}

impl<J: Send + 'static, O: Send + 'static> Drop for NewestWins<J, O> {
    fn drop(&mut self) {
        self.cancel_in_flight();
        let Ok(worker) = self.worker.get_mut() else {
            return;
        };
        // Dropping the job sender ends the worker's loop. Joining keeps a
        // half-finished job from outliving what it borrows, unless the worker
        // is held in a read that does not return: closing the window must not
        // wait on a dead server.
        let (dead, _) = channel();
        drop(std::mem::replace(&mut worker.jobs, dead));
        let stuck = is_stuck(worker);
        if let Some(handle) = worker.handle.take()
            && !stuck
        {
            let _ = handle.join();
        }
    }
}

fn is_stuck<J>(worker: &Worker<J>) -> bool {
    worker
        .busy_since
        .lock()
        .ok()
        .and_then(|since| *since)
        .is_some_and(|since| since.elapsed() >= STUCK_AFTER)
}

/// Starts a worker. It ends when its job sender is dropped.
fn spawn_worker<J: Send + 'static, O: Send + 'static>(
    name: &'static str,
    work: Arc<Work<J, O>>,
    result_tx: Sender<Finished<J, O>>,
    live: Arc<AtomicUsize>,
) -> Worker<J> {
    let (jobs, job_rx) = channel::<Job<J>>();
    let busy_since = Arc::new(Mutex::new(None));
    let busy = Arc::clone(&busy_since);
    live.fetch_add(1, Ordering::SeqCst);
    let handle = std::thread::Builder::new()
        .name(name.to_string())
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
                    let _ = result_tx.send(Finished {
                        id: job.id,
                        job: job.job,
                        output: None,
                    });
                    continue;
                }
                if let Ok(mut since) = busy.lock() {
                    *since = Some(Instant::now());
                }
                let output = work(&job.job, &job.cancel);
                if let Ok(mut since) = busy.lock() {
                    *since = None;
                }
                if result_tx
                    .send(Finished {
                        id: job.id,
                        job: job.job,
                        output,
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .expect("worker thread");
    Worker {
        jobs,
        busy_since,
        handle: Some(handle),
    }
}

/// The preview pane's worker: [`NewestWins`] over a [`PreviewEngine`].
pub struct PreviewService {
    runner: NewestWins<PreviewRequest, Preview>,
}

impl Default for PreviewService {
    fn default() -> Self {
        Self::new(Arc::new(PreviewEngine::default()))
    }
}

impl PreviewService {
    pub fn new(engine: Arc<PreviewEngine>) -> Self {
        Self {
            runner: NewestWins::new("files-preview", move |request, cancel| {
                engine.preview(request, cancel).ok()
            }),
        }
    }

    /// How many workers are alive; see [`NewestWins::live_workers`].
    pub fn live_workers(&self) -> usize {
        self.runner.live_workers()
    }

    /// Asks for a preview, cancelling whatever was in flight.
    ///
    /// Returns the id the answer will carry. This does no I/O and takes no
    /// lock the worker holds while it reads, so calling it from a frame is
    /// free.
    pub fn request(&self, request: PreviewRequest) -> RequestId {
        self.runner.request(request)
    }

    /// Cancels whatever is in flight without asking for anything new. This is
    /// what closing the preview pane does.
    pub fn cancel_in_flight(&self) {
        self.runner.cancel_in_flight();
    }

    /// Takes every finished outcome. Never blocks.
    pub fn poll(&self) -> Vec<PreviewOutcome> {
        self.runner.poll().into_iter().map(outcome).collect()
    }

    /// Blocks until one outcome arrives. Tests only: no frame calls this.
    pub fn wait(&self) -> Option<PreviewOutcome> {
        self.runner.wait().map(outcome)
    }
}

fn outcome(finished: Finished<PreviewRequest, Preview>) -> PreviewOutcome {
    PreviewOutcome {
        id: finished.id,
        request: finished.job,
        preview: finished.output,
    }
}
