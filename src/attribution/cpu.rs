//! Credits processor time to the owner of each program.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::iter;
use std::mem;
use std::time::Duration;

use super::owner::{MAX_LEVELS, is_in, is_service_manager};
use crate::host::{ProcId, ProcStat, ProcTable};
use crate::model::Owner;

/// After a longer gap, such as a night asleep, a reading shows no load. It is
/// still settled like any other, so that the next one is right.
pub(crate) const LONGEST_GAP: Duration = Duration::from_secs(15);

/// The time from one reading to the next.
#[derive(Clone, Copy, Debug)]
pub struct Interval {
    /// When the process table of the earlier one began to be read, since boot.
    pub start: Duration,
    pub length: Duration,
}

impl Interval {
    /// Whether what started at this tick already ran when the interval began. If
    /// the reading then did not see it, it was missed, and it is not known how
    /// much of its time is new.
    ///
    /// A program shows up in the table a moment after its start time is set, so
    /// one that started just before may have been missed for that reason. It
    /// had no time to use much.
    pub(super) fn began_after(self, start: u64, ticks_per_second: u64) -> bool {
        let start = start as f64 / ticks_per_second as f64;
        start + JUST_STARTED.as_secs_f64() < self.start.as_secs_f64()
    }
}

/// How long a new program may take to show up, with much to spare.
const JUST_STARTED: Duration = Duration::from_millis(100);

/// What the last reading said about one program.
struct Before {
    id: ProcId,
    ppid: i32,
    own_ticks: u64,
    child_ticks: u64,
    /// Whether the reading before did not have it.
    is_new: bool,
}

type BeforeTable = HashMap<i32, Before>;

/// See `Ended::waited`.
const LONGEST_WAIT: u8 = 2;

/// Time of an ended program that was credited while it ran. It must be taken
/// from the child time of whoever reaped the program, or it counts twice.
struct Ended {
    id: ProcId,
    /// The program to look for first: the parent, later the nearest one that lived.
    above: i32,
    ticks: u64,
    /// Its parent ended too, so a program further up may have adopted it.
    adoptable: bool,
    /// How many readings it has waited for already. One that has waited for
    /// `LONGEST_WAIT` only counts if a table turns out to have lacked programs.
    waited: u8,
    /// What was taken off in this reading, and from whose child time.
    taken: Vec<(i32, u64)>,
}

impl Ended {
    /// Takes as much as possible off the growth of one program.
    fn take(&mut self, growth: &mut HashMap<i32, u64>, pid: i32) {
        if self.ticks == 0 {
            return;
        }
        if let Some(growth) = growth.get_mut(&pid).filter(|growth| **growth > 0) {
            let taken = self.ticks.min(*growth);
            *growth -= taken;
            self.ticks -= taken;
            self.taken.push((pid, taken));
        }
    }
}

/// Turns processor time counters into load per owner.
///
/// When a program ends, Linux adds its whole time to the child time of the
/// program that reaps it. The part that was already credited is taken off the
/// nearest program above that still runs. If the parent ended too, another one
/// may have adopted the program. That is usually a service manager: then it is
/// taken off there, if there is room for all of it and for all that nobody else
/// can cover. It can also be any program further up, such as the first one of a
/// sandbox or a container, so what is left is looked for there. The table is not
/// read in one instant, so that time can show up a reading late: what is still
/// left waits for one more reading.
///
/// A program can also be missing from a table while it runs, if its file could
/// not be read. Its time then counts from the reading it is back in. Such a gap
/// shows in the next table, where a program is back or a parent was not there.
/// For two readings, what is left may then hide time of any other children,
/// because none of the known time may count twice.
///
/// Known limits: a child read before its parent, and reaped in between, counts
/// twice in that reading. Time that reaches nobody can hide as much time of other
/// children, in the next reading, or later if more children end in that one. With
/// a parent that ended too, those can be children of any program further up. A
/// program that is only missing hides as much too, and so do its children that
/// end meanwhile. Where `/proc` hides other users' programs, a hidden one that
/// keeps starting visible programs looks like a gap each time. That can hide
/// child time of sessions too, at most the known time of those programs.
///
/// Known time still counts twice in these cases:
/// - A program is missing from two tables in a row, and then ends.
/// - It is missing from the first table of all, and ends before the second.
/// - It is missing from one table, ends before the next, nothing else shows the
///   gap, and a child reaped while the table before was read lost its place to
///   it. That looks the same as a program that ended during the reading.
/// - Several programs end together with their parents, and the time of some
///   shows up a reading late. Another may have been settled with the time of one
///   of these, and nobody looks then where that other one's time can turn up.
/// - A program was put into a running container or sandbox from outside, by a
///   tool other than Docker, and ends together with its parent. The first
///   program in there adopts it, which is not above it.
pub struct CpuLedger {
    ticks_per_second: u64,
    before: Option<BeforeTable>,
    /// The programs that the last table lacked, as the one before it had them.
    left: BeforeTable,
    carried: Vec<Ended>,
    /// Whether the table before the last one lacked programs that ran.
    lacked: bool,
}

impl CpuLedger {
    pub fn new(ticks_per_second: u64) -> Self {
        Self {
            ticks_per_second,
            before: None,
            left: HashMap::new(),
            carried: Vec::new(),
            lacked: false,
        }
    }

