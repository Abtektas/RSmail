//! The functions of `swift/bridge.swift` on a system without them. Nothing is
//! supported, as on a macOS that is too old, and no pointer is read.
//!
//! They are `unsafe` only because the ones they stand in for are.

use crate::{Emit, UNSUPPORTED};
use std::ffi::c_void;

pub unsafe fn roligmail_job_new() -> *mut c_void {
    std::ptr::null_mut()
}

pub unsafe fn roligmail_job_cancel(_job: *mut c_void) {}

pub unsafe fn roligmail_job_free(_job: *mut c_void) {}

pub unsafe fn roligmail_availability(_: *const u8, _: usize, _: *const u8, _: usize) -> i32 {
    UNSUPPORTED
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn roligmail_translate(
    _job: *mut c_void,
    _texts: *const *const u8,
    _lens: *const usize,
    _count: usize,
    _source: *const u8,
    _source_len: usize,
    _target: *const u8,
    _target_len: usize,
    _context: *mut c_void,
    _emit: Emit,
) -> i32 {
    UNSUPPORTED
}

pub unsafe fn roligmail_model_state() -> i32 {
    UNSUPPORTED
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn roligmail_summarize(
    _job: *mut c_void,
    _instructions: *const u8,
    _instructions_len: usize,
    _answer: *const u8,
    _answer_len: usize,
    _mail: *const u8,
    _mail_len: usize,
    _context: *mut c_void,
    _emit: Emit,
) -> i32 {
    UNSUPPORTED
}

/// Emits nothing: no guess.
pub unsafe fn roligmail_language(_: *const u8, _: usize, _: *mut c_void, _: Emit) -> f64 {
    0.0
}
