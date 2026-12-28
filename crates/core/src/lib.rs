// SPDX-License-Identifier: Apache-2.0
//! The part of explosive-sandbox that needs no macOS API: the run spec, the policy, the verdict, the queue
//! and who may enter it, the journal, the status document and the read of one run, and the course of one run over any backend. The command line, the
//! MCP server and the app's binding all use it.
//!
//! It builds for any Unix. What starts a sandbox or clones a project stays in the binary.

pub mod admission;
pub mod backend;
pub mod capture;
pub mod certificate;
pub mod context;
pub mod data;
pub mod dirs;
pub mod document;
pub mod drive;
pub mod journal;
pub mod policy;
pub mod program;
pub mod project_name;
pub mod queue;
pub mod run_data;
pub mod spec;
pub mod state;
pub mod status;
pub mod verdict;
pub mod what_ran;
