//! The commit-log writer (ADR-022). One dedicated OS thread owns the file:
//! `write` and `fsync` are blocking system calls and must not stall a tokio
//! worker. Handlers send lines over a channel after their compare-and-swap; the
//! thread writes every queued line and, in `fsync` mode, fsyncs once per batch
//! (group commit) before releasing acknowledgements in version order. A write,
//! flush or fsync error marks the log unhealthy until restart (ADR-020).

use super::ack::AckTracker;
use super::line::start_line;
use super::replay::{Replayed, replay_file};
use crate::stats::Stats;
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

/// When a commit is acknowledged relative to the log (`DESIGN.md §7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogMode {
    /// Acknowledge at once; write the buffer to the OS every `flush_interval`.
    Async { flush_interval: Duration },
    /// Acknowledge only after the line and every earlier version of the record are fsynced.
    Fsync,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the commit log could not be written")]
pub struct WalFailed;

/// Resolves when the line is durable (`fsync` mode only).
pub type AckReceiver = oneshot::Receiver<Result<(), WalFailed>>;
type AckSender = oneshot::Sender<Result<(), WalFailed>>;

/// What the writer needs from its file; tests pass an in-memory or failing one.
pub trait LogFile: Write + Send {
    fn sync(&mut self) -> io::Result<()>;
    fn truncate(&mut self) -> io::Result<()>;
}

impl LogFile for File {
    fn sync(&mut self) -> io::Result<()> {
        self.sync_data()
    }
    fn truncate(&mut self) -> io::Result<()> {
        self.set_len(0)?;
        self.seek(SeekFrom::Start(0)).map(|_| ())
    }
}

enum Msg {
    Line {
        rid: String,
        rv: u64,
        line: String,
        ack: Option<AckSender>,
    },
    Reset {
        start_line: String,
    },
    Shutdown,
}

/// Held by the store; cheap to clone.
#[derive(Clone)]
pub struct WalHandle {
    tx: mpsc::Sender<Msg>,
    healthy: Arc<AtomicBool>,
    mode: LogMode,
}

impl WalHandle {
    /// False after any write error, until restart (ADR-020).
    pub fn healthy(&self) -> bool {
        self.healthy.load(Ordering::Acquire)
    }

    /// Queue one line for version `rv` of record `rid`. In `fsync` mode the
    /// receiver resolves once it is durable — or with an error if it can't be.
    pub fn submit(&self, rid: &str, rv: u64, line: String) -> Option<AckReceiver> {
        let (ack, rx) = match self.mode {
            LogMode::Fsync => {
                let (tx, rx) = oneshot::channel();
                (Some(tx), Some(rx))
            }
            LogMode::Async { .. } => (None, None),
        };
        let msg = Msg::Line {
            rid: rid.to_string(),
            rv,
            line,
            ack,
        };
        if self.tx.send(msg).is_err() {
            // The writer has stopped: nothing more can be made durable. The
            // dropped sender makes `rx` resolve with an error.
            self.healthy.store(false, Ordering::Release);
        }
        rx
    }

    /// After `POST /admin/reset`: empty the log and start it with `incarnation` (ADR-021).
    pub fn reset(&self, incarnation: u64) {
        if let Ok(start_line) = start_line(incarnation) {
            let _ = self.tx.send(Msg::Reset { start_line });
        }
    }
}

/// Owns the writer thread; `shutdown` drains, flushes, fsyncs and joins it.
pub struct WalWriter {
    handle: WalHandle,
    thread: Option<JoinHandle<()>>,
}

