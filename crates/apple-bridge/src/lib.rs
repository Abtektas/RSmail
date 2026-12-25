//! Translation, language detection and summaries by macOS itself, on this Mac:
//! no text leaves it. A safe wrapper around `swift/bridge.swift`.
//!
//! Translation and summaries need macOS 26.0. On older systems every call works and
//! answers "unsupported", and so it does on another system than macOS. This crate
//! never downloads a language pack.
//!
//! macOS answers through the main queue. [`availability`], [`translate`] and
//! [`summarize`] therefore need a worker thread and a main thread that runs its event loop,
//! as the one of a window does. Without that they return [`Failed`].

#[cfg(not(target_os = "macos"))]
mod stand_in;
#[cfg(not(target_os = "macos"))]
use stand_in::*;

use std::ffi::c_void;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Whether a language pair can be translated now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    Installed,
    /// macOS knows the pair, but a language pack is missing.
    NotInstalled,
    /// Not on this macOS, or not for this pair.
    Unsupported,
}

/// Why there is no translation, when nothing went wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    /// A language pack is missing; the user can add it.
    NotInstalled,
    Unsupported,
    /// [`Cancel::cancel`] was called.
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome<T> {
    Done(T),
    Stopped(Stopped),
}

/// A language service of macOS failed. It carries no text, because the
/// message of the system could quote the mail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failed;

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the macOS language service failed")
    }
}

impl std::error::Error for Failed {}

/// Stops translations and summaries, from any thread. Clones stop the same work. Once
/// cancelled it stays so: use a new one for each opened mail.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<Mutex<Work>>);

#[derive(Debug, Default)]
struct Work {
    cancelled: bool,
    running: Vec<Arc<Job>>,
}

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        let running = {
            let mut work = self.work();
            work.cancelled = true;
            std::mem::take(&mut work.running)
        };
        for job in running {
            job.cancel();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.work().cancelled
    }

    /// `None` when already cancelled.
    fn start(&self) -> Option<Arc<Job>> {
        let mut work = self.work();
        if work.cancelled {
            return None;
        }
        let job = Arc::new(Job::new());
        work.running.push(job.clone());
        Some(job)
    }

    fn end(&self, job: &Arc<Job>) {
        self.work().running.retain(|j| !Arc::ptr_eq(j, job));
    }

    fn work(&self) -> MutexGuard<'_, Work> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Whether macOS can translate between two languages, given as BCP 47 codes
/// such as `nb` or `en-GB`. Blocks for a short time: not for the main thread.
pub fn availability(source: &str, target: &str) -> Result<Availability, Failed> {
    // SAFETY: both buffers live until the call returns.
    let code = unsafe {
        roligmail_availability(source.as_ptr(), source.len(), target.as_ptr(), target.len())
    };
    match code {
        OK => Ok(Availability::Installed),
        NOT_INSTALLED => Ok(Availability::NotInstalled),
        UNSUPPORTED => Ok(Availability::Unsupported),
        _ => Err(Failed),
    }
}

/// Translates `texts`; the answer has the same length and order. Blocks until
/// it is done or cancelled: not for the main thread.
pub fn translate(
    texts: &[String],
    source: &str,
    target: &str,
    cancel: &Cancel,
) -> Result<Outcome<Vec<String>>, Failed> {
    let Some(job) = cancel.start() else {
        return Ok(Outcome::Stopped(Stopped::Cancelled));
    };
    // macOS drops everything after a NUL without a word.
    let texts: Vec<String> = texts.iter().map(|t| t.replace('\0', " ")).collect();
    let pointers: Vec<*const u8> = texts.iter().map(|t| t.as_ptr()).collect();
    let lengths: Vec<usize> = texts.iter().map(String::len).collect();
    let mut out: Vec<String> = Vec::with_capacity(texts.len());
    // SAFETY: every buffer lives until the call returns, and `collect` is
    // only called during it, on this thread, with `out` as its context.
    let code = unsafe {
        roligmail_translate(
            job.0,
            pointers.as_ptr(),
            lengths.as_ptr(),
            texts.len(),
            source.as_ptr(),
            source.len(),
            target.as_ptr(),
            target.len(),
            (&raw mut out).cast(),
            collect,
        )
    };
    cancel.end(&job);
    match code {
        OK if out.len() == texts.len() => Ok(Outcome::Done(out)),
        NOT_INSTALLED => Ok(Outcome::Stopped(Stopped::NotInstalled)),
        UNSUPPORTED => Ok(Outcome::Stopped(Stopped::Unsupported)),
        CANCELLED => Ok(Outcome::Stopped(Stopped::Cancelled)),
        _ => Err(Failed),
    }
}

/// Whether the language model of macOS can be used now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    Ready,
    /// Apple Intelligence is off in System Settings.
    Off,
    /// macOS is still downloading it.
    Loading,
    /// Not on this Mac or this macOS.
    Unsupported,
}

