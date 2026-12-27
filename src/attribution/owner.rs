//! Decides which session owns each program.

use std::collections::{HashMap, HashSet};
use std::iter;
use std::mem;

use super::starters::is_starter;
use crate::host::{Links, ProcId, ProcStat, ProcTable, Tag};
use crate::model::{AgentKind, Owner, SessionKey};

/// How many levels a walk up the tree may climb.
pub(super) const MAX_LEVELS: usize = 40;

/// The name of what the kernel does itself.
pub(crate) const SYSTEM: &str = "System";

/// The session a program was last given, and the tags it carried then.
struct Decided {
    session: SessionKey,
    tags: Vec<Tag>,
    /// See `Ownership::inferred`. This is only the part about shared hosts.
    inferred: bool,
}

/// The session of a program, and whether it is inferred from a shared host.
struct Found {
    session: SessionKey,
    inferred: bool,
}

/// The session a host program is running, and the command that showed it.
struct Running {
    /// `None` once the commands of a shared host have shown two. Nobody can say
    /// then which one its own work is for, so it counts as no host any more.
    session: Option<SessionKey>,
    /// Start time, then PID. An older command cannot take the host back.
    shown_by: (u64, i32),
}

/// Decides who owns each program, and remembers it for programs that detach.
pub struct Ownership {
    hosts: Vec<(&'static str, AgentKind)>,
    /// One of these can run several sessions at a time.
    shared_hosts: Vec<(&'static str, AgentKind)>,
    /// The last tags each program showed. A reading without any does not erase
    /// them: a program that drops its ID still belongs to the session.
    tags: HashMap<ProcId, Vec<Tag>>,
    decided: HashMap<ProcId, Decided>,
    running: HashMap<ProcId, Running>,
    /// Programs of a session that another one has connected to, and those that
    /// they started.
    asked: HashSet<ProcId>,
    /// Remembered programs that the last table lacked.
    missing: HashSet<ProcId>,
}

impl Ownership {
    /// `hosts` names the programs that run sessions, such as `("claude", Claude)`.
    /// One of `shared_hosts` can run several at a time.
    pub fn new(
        hosts: &[(&'static str, AgentKind)],
        shared_hosts: &[(&'static str, AgentKind)],
    ) -> Self {
        Self {
            hosts: hosts.to_vec(),
            shared_hosts: shared_hosts.to_vec(),
            tags: HashMap::new(),
            decided: HashMap::new(),
            running: HashMap::new(),
            asked: HashSet::new(),
            missing: HashSet::new(),
        }
    }

    /// The owner of every program in `table`, by PID.
    pub fn resolve(
        &mut self,
        table: &ProcTable,
        tags: &HashMap<ProcId, Vec<Tag>>,
    ) -> HashMap<i32, Owner> {
        self.forget(table);
        self.update_tags(table, tags);
        self.update_running(table);
        let mut owners = HashMap::with_capacity(table.len());
        let mut decided = HashMap::new();
        for stat in table.values() {
            let owner = match self.owner(table, stat) {
                Ok(Found { session, inferred }) => {
                    let decision = Decided {
                        session: session.clone(),
                        tags: self.tags_of(stat).to_vec(),
                        inferred,
                    };
                    decided.insert(stat.id, decision);
                    Owner::Session(session)
                }
                Err(name) => Owner::Program(name),
            };
            owners.insert(stat.id.pid, owner);
        }
        // Of the programs not in the table, the missing ones are kept.
        self.decided.retain(|id, _| self.missing.contains(id));
        self.decided.extend(decided);
        owners
    }

    /// The programs, by PID, whose load may be for another session than the one
    /// they were given in the reading just resolved. It is a session's only
    /// because of where they run, or another session uses them too:
    /// - Their session was found at a shared host, or above one, or their ID is
    ///   one that such a host carries itself and passed on.
    /// - Another session has connected to them, or to a program above them of the
    ///   same session. This holds for as long as they run.
    ///
    /// Known limits: a connection that opens and closes between two readings of
    /// the links is not seen, nor one that is no TCP connection. What such a
    /// program did right before it ended counts for whoever waited for it, who
    /// may not be inferred.
    pub fn inferred(
        &mut self,
        table: &ProcTable,
        owners: &HashMap<i32, Owner>,
        links: &Links,
    ) -> HashSet<i32> {
        self.update_asked(table, owners, links);
        let is_inferred = |stat: &&ProcStat| {
            let decided = self.decided.get(&stat.id);
            decided.is_some_and(|decided| decided.inferred || self.asked.contains(&stat.id))
        };
        let inferred = table.values().filter(is_inferred);
        inferred.map(|stat| stat.id.pid).collect()
    }

    /// Notes which programs of a session another one has connected to, with what
    /// they started.
    fn update_asked(&mut self, table: &ProcTable, owners: &HashMap<i32, Owner>, links: &Links) {
        let session = |id: &ProcId| {
            let owner = owners.get(&id.pid).filter(|_| is_in(table, id));
            owner.filter(|owner| matches!(owner, Owner::Session(_)))
        };
        for (client, server) in links.programs() {
            if let Some((client, own)) = session(&client).zip(session(&server))
                && client != own
            {
                self.asked.insert(server);
            }
        }
        if self.asked.is_empty() {
            return;
        }
        let works_for_asked = |stat: &&ProcStat| {
            let own = session(&stat.id);
            // The commands of an agent are its own, whoever asked the agent.
            let mut same = above(table, stat)
                .take_while(|up| session(&up.id) == own && self.agent(up).is_none());
            own.is_some() && same.any(|up| self.asked.contains(&up.id))
        };
        let below: Vec<ProcId> = table
            .values()
            .filter(works_for_asked)
            .map(|stat| stat.id)
            .collect();
        self.asked.extend(below);
    }

    /// Forgets the programs that left. One table can lack a program that still
    /// runs, so they are kept until the second one without them.
    fn forget(&mut self, table: &ProcTable) {
        let missed = mem::take(&mut self.missing);
        let remembered = self.tags.keys().chain(self.decided.keys());
        self.missing = remembered
            .chain(self.running.keys())
            .chain(&self.asked)
            .filter(|id| !table.contains_key(&id.pid) && !missed.contains(id))
            .copied()
            .collect();
        let missing = &self.missing;
        self.tags
            .retain(|id, _| is_in(table, id) || missing.contains(id));
        self.running
            .retain(|id, _| is_in(table, id) || missing.contains(id));
        self.asked
            .retain(|id| is_in(table, id) || missing.contains(id));
    }

    /// Takes over every new reading that has tags.
    fn update_tags(&mut self, table: &ProcTable, tags: &HashMap<ProcId, Vec<Tag>>) {
        for stat in table.values() {
            if let Some(read) = tags.get(&stat.id).filter(|read| !read.is_empty()) {
                self.tags.insert(stat.id, read.clone());
            }
        }
    }

    /// Moves each host program to the session of the newest command it started.
    /// A shared host is never moved: a second session leaves it with none.
    fn update_running(&mut self, table: &ProcTable) {
        for stat in table.values() {
            let Some((host, session)) = self.shows_session(table, stat) else {
                continue;
            };
            let shown_by = (stat.id.start, stat.id.pid);
            let session = match self.running.get(&host.id) {
                Some(running) if self.is_shared(host) => {
                    running.session.clone().filter(|known| *known == session)
                }
                Some(running) if shown_by < running.shown_by => continue,
                _ => Some(session),
            };
            self.running.insert(host.id, Running { session, shown_by });
        }
    }

    /// The host that started this tagged program, and the session it shows.
    fn shows_session<'a>(
        &self,
        table: &'a ProcTable,
        stat: &ProcStat,
    ) -> Option<(&'a ProcStat, SessionKey)> {
        let own = self.tags_of(stat);
        if own.is_empty() {
            return None;
        }
        // Below another tagged program, the tag was inherited from that one and
        // says nothing about what the host is running now.
        let host = above(table, stat)
            .find(|up| self.agent(up).is_some() || !self.tags_of(up).is_empty())?;
        let agent = self.agent(host)?;
        let tag = match own {
            [tag] if !self.is_shared(host) => tag,
            // An ID of another agent must not make a shared host ambiguous.
            tags => tags.iter().find(|tag| tag.agent == agent)?,
        };
        // A tag the host carries itself names the session that launched it.
        (!self.tags_of(host).contains(tag)).then(|| (host, session_of(tag)))
    }

    /// The session of a program. If it has none, the name to show it under.
    fn owner(&self, table: &ProcTable, stat: &ProcStat) -> Result<Found, String> {
        let mut remembered: Option<&Decided> = None;
        let mut top = stat;
        // Topmost program in the walk that is not a mere starter.
        let mut non_starter: Option<&ProcStat> = None;
        // Whether the walk has come to a shared host. What it finds from there
        // on is the session of the host, not surely that of the program.
        let mut at_shared = false;
        for up in iter::once(stat).chain(above(table, stat)) {
            at_shared |= self.is_shared(up);
            let running = self.running.get(&up.id);
            let running = running.filter(|_| self.agent(up).is_some());
            let mut decided = self.decided.get(&up.id);
            match running.map(|running| &running.session) {
                Some(Some(session)) => {
                    return Ok(Found {
                        session: session.clone(),
                        inferred: at_shared,
                    });
                }
                // What was decided here and below may be from when it had one.
                Some(None) => (decided, remembered) = (None, None),
                None => {}
            }
            match self.tags_of(up) {
                // Without a tag it follows its parent, so keep climbing. What was
                // decided before counts only if no session is found above.
                [] => remembered = decided.or(remembered),
                tags => {
                    let decided = decided.filter(|decided| decided.tags == tags);
                    let inferred = at_shared || decided.is_some_and(|decided| decided.inferred);
                    let tag = match (tags, decided) {
                        ([tag], _) => Some(tag),
                        (_, Some(decided)) => {
                            let session = decided.session.clone();
                            return Ok(Found { session, inferred });
                        }
                        _ => self.innermost(table, up, tags),
                    };
                    let Some(tag) = tag else {
                        if !is_starter(&up.name) {
                            non_starter = Some(up);
                        }
                        top = up;
                        break;
                    };
                    return Ok(Found {
                        session: session_of(tag),
                        inferred: inferred || self.is_passed_on(table, up, tag),
                    });
                }
            }
            if !is_starter(&up.name) {
                non_starter = Some(up);
            }
            top = up;
        }
        if let Some(decided) = remembered {
            return Ok(Found {
                session: decided.session.clone(),
                inferred: at_shared || decided.inferred,
            });
        }
        if is_kernel_thread(table, top) {
            return Err(SYSTEM.to_string());
        }
        // The walk gave up before the top: too deep, or a loop.
        let gave_up = self.tags_of(top).is_empty() && parent(table, top).is_some();
        let chosen = if gave_up {
            stat
        } else {
            non_starter.unwrap_or(stat)
        };
        Err(chosen.name.clone())
    }

    /// The one among `tags` whose agent matches the nearest host above.
    fn innermost<'a>(
        &self,
        table: &ProcTable,
        stat: &ProcStat,
        tags: &'a [Tag],
    ) -> Option<&'a Tag> {
        let agent = above(table, stat).find_map(|up| self.agent(up))?;
        tags.iter().find(|tag| tag.agent == agent)
    }

    /// Whether this program got its tag through a shared host, which carries the
    /// same one. It names the session that launched the host then, and not the
    /// one that the host started this program for.
    fn is_passed_on(&self, table: &ProcTable, stat: &ProcStat, tag: &Tag) -> bool {
        let mut carriers = above(table, stat).take_while(|up| match self.tags_of(up) {
            // One in between may have dropped it. A host started with it.
            [] => self.agent(up).is_none(),
            tags => tags.contains(tag),
        });
        carriers.any(|up| self.is_shared(up))
    }

    /// The tags a program carries, or the last ones it showed.
    fn tags_of(&self, stat: &ProcStat) -> &[Tag] {
        self.tags.get(&stat.id).map_or(&[], Vec::as_slice)
    }

    /// The agent this program runs, if it is a host.
    fn agent(&self, stat: &ProcStat) -> Option<AgentKind> {
        let mut hosts = self.hosts.iter().chain(&self.shared_hosts);
        hosts
            .find(|(name, _)| *name == stat.name)
            .map(|&(_, agent)| agent)
    }

    fn is_shared(&self, host: &ProcStat) -> bool {
        self.shared_hosts.iter().any(|(name, _)| *name == host.name)
    }
}

fn session_of(tag: &Tag) -> SessionKey {
    SessionKey {
        agent: tag.agent,
        id: tag.session.clone(),
    }
}

/// Whether this very program is in the table, not a later one with its PID.
pub(crate) fn is_in(table: &ProcTable, id: &ProcId) -> bool {
    table.get(&id.pid).is_some_and(|stat| stat.id == *id)
}

/// The programs above this one, nearest first.
pub(super) fn above<'a>(
    table: &'a ProcTable,
    stat: &ProcStat,
) -> impl Iterator<Item = &'a ProcStat> {
    iter::successors(parent(table, stat), |up| parent(table, up)).take(MAX_LEVELS)
}

/// The program above this one. None at the top, where the parent is missing or
/// only looks after programs that others started.
fn parent<'a>(table: &'a ProcTable, stat: &ProcStat) -> Option<&'a ProcStat> {
    table.get(&stat.ppid).filter(|up| !is_service_manager(up))
}

