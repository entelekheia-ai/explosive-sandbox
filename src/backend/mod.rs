// SPDX-License-Identifier: Apache-2.0
//! The backends of this system, behind the contract the core crate declares.

pub mod container;
pub mod native;
pub mod openfiles;

pub use explosive_sandbox_core::backend::{Backend, Caller, RunReport, Stop, USED_EVERY, Used};