    /// Threads' worth of time per owner since the last call.
    ///
    /// None on the first call, or if the interval is over 15 s; the reading is then
    /// the baseline for the next one. Also None if no time has passed: the
    /// baseline then stays, so nothing is lost.
    pub fn update(
        &mut self,
        table: &ProcTable,
        owners: &HashMap<i32, Owner>,
        interval: Interval,
    ) -> Option<HashMap<Owner, f32>> {
        let elapsed = interval.length;
        if elapsed.is_zero() && self.before.is_some() {
            return None;
        }
        let carried = mem::take(&mut self.carried);
        let left_before = mem::take(&mut self.left);
        let now = remember(table, self.before.as_ref());
        let mut before = self.before.replace(now)?;
        let lacked = lacked_programs(&before, &left_before, table);
        // Time can show up a reading late, so a gap matters for two.
        let has_gap = mem::replace(&mut self.lacked, lacked) || lacked;
        let tree = Tree {
            before: &before,
            left: &left_before,
            table,
        };
        let mut ended = ended(&tree, carried);
        ended.retain(|program| program.waited < LONGEST_WAIT || has_gap);
        let mut growth = child_growth(&before, table);
        self.carried = settle(ended, &tree, &mut growth, has_gap);

        let mut ticks: HashMap<&Owner, u64> = HashMap::new();
        for stat in table.values() {
            let Some(owner) = owners.get(&stat.id.pid) else {
                continue;
            };
            let used = match same(&before, stat) {
                Some(old) => stat.own_ticks.saturating_sub(old.own_ticks) + growth[&stat.id.pid],
                None if interval.began_after(stat.id.start, self.ticks_per_second) => 0,
                None => stat.own_ticks + stat.child_ticks,
            };
            *ticks.entry(owner).or_default() += used;
        }
        let load = |ticks| threads(ticks, elapsed, self.ticks_per_second);
        let loads = ticks.into_iter().map(|(owner, t)| (owner.clone(), load(t)));
        before.retain(|_, old| !is_in(table, &old.id));
        self.left = before;
        // After a long gap too, all of the above is needed: this table may lack
        // programs. Only the loads mean nothing.
        (elapsed <= LONGEST_GAP).then(|| loads.collect())
    }
}

/// How many threads would use this many ticks in the time that passed.
pub(super) fn threads(ticks: u64, elapsed: Duration, ticks_per_second: u64) -> f32 {
    (ticks as f64 / (elapsed.as_secs_f64() * ticks_per_second as f64)) as f32
}

fn remember(table: &ProcTable, before: Option<&BeforeTable>) -> BeforeTable {
    let before = |stat: &ProcStat| Before {
        id: stat.id,
        ppid: stat.ppid,
        own_ticks: stat.own_ticks,
        child_ticks: stat.child_ticks,
        is_new: before.is_none_or(|before| same(before, stat).is_none()),
    };
    table
        .iter()
        .map(|(&pid, stat)| (pid, before(stat)))
        .collect()
}

/// The last reading of this very program, not of an earlier one with its PID.
fn same<'a>(before: &'a BeforeTable, stat: &ProcStat) -> Option<&'a Before> {
    before.get(&stat.id.pid).filter(|old| old.id == stat.id)
}

/// How much the child time of each program seen before has risen.
fn child_growth(before: &BeforeTable, table: &ProcTable) -> HashMap<i32, u64> {
    let risen = |stat: &ProcStat| {
        let old = same(before, stat)?;
        let growth = stat.child_ticks.saturating_sub(old.child_ticks);
        Some((stat.id.pid, growth))
    };
    table.values().filter_map(risen).collect()
}

/// The program that Docker keeps above each container. What `docker exec` starts
/// is below it too, beside the container's first program, and that one adopts
/// what loses its parent.
const CONTAINER_KEEPER: &str = "containerd-shim";

/// Who was above whom at the last reading, and who still runs.
struct Tree<'a> {
    before: &'a BeforeTable,
    /// The last reading may have missed a program above, so those that it lacked
    /// lead further up as well.
    left: &'a BeforeTable,
    table: &'a ProcTable,
}

impl Tree<'_> {
    fn get(&self, pid: i32) -> Option<&Before> {
        self.before.get(&pid).or_else(|| self.left.get(&pid))
    }

    fn runs(&self, program: &Before) -> bool {
        is_in(self.table, &program.id)
    }

    /// The programs that may have reaped one whose parent ended too, nearest
    /// first: `nearest`, those that run further up, the first program of a Docker
    /// container that it was in, and the service managers.
    ///
    /// Further up means as it was before. A program whose own parent ended is
    /// below another one now, which can leave out some of those in between.
    fn adopters(&self, nearest: i32, managers: &[i32]) -> Vec<i32> {
        let parent = |program: &&Before| self.get(program.ppid);
        let up = iter::successors(self.get(nearest), parent).skip(1);
        let further = up.take(MAX_LEVELS).filter(|program| self.runs(program));
        let mut all: Vec<i32> = iter::once(nearest)
            .chain(further.map(|program| program.id.pid))
            .collect();
        let mut keepers = all.iter().filter_map(|pid| self.table.get(pid));
        if let Some(keeper) = keepers.find(|above| above.name == CONTAINER_KEEPER) {
            let below = self.table.values();
            let below = below.filter(|stat| stat.ppid == keeper.id.pid);
            let mut below: Vec<i32> = below.map(|stat| stat.id.pid).collect();
            below.sort_unstable();
            all.extend(below);
        }
        all.extend(managers);
        all
    }
}

/// The carried programs, and those that ended since the last reading.
/// Each is moved up to the nearest program above it that still runs.
fn ended(tree: &Tree, carried: Vec<Ended>) -> Vec<Ended> {
    let gone = tree.before.values().filter(|old| !tree.runs(old));
    let new = gone.map(|old| Ended {
        id: old.id,
        above: old.ppid,
        ticks: old.own_ticks + old.child_ticks,
        adoptable: false,
        waited: 0,
        taken: Vec::new(),
    });
    // One that is back had not ended.
    let carried = carried
        .into_iter()
        .filter(|old| !is_in(tree.table, &old.id));
    let mut all: Vec<Ended> = carried.chain(new).collect();
    for program in &mut all {
        for _ in 0..MAX_LEVELS {
            let above = tree.get(program.above);
            if above.is_some_and(|above| tree.runs(above)) {
                break;
            }
            program.adoptable = true;
            let Some(above) = above else { break };
            program.above = above.ppid;
        }
    }
    all
}

/// Whether the last table visibly lacked programs that ran: one is back, or the
/// parent of one was not there. A parent that is never there is only hidden.
fn lacked_programs(before: &BeforeTable, left: &BeforeTable, table: &ProcTable) -> bool {
    let lacked_parent = |old: &Before| {
        let is_known = old.ppid <= 1 || before.contains_key(&old.ppid);
        !is_known && (old.is_new || left.contains_key(&old.ppid))
    };
    left.values().any(|old| is_in(table, &old.id)) || before.values().any(lacked_parent)
}

