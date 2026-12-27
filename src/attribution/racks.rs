//! Places each session's load on the processor threads ("racks").

use std::collections::{BTreeMap, HashMap, HashSet};

use super::cpu::{Interval, LONGEST_GAP, threads};
use crate::model::{Owner, SessionKey, ThreadLoad};

/// Smaller parts are left over from rounding, or too small to show.
const ROUNDING: f32 = 1e-5;

/// Processor time of one task, and where it last ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskTicks {
    pub pid: i32,
    pub task: i32,
    /// When the task started, in clock ticks since boot.
    pub start: u64,
    /// Time the task used itself, in clock ticks.
    pub ticks: u64,
    /// The processor thread it last ran on.
    pub cpu: u32,
}

/// The parts of one rack. Sorted by session, so their order is stable.
type Parts<'a> = BTreeMap<&'a SessionKey, f32>;

/// Splits the load of every processor thread over the sessions that cause it.
///
/// Time goes to the thread a task last ran on. The rest of a session's load,
/// such as that of programs that already ended, or that the last reading did not
/// have although they ran, is shared out over the racks in
/// proportion to their load that is still unexplained.
#[derive(Default)]
pub struct RackLedger {
    /// Ticks by PID and task. None before the first reading.
    before: Option<HashMap<(i32, i32), u64>>,
}

impl RackLedger {
    /// One entry per entry of `loads`. Nothing is placed on the first call, or
    /// if the interval is over 15 s or zero.
    pub fn update(
        &mut self,
        tasks: &[TaskTicks],
        owners: &HashMap<i32, Owner>,
        session_totals: &HashMap<SessionKey, f32>,
        loads: &[f32],
        interval: Interval,
        ticks_per_second: u64,
    ) -> Vec<ThreadLoad> {
        let elapsed = interval.length;
        let mut racks = vec![Parts::new(); loads.len()];
        // Without elapsed time the baseline stays, so nothing is lost.
        if !elapsed.is_zero() || self.before.is_none() {
            let ticks = tasks.iter().map(|task| ((task.pid, task.task), task.ticks));
            let before = self.before.replace(ticks.collect());
            if let Some(before) = before
                && elapsed <= LONGEST_GAP
            {
                let load = |ticks| threads(ticks, elapsed, ticks_per_second);
                let seen: HashSet<i32> = before.keys().map(|&(pid, _)| pid).collect();
                let unknown = |task: &TaskTicks| {
                    let began_after = interval.began_after(task.start, ticks_per_second);
                    began_after && !seen.contains(&task.pid)
                };
                let tasks = tasks.iter().filter(|task| !unknown(task));
                place(&mut racks, tasks, &before, owners, load);
                fit_totals(&mut racks, session_totals);
                fit_loads(&mut racks, loads);
                share_out_rest(&mut racks, session_totals, loads);
            }
        }
        let by = |parts: Parts| {
            let parts = parts.into_iter().filter(|(_, part)| *part > ROUNDING);
            parts.map(|(key, part)| (key.clone(), part)).collect()
        };
        let racks = loads.iter().zip(racks);
        racks
            .map(|(&load, parts)| ThreadLoad {
                load,
                by: by(parts),
            })
            .collect()
    }
}