pub fn model() -> Model {
    // SAFETY: no arguments; reads a property that any thread may read.
    match unsafe { roligmail_model_state() } {
        OK => Model::Ready,
        OFF => Model::Off,
        LOADING => Model::Loading,
        _ => Model::Unsupported,
    }
}

/// Summarises `mail` by `instructions` with the model on this Mac; `answer`
/// describes the text to give back. Blocks
/// until it is done or cancelled: not for the main thread. [`Failed`] is a
/// normal answer here, because the model refuses some mails.
pub fn summarize(
    instructions: &str,
    answer: &str,
    mail: &str,
    cancel: &Cancel,
) -> Result<Outcome<String>, Failed> {
    let Some(job) = cancel.start() else {
        return Ok(Outcome::Stopped(Stopped::Cancelled));
    };
    let mut out: Vec<String> = Vec::new();
    // SAFETY: as in `translate`.
    let code = unsafe {
        roligmail_summarize(
            job.0,
            instructions.as_ptr(),
            instructions.len(),
            answer.as_ptr(),
            answer.len(),
            mail.as_ptr(),
            mail.len(),
            (&raw mut out).cast(),
            collect,
        )
    };
    cancel.end(&job);
    match (code, out.pop()) {
        (OK, Some(text)) => Ok(Outcome::Done(text)),
        (OFF | LOADING, _) => Ok(Outcome::Stopped(Stopped::NotInstalled)),
        (UNSUPPORTED, _) => Ok(Outcome::Stopped(Stopped::Unsupported)),
        (CANCELLED, _) => Ok(Outcome::Stopped(Stopped::Cancelled)),
        _ => Err(Failed),
    }
}

/// The most likely language of `text` as a BCP 47 code, and how likely it is
/// (0 to 1). `None` when macOS has no guess.
pub fn language(text: &str) -> Option<(String, f64)> {
    let mut out: Vec<String> = Vec::new();
    // SAFETY: as in `translate`.
    let likely =
        unsafe { roligmail_language(text.as_ptr(), text.len(), (&raw mut out).cast(), collect) };
    // `und` is the code for "undetermined".
    out.pop()
        .filter(|code| code != "und")
        .map(|code| (code, likely))
}

/// One call of the Swift side.
#[derive(Debug)]
struct Job(*mut c_void);

// SAFETY: the Swift object behind the pointer guards its state with a lock,
// and its reference count is atomic.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

impl Job {
    fn new() -> Self {
        // SAFETY: returns a new object that `drop` releases.
        Self(unsafe { roligmail_job_new() })
    }

    fn cancel(&self) {
        // SAFETY: the object lives as long as `self`.
        unsafe { roligmail_job_cancel(self.0) }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: releases the reference `new` got, once.
        unsafe { roligmail_job_free(self.0) }
    }
}

// The codes of `bridge.swift`.
const OK: i32 = 0;
const NOT_INSTALLED: i32 = 1;
const UNSUPPORTED: i32 = 2;
const CANCELLED: i32 = 3;
const OFF: i32 = 5;
const LOADING: i32 = 6;

type Emit = unsafe extern "C" fn(*mut c_void, *const u8, usize);

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn roligmail_job_new() -> *mut c_void;
    fn roligmail_job_cancel(job: *mut c_void);
    fn roligmail_job_free(job: *mut c_void);
    fn roligmail_availability(
        source: *const u8,
        source_len: usize,
        target: *const u8,
        target_len: usize,
    ) -> i32;
    fn roligmail_translate(
        job: *mut c_void,
        texts: *const *const u8,
        lens: *const usize,
        count: usize,
        source: *const u8,
        source_len: usize,
        target: *const u8,
        target_len: usize,
        context: *mut c_void,
        emit: Emit,
    ) -> i32;
    fn roligmail_model_state() -> i32;
    fn roligmail_summarize(
        job: *mut c_void,
        instructions: *const u8,
        instructions_len: usize,
        answer: *const u8,
        answer_len: usize,
        mail: *const u8,
        mail_len: usize,
        context: *mut c_void,
        emit: Emit,
    ) -> i32;
    fn roligmail_language(text: *const u8, len: usize, context: *mut c_void, emit: Emit) -> f64;
}

/// Copies one text into the `Vec<String>` behind `context`.
unsafe extern "C" fn collect(context: *mut c_void, text: *const u8, len: usize) {
    // SAFETY: the callers above pass a live `Vec<String>` nobody else uses,
    // and Swift passes a buffer of `len` bytes, or null when it is empty.
    let (out, bytes) = unsafe {
        let bytes = if text.is_null() {
            &[]
        } else {
            std::slice::from_raw_parts(text, len)
        };
        (&mut *context.cast::<Vec<String>>(), bytes)
    };
    out.push(String::from_utf8_lossy(bytes).into_owned());
}
