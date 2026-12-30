// SPDX-License-Identifier: Apache-2.0
//! The memory and the processors of this Mac, as the queue's rule takes them.

use std::ffi::CStr;

use explosive_sandbox_core::admission::{Machine, Pressure};

/// What the machine has now; `None` when macOS does not say. It takes some microseconds.
pub fn machine() -> Option<Machine> {
    // A test makes up the machine, in a file it can change meanwhile. A shipped build only ever asks macOS.
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("EXPLOSIVE_SANDBOX_TEST_MACHINE") {
        let text = std::fs::read_to_string(path).ok()?;
        let numbers: Vec<u64> = text.split_whitespace().flat_map(str::parse).collect();
        let [memory_mib, available_mib, level, processors] = numbers[..] else {
            return None;
        };
        return Some(Machine {
            memory_mib,
            available_mib,
            pressure: pressure(level),
            processors: processors.try_into().ok()?,
        });
    }
    let memory_mib = number(c"hw.memsize")? >> 20;
    // A whole percent of the memory.
    let level = number(c"kern.memorystatus_level")?.min(100);
    Some(Machine {
        memory_mib,
        available_mib: memory_mib * level / 100,
        pressure: pressure(number(c"kern.memorystatus_vm_pressure_level")?),
        processors: std::thread::available_parallelism()
            .ok()?
            .get()
            .try_into()
            .ok()?,
    })
}

/// The kernel's level: 1, 2 or 4. Another one is no reason to let more in.
fn pressure(level: u64) -> Pressure {
    match level {
        1 => Pressure::Normal,
        4.. => Pressure::Critical,
        _ => Pressure::Warning,
    }
}

/// The value of the integer `name` of `sysctl`, of four bytes or eight.
fn number(name: &CStr) -> Option<u64> {
    let mut value = [0u8; 8];
    let mut len = value.len();
    // SAFETY: a C string, and a buffer with its own length, which the call writes no further than.
    let done = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            value.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    // The rest stays zero, and every Mac this is built for has the least byte first.
    (done == 0 && (len == 4 || len == 8)).then(|| u64::from_le_bytes(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_mac_says_what_it_has() {
        let m = machine().unwrap();
        assert!(m.memory_mib >= 4096 && m.available_mib <= m.memory_mib);
        assert!(m.available_mib > 0 && m.processors > 0, "{m:?}");
        assert_eq!(number(c"kern.no-such-number"), None);
        let all = [0, 1, 2, 3, 4, 8].map(pressure);
        use Pressure::*;
        assert_eq!(all, [Warning, Normal, Warning, Warning, Critical, Critical]);
    }
}