/// Puts the time of every session's tasks on the threads they last ran on.
fn place<'a, 'b>(
    racks: &mut [Parts<'a>],
    tasks: impl Iterator<Item = &'b TaskTicks>,
    before: &HashMap<(i32, i32), u64>,
    owners: &'a HashMap<i32, Owner>,
    load: impl Fn(u64) -> f32,
) {
    for task in tasks {
        let Some(Owner::Session(session)) = owners.get(&task.pid) else {
            continue;
        };
        let Some(rack) = racks.get_mut(task.cpu as usize) else {
            continue;
        };
        let old = before.get(&(task.pid, task.task)).copied().unwrap_or(0);
        // Fewer ticks than before means a new task with an old number.
        let used = task.ticks.checked_sub(old).unwrap_or(task.ticks);
        // One seen late can carry old ticks, but a task fills one thread at most.
        *rack.entry(session).or_default() += load(used).min(1.0);
    }
}

/// Scales sessions down that have more placed than their total.
fn fit_totals(racks: &mut [Parts], totals: &HashMap<SessionKey, f32>) {
    let placed = placed(racks);
    for rack in racks {
        for (session, part) in rack {
            let total = totals.get(*session).copied().unwrap_or(0.0);
            *part *= scale(placed[*session], total);
        }
    }
}

/// Scales racks down whose parts add up to more than their load.
fn fit_loads(racks: &mut [Parts], loads: &[f32]) {
    for (rack, &load) in racks.iter_mut().zip(loads) {
        let scale = scale(rack.values().sum(), load);
        for part in rack.values_mut() {
            *part *= scale;
        }
    }
}

/// Shares what is left of each session's total over the load still unexplained.
fn share_out_rest<'a>(
    racks: &mut [Parts<'a>],
    totals: &'a HashMap<SessionKey, f32>,
    loads: &[f32],
) {
    let placed = placed(racks);
    let left: Vec<(&SessionKey, f32)> = totals
        .iter()
        .map(|(session, total)| {
            let placed = placed.get(session).copied().unwrap_or(0.0);
            (session, (total - placed).max(0.0))
        })
        .collect();
    let free: Vec<f32> = racks
        .iter()
        .zip(loads)
        .map(|(rack, load)| (load - rack.values().sum::<f32>()).max(0.0))
        .collect();
    let all_free: f32 = free.iter().sum();
    if all_free <= 0.0 {
        return;
    }
    let scale = scale(left.iter().map(|(_, left)| left).sum(), all_free);
    for (rack, free) in racks.iter_mut().zip(free) {
        for &(session, left) in &left {
            *rack.entry(session).or_default() += left * scale * free / all_free;
        }
    }
}

/// How much each session has on all racks together.
fn placed<'a>(racks: &[Parts<'a>]) -> HashMap<&'a SessionKey, f32> {
    let mut placed = HashMap::new();
    for (&session, part) in racks.iter().flatten() {
        *placed.entry(session).or_default() += part;
    }
    placed
}