/// Takes the time of ended programs off `growth`, and returns what is left to carry.
///
/// With `has_gap`, one of the last two tables lacked programs that ran. They were
/// taken for ended ones, and may have been settled with the time of others. So
/// nobody can say any more where the rest belongs, and it is taken off wherever
/// there is room. That can hide time of other children, but counts none twice.
fn settle(
    mut ended: Vec<Ended>,
    tree: &Tree,
    growth: &mut HashMap<i32, u64>,
    has_gap: bool,
) -> Vec<Ended> {
    // Time that can only go to the parent comes first. The start and the PID
    // make the order the same every time.
    ended.sort_by_key(|program| (program.adoptable, program.id.start, program.id.pid));
    let mut managers: Vec<i32> = tree
        .table
        .values()
        .filter(|stat| is_service_manager(stat))
        .map(|stat| stat.id.pid)
        .collect();
    // Init last: a user's service manager adopts before it does.
    managers.sort_unstable_by_key(|&pid| Reverse(pid));

    let first_adoptable = ended.partition_point(|program| !program.adoptable);
    let (direct, adoptable) = ended.split_at_mut(first_adoptable);
    for program in direct {
        program.take(growth, program.above);
    }
    settle_adoptable(adoptable, tree, &managers, growth);
    if has_gap {
        let mut room: Vec<i32> = growth.keys().copied().collect();
        room.sort_unstable_by_key(|pid| (Reverse(growth[pid]), *pid));
        for program in &mut ended {
            for &pid in &room {
                if program.ticks == 0 {
                    break;
                }
                program.take(growth, pid);
            }
        }
    }

    let (mut carried, mut new): (Vec<_>, Vec<_>) = ended.into_iter().partition(|p| p.waited > 0);
    for program in &mut carried {
        hand_over(program, &mut new, tree, &managers);
    }
    carried.append(&mut new);
    carried.retain(|program| program.ticks > 0 && program.waited < LONGEST_WAIT);
    for program in &mut carried {
        program.waited += 1;
        program.taken.clear();
    }
    carried
}

/// Settles programs that a program above or a service manager reaped.
///
/// A service manager with room for all of a program's time has most likely
/// reaped it, so it comes first. But not if that leaves too little for programs
/// that nobody else can cover: their whole time would then count twice.
///
/// Otherwise the nearest one comes first, then those further up, who may be
/// needed by programs that nobody nearer can cover. The service managers come
/// last then, because everybody can turn to them.
fn settle_adoptable(
    programs: &mut [Ended],
    tree: &Tree,
    managers: &[i32],
    growth: &mut HashMap<i32, u64>,
) {
    let mut waiting: HashMap<i32, u64> = HashMap::new();
    for program in programs.iter() {
        *waiting.entry(program.above).or_default() += program.ticks;
    }
    // What a program above cannot cover itself, of the time waiting for it.
    let lacks = |above: i32, waiting: u64, growth: &HashMap<i32, u64>| {
        let own = growth.get(&above).filter(|_| !managers.contains(&above));
        waiting.saturating_sub(own.copied().unwrap_or(0))
    };
    let needed: u64 = waiting.iter().map(|(&pid, &t)| lacks(pid, t, growth)).sum();
    let room: u64 = managers.iter().filter_map(|pid| growth.get(pid)).sum();
    // None if there is too little for all, by this count.
    let mut spare = room.checked_sub(needed);

    for program in programs {
        let ticks = program.ticks;
        let waiting = waiting.entry(program.above).or_default();
        // The part that the program above could have covered.
        let extra = ticks.saturating_sub(lacks(program.above, *waiting, growth));
        *waiting -= ticks;

        let covers = |pid: &&i32| growth.get(pid).is_some_and(|&room| room >= ticks);
        if let Some(&manager) = managers.iter().find(covers)
            && let Some(left) = spare.and_then(|spare| spare.checked_sub(extra))
        {
            spare = Some(left);
            program.take(growth, manager);
        }
        for pid in tree.adopters(program.above, managers) {
            program.take(growth, pid);
        }
    }
}

