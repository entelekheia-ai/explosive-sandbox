// SPDX-License-Identifier: Apache-2.0
//! How many runs may be at work at once: the rule, from one reading of the machine and what the runs at work can take. It reads
//! nothing by itself; the numbers of the machine come from the binary.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The most runs at work at once, whatever the machine and the policy.
pub const MOST_AT_ONCE: u32 = 4;

/// What a virtual machine is given beyond the ceiling of its run, in MiB.
pub const HEADROOM_MIB: u64 = 128;

/// The memory and the processors of the machine at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Machine {
    pub memory_mib: u64,
    /// What a new process could take.
    pub available_mib: u64,
    pub pressure: Pressure,
    pub processors: u32,
}

/// How short of memory the system says that it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Pressure {
    Normal,
    Warning,
    Critical,
}

/// What a run that waits is waiting for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum WaitsFor {
    /// As many runs are at work as may be.
    Slot,
    /// The policy's memory budget, which the runs at work reserve.
    Budget,
    /// Memory: what is available does not cover this run and what the ones at work may still take.
    Memory,
    /// The system to be less short of memory.
    Pressure,
    /// The native run at work: they go one at a time.
    Native,
}

/// The memory one run can take, and whether it goes alone.
#[derive(Debug, Clone, Copy)]
pub struct Claim {
    pub ceiling_mib: u64,
    /// Whether it is in a virtual machine, which takes [`HEADROOM_MIB`] more.
    pub is_vm: bool,
    /// Whether it goes one at a time with the others that do: a native run, or one that may be.
    pub goes_alone: bool,
    /// What it takes now, as the host measured it; `None` when that is not known, and it is then taken for nothing. Never what the
    /// workload says of itself.
    pub host_mib: Option<u64>,
}

impl Claim {
    fn whole(&self) -> u64 {
        let headroom = if self.is_vm { HEADROOM_MIB } else { 0 };
        self.ceiling_mib.saturating_add(headroom)
    }

    /// What it may still take. What a virtual machine has is no longer available, and is not asked for twice. The footprint of several
    /// processes says less: a page that they share counts in each, and leaves the available memory once.
    fn left(&self) -> u64 {
        let taken = self.host_mib.filter(|_| self.is_vm);
        self.whole().saturating_sub(taken.unwrap_or(0))
    }
}

/// The rule, for one policy and one reading of the machine.
#[derive(Debug, Clone, Copy)]
pub struct Rule {
    pub budget_mib: u64,
    /// The policy's limit of runs at once, if it has one.
    pub max_concurrent: Option<u32>,
    /// `None` when the machine cannot be read: runs then go one at a time.
    pub machine: Option<Machine>,
}

impl Rule {
    /// The most runs that can be at work now: [`MOST_AT_ONCE`], half the processors or the policy's number, whichever is the least,
    /// and never none.
    pub fn most_at_once(&self) -> u32 {
        let by_machine = self.machine.map_or(1, |m| m.processors / 2);
        by_machine
            .min(self.max_concurrent.unwrap_or(MOST_AT_ONCE))
            .clamp(1, MOST_AT_ONCE)
    }

    /// Why `new` does not enter beside `held`; `None` when it does.
    ///
    /// Runs that go alone go one at a time, whatever room there is. With nothing at work its ceiling is not compared with the budget, which the caller does without the headroom.
    pub fn refuses(&self, held: &[Claim], new: &Claim) -> Option<WaitsFor> {
        if new.goes_alone && held.iter().any(|h| h.goes_alone) {
            return Some(WaitsFor::Native);
        }
        if held.is_empty() {
            let critical = |m: Machine| m.pressure == Pressure::Critical;
            return self
                .machine
                .is_some_and(critical)
                .then_some(WaitsFor::Pressure);
        }
        let Some(machine) = self
            .machine
            .filter(|_| held.len() < self.most_at_once() as usize)
        else {
            return Some(WaitsFor::Slot);
        };
        let all = |of: fn(&Claim) -> u64| held.iter().map(of).fold(of(new), u64::saturating_add);
        if all(Claim::whole) > self.budget_mib {
            return Some(WaitsFor::Budget);
        }
        if machine.pressure != Pressure::Normal {
            return Some(WaitsFor::Pressure);
        }
        let asked = all(Claim::left).saturating_add(machine.memory_mib.div_ceil(10));
        (asked > machine.available_mib).then_some(WaitsFor::Memory)
    }

    /// How many more runs like `new` would enter now beside `held`.
    pub fn room_for(&self, held: &[Claim], new: &Claim) -> u32 {
        let mut held = held.to_vec();
        let mut room = 0;
        while self.refuses(&held, new).is_none() {
            held.push(*new);
            room += 1;
        }
        room
    }
}