/// Init, or the service manager of one user.
pub(super) fn is_service_manager(stat: &ProcStat) -> bool {
    stat.id.pid == 1 || (stat.ppid == 1 && stat.name == "systemd")
}

/// Kernel threads are `kthreadd` and its children, but the table has only the
/// first one. A child in there is a program that the kernel started.
fn is_kernel_thread(table: &ProcTable, stat: &ProcStat) -> bool {
    [stat.id.pid, stat.ppid].contains(&2) && has_kernel(table)
}

/// Whether the kernel shows its own threads, which it does not in a container.
pub(crate) fn has_kernel(table: &ProcTable) -> bool {
    table.get(&2).is_some_and(|two| two.name == "kthreadd")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One program: PID, parent, start, name, and its tags as "claude:a codex:x".
    type Row<'a> = (i32, i32, u64, &'a str, &'a str);

    fn ownership() -> Ownership {
        Ownership::new(
            &[("claude", AgentKind::Claude)],
            &[("codex", AgentKind::Codex)],
        )
    }

    fn key(text: &str) -> SessionKey {
        let (agent, id) = text.split_once(':').unwrap();
        let agent = match agent {
            "claude" => AgentKind::Claude,
            "codex" => AgentKind::Codex,
            other => panic!("unknown agent {other}"),
        };
        SessionKey {
            agent,
            id: id.to_string(),
        }
    }

    /// Resolves a table that holds exactly these programs.
    fn see(ownership: &mut Ownership, rows: &[Row]) -> HashMap<i32, Owner> {
        see_all(ownership, rows, &[]).0
    }

    /// The programs whose session is only inferred, in order.
    fn inferred(ownership: &mut Ownership, rows: &[Row]) -> Vec<i32> {
        see_all(ownership, rows, &[]).1
    }

    /// The same while these clients are connected to these servers, which must
    /// all have started at tick 1.
    fn inferred_with(ownership: &mut Ownership, rows: &[Row], talking: &[(i32, i32)]) -> Vec<i32> {
        see_all(ownership, rows, talking).1
    }

    fn see_all(
        ownership: &mut Ownership,
        rows: &[Row],
        talking: &[(i32, i32)],
    ) -> (HashMap<i32, Owner>, Vec<i32>) {
        let mut table = ProcTable::new();
        let mut tags = HashMap::new();
        for &(pid, ppid, start, name, carried) in rows {
            let id = ProcId { pid, start };
            let stat = ProcStat {
                id,
                ppid,
                name: name.to_string(),
                own_ticks: 0,
                child_ticks: 0,
                last_cpu: 0,
            };
            assert!(table.insert(pid, stat).is_none(), "PID {pid} given twice");
            if !carried.is_empty() {
                let carried = carried.split(' ').map(key).map(|key| Tag {
                    agent: key.agent,
                    session: key.id,
                });
                tags.insert(id, carried.collect::<Vec<_>>());
            }
        }
        let owners = ownership.resolve(&table, &tags);
        assert_eq!(owners.len(), table.len(), "every program has an owner");
        let links: Vec<_> = talking
            .iter()
            .map(|&(client, server)| (client, Some(server), server as u16))
            .collect();
        let inferred = ownership.inferred(&table, &owners, &Links::made_up(&links));
        let mut inferred: Vec<i32> = inferred.into_iter().collect();
        inferred.sort();
        (owners, inferred)
    }

    fn session(text: &str) -> Owner {
        Owner::Session(key(text))
    }

    fn program(name: &str) -> Owner {
        Owner::Program(name.to_string())
    }

    #[test]
    fn tagged_command_belongs_to_its_session() {
        let owners = see(&mut ownership(), &[(20, 1, 2, "bash", "claude:a")]);
        assert_eq!(owners[&20], session("claude:a"));
    }

    #[test]
    fn untagged_child_follows_its_parent() {
        let owners = see(
            &mut ownership(),
            &[
                (20, 1, 2, "bash", "claude:a"),
                (30, 20, 3, "make", ""),
                (40, 30, 4, "cc", ""),
            ],
        );
        assert_eq!(owners[&30], session("claude:a"));
        assert_eq!(owners[&40], session("claude:a"));
    }

    #[test]
    fn claude_program_joins_the_session_of_its_commands() {
        let mut ownership = ownership();
        let claude = (10, 1, 1, "claude", "");
        let owners = see(&mut ownership, &[claude]);
        assert_eq!(owners[&10], program("claude"));
        let owners = see(&mut ownership, &[claude, (20, 10, 2, "bash", "claude:a")]);
        assert_eq!(owners[&10], session("claude:a"));
        // It stays when the command ends.
        let owners = see(&mut ownership, &[claude]);
        assert_eq!(owners[&10], session("claude:a"));
    }

    #[test]
    fn after_clear_the_new_session_takes_over() {
        let mut ownership = ownership();
        let claude = (10, 1, 1, "claude", "");
        let server = (20, 10, 2, "node", "claude:a");
        let owners = see(&mut ownership, &[claude, server]);
        assert_eq!(owners[&10], session("claude:a"));
        let owners = see(
            &mut ownership,
            &[claude, server, (30, 10, 3, "bash", "claude:b")],
        );
        assert_eq!(owners[&10], session("claude:b"));
        assert_eq!(owners[&20], session("claude:a"));
        assert_eq!(owners[&30], session("claude:b"));
    }

    #[test]
    fn finished_newest_command_does_not_give_the_host_back() {
        let mut ownership = ownership();
        let claude = (10, 1, 1, "claude", "");
        let server = (20, 10, 2, "node", "claude:a");
        let command = (30, 10, 3, "bash", "claude:b");
        see(&mut ownership, &[claude, server, command]);
        let owners = see(&mut ownership, &[claude, server]);
        assert_eq!(owners[&10], session("claude:b"));
        assert_eq!(owners[&20], session("claude:a"));
    }

    #[test]
    fn child_of_a_leftover_server_does_not_move_the_host() {
        let mut ownership = ownership();
        let owners = see(
            &mut ownership,
            &[
                (10, 1, 1, "claude", ""),
                (20, 10, 2, "node", "claude:a"),
                (30, 10, 3, "bash", "claude:b"),
                // The second worker is reached through a program without a tag.
                (40, 20, 4, "worker", "claude:a"),
                (50, 20, 5, "sh", ""),
                (60, 50, 6, "worker", "claude:a"),
            ],
        );
        assert_eq!(owners[&10], session("claude:b"));
        assert_eq!(owners[&40], session("claude:a"));
        assert_eq!(owners[&60], session("claude:a"));
    }

    #[test]
    fn untagged_program_between_host_and_command_is_no_barrier() {
        let owners = see(
            &mut ownership(),
            &[
                (10, 1, 1, "claude", ""),
                (20, 10, 2, "sh", ""),
                (30, 20, 3, "bash", "claude:a"),
            ],
        );
        assert_eq!(owners[&10], session("claude:a"));
        assert_eq!(owners[&20], session("claude:a"));
    }

    #[test]
    fn equal_start_times_are_settled_by_pid() {
        let owners = see(
            &mut ownership(),
            &[
                (10, 1, 1, "claude", ""),
                (21, 10, 2, "bash", "claude:b"),
                (20, 10, 2, "bash", "claude:a"),
            ],
        );
        assert_eq!(owners[&10], session("claude:b"));
    }

    #[test]
    fn deciding_program_can_correct_its_session() {
        let mut ownership = ownership();
        let claude = (10, 1, 1, "claude", "");
        see(&mut ownership, &[claude, (20, 10, 2, "bash", "claude:a")]);
        let owners = see(&mut ownership, &[claude, (20, 10, 2, "bash", "claude:b")]);
        assert_eq!(owners[&10], session("claude:b"));
        assert_eq!(owners[&20], session("claude:b"));
    }

    #[test]
    fn inner_agent_wins() {
        let owners = see(
            &mut ownership(),
            &[
                (10, 1, 1, "claude", ""),
                (20, 10, 2, "codex", "claude:a"),
                (30, 20, 3, "bash", "claude:a codex:x"),
            ],
        );
        assert_eq!(owners[&10], session("claude:a"));
        assert_eq!(owners[&20], session("codex:x"));
        assert_eq!(owners[&30], session("codex:x"));
    }

    #[test]
    fn shared_host_with_two_sessions_belongs_to_neither() {
        let owners = see(
            &mut ownership(),
            &[
                (20, 1, 2, "codex", ""),
                (25, 20, 3, "node", ""),
                (30, 20, 4, "bash", "codex:x"),
                (35, 30, 5, "make", ""),
                (40, 20, 6, "bash", "codex:y"),
            ],
        );
        assert_eq!(owners[&20], program("codex"));
        assert_eq!(owners[&25], program("codex"));
        assert_eq!(owners[&30], session("codex:x"));
        assert_eq!(owners[&35], session("codex:x"));
        assert_eq!(owners[&40], session("codex:y"));
    }

    #[test]
    fn shared_host_with_one_session_belongs_to_it() {
        let mut ownership = ownership();
        let (codex, helper) = ((20, 1, 2, "codex", ""), (25, 20, 3, "node", ""));
        for command in [30, 40] {
            let command = (command, 20, command as u64, "bash", "codex:x");
            see(&mut ownership, &[codex, helper, command]);
            let owners = see(&mut ownership, &[codex, helper]);
            assert_eq!(owners[&20], session("codex:x"));
            assert_eq!(owners[&25], session("codex:x"));
        }
    }

    #[test]
    fn shared_host_stays_ambiguous_after_one_session_goes_quiet() {
        let mut ownership = ownership();
        let (codex, helper) = ((20, 1, 2, "codex", ""), (25, 20, 3, "node", ""));
        let command = (30, 20, 4, "bash", "codex:x");
        let owners = see(&mut ownership, &[codex, helper, command]);
        assert_eq!(owners[&25], session("codex:x"));
        see(
            &mut ownership,
            &[codex, helper, command, (40, 20, 5, "bash", "codex:y")],
        );
        // Also after a table that lacks them, and with later commands of one.
        see(&mut ownership, &[]);
        for command in [command, (50, 20, 6, "bash", "codex:x")] {
            let owners = see(&mut ownership, &[codex, helper, command]);
            assert_eq!(owners[&20], program("codex"));
            assert_eq!(owners[&25], program("codex"));
            assert_eq!(owners[&command.0], session("codex:x"));
        }
        // Another program with the same PID starts afresh.
        let codex = (20, 1, 9, "codex", "");
        let owners = see(&mut ownership, &[codex, (60, 20, 10, "bash", "codex:x")]);
        assert_eq!(owners[&20], session("codex:x"));
    }

    #[test]
    fn shared_host_below_claude_falls_back_to_its_session() {
        // The host carries one ID, or those of two agents around it.
        for (tags, outer) in [
            ("claude:a", "claude:a"),
            ("claude:a codex:outer", "claude:a"),
        ] {
            let mut ownership = ownership();
            let rows = [
                (10, 1, 1, "claude", ""),
                (15, 10, 2, "bash", "claude:a"),
                (20, 15, 3, "codex", tags),
                (25, 20, 4, "node", ""),
                (30, 20, 5, "bash", "claude:a codex:x"),
                (40, 20, 6, "bash", "claude:a codex:y"),
            ];
            let owners = see(&mut ownership, &rows[..5]);
            assert_eq!(owners[&20], session("codex:x"));
            assert_eq!(owners[&25], session("codex:x"));
            for _ in 0..2 {
                let owners = see(&mut ownership, &rows);
                assert_eq!(owners[&10], session("claude:a"));
                assert_eq!(owners[&20], session(outer));
                assert_eq!(owners[&25], session(outer));
                assert_eq!(owners[&30], session("codex:x"));
                assert_eq!(owners[&40], session("codex:y"));
            }
        }
    }

    #[test]
    fn ids_of_other_agents_do_not_make_a_shared_host_ambiguous() {
        let mut ownership = ownership();
        let codex = (20, 1, 2, "codex", "");
        see(&mut ownership, &[codex, (30, 20, 3, "bash", "claude:a")]);
        let command = (30, 20, 3, "bash", "claude:a codex:x");
        let owners = see(&mut ownership, &[codex, command]);
        assert_eq!(owners[&20], session("codex:x"));
    }

    #[test]
    fn several_tags_without_a_matching_host_give_no_session() {
        let owners = see(
            &mut ownership(),
            &[
                (20, 1, 2, "node", "claude:a codex:x"),
                (30, 20, 3, "worker", ""),
                // Under a session, but not under a host.
                (40, 1, 4, "bash", "claude:a"),
                (50, 40, 5, "make", "claude:a codex:x"),
            ],
        );
        assert_eq!(owners[&20], program("node"));
        assert_eq!(owners[&30], program("node"));
        assert_eq!(owners[&50], program("make"));
    }

    #[test]
    fn gaining_a_second_tag_decides_again() {
        let mut ownership = ownership();
        let claude = (10, 1, 1, "claude", "");
        let codex = (20, 10, 2, "codex", "claude:a");
        // Seen between fork and exec, the command shows Codex's environment.
        let owners = see(
            &mut ownership,
            &[claude, codex, (30, 20, 3, "codex", "claude:a")],
        );
        assert_eq!(owners[&30], session("claude:a"));
        let command = (30, 20, 3, "bash", "claude:a codex:x");
        let owners = see(&mut ownership, &[claude, codex, command]);
        assert_eq!(owners[&30], session("codex:x"));
    }

    #[test]
    fn gaining_a_second_tag_after_detaching_gives_no_session() {
        let mut ownership = ownership();
        see(&mut ownership, &[(30, 1, 3, "node", "claude:a")]);
        let owners = see(&mut ownership, &[(30, 1, 3, "node", "claude:a codex:x")]);
        assert_eq!(owners[&30], program("node"));
    }

    #[test]
    fn losing_a_second_tag_leaves_the_remaining_session() {
        let mut ownership = ownership();
        let codex = (20, 1, 2, "codex", "");
        let owners = see(
            &mut ownership,
            &[codex, (30, 20, 3, "bash", "claude:a codex:x")],
        );
        assert_eq!(owners[&30], session("codex:x"));
        let owners = see(&mut ownership, &[codex, (30, 20, 3, "bash", "claude:a")]);
        assert_eq!(owners[&30], session("claude:a"));
    }

    #[test]
    fn claude_started_by_claude_has_its_own_session() {
        let mut ownership = ownership();
        let outer = (10, 1, 1, "claude", "");
        let shell = (20, 10, 2, "bash", "claude:outer");
        let inner = (30, 20, 3, "claude", "claude:outer");
        // Until it runs a command, it counts towards the session that started it.
        let owners = see(&mut ownership, &[outer, shell, inner]);
        assert_eq!(owners[&30], session("claude:outer"));
        let command = (40, 30, 4, "bash", "claude:inner");
        let owners = see(&mut ownership, &[outer, shell, inner, command]);
        assert_eq!(owners[&10], session("claude:outer"));
        assert_eq!(owners[&20], session("claude:outer"));
        assert_eq!(owners[&30], session("claude:inner"));
        assert_eq!(owners[&40], session("claude:inner"));
    }

    #[test]
    fn id_the_host_carries_does_not_decide_its_session() {
        let mut ownership = ownership();
        let inner = (30, 1, 3, "claude", "claude:outer");
        let command = (40, 30, 4, "bash", "claude:inner");
        // A newer child, seen between fork and exec, shows its parent's environment.
        let forked = (50, 30, 5, "claude", "claude:outer");
        let owners = see(&mut ownership, &[inner, command, forked]);
        assert_eq!(owners[&30], session("claude:inner"));
        let owners = see(&mut ownership, &[inner, forked]);
        assert_eq!(owners[&30], session("claude:inner"));
    }

    #[test]
    fn untagged_helper_follows_its_host_to_a_new_session() {
        let mut ownership = ownership();
        let claude = (10, 1, 1, "claude", "");
        let helper = (20, 10, 2, "python", "");
        let owners = see(
            &mut ownership,
            &[claude, helper, (30, 10, 3, "bash", "claude:a")],
        );
        assert_eq!(owners[&20], session("claude:a"));
        let owners = see(
            &mut ownership,
            &[claude, helper, (40, 10, 4, "bash", "claude:b")],
        );
        assert_eq!(owners[&20], session("claude:b"));
        // Once detached, it keeps the last session it followed.
        let owners = see(&mut ownership, &[claude, (20, 1, 2, "python", "")]);
        assert_eq!(owners[&20], session("claude:b"));
    }

    #[test]
    fn detached_program_keeps_its_owner() {
        let mut ownership = ownership();
        let claude = (10, 1, 1, "claude", "");
        let shell = (20, 10, 2, "bash", "claude:a");
        see(
            &mut ownership,
            &[
                claude,
                shell,
                (30, 20, 3, "node", ""),
                (40, 20, 4, "make", "claude:a"),
            ],
        );
        for _ in 0..2 {
            let owners = see(
                &mut ownership,
                &[
                    (30, 1, 3, "node", ""),
                    (40, 1, 4, "make", "claude:a"),
                    // Started after the parent was detached.
                    (50, 30, 5, "worker", ""),
                ],
            );
            assert_eq!(owners[&30], session("claude:a"));
            assert_eq!(owners[&40], session("claude:a"));
            assert_eq!(owners[&50], session("claude:a"));
        }
    }

    #[test]
    fn detached_program_with_several_tags_keeps_its_owner() {
        let mut ownership = ownership();
        see(
            &mut ownership,
            &[
                (20, 1, 2, "codex", "claude:a"),
                (30, 20, 3, "node", "claude:a codex:x"),
            ],
        );
        let owners = see(&mut ownership, &[(30, 1, 3, "node", "claude:a codex:x")]);
        assert_eq!(owners[&30], session("codex:x"));
    }

    #[test]
    fn reused_pid_starts_fresh() {
        let mut ownership = ownership();
        let owners = see(
            &mut ownership,
            &[(10, 1, 1, "claude", ""), (20, 10, 2, "bash", "claude:a")],
        );
        assert_eq!(owners[&10], session("claude:a"));
        assert_eq!(owners[&20], session("claude:a"));
        // Both PIDs now belong to other programs, one of them a new host.
        let owners = see(
            &mut ownership,
            &[(10, 1, 8, "claude", ""), (20, 1, 9, "firefox", "")],
        );
        assert_eq!(owners[&10], program("claude"));
        assert_eq!(owners[&20], program("firefox"));
    }

    #[test]
    fn program_whose_tag_vanishes_keeps_its_session() {
        let mut ownership = ownership();
        let claude = (10, 1, 1, "claude", "");
        let command = (30, 10, 3, "bash", "claude:b");
        see(&mut ownership, &[claude, (20, 10, 2, "node", "claude:a")]);
        // Several readings in a row, with a child that has no tag either.
        for _ in 0..3 {
            let owners = see(
                &mut ownership,
                &[
                    claude,
                    command,
                    (20, 10, 2, "node", ""),
                    (40, 20, 4, "sh", ""),
                ],
            );
            assert_eq!(owners[&10], session("claude:b"));
            assert_eq!(owners[&20], session("claude:a"));
            assert_eq!(owners[&40], session("claude:a"));
        }
    }

    #[test]
    fn child_of_a_server_whose_tag_vanished_does_not_move_the_host() {
        let mut ownership = ownership();
        let claude = (10, 1, 1, "claude", "");
        let command = (30, 10, 3, "bash", "claude:b");
        let silent = (20, 10, 2, "node", "");
        see(&mut ownership, &[claude, (20, 10, 2, "node", "claude:a")]);
        see(&mut ownership, &[claude, command, silent]);
        let worker = (40, 20, 4, "worker", "claude:a");
        for _ in 0..2 {
            let owners = see(&mut ownership, &[claude, command, silent, worker]);
            assert_eq!(owners[&10], session("claude:b"));
            assert_eq!(owners[&20], session("claude:a"));
            assert_eq!(owners[&40], session("claude:a"));
        }
    }

    #[test]
    fn new_tag_replaces_a_vanished_one() {
        let mut ownership = ownership();
        let claude = (10, 1, 1, "claude", "");
        see(&mut ownership, &[claude, (20, 10, 2, "node", "claude:a")]);
        see(&mut ownership, &[claude, (20, 10, 2, "node", "")]);
        let owners = see(&mut ownership, &[claude, (20, 10, 2, "node", "claude:b")]);
        assert_eq!(owners[&20], session("claude:b"));
        // From now on the new one is remembered, whatever the host moves to.
        let owners = see(
            &mut ownership,
            &[
                claude,
                (20, 10, 2, "node", ""),
                (30, 10, 3, "bash", "claude:c"),
            ],
        );
        assert_eq!(owners[&10], session("claude:c"));
        assert_eq!(owners[&20], session("claude:b"));
    }

    #[test]
    fn vanished_tags_that_gave_no_session_still_give_none() {
        let mut ownership = ownership();
        let shell = (20, 1, 2, "bash", "claude:a");
        see(
            &mut ownership,
            &[shell, (30, 20, 3, "make", "claude:a codex:x")],
        );
        for _ in 0..2 {
            let owners = see(&mut ownership, &[shell, (30, 20, 3, "make", "")]);
            assert_eq!(owners[&30], program("make"));
        }
    }

    #[test]
    fn vanished_id_of_the_host_still_does_not_decide_its_session() {
        let mut ownership = ownership();
        let command = (40, 30, 4, "bash", "claude:inner");
        see(
            &mut ownership,
            &[(30, 1, 3, "claude", "claude:outer"), command],
        );
        let forked = (50, 30, 5, "claude", "claude:outer");
        let owners = see(&mut ownership, &[(30, 1, 3, "claude", ""), command, forked]);
        assert_eq!(owners[&30], session("claude:inner"));
    }

    #[test]
    fn reused_pid_does_not_inherit_vanished_tags() {
        let mut ownership = ownership();
        let claude = (10, 1, 1, "claude", "");
        see(&mut ownership, &[claude, (20, 10, 2, "node", "claude:a")]);
        see(&mut ownership, &[claude, (20, 10, 2, "node", "")]);
        let command = (30, 10, 3, "bash", "claude:b");
        let owners = see(&mut ownership, &[claude, command, (20, 10, 9, "node", "")]);
        assert_eq!(owners[&20], session("claude:b"));
        let owners = see(&mut ownership, &[claude, command, (20, 1, 12, "node", "")]);
        assert_eq!(owners[&20], program("node"));
    }

    #[test]
    fn programs_that_left_are_forgotten() {
        let mut ownership = ownership();
        see(
            &mut ownership,
            &[(10, 1, 1, "claude", ""), (20, 10, 2, "bash", "claude:a")],
        );
        assert!(!ownership.decided.is_empty() && !ownership.running.is_empty());
        assert!(!ownership.tags.is_empty());
        // One reading may have missed them.
        see(&mut ownership, &[]);
        see(&mut ownership, &[]);
        assert!(ownership.decided.is_empty() && ownership.running.is_empty());
        assert!(ownership.tags.is_empty() && ownership.missing.is_empty());

        let rows = [
            (20, 1, 1, "server", "claude:a"),
            (30, 1, 1, "curl", "claude:b"),
        ];
        inferred_with(&mut ownership, &rows, &[(30, 20)]);
        assert!(!ownership.asked.is_empty());
        see(&mut ownership, &[]);
        see(&mut ownership, &[]);
        assert!(ownership.asked.is_empty() && ownership.missing.is_empty());
    }

    #[test]
    fn programs_missing_from_one_table_keep_their_session() {
        // The host shows no command any more, 20 has lost its tag, and 30 is
        // left over from a command that ended.
        let claude = (10, 1, 1, "claude", "");
        let command = (15, 10, 2, "bash", "claude:a");
        let rows = [claude, (20, 1, 3, "node", ""), (30, 1, 4, "node", "")];
        let start = || {
            let mut ownership = ownership();
            let tagged = (20, 1, 3, "node", "claude:b");
            see(
                &mut ownership,
                &[claude, command, tagged, (30, 15, 4, "node", "")],
            );
            ownership
        };
        let owners = |ownership: &mut Ownership, rows: &[Row]| {
            let owners = see(ownership, rows);
            [10, 20, 30].map(|pid| owners[&pid].clone())
        };
        let kept = [
            session("claude:a"),
            session("claude:b"),
            session("claude:a"),
        ];
        let lost = [program("claude"), program("node"), program("node")];

        let mut ownership = start();
        assert_eq!(owners(&mut ownership, &rows), kept);
        for _ in 0..2 {
            see(&mut ownership, &[]);
            assert_eq!(owners(&mut ownership, &rows), kept);
        }
        see(&mut ownership, &[]);
        see(&mut ownership, &[]);
        assert_eq!(owners(&mut ownership, &rows), lost);

        // Other programs with the same PIDs.
        let mut ownership = start();
        see(&mut ownership, &[]);
        let later = rows.map(|(pid, ppid, start, name, tags)| (pid, ppid, start + 10, name, tags));
        assert_eq!(owners(&mut ownership, &later), lost);
        assert_eq!(owners(&mut ownership, &rows), lost);
    }

    // ---- Inferred ----

    const NOBODY: [i32; 0] = [];

    #[test]
    fn claude_and_programs_with_their_own_id_are_not_inferred() {
        let rows = [
            (10, 1, 1, "claude", ""),
            (15, 10, 2, "python", ""),
            (20, 10, 3, "bash", "claude:a"),
            (30, 20, 4, "make", ""),
            // Started by a command of the first one.
            (40, 20, 5, "claude", "claude:a"),
            (50, 40, 6, "bash", "claude:b"),
        ];
        assert_eq!(inferred(&mut ownership(), &rows), NOBODY);
    }

    #[test]
    fn what_is_found_at_a_shared_host_is_inferred() {
        let mut ownership = ownership();
        let (codex, helper) = ((20, 1, 2, "codex", ""), (25, 20, 3, "node", ""));
        let rows = [
            codex,
            helper,
            (30, 20, 4, "bash", "codex:x"),
            (35, 30, 5, "make", ""),
        ];
        assert_eq!(inferred(&mut ownership, &rows), [20, 25]);
        // Also with no command running, and in a helper that has detached.
        assert_eq!(inferred(&mut ownership, &rows[..2]), [20, 25]);
        let rows = [(25, 1, 3, "node", ""), (26, 25, 6, "sh", "")];
        for _ in 0..2 {
            assert_eq!(inferred(&mut ownership, &rows), [25, 26]);
        }
        see(&mut ownership, &[]);
        assert_eq!(inferred(&mut ownership, &rows), [25, 26]);
    }

    #[test]
    fn an_ambiguous_host_without_a_session_is_nobodys() {
        let rows = [
            (20, 1, 2, "codex", ""),
            (25, 20, 3, "node", ""),
            (30, 20, 4, "bash", "codex:x"),
            (40, 20, 5, "bash", "codex:y"),
        ];
        assert_eq!(inferred(&mut ownership(), &rows), NOBODY);
    }

    #[test]
    fn what_falls_to_a_session_above_a_shared_host_is_inferred() {
        for tags in ["claude:a", "claude:a codex:outer", ""] {
            let mut ownership = ownership();
            let rows = [
                (10, 1, 1, "claude", ""),
                (15, 10, 2, "bash", "claude:a"),
                (20, 15, 3, "codex", tags),
                (25, 20, 4, "node", ""),
                (30, 20, 5, "bash", "claude:a codex:x"),
                (40, 20, 6, "bash", "claude:a codex:y"),
            ];
            // Before a command, with one session, and with two.
            for seen in [4, 5, 6] {
                assert_eq!(inferred(&mut ownership, &rows[..seen]), [20, 25], "{tags}");
            }
        }
    }

    #[test]
    fn an_id_that_a_shared_host_passed_on_is_inferred() {
        let mut ownership = ownership();
        let helper = |ppid| (25, ppid, 4, "node", "claude:a");
        let rows = [
            (15, 1, 2, "bash", "claude:a"),
            (20, 15, 3, "codex", "claude:a"),
            helper(20),
            (30, 20, 5, "bash", "claude:a codex:x"),
        ];
        assert_eq!(inferred(&mut ownership, &rows), [20, 25]);
        // It keeps that once it has detached, and passes it on.
        let rows = [rows[0], helper(1), (26, 25, 6, "sh", "")];
        for _ in 0..2 {
            assert_eq!(inferred(&mut ownership, &rows), [25, 26]);
        }
    }

    #[test]
    fn a_command_seen_before_it_started_is_not_inferred_for_long() {
        let mut ownership = ownership();
        let codex = (20, 1, 2, "codex", "");
        let before = (30, 20, 4, "bash", "codex:x");
        see(&mut ownership, &[codex, before]);
        assert_eq!(
            inferred(&mut ownership, &[codex, before, (40, 20, 5, "codex", "")]),
            [20, 40]
        );
        let command = (40, 20, 5, "bash", "codex:x");
        assert_eq!(inferred(&mut ownership, &[codex, command]), [20]);
    }

    #[test]
    fn a_program_that_another_session_asked_is_inferred_while_it_runs() {
        let mut ownership = ownership();
        let rows = [
            (10, 1, 1, "claude", ""),
            (20, 10, 1, "server", "claude:a"),
            (21, 20, 1, "worker", ""),
            (22, 10, 1, "bash", "claude:a"),
            (30, 1, 1, "curl", "claude:b"),
        ];
        assert_eq!(inferred(&mut ownership, &rows), NOBODY);
        // Its own session, and a program without one, do not count.
        let browser = (60, 1, 1, "firefox", "");
        let mut others = rows.to_vec();
        others.push(browser);
        assert_eq!(
            inferred_with(&mut ownership, &others, &[(22, 20), (60, 20)]),
            NOBODY
        );
        // What the server started works for it.
        assert_eq!(inferred_with(&mut ownership, &rows, &[(30, 20)]), [20, 21]);
        // The client is gone, and then one table lacks the server.
        assert_eq!(inferred(&mut ownership, &rows[..4]), [20, 21]);
        see(&mut ownership, &rows[..1]);
        assert_eq!(inferred(&mut ownership, &rows[..4]), [20, 21]);
        // The worker is left over, and another program has the server's PID.
        let left = [
            rows[0],
            (20, 10, 9, "server", "claude:a"),
            (21, 1, 1, "worker", ""),
        ];
        assert_eq!(inferred(&mut ownership, &left), [21]);
    }

    #[test]
    fn a_session_that_asks_becomes_no_less_certain() {
        let rows = [
            (20, 1, 1, "server", "claude:a"),
            (30, 1, 1, "curl", "claude:b"),
            (40, 1, 1, "ollama", ""),
        ];
        let talking = [(30, 20), (30, 40)];
        assert_eq!(inferred_with(&mut ownership(), &rows, &talking), [20]);
    }

    #[test]
    fn commands_of_an_agent_that_was_asked_are_not_inferred() {
        let rows = [
            (10, 1, 1, "claude", ""),
            (20, 10, 1, "bash", "claude:a"),
            (30, 1, 1, "curl", "claude:b"),
        ];
        assert_eq!(inferred_with(&mut ownership(), &rows, &[(30, 10)]), [10]);
    }

    #[test]
    fn ordinary_programs_take_the_name_at_the_top() {
        let owners = see(
            &mut ownership(),
            &[
                (1, 0, 0, "systemd", ""),
                (5, 1, 1, "systemd", ""),
                (10, 5, 2, "terminal", ""),
                (20, 10, 3, "bash", ""),
                (30, 99, 4, "orphan", ""),
            ],
        );
        assert_eq!(owners[&1], program("systemd"));
        assert_eq!(owners[&5], program("systemd"));
        assert_eq!(owners[&10], program("terminal"));
        assert_eq!(owners[&20], program("terminal"));
        assert_eq!(owners[&30], program("orphan"));
    }

    #[test]
    fn a_program_that_is_only_named_systemd_is_no_service_manager() {
        let owners = see(
            &mut ownership(),
            &[
                (20, 1, 2, "bash", "claude:a"),
                (30, 20, 3, "systemd", ""),
                (40, 30, 4, "unit", ""),
            ],
        );
        assert_eq!(owners[&40], session("claude:a"));
    }

    #[test]
    fn kernel_threads_are_the_system() {
        let owners = see(
            &mut ownership(),
            &[(2, 0, 0, "kthreadd", ""), (7, 2, 0, "kworker/0:1", "")],
        );
        assert_eq!(owners[&2], program("System"));
        assert_eq!(owners[&7], program("System"));
    }

    #[test]
    fn parent_loop_does_not_hang() {
        let owners = see(
            &mut ownership(),
            &[
                (20, 30, 2, "ping", ""),
                (30, 20, 3, "pong", ""),
                (40, 30, 4, "make", "claude:a codex:x"),
            ],
        );
        assert_eq!(owners[&20], program("ping"));
        assert_eq!(owners[&30], program("pong"));
        assert_eq!(owners[&40], program("make"));
    }

    #[test]
    fn walks_stop_after_40_levels() {
        // Program 100 carries a tag, and each later one is the child of the one before.
        let mut rows = vec![(100, 1, 1, "bash", "claude:a")];
        rows.extend((101..=141).map(|pid| (pid, pid - 1, 1, "sh", "")));
        let owners = see(&mut ownership(), &rows);
        assert_eq!(owners[&140], session("claude:a"));
        assert_eq!(owners[&141], program("sh"));
    }

    #[test]
    fn real_chains_skip_starters() {
        let owners = see(
            &mut ownership(),
            &[
                (1, 0, 0, "systemd", ""),
                (5, 1, 1, "systemd", ""),
                // greetd < greetd < cosmic-session < cosmic-comp / cosmic-files
                (10, 1, 2, "greetd", ""),
                (11, 10, 3, "greetd", ""),
                (12, 11, 4, "cosmic-session", ""),
                (13, 12, 5, "cosmic-comp", ""),
                (14, 12, 6, "cosmic-files", ""),
                // systemd < cosmic-term < bash < npm < sh < node
                (20, 5, 7, "cosmic-term", ""),
                (21, 20, 8, "bash", ""),
                (22, 21, 9, "npm", ""),
                (23, 22, 10, "sh", ""),
                (24, 23, 11, "node", ""),
                // systemd < bash < npm
                (30, 5, 12, "bash", ""),
                (31, 30, 13, "npm", ""),
                // systemd < firefox-bin < forkserver
                (40, 5, 14, "firefox-bin", ""),
                (41, 40, 15, "forkserver", ""),
                // systemd < claude-desktop < disclaimer
                (50, 5, 16, "claude-desktop", ""),
                (51, 50, 17, "disclaimer", ""),
                // containerd-shim < postgres
                (60, 1, 18, "containerd-shim", ""),
                (61, 60, 19, "postgres", ""),
                // sshd < sshd < bash < cargo < rustc
                (70, 1, 20, "sshd", ""),
                (71, 70, 21, "sshd", ""),
                (72, 71, 22, "bash", ""),
                (73, 72, 23, "cargo", ""),
                (74, 73, 24, "rustc", ""),
            ],
        );
        assert_eq!(owners[&13], program("cosmic-comp"));
        assert_eq!(owners[&14], program("cosmic-files"));
        assert_eq!(owners[&24], program("npm"));
        assert_eq!(owners[&31], program("npm"));
        assert_eq!(owners[&41], program("firefox-bin"));
        assert_eq!(owners[&51], program("claude-desktop"));
        assert_eq!(owners[&61], program("postgres"));
        assert_eq!(owners[&74], program("cargo"));
        // Starters with work of their own keep their own name.
        assert_eq!(owners[&20], program("cosmic-term"));
        assert_eq!(owners[&21], program("bash"));
        assert_eq!(owners[&72], program("bash"));
    }

    #[test]
    fn desktop_shell_children_take_their_own_name() {
        let owners = see(
            &mut ownership(),
            &[
                (1, 0, 0, "systemd", ""),
                (10, 1, 1, "lightdm", ""),
                (11, 10, 2, "gnome-session-b", ""),
                (12, 11, 3, "gnome-shell", ""),
                (13, 12, 4, "firefox", ""),
                (14, 12, 5, "steam", ""),
                (15, 14, 6, "game", ""),
            ],
        );
        assert_eq!(owners[&12], program("gnome-shell"));
        assert_eq!(owners[&13], program("firefox"));
        assert_eq!(owners[&14], program("steam"));
        assert_eq!(owners[&15], program("steam"));
    }

    #[test]
    fn name_is_steady_until_ancestor_ends() {
        let mut ownership = ownership();
        let rows = [
            (1, 0, 0, "systemd", ""),
            (10, 1, 1, "cosmic-term", ""),
            (11, 10, 2, "bash", ""),
            (12, 11, 3, "npm", ""),
            (13, 12, 4, "sh", ""),
            (14, 13, 5, "node", ""),
        ];
        for _ in 0..3 {
            let owners = see(&mut ownership, &rows);
            assert_eq!(owners[&14], program("npm"));
        }
        // npm ends, so sh is reparented to init; node now has only sh above it.
        let after = [
            (1, 0, 0, "systemd", ""),
            (10, 1, 1, "cosmic-term", ""),
            (11, 10, 2, "bash", ""),
            (13, 1, 4, "sh", ""),
            (14, 13, 5, "node", ""),
        ];
        let owners = see(&mut ownership, &after);
        assert_eq!(owners[&14], program("node"));
    }

    #[test]
    fn missing_parent_and_starter_loops_and_deep_chains() {
        let mut rows = vec![
            (1, 0, 0, "systemd", ""),
            (2, 0, 0, "kthreadd", ""),
            // Missing parent under a starter.
            (10, 999, 1, "bash", ""),
            (11, 10, 2, "worker", ""),
            // Loop of starters, and a program below it.
            (20, 21, 3, "bash", ""),
            (21, 20, 4, "sh", ""),
            (22, 21, 5, "cargo", ""),
        ];
        // Chain of 45 starters with a non-starter at the top: deeper than MAX_LEVELS.
        rows.push((100, 1, 10, "app", ""));
        rows.extend((101..=145).map(|pid| (pid, pid - 1, pid as u64, "sh", "")));
        let owners = see(&mut ownership(), &rows);
        assert_eq!(owners[&2], program("System"));
        assert_eq!(owners[&10], program("bash"));
        assert_eq!(owners[&11], program("worker"));
        assert_eq!(owners[&20], program("bash"));
        assert_eq!(owners[&21], program("sh"));
        assert_eq!(owners[&22], program("cargo"));
        // Within MAX_LEVELS (40), 140 reaches 100 ("app"); 141 gives up -> keeps "sh".
        assert_eq!(owners[&140], program("app"));
        assert_eq!(owners[&141], program("sh"));
    }
}