/// Lets new programs carry what is left of a carried one, which cannot wait
/// any longer, up to what they took from where its time may have gone.
fn hand_over(from: &mut Ended, new: &mut [Ended], tree: &Tree, managers: &[i32]) {
    if from.ticks == 0 {
        return;
    }
    let reapers: Vec<i32> = if from.adoptable {
        tree.adopters(from.above, managers)
    } else {
        vec![from.above]
    };
    for program in new {
        for (pid, taken) in &mut program.taken {
            if reapers.contains(pid) {
                let moved = from.ticks.min(*taken);
                from.ticks -= moved;
                *taken -= moved;
                program.ticks += moved;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AgentKind, SessionKey};

    const SECOND: Duration = Duration::from_secs(1);

    /// An interval in which every program of `table` may have started.
    fn over(length: Duration) -> Interval {
        let start = Duration::ZERO;
        Interval { start, length }
    }

    /// One program: PID, parent, own ticks, child ticks. It started at tick 1.
    type Row = (i32, i32, u64, u64);

    fn ledger() -> CpuLedger {
        CpuLedger::new(100)
    }

    fn stat((pid, ppid, own_ticks, child_ticks): Row) -> ProcStat {
        ProcStat {
            id: ProcId { pid, start: 1 },
            ppid,
            // 5 is the service manager of one user.
            name: if pid == 5 { "systemd" } else { "sh" }.to_string(),
            own_ticks,
            child_ticks,
            last_cpu: 0,
        }
    }

    fn table(rows: &[Row]) -> ProcTable {
        rows.iter().map(|&row| (row.0, stat(row))).collect()
    }

    /// The ticks credited to each program, when every program is its own owner.
    fn read(ledger: &mut CpuLedger, table: &ProcTable, elapsed: Duration) -> Option<Credit> {
        let owner = |pid: &i32| Owner::Program(pid.to_string());
        let owners = table.keys().map(|pid| (*pid, owner(pid))).collect();
        let threads = ledger.update(table, &owners, over(elapsed))?;
        let ticks = |pid| (threads[&owner(pid)] * 100.0 * elapsed.as_secs_f32()).round() as u64;
        Some(table.keys().map(|pid| (*pid, ticks(pid))).collect())
    }

    type Credit = HashMap<i32, u64>;

    /// Takes a reading that must not give a result.
    fn skip(ledger: &mut CpuLedger, rows: &[Row], elapsed: Duration) {
        assert_eq!(read(ledger, &table(rows), elapsed), None);
    }

    /// A ledger whose first reading was this one.
    fn after(rows: &[Row]) -> CpuLedger {
        let mut ledger = ledger();
        skip(&mut ledger, rows, SECOND);
        ledger
    }

    /// The next reading, one second later.
    fn next(ledger: &mut CpuLedger, rows: &[Row]) -> Credit {
        read(ledger, &table(rows), SECOND).unwrap()
    }

    #[test]
    fn steady_program() {
        let owner = Owner::Session(SessionKey {
            agent: AgentKind::Claude,
            id: "a".to_string(),
        });
        let owners = HashMap::from([(10, owner.clone())]);
        let mut ledger = ledger();
        ledger.update(&table(&[(10, 1, 1000, 0)]), &owners, over(SECOND));
        let threads = ledger.update(&table(&[(10, 1, 1300, 0)]), &owners, over(SECOND));
        assert_eq!(threads, Some(HashMap::from([(owner, 3.0)])));
    }

    #[test]
    fn programs_of_one_owner_add_up() {
        let owner = Owner::Program("make".to_string());
        let owners = HashMap::from([(10, owner.clone()), (20, owner.clone())]);
        let mut ledger = ledger();
        ledger.update(
            &table(&[(10, 1, 0, 0), (20, 10, 0, 0)]),
            &owners,
            over(SECOND),
        );
        let rows = table(&[(10, 1, 50, 0), (20, 10, 100, 0), (30, 1, 70, 0)]);
        let threads = ledger.update(&rows, &owners, over(SECOND));
        assert_eq!(threads, Some(HashMap::from([(owner, 1.5)])));
    }

    #[test]
    fn first_reading_is_none() {
        skip(&mut ledger(), &[(10, 1, 1000, 0)], SECOND);
    }

    #[test]
    fn long_gap_is_skipped() {
        let mut ledger = after(&[(10, 1, 100, 0)]);
        let hours = Duration::from_secs(3 * 60 * 60);
        skip(&mut ledger, &[(10, 1, 90_000, 0)], hours);
        assert_eq!(next(&mut ledger, &[(10, 1, 90_040, 0)])[&10], 40);
    }

    #[test]
    fn gap_of_15_seconds_still_counts() {
        let mut ledger = after(&[(10, 1, 0, 0)]);
        let rows = table(&[(10, 1, 1500, 0)]);
        let credit = read(&mut ledger, &rows, Duration::from_secs(15)).unwrap();
        assert_eq!(credit[&10], 1500);
        let longer = Duration::from_millis(15_001);
        assert_eq!(read(&mut ledger, &rows, longer), None);
    }

    #[test]
    fn no_elapsed_time_loses_nothing() {
        let mut ledger = ledger();
        skip(&mut ledger, &[(10, 1, 100, 0)], Duration::ZERO);
        skip(&mut ledger, &[(10, 1, 120, 0)], Duration::ZERO);
        assert_eq!(next(&mut ledger, &[(10, 1, 150, 0)])[&10], 50);
    }

    #[test]
    fn new_program_is_credited_its_whole_total() {
        let mut ledger = after(&[(10, 1, 0, 0)]);
        let credit = next(&mut ledger, &[(10, 1, 0, 0), (20, 10, 30, 12)]);
        assert_eq!(credit[&20], 42);
    }

    /// A reading that covers the second after the PC had run for 100 seconds.
    /// All programs started long before, but those in `starts` at these ticks.
    fn at_100_s(ledger: &mut CpuLedger, rows: &[Row], starts: &[(i32, u64)]) -> Credit {
        let mut table = table(rows);
        for (pid, start) in starts {
            table.get_mut(pid).unwrap().id.start = *start;
        }
        let owner = |pid: &i32| Owner::Program(pid.to_string());
        let owners = table.keys().map(|pid| (*pid, owner(pid))).collect();
        let interval = Interval {
            start: Duration::from_secs(100),
            length: SECOND,
        };
        let threads = ledger.update(&table, &owners, interval).unwrap();
        let ticks = |pid| (threads[&owner(pid)] * 100.0).round() as u64;
        table.keys().map(|pid| (*pid, ticks(pid))).collect()
    }

    #[test]
    fn a_program_missing_from_one_table_is_not_new() {
        let shell = (10, 1, 0, 0);
        let mut ledger = after(&[shell, (20, 10, 360_000, 500)]);
        at_100_s(&mut ledger, &[shell], &[]);
        let back = [shell, (20, 10, 360_050, 500)];
        // What it did meanwhile is not known.
        let credit = at_100_s(&mut ledger, &back, &[]);
        assert_eq!(credit, HashMap::from([(10, 0), (20, 0)]));
        let credit = at_100_s(&mut ledger, &[shell, (20, 10, 360_080, 503)], &[]);
        assert_eq!(credit[&20], 33);
    }

    #[test]
    fn a_program_is_new_if_it_started_around_the_last_reading_or_later() {
        for (start, credited) in [
            (9_000, 0),
            (9_980, 0),
            (9_995, 30),
            (10_000, 30),
            (10_050, 30),
        ] {
            let mut ledger = after(&[(10, 1, 0, 0)]);
            let rows = [(10, 1, 0, 0), (20, 10, 30, 0)];
            let credit = at_100_s(&mut ledger, &rows, &[(20, start)]);
            assert_eq!(credit[&20], credited, "{start}");
        }
    }

    #[test]
    fn a_child_of_a_missing_program_is_counted_once() {
        let command = (30, 20, 500, 0);
        let mut ledger = after(&[(10, 1, 0, 0), (20, 10, 7, 0), command]);
        at_100_s(&mut ledger, &[(10, 1, 0, 0), command], &[]);
        // Both ended since, 30 at 503.
        assert_eq!(at_100_s(&mut ledger, &[(10, 1, 0, 510)], &[])[&10], 3);
    }

    #[test]
    fn an_idle_shell_that_was_missing_still_leads_to_the_program_above() {
        let command = (30, 20, 360_000, 0);
        let mut ledger = after(&[(10, 1, 0, 0), (20, 10, 0, 0), command]);
        at_100_s(&mut ledger, &[(10, 1, 0, 0), command], &[]);
        assert_eq!(at_100_s(&mut ledger, &[(10, 1, 0, 360_003)], &[])[&10], 3);
    }

    #[test]
    fn a_missing_shell_whose_time_was_settled_still_leads_above() {
        let command = (30, 20, 500, 0);
        let mut ledger = after(&[(10, 1, 0, 0), (20, 10, 7, 0), command]);
        // A child never seen used 7, which looks like the end of the shell.
        let credit = at_100_s(&mut ledger, &[(10, 1, 0, 7), command], &[]);
        assert_eq!(credit[&10], 0);
        // Now it does end, with 7, and the command with 503. The 7 are made up for.
        let credit = at_100_s(&mut ledger, &[(10, 1, 0, 517)], &[]);
        assert_eq!(credit[&10], 3 + 7);
    }

    #[test]
    fn a_child_of_a_program_the_first_table_lacked_is_counted_once() {
        // 20 is never seen, so nothing says that it is below 10.
        let mut ledger = after(&[(10, 1, 0, 0), (30, 20, 500, 0)]);
        assert_eq!(at_100_s(&mut ledger, &[(10, 1, 0, 503)], &[])[&10], 3);
    }

    #[test]
    fn missing_programs_do_not_use_up_the_place_of_ended_ones() {
        let rows = [
            (5, 1, 0, 0),
            (10, 5, 0, 0),
            (12, 5, 3, 0),
            (19, 10, 0, 0),
            (20, 19, 900, 0),
            (21, 5, 0, 0),
            (31, 21, 500, 0),
        ];
        let mut ledger = after(&rows);
        // 21 and 31 ended, while 12, 19 and 20 are only missing. They take the
        // 500 at 5, and 31 finds nothing.
        let credit = at_100_s(&mut ledger, &[(5, 1, 0, 500), rows[1]], &[]);
        assert_eq!(credit, HashMap::from([(5, 0), (10, 0)]));
        // 12 is back, and 19 and 20 did end. The 3 that 12 took stay hidden.
        let now = [(5, 1, 0, 500), (10, 5, 0, 912), rows[2]];
        let credit = at_100_s(&mut ledger, &now, &[]);
        assert_eq!(credit, HashMap::from([(5, 0), (10, 12 - 3), (12, 0)]));
    }

    #[test]
    fn late_time_is_not_lost_with_the_program_that_has_it() {
        let (shell, idle) = ((20, 10, 0, 0), (40, 20, 0, 0));
        let mut ledger = after(&[(10, 1, 0, 0), shell, (30, 20, 500, 0), idle]);
        // 30 was reaped after 20 was read, and then a table lacks 20.
        at_100_s(&mut ledger, &[(10, 1, 0, 0), shell, idle], &[]);
        at_100_s(&mut ledger, &[(10, 1, 0, 0), idle], &[]);
        assert_eq!(at_100_s(&mut ledger, &[(10, 1, 0, 502)], &[])[&10], 2);
    }

    #[test]
    fn a_program_missing_right_after_a_sleep_is_counted_once() {
        let command = (30, 20, 500, 0);
        let mut ledger = after(&[(10, 1, 0, 0), (20, 10, 400, 0), command]);
        let hours = Duration::from_secs(3 * 60 * 60);
        skip(&mut ledger, &[(10, 1, 0, 0), command], hours);
        assert_eq!(at_100_s(&mut ledger, &[(10, 1, 0, 903)], &[])[&10], 3);
    }

    #[test]
    fn a_program_that_ends_right_after_a_sleep_is_counted_once() {
        let mut ledger = after(&[(10, 1, 0, 0), (20, 10, 500, 0)]);
        // The first table lacks 20, and nothing shows it.
        let hours = Duration::from_secs(3 * 60 * 60);
        skip(&mut ledger, &[(10, 1, 0, 0)], hours);
        assert_eq!(next(&mut ledger, &[(10, 1, 0, 503)])[&10], 3);
    }

    #[test]
    fn nothing_is_shown_for_the_time_asleep_and_the_next_reading_is_right() {
        let mut ledger = after(&[(10, 1, 100, 0), (20, 10, 500, 0), (30, 10, 60, 0)]);
        // 20 ended with 520, and so did a child that nobody saw, with 1000.
        let hours = Duration::from_secs(3 * 60 * 60);
        skip(&mut ledger, &[(10, 1, 900, 1520), (30, 10, 70, 0)], hours);
        // 30 ends with 75, and another unseen one with 40.
        let credit = next(&mut ledger, &[(10, 1, 902, 1635)]);
        assert_eq!(credit[&10], 2 + 5 + 40);
    }

    #[test]
    fn a_program_that_was_only_missing_hides_no_other_children() {
        let mut ledger = after(&[(10, 1, 0, 0), (20, 10, 500, 0)]);
        at_100_s(&mut ledger, &[(10, 1, 0, 0)], &[]);
        // 20 did not end, so all of this is from children never seen.
        let credit = at_100_s(&mut ledger, &[(10, 1, 0, 100), (20, 10, 500, 0)], &[]);
        assert_eq!(credit[&10], 100);
    }

    #[test]
    fn falling_counters_are_never_negative() {
        let mut ledger = after(&[(10, 1, 100, 100)]);
        assert_eq!(next(&mut ledger, &[(10, 1, 90, 130)])[&10], 30);
        assert_eq!(next(&mut ledger, &[(10, 1, 95, 20)])[&10], 5);
    }

    #[test]
    fn reused_pid_is_a_new_program() {
        let mut ledger = after(&[(10, 1, 0, 0), (20, 10, 500, 0)]);
        let mut table = table(&[(10, 1, 0, 505), (20, 10, 30, 0)]);
        table.get_mut(&20).unwrap().id.start = 9;
        let credit = read(&mut ledger, &table, SECOND).unwrap();
        assert_eq!(credit[&20], 30);
        assert_eq!(credit[&10], 5);
    }

    #[test]
    fn child_that_ends_is_counted_once() {
        let mut ledger = after(&[(10, 1, 0, 0), (20, 10, 50, 0)]);
        assert_eq!(next(&mut ledger, &[(10, 1, 0, 80)])[&10], 30);
        assert_eq!(next(&mut ledger, &[(10, 1, 0, 80)])[&10], 0);
    }

    #[test]
    fn child_never_seen_is_still_counted() {
        let mut ledger = after(&[(10, 1, 0, 7)]);
        assert_eq!(next(&mut ledger, &[(10, 1, 0, 47)])[&10], 40);
    }

    #[test]
    fn chain_of_ended_programs_is_counted_once() {
        // 30 ends at 25 and 20 at 35, so 10 gets 60, of which 50 is known.
        let mut ledger = after(&[(10, 1, 0, 0), (20, 10, 30, 0), (30, 20, 20, 0)]);
        assert_eq!(next(&mut ledger, &[(10, 1, 0, 60)])[&10], 10);
    }

    #[test]
    fn longer_chain_is_counted_once() {
        let chain = [(20, 10, 30, 0), (30, 20, 20, 0), (40, 30, 15, 0)];
        let mut ledger = after(&[(10, 1, 0, 0), chain[0], chain[1], chain[2]]);
        assert_eq!(next(&mut ledger, &[(10, 1, 0, 80)])[&10], 15);
    }

    #[test]
    fn child_reaped_during_the_reading_is_counted_once() {
        let mut ledger = after(&[(10, 1, 0, 0), (20, 10, 500, 0)]);
        // 10 was read before 20 ended, so it does not have the time of 20 yet.
        assert_eq!(next(&mut ledger, &[(10, 1, 4, 0)])[&10], 4);
        assert_eq!(next(&mut ledger, &[(10, 1, 7, 510)])[&10], 3 + 10);
        assert_eq!(next(&mut ledger, &[(10, 1, 7, 530)])[&10], 20);
    }

    #[test]
    fn late_child_does_not_hide_other_children() {
        let mut ledger = after(&[(10, 1, 0, 0), (20, 10, 500, 0)]);
        next(&mut ledger, &[(10, 1, 0, 0)]);
        // 510 from the late child, and 40 from one that was never seen.
        assert_eq!(next(&mut ledger, &[(10, 1, 0, 550)])[&10], 50);
    }

    #[test]
    fn two_late_children_in_a_row_are_counted_once() {
        let other = (30, 10, 50, 0);
        let mut ledger = after(&[(10, 1, 0, 0), (20, 10, 500, 0), other]);
        next(&mut ledger, &[(10, 1, 0, 0), other]);
        // The time of 20 arrives while 30 is reaped, and that of 30 comes after.
        assert_eq!(next(&mut ledger, &[(10, 1, 0, 510)])[&10], 0);
        assert_eq!(next(&mut ledger, &[(10, 1, 0, 562)])[&10], 10 + 2);
    }

    #[test]
    fn late_time_is_found_above_a_parent_that_ended_too() {
        let mut ledger = after(&[(8, 1, 0, 0), (10, 8, 7, 0), (20, 10, 500, 0)]);
        next(&mut ledger, &[(8, 1, 0, 0), (10, 8, 7, 0)]);
        // 10 reaped 20 at 505 and ended at 7 itself.
        assert_eq!(next(&mut ledger, &[(8, 1, 0, 512)])[&8], 5);
    }

    #[test]
    fn time_that_never_reaches_the_parent_is_dropped() {
        let mut ledger = after(&[(10, 1, 0, 0), (20, 10, 500, 0)]);
        assert_eq!(next(&mut ledger, &[(10, 1, 3, 0)])[&10], 3);
        // For one more reading it hides other children, but never own time.
        assert_eq!(next(&mut ledger, &[(10, 1, 8, 100)])[&10], 5);
        assert_eq!(next(&mut ledger, &[(10, 1, 8, 300)])[&10], 200);
    }

    #[test]
    fn long_gap_drops_what_was_carried() {
        let mut ledger = after(&[(10, 1, 0, 0), (20, 10, 500, 0)]);
        next(&mut ledger, &[(10, 1, 0, 0)]);
        skip(&mut ledger, &[(10, 1, 0, 0)], Duration::from_secs(16));
        assert_eq!(next(&mut ledger, &[(10, 1, 0, 100)])[&10], 100);
    }

    /// Init, a user's service manager, a terminal, its shell and a busy command.
    const TREE: [Row; 5] = [
        (1, 0, 0, 0),
        (5, 1, 0, 0),
        (10, 5, 0, 0),
        (20, 10, 6, 0),
        (30, 20, 900, 0),
    ];

    /// A user's service manager, and two terminals, each with a shell and a command.
    const TWO_TREES: [Row; 7] = [
        (5, 1, 0, 0),
        (10, 5, 0, 0),
        (11, 5, 0, 0),
        (20, 10, 0, 0),
        (21, 11, 0, 0),
        (30, 20, 500, 0),
        (31, 21, 500, 0),
    ];

    #[test]
    fn adopted_program_is_counted_once() {
        let mut ledger = after(&TREE);
        // The shell ended first, so the user's service manager reaped the command.
        // What init's own children used in the same second still counts.
        let credit = next(&mut ledger, &[(1, 0, 0, 50), (5, 1, 0, 903), (10, 5, 0, 6)]);
        assert_eq!(credit, HashMap::from([(1, 50), (5, 3), (10, 0)]));
    }

    #[test]
    fn program_adopted_by_init_is_counted_once() {
        let mut ledger = after(&TREE);
        let credit = next(&mut ledger, &[(1, 0, 0, 903), (5, 1, 0, 0), (10, 5, 0, 6)]);
        assert_eq!(credit, HashMap::from([(1, 3), (5, 0), (10, 0)]));
    }

    #[test]
    fn adopted_program_reaped_late_is_counted_once() {
        let mut ledger = after(&TREE);
        next(&mut ledger, &[(1, 0, 0, 0), (5, 1, 0, 0), (10, 5, 0, 6)]);
        let credit = next(&mut ledger, &[(1, 0, 0, 0), (5, 1, 0, 903), (10, 5, 0, 6)]);
        assert_eq!(credit, HashMap::from([(1, 0), (5, 3), (10, 0)]));
    }

    #[test]
    fn service_manager_keeps_its_time_while_the_parent_lives() {
        let mut ledger = after(&TREE);
        let shell = (20, 10, 6, 0);
        let rows = [(1, 0, 0, 40), (5, 1, 0, 700), (10, 5, 0, 0), shell];
        let credit = next(&mut ledger, &rows);
        assert_eq!(credit, HashMap::from([(1, 40), (5, 700), (10, 0), (20, 0)]));
        // The command was reaped during that reading and reaches the shell now.
        let shell = (20, 10, 6, 902);
        let credit = next(&mut ledger, &[rows[0], rows[1], rows[2], shell]);
        assert_eq!(credit[&20], 2);
    }

    #[test]
    fn adopted_time_does_not_hide_other_children_of_the_old_ancestor() {
        let mut ledger = after(&TREE);
        // 10 reaped the shell, and children never seen that used 300.
        let credit = next(
            &mut ledger,
            &[(1, 0, 0, 0), (5, 1, 0, 903), (10, 5, 0, 306)],
        );
        assert_eq!(credit, HashMap::from([(1, 0), (5, 3), (10, 300)]));
    }

    #[test]
    fn service_manager_is_left_to_the_program_that_needs_it() {
        let mut ledger = after(&TWO_TREES);
        // 10 got the time of 30 through its shell, and 5 adopted and reaped 31.
        let credit = next(
            &mut ledger,
            &[(5, 1, 0, 505), (10, 5, 0, 503), (11, 5, 0, 0)],
        );
        assert_eq!(credit, HashMap::from([(5, 5), (10, 3), (11, 0)]));
    }

    #[test]
    fn service_manager_with_room_for_all_of_it_comes_first() {
        // Init adopted the command. The other one's children used 40.
        let credit = next(
            &mut after(&TREE),
            &[(1, 0, 0, 903), (5, 1, 0, 40), (10, 5, 0, 6)],
        );
        assert_eq!(credit, HashMap::from([(1, 3), (5, 40), (10, 0)]));
        // Both have room, and a user's service manager adopts before init.
        let credit = next(
            &mut after(&TREE),
            &[(1, 0, 0, 1000), (5, 1, 0, 903), (10, 5, 0, 6)],
        );
        assert_eq!(credit, HashMap::from([(1, 1000), (5, 3), (10, 0)]));
        // Neither has room for all of it, so 10 comes first.
        let credit = next(
            &mut after(&TREE),
            &[(1, 0, 0, 0), (5, 1, 0, 700), (10, 5, 0, 306)],
        );
        assert_eq!(credit, HashMap::from([(1, 0), (5, 100), (10, 0)]));
    }

    #[test]
    fn service_manager_is_left_to_its_own_grandchildren() {
        let mut ledger = after(&[
            (5, 1, 0, 0),
            (10, 5, 0, 0),
            (20, 10, 0, 0),
            (21, 5, 0, 0),
            (30, 20, 500, 0),
            (31, 21, 500, 0),
        ]);
        let credit = next(&mut ledger, &[(5, 1, 0, 505), (10, 5, 0, 503)]);
        assert_eq!(credit, HashMap::from([(5, 5), (10, 3)]));
    }

    #[test]
    fn room_is_not_given_away_twice() {
        // The shell below 10 had two commands, and the one below 11 had one.
        let rows = [
            (5, 1, 0, 0),
            (10, 5, 0, 0),
            (11, 5, 0, 0),
            (20, 10, 0, 0),
            (21, 11, 0, 0),
            (30, 20, 500, 0),
            (31, 20, 500, 0),
            (32, 21, 500, 0),
        ];
        let total = |manager, terminal| -> u64 {
            let rows_now = [(5, 1, 0, manager), (10, 5, 0, terminal), (11, 5, 0, 0)];
            next(&mut after(&rows), &rows_now).values().sum()
        };
        // Room at 5 for one more than 32, but not for two.
        assert_eq!(total(1005, 1003), 508);
        // 31 finds only 100 left at 10, and must leave 500 at 5 for 32.
        assert_eq!(total(905, 600), 5);
    }

    /// A user's service manager, an agent, the first program of a sandbox, a
    /// shell in there, and one below it with a busy command.
    const SANDBOX: [Row; 6] = [
        (5, 1, 0, 0),
        (10, 5, 0, 0),
        (20, 10, 0, 0),
        (25, 20, 0, 0),
        (30, 25, 6, 0),
        (40, 30, 900, 0),
    ];

    /// The next reading of the sandbox after 30 and 40 were killed together,
    /// with the child time of the four others.
    fn after_kill(ledger: &mut CpuLedger, child_ticks: [u64; 4]) -> [u64; 4] {
        let mut rows = [SANDBOX[0], SANDBOX[1], SANDBOX[2], SANDBOX[3]];
        for (row, ticks) in rows.iter_mut().zip(child_ticks) {
            row.3 = ticks;
        }
        let credit = next(ledger, &rows);
        [5, 10, 20, 25].map(|pid| credit[&pid])
    }

    #[test]
    fn program_adopted_further_up_is_counted_once() {
        // 25 reaped the shell, and one further up adopted the command.
        let credit = after_kill(&mut after(&SANDBOX), [0, 0, 903, 6]);
        assert_eq!(credit, [0, 0, 3, 0]);
        let credit = after_kill(&mut after(&SANDBOX), [0, 903, 0, 6]);
        assert_eq!(credit, [0, 3, 0, 0]);
        // A service manager still can.
        let credit = after_kill(&mut after(&SANDBOX), [903, 0, 0, 6]);
        assert_eq!(credit, [3, 0, 0, 0]);
    }

    #[test]
    fn program_adopted_further_up_and_reaped_late_is_counted_once() {
        let mut ledger = after(&SANDBOX);
        assert_eq!(after_kill(&mut ledger, [0, 0, 0, 6]), [0; 4]);
        assert_eq!(after_kill(&mut ledger, [0, 0, 903, 6]), [0, 0, 3, 0]);
        assert_eq!(after_kill(&mut ledger, [0, 0, 953, 6]), [0, 0, 50, 0]);
    }

    #[test]
    fn late_time_further_up_meets_a_child_that_ends() {
        let other = (35, 20, 6000, 0);
        let mut rows = SANDBOX.to_vec();
        rows.push(other);
        let mut ledger = after(&rows);
        let shell = (25, 20, 0, 6);
        next(
            &mut ledger,
            &[SANDBOX[0], SANDBOX[1], SANDBOX[2], shell, other],
        );
        // The time of 40 arrives at 20 while it reaps 35, whose time comes after.
        let rows = [SANDBOX[0], SANDBOX[1], (20, 10, 0, 902), shell];
        assert_eq!(next(&mut ledger, &rows)[&20], 0);
        let rows = [SANDBOX[0], SANDBOX[1], (20, 10, 0, 6905), shell];
        assert_eq!(next(&mut ledger, &rows)[&20], 5);
    }

    #[test]
    fn room_further_up_is_left_to_those_who_need_it() {
        // Below 20, a second shell with a command. Both pairs end together.
        let mut rows = SANDBOX.to_vec();
        rows.extend([(31, 20, 0, 0), (41, 31, 500, 0)]);
        // 25 reaped 40 through its shell, and 20 reaped 41.
        let credit = after_kill(&mut after(&rows), [0, 0, 502, 907]);
        assert_eq!(credit, [0, 0, 2, 1]);
        // 20 adopted both.
        let credit = after_kill(&mut after(&rows), [0, 0, 1403, 6]);
        assert_eq!(credit, [0, 0, 3, 0]);
    }

    /// Many made-up trees in which programs end together. Each one's time goes to
    /// its parent, or to anyone further up if the parent ended too. Whatever was
    /// known already must never count again.
    #[test]
    fn known_time_never_counts_twice_whoever_adopts() {
        let mut state = 1_u64;
        let mut random = |below: u64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (state >> 33) % below
        };
        for case in 0..20_000 {
            // Each program is below one with a lower number, or the manager 5.
            let mut rows: Vec<Row> = vec![(1, 0, 0, 0), (5, 1, 0, 0)];
            for pid in 10..12 + random(10) as i32 {
                let ppid = match random(pid as u64 - 9) as i32 {
                    0 => 5,
                    above => 9 + above,
                };
                rows.push((pid, ppid, random(1000), random(100)));
            }
            let ends = rows.iter().map(|row| row.0 >= 10 && random(2) == 0);
            let ends: Vec<bool> = ends.collect();
            let at = |pid: i32| rows.iter().position(|row| row.0 == pid).unwrap();
            // What each program gets from its children.
            let mut got = vec![0; rows.len()];
            let mut new = 0;
            for i in (0..rows.len()).rev().filter(|&i| ends[i]) {
                let used = random(20);
                new += used;
                let mut reaper = at(rows[i].1);
                if ends[reaper] && random(2) == 0 {
                    // Adopted by one that lives.
                    while ends[reaper] || (rows[reaper].0 != 1 && random(2) == 0) {
                        reaper = at(rows[reaper].1);
                    }
                }
                got[reaper] += rows[i].2 + rows[i].3 + used + got[i];
            }
            let mut ledger = after(&rows);
            let grown = |i: usize| (rows[i].0, rows[i].1, rows[i].2, rows[i].3 + got[i]);
            let left = (0..rows.len()).filter(|&i| !ends[i]).map(grown);
            let left: Vec<Row> = left.collect();
            let credited: u64 = next(&mut ledger, &left).values().sum();
            assert_eq!(credited, new, "case {case}");
        }
    }

    #[test]
    fn program_adopted_by_the_first_one_of_a_container_is_counted_once() {
        // 10 keeps a container, whose first program is 20. An agent in there, 25,
        // came in from outside, and so did the shell 26. Each has a busy command.
        let next = |ledger: &mut CpuLedger, rows: &[Row]| {
            let mut table = table(rows);
            table.get_mut(&10).unwrap().name = CONTAINER_KEEPER.to_string();
            read(ledger, &table, SECOND)
        };
        let agent = [(5, 1, 0, 0), (10, 5, 0, 0), (20, 10, 0, 0), (25, 10, 0, 0)];
        let mut rows = agent.to_vec();
        rows.extend([
            (26, 10, 6, 0),
            (30, 25, 6, 0),
            (40, 30, 900, 0),
            (41, 26, 500, 0),
        ]);
        let mut ledger = ledger();
        assert_eq!(next(&mut ledger, &rows), None);
        // Both shells were killed with their commands, which 20 reaped.
        let rows = [agent[0], (10, 5, 0, 6), (20, 10, 0, 1403), (25, 10, 0, 6)];
        let credit = next(&mut ledger, &rows).unwrap();
        assert_eq!(credit, HashMap::from([(5, 0), (10, 0), (20, 3), (25, 0)]));
    }

    #[test]
    fn normal_end_is_not_taken_from_a_service_manager() {
        let mut ledger = after(&TREE);
        // The shell reaped the command, and ended itself.
        let credit = next(&mut ledger, &[(1, 0, 0, 0), (5, 1, 0, 2), (10, 5, 0, 910)]);
        assert_eq!(credit, HashMap::from([(1, 0), (5, 2), (10, 4)]));
    }

    #[test]
    fn late_time_meets_another_late_child() {
        let other = (30, 8, 6000, 0);
        let mut ledger = after(&[(8, 1, 0, 0), (10, 8, 7, 0), (20, 10, 6000, 0), other]);
        assert_eq!(next(&mut ledger, &[(8, 1, 0, 0), other])[&8], 0);
        // The time of 10 and 20 arrives while 30 is reaped, and that of 30 after.
        assert_eq!(next(&mut ledger, &[(8, 1, 0, 6012)])[&8], 0);
        assert_eq!(next(&mut ledger, &[(8, 1, 0, 12_014)])[&8], 7);
    }

    #[test]
    fn late_adopted_time_meets_a_child_that_ends() {
        let (init, other) = ((1, 0, 0, 0), (30, 8, 6000, 0));
        let mut ledger = after(&[
            init,
            (5, 1, 0, 0),
            (8, 5, 0, 0),
            (10, 8, 7, 0),
            (20, 10, 6000, 0),
            other,
        ]);
        next(&mut ledger, &[init, (5, 1, 0, 0), (8, 5, 0, 0), other]);
        // 5 adopted and reaped 20, and 8 reaped 10 and 30.
        let credit = next(&mut ledger, &[init, (5, 1, 0, 6005), (8, 5, 0, 6012)]);
        assert_eq!(credit, HashMap::from([(1, 0), (5, 5), (8, 5)]));
    }

    #[test]
    fn ties_are_settled_the_same_way_every_time() {
        let run = || {
            let mut ledger = after(&TWO_TREES);
            // Only one of 30 and 31 has reached the service manager.
            let first = next(&mut ledger, &[(5, 1, 0, 505), (10, 5, 0, 0), (11, 5, 0, 0)]);
            let rows = [(5, 1, 0, 505), (10, 5, 0, 40), (11, 5, 0, 40)];
            (first, next(&mut ledger, &rows))
        };
        let expected = run();
        for _ in 0..50 {
            assert_eq!(run(), expected);
        }
    }

    #[test]
    fn parent_loop_does_not_hang() {
        let mut ledger = after(&[(10, 1, 0, 0), (20, 30, 5, 0), (30, 20, 5, 0)]);
        assert_eq!(next(&mut ledger, &[(10, 1, 9, 0)])[&10], 9);
    }
}
