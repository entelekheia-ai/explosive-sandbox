// SPDX-License-Identifier: Apache-2.0
//! The one function the spike carries across UniFFI.
uniffi::setup_scaffolding!();

#[uniffi::export]
pub fn describe(name: String) -> String {
    format!("rust says hello to {name}")
}