impl WalWriter {
    /// `durable`: record → last version already on disk (from replay).
    pub fn spawn(
        file: Box<dyn LogFile>,
        mode: LogMode,
        stats: Arc<Stats>,
        durable: Vec<(String, u64)>,
    ) -> io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let healthy = Arc::new(AtomicBool::new(true));
        let writer_healthy = Arc::clone(&healthy);
        let thread = std::thread::Builder::new()
            .name("wal-writer".into())
            .spawn(move || {
                let acks = AckTracker::with_durable(durable);
                run(BufWriter::new(file), rx, mode, stats, writer_healthy, acks);
            })?;
        Ok(Self {
            handle: WalHandle { tx, healthy, mode },
            thread: Some(thread),
        })
    }

    pub fn handle(&self) -> WalHandle {
        self.handle.clone()
    }

    /// Graceful shutdown (NFR-REL-05): every queued line is written, flushed and fsynced.
    pub fn shutdown(mut self) {
        let _ = self.handle.tx.send(Msg::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// What `open` found and started.
pub struct Opened {
    pub writer: WalWriter,
    pub replayed: Replayed,
    pub incarnation: u64,
}

/// Replay `path`, then write and fsync a `start` line with the next incarnation
/// **before** returning, so the node never serves before it is durable (ADR-021).
pub fn open(path: &Path, mode: LogMode, stats: Arc<Stats>) -> io::Result<Opened> {
    let replayed = replay_file(path)?;
    let incarnation = replayed.max_incarnation + 1;
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let new_file = !path.exists();
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    let line = start_line(incarnation).map_err(io::Error::other)?;
    file.write_all(line.as_bytes())?;
    file.write_all(b"\n")?;
    file.sync_data()?;
    if new_file {
        // A new file's directory entry must be durable too.
        File::open(dir)?.sync_all()?;
    }
    stats.add_wal_bytes(line.len() as u64 + 1);
    let durable = replayed
        .records
        .iter()
        .map(|(id, s)| (id.clone(), s.record_version))
        .collect();
    let writer = WalWriter::spawn(Box::new(file), mode, stats, durable)?;
    Ok(Opened {
        writer,
        replayed,
        incarnation,
    })
}

type Out = BufWriter<Box<dyn LogFile>>;

fn run(
    mut out: Out,
    rx: mpsc::Receiver<Msg>,
    mode: LogMode,
    stats: Arc<Stats>,
    healthy: Arc<AtomicBool>,
    mut acks: AckTracker<AckSender>,
) {
    let flush_every = match mode {
        LogMode::Async { flush_interval } => flush_interval,
        LogMode::Fsync => Duration::from_secs(3600),
    };
    let mut last_flush = Instant::now();
    let mut dirty = false;
    loop {
        let first = match rx.recv_timeout(flush_every) {
            Ok(msg) => Some(msg),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let idle = first.is_none();
        let mut batch: Vec<Msg> = first.into_iter().collect();
        batch.extend(rx.try_iter()); // everything queued joins this batch (group commit)
        let mut written: Vec<(String, u64)> = Vec::new();
        let mut stop = false;
        for msg in batch {
            match msg {
                Msg::Line { rid, rv, line, ack } => {
                    if !healthy.load(Ordering::Acquire) {
                        if let Some(ack) = ack {
                            let _ = ack.send(Err(WalFailed));
                        }
                        continue;
                    }
                    if let Some(ack) = ack {
                        acks.wait(&rid, rv, ack);
                    }
                    match write_line(&mut out, &line) {
                        Ok(n) => {
                            stats.add_wal_bytes(n);
                            written.push((rid, rv));
                            dirty = true;
                        }
                        Err(e) => fail(&healthy, &mut acks, &e),
                    }
                }
                Msg::Reset { start_line } => {
                    if !healthy.load(Ordering::Acquire) {
                        continue;
                    }
                    // Make earlier lines durable and acknowledge them, then empty the log.
                    let done = persist(&mut out, LogMode::Fsync).and_then(|()| {
                        release(&mut acks, &mut written);
                        out.get_mut().truncate()?;
                        stats.add_wal_bytes(write_line(&mut out, &start_line)?);
                        persist(&mut out, LogMode::Fsync)
                    });
                    match done {
                        Ok(()) => {
                            acks = AckTracker::default();
                            dirty = false;
                        }
                        Err(e) => fail(&healthy, &mut acks, &e),
                    }
                }
                Msg::Shutdown => stop = true,
            }
        }
        let due = mode == LogMode::Fsync || idle || stop || last_flush.elapsed() >= flush_every;
        if dirty && due && healthy.load(Ordering::Acquire) {
            match persist(&mut out, mode) {
                Ok(()) => {
                    dirty = false;
                    last_flush = Instant::now();
                    release(&mut acks, &mut written);
                }
                Err(e) => fail(&healthy, &mut acks, &e),
            }
        }
        if stop {
            break;
        }
    }
    // Shutdown or every handle dropped: flush and fsync whatever is left, in any mode.
    if healthy.load(Ordering::Acquire) {
        match persist(&mut out, LogMode::Fsync) {
            Ok(()) => {
                for ack in acks.drain_all() {
                    let _ = ack.send(Ok(()));
                }
            }
            Err(e) => fail(&healthy, &mut acks, &e),
        }
    }
}

fn write_line(out: &mut Out, line: &str) -> io::Result<u64> {
    out.write_all(line.as_bytes())?;
    out.write_all(b"\n")?;
    Ok(line.len() as u64 + 1)
}

/// Push the buffer to the OS; in `fsync` mode also to the disk.
fn persist(out: &mut Out, mode: LogMode) -> io::Result<()> {
    out.flush()?;
    match mode {
        LogMode::Fsync => out.get_mut().sync(),
        LogMode::Async { .. } => Ok(()),
    }
}

/// The lines in `written` are durable: release every ack that is now contiguous.
fn release(acks: &mut AckTracker<AckSender>, written: &mut Vec<(String, u64)>) {
    for (rid, rv) in written.drain(..) {
        for ack in acks.mark_durable(&rid, rv) {
            let _ = ack.send(Ok(()));
        }
    }
}

/// Mark the log unhealthy first, then fail every waiting ack, so a handler that
/// sees its error also sees later commits refused (ADR-020).
fn fail(healthy: &AtomicBool, acks: &mut AckTracker<AckSender>, e: &io::Error) {
    if healthy.swap(false, Ordering::AcqRel) {
        tracing::error!("commit log write failed: {e}; refusing commits until restart (ADR-020)");
    }
    for ack in acks.drain_all() {
        let _ = ack.send(Err(WalFailed));
    }
}