/// The factor that brings `sum` down to `limit`, or 1 if it already fits.
fn scale(sum: f32, limit: f32) -> f32 {
    if sum > limit { limit / sum } else { 1.0 }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::model::AgentKind;

    const SECOND: Duration = Duration::from_secs(1);

    fn key(id: &str) -> SessionKey {
        SessionKey {
            agent: AgentKind::Claude,
            id: id.to_string(),
        }
    }

    /// One task of a program: PID, task, ticks, processor thread.
    fn task((pid, task, ticks, cpu): (i32, i32, u64, u32)) -> TaskTicks {
        TaskTicks {
            pid,
            task,
            start: 1,
            ticks,
            cpu,
        }
    }

    /// One reading. Program 10 belongs to session a, 20 to b, and 30 to no session.
    fn read(
        ledger: &mut RackLedger,
        tasks: &[(i32, i32, u64, u32)],
        totals: &[(&str, f32)],
        loads: &[f32],
        elapsed: Duration,
    ) -> Vec<ThreadLoad> {
        let owners = HashMap::from([
            (10, Owner::Session(key("a"))),
            (20, Owner::Session(key("b"))),
            (30, Owner::Program("firefox".to_string())),
        ]);
        let tasks: Vec<_> = tasks.iter().copied().map(task).collect();
        let totals: HashMap<_, _> = totals.iter().map(|&(id, t)| (key(id), t)).collect();
        // Every task may have started since the last reading.
        let interval = Interval {
            start: Duration::ZERO,
            length: elapsed,
        };
        let racks = ledger.update(&tasks, &owners, &totals, loads, interval, 100);
        assert_eq!(
            racks.iter().map(|rack| rack.load).collect::<Vec<_>>(),
            loads
        );
        for rack in &racks {
            let sum: f32 = rack.by.iter().map(|(_, part)| part).sum();
            assert!(sum <= rack.load + 1e-5, "{sum} on a load of {}", rack.load);
            assert!(rack.by.iter().all(|(_, part)| *part > 0.0), "{rack:?}");
        }
        for (session, total) in &totals {
            let parts = racks.iter().flat_map(|rack| &rack.by);
            let sum: f32 = parts.filter(|(by, _)| by == session).map(|(_, p)| p).sum();
            assert!(sum <= total + 1e-5, "{sum} of a total of {total}");
        }
        racks
    }

    /// A reading of the tasks one second after they all stood at no ticks.
    fn second(
        tasks: &[(i32, i32, u64, u32)],
        totals: &[(&str, f32)],
        loads: &[f32],
    ) -> Vec<ThreadLoad> {
        let mut ledger = RackLedger::default();
        let zero: Vec<_> = tasks.iter().map(|&(p, t, _, c)| (p, t, 0, c)).collect();
        read(&mut ledger, &zero, totals, loads, SECOND);
        read(&mut ledger, tasks, totals, loads, SECOND)
    }

    /// Checks the parts of every rack, in order, as `("a", 0.5)`.
    #[track_caller]
    fn assert_by(racks: &[ThreadLoad], expected: &[&[(&str, f32)]]) {
        assert_eq!(racks.len(), expected.len());
        for (rack, expected) in racks.iter().zip(expected) {
            let same = rack.by.len() == expected.len()
                && rack
                    .by
                    .iter()
                    .zip(*expected)
                    .all(|((by, part), (id, want))| *by == key(id) && (part - want).abs() < 1e-4);
            assert!(same, "{:?} is not {expected:?}", rack.by);
        }
    }

    #[test]
    fn racks_place_known_tasks() {
        let loads = [0.2, 0.0, 0.0, 0.0, 0.0, 0.95];
        let racks = second(&[(10, 11, 90, 5)], &[("a", 0.9)], &loads);
        assert_by(&racks, &[&[], &[], &[], &[], &[], &[("a", 0.9)]]);
    }

    #[test]
    fn racks_share_out_the_rest() {
        let racks = second(&[], &[("a", 1.0)], &[0.5, 0.5, 0.0]);
        assert_by(&racks, &[&[("a", 0.5)], &[("a", 0.5)], &[]]);
    }

    #[test]
    fn rest_goes_where_load_is_still_unexplained() {
        let racks = second(&[(10, 11, 40, 0)], &[("a", 0.7)], &[0.6, 0.4]);
        // 0.3 is left, for 0.2 and 0.4 of unexplained load.
        assert_by(&racks, &[&[("a", 0.5)], &[("a", 0.2)]]);
    }

    #[test]
    fn rest_never_exceeds_the_load() {
        let racks = second(&[], &[("a", 3.0), ("b", 1.0)], &[0.8, 0.4]);
        let first: &[_] = &[("a", 0.6), ("b", 0.2)];
        assert_by(&racks, &[first, &[("a", 0.3), ("b", 0.1)]]);
    }

    #[test]
    fn first_reading_places_nothing_and_is_the_baseline() {
        let mut ledger = RackLedger::default();
        let (totals, loads) = ([("a", 0.3)], [0.5, 0.5]);
        let racks = read(&mut ledger, &[(10, 11, 80, 1)], &totals, &loads, SECOND);
        assert_by(&racks, &[&[], &[]]);
        let racks = read(&mut ledger, &[(10, 11, 110, 1)], &totals, &loads, SECOND);
        assert_by(&racks, &[&[], &[("a", 0.3)]]);
    }

    #[test]
    fn long_gap_places_nothing_and_is_the_baseline() {
        let mut ledger = RackLedger::default();
        let (totals, loads) = ([("a", 0.3)], [0.5, 0.5]);
        read(&mut ledger, &[(10, 11, 0, 1)], &totals, &loads, SECOND);
        let gap = Duration::from_millis(15_001);
        let racks = read(&mut ledger, &[(10, 11, 80, 1)], &totals, &loads, gap);
        assert_by(&racks, &[&[], &[]]);
        // The task used 20 ticks since, so 0.1 is shared out: 0.5 and 0.3 are free.
        let racks = read(&mut ledger, &[(10, 11, 100, 1)], &totals, &loads, SECOND);
        assert_by(&racks, &[&[("a", 0.0625)], &[("a", 0.2375)]]);
    }

    #[test]
    fn no_elapsed_time_places_nothing_and_loses_nothing() {
        let mut ledger = RackLedger::default();
        let (totals, loads) = ([("a", 0.3)], [0.5, 0.5]);
        read(
            &mut ledger,
            &[(10, 11, 0, 1)],
            &totals,
            &loads,
            Duration::ZERO,
        );
        let racks = read(
            &mut ledger,
            &[(10, 11, 10, 1)],
            &totals,
            &loads,
            Duration::ZERO,
        );
        assert_by(&racks, &[&[], &[]]);
        let racks = read(&mut ledger, &[(10, 11, 30, 1)], &totals, &loads, SECOND);
        assert_by(&racks, &[&[], &[("a", 0.3)]]);
    }

    #[test]
    fn one_task_counts_for_one_thread_at_most() {
        let mut ledger = RackLedger::default();
        let (totals, loads) = ([("a", 2.0)], [1.0, 1.0, 1.0]);
        read(&mut ledger, &[], &totals, &loads, SECOND);
        // Task 11 carries old ticks. Uncapped, it would push 12 off its thread.
        let tasks = [(10, 11, 9900, 0), (10, 12, 100, 1)];
        let racks = read(&mut ledger, &tasks, &totals, &loads, SECOND);
        assert_by(&racks, &[&[("a", 1.0)], &[("a", 1.0)], &[]]);
    }

    #[test]
    fn placed_parts_never_exceed_the_session_total() {
        let tasks = [(10, 11, 80, 0), (10, 12, 40, 1)];
        let racks = second(&tasks, &[("a", 0.6)], &[1.0, 1.0]);
        assert_by(&racks, &[&[("a", 0.4)], &[("a", 0.2)]]);
        let racks = second(&tasks, &[], &[1.0, 1.0]);
        assert_by(&racks, &[&[], &[]]);
    }

    #[test]
    fn parts_never_exceed_the_load_of_the_rack() {
        // Both tasks last ran on thread 0, but ran elsewhere before.
        let tasks = [(20, 21, 30, 0), (10, 11, 90, 0)];
        let racks = second(&tasks, &[("a", 0.9), ("b", 0.3)], &[0.8, 0.4]);
        let first: &[_] = &[("a", 0.6), ("b", 0.2)];
        assert_by(&racks, &[first, &[("a", 0.3), ("b", 0.1)]]);
    }

    #[test]
    fn task_on_an_unknown_processor_is_shared_out() {
        let racks = second(&[(10, 11, 60, 2)], &[("a", 0.6)], &[0.4, 0.8]);
        assert_by(&racks, &[&[("a", 0.2)], &[("a", 0.4)]]);
    }

    #[test]
    fn only_sessions_are_placed() {
        let tasks = [(30, 31, 90, 0), (99, 99, 90, 0)];
        let racks = second(&tasks, &[("a", 0.0)], &[0.9]);
        assert_by(&racks, &[&[]]);
    }

    #[test]
    fn a_program_that_was_missing_is_not_placed_by_its_past() {
        // Task 11 used 9900 ticks since it started, in a program that was not
        // there in the last reading, when the PC had run for 100 seconds.
        let owners = HashMap::from([(10, Owner::Session(key("a")))]);
        let totals = HashMap::from([(key("a"), 0.4)]);
        let interval = Interval {
            start: Duration::from_secs(100),
            length: SECOND,
        };
        let task = |task, start, ticks| TaskTicks {
            pid: 10,
            task,
            start,
            ticks,
            cpu: 1,
        };
        let placed = |before: &[TaskTicks], now: TaskTicks| {
            let mut ledger = RackLedger::default();
            let loads = [0.5, 0.5];
            ledger.update(before, &owners, &totals, &loads, interval, 100);
            ledger.update(&[now], &owners, &totals, &loads, interval, 100)
        };
        let shared_out: &[&[(&str, f32)]] = &[&[("a", 0.2)], &[("a", 0.2)]];
        assert_by(&placed(&[], task(11, 1, 9900)), shared_out);
        // The program started since, or it was there without this task.
        let on_its_thread: &[&[(&str, f32)]] = &[&[], &[("a", 0.4)]];
        assert_by(&placed(&[], task(11, 10_050, 40)), on_its_thread);
        assert_by(&placed(&[task(10, 1, 0)], task(11, 1, 40)), on_its_thread);
    }

    #[test]
    fn reused_task_id_is_a_new_task() {
        let mut ledger = RackLedger::default();
        let (totals, loads) = ([("a", 0.4)], [0.5, 0.5]);
        read(&mut ledger, &[(10, 11, 500, 1)], &totals, &loads, SECOND);
        let racks = read(&mut ledger, &[(10, 11, 40, 1)], &totals, &loads, SECOND);
        assert_by(&racks, &[&[], &[("a", 0.4)]]);
    }
}