/// The memory a run at work uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    /// What the workload uses, in MiB, as its verdict's `peakMiB` counts it; absent for a backend that cannot tell, and when it could not be
    /// asked.
    #[serde(rename = "memoryMiB", default, skip_serializing_if = "Option::is_none")]
    pub memory_mib: Option<u64>,
    /// What the run takes of the host's memory, in MiB: the footprint of its virtual machine, or of its processes.
    #[serde(rename = "hostMiB")]
    pub host_mib: u64,
    /// When it was measured, RFC 3339 in UTC.
    pub at: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A machine of 24 GiB and 12 processors, of which a tenth is 2458 MiB.
    fn machine(available_mib: u64, pressure: Pressure) -> Option<Machine> {
        Some(Machine {
            memory_mib: 24576,
            available_mib,
            pressure,
            processors: 12,
        })
    }

    fn rule(available_mib: u64, pressure: Pressure) -> Rule {
        Rule {
            budget_mib: 4096,
            max_concurrent: None,
            machine: machine(available_mib, pressure),
        }
    }

    const RUN: Claim = Claim {
        ceiling_mib: 512,
        is_vm: true,
        goes_alone: false,
        host_mib: None,
    };

    #[test]
    fn a_run_alone_enters_unless_pressure_is_critical() {
        let whole_budget = Claim {
            ceiling_mib: 4096,
            ..RUN
        };
        for pressure in [Pressure::Normal, Pressure::Warning] {
            assert_eq!(rule(0, pressure).refuses(&[], &whole_budget), None);
        }
        let critical = rule(24576, Pressure::Critical);
        assert_eq!(critical.refuses(&[], &RUN), Some(WaitsFor::Pressure));
    }

    /// Two that enter one after the other over one reading: the first has used nothing yet, and what it may take is not given twice.
    #[test]
    fn free_memory_is_given_once() {
        let enough_for_two = 2458 + 2 * 640;
        let rule = |available| rule(available, Pressure::Normal);
        assert_eq!(rule(enough_for_two).refuses(&[RUN], &RUN), None);
        let short = rule(enough_for_two - 1).refuses(&[RUN], &RUN);
        assert_eq!(short, Some(WaitsFor::Memory));
        let third = rule(enough_for_two).refuses(&[RUN, RUN], &RUN);
        assert_eq!(third, Some(WaitsFor::Memory));
        // What the one at work uses has left the available memory already. Using more than it was given gives nothing back.
        for (host_mib, left) in [(240, 400), (640, 0), (9000, 0)] {
            let at_work = Claim {
                host_mib: Some(host_mib),
                ..RUN
            };
            let need = 2458 + 640 + left;
            assert_eq!(rule(need).refuses(&[at_work], &RUN), None);
            let short = rule(need - 1).refuses(&[at_work], &RUN);
            assert_eq!(short, Some(WaitsFor::Memory));
        }
    }

    #[test]
    fn a_second_waits_under_any_pressure_whatever_is_available() {
        for pressure in [Pressure::Warning, Pressure::Critical] {
            let second = rule(24576, pressure).refuses(&[RUN], &RUN);
            assert_eq!(second, Some(WaitsFor::Pressure));
        }
    }

    #[test]
    fn the_most_at_once_is_the_least_of_its_limits_and_at_least_one() {
        let most = |processors, max_concurrent| {
            let machine = machine(24576, Pressure::Normal).map(|m| Machine { processors, ..m });
            let rule = Rule {
                max_concurrent,
                machine,
                ..rule(0, Pressure::Normal)
            };
            rule.most_at_once()
        };
        assert_eq!([12, 8, 7, 3, 1].map(|n| most(n, None)), [4, 4, 3, 1, 1]);
        assert_eq!([1, 3, 9].map(|n| most(12, Some(n))), [1, 3, 4]);
        let unread = Rule {
            machine: None,
            max_concurrent: Some(4),
            ..rule(0, Pressure::Normal)
        };
        assert_eq!(unread.most_at_once(), 1);
        assert_eq!(unread.refuses(&[], &RUN), None);
        assert_eq!(unread.refuses(&[RUN], &RUN), Some(WaitsFor::Slot));
    }

    /// The headroom of a virtual machine counts in the budget, and a native run has none.
    #[test]
    fn the_budget_and_the_count_bound_the_room() {
        let rule = rule(24576, Pressure::Normal);
        assert_eq!(rule.room_for(&[], &RUN), 4);
        assert_eq!(rule.room_for(&[RUN, RUN], &RUN), 2);
        assert_eq!(rule.refuses(&[RUN; 4], &RUN), Some(WaitsFor::Slot));
        let big = Claim {
            ceiling_mib: 2048,
            ..RUN
        };
        assert_eq!(rule.refuses(&[big], &big), Some(WaitsFor::Budget));
        let native = Claim {
            is_vm: false,
            goes_alone: true,
            ..big
        };
        assert_eq!(rule.refuses(&[native], &big), Some(WaitsFor::Budget));
        let smaller = Claim {
            ceiling_mib: 1920,
            ..big
        };
        assert_eq!(rule.refuses(&[native], &smaller), None);
        assert_eq!(rule.refuses(&[native], &native), Some(WaitsFor::Native));
        assert_eq!(rule.room_for(&[smaller], &native), 1);
    }

    /// Its processes can share what the sum of their footprints counts for each.
    #[test]
    fn a_native_run_at_work_is_asked_for_whole() {
        let native = Claim {
            is_vm: false,
            goes_alone: true,
            host_mib: Some(512),
            ..RUN
        };
        let need = 2458 + 640 + 512;
        assert_eq!(rule(need, Pressure::Normal).refuses(&[native], &RUN), None);
        let short = rule(need - 1, Pressure::Normal).refuses(&[native], &RUN);
        assert_eq!(short, Some(WaitsFor::Memory));
    }
}
