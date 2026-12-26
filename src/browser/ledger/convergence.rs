//! `design/model/fuzz.py` on the real store. Each case: 2 to 4 devices (sometimes copies of
//! one schema-18 profile), local operations, partial and repeated deliveries, lost
//! acknowledgements, crashes between build and send, snapshots, clock skew, backups and
//! restores, sign-out and sign-in, copied folders, devices joining and leaving. Every touched
//! device passes `ledger_check` after each step. At the end clocks settle, every device
//! exchanges everything, and
//!
//! - every device holds equal synced columns and equal live rows, and passes `forest_on`;
//! - a device that joins now agrees;
//! - re-merging every item ever uploaded, in any order, changes nothing.
//!
//! `CANOPY_FUZZ_CASES` sets the number of cases (default 40, up to two processes),
//! `CANOPY_FUZZ_FIRST` the first seed, and `CANOPY_FUZZ_SEED` replays one. A seed replays the
//! same choices; page and device ids are random, so not the same ids. Set CANOPY_FUZZ_JOBS=1
//! for serial execution, or choose 2..16 to bound explicitly requested runs.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::Instant;

use super::exchange::{
    assert_converged, full_exchange, live_ledger, rows_of, synced_view, Backup, Device, Legacy,
    LegacyPage, LegacyTree, Rng, Sim, DAY, HOUR,
};
use super::BATCH_CAP;
use crate::browser::{DeviceId, VisitId};

const URLS: usize = 8;
const TITLES: [&str; 4] = ["", "a", "b", "c"];
const NAMES: [Option<&str>; 3] = [None, Some("work"), Some("trip")];

/// The model's weights, then five Rust-only operations that write synced columns the model
/// has no field for (dismissed, settled, bookmarks, declined).
const OPS: &[(&str, u32)] = &[
    ("open_root", 6),
    ("open_child", 10),
    ("queue", 4),
    ("read", 8),
    ("later", 3),
    ("title", 5),
    ("rename", 3),
    ("attach", 5),
    ("cross_attach", 2),
    ("detach", 3),
    ("delete", 5),
    ("undo", 3),
    ("save", 4),
    ("settle", 4),
    ("open_tree", 3),
    ("continue", 3),
    ("close_reopen", 2),
    ("push", 14),
    ("pull", 16),
    ("replay_pull", 3),
    ("lost_ack", 2),
    ("crash_build", 2),
    ("snapshot", 3),
    ("clock", 6),
    ("skew", 2),
    ("backup", 2),
    ("restore", 1),
    ("reenroll", 1),
    ("clone", 1),
    ("join", 1),
    ("leave", 1),
    ("dismiss", 2),
    ("put_away", 2),
    ("undo_put_away", 1),
    ("bookmark", 2),
    ("reorder_bookmark", 2),
    ("capture", 2),
    ("decline", 1),
];

fn address(rng: &mut Rng) -> String {
    format!("https://site{}.test/", rng.below(URLS))
}

fn title(rng: &mut Rng) -> &'static str {
    TITLES[rng.below(TITLES.len())]
}

fn random_legacy(sim: &Sim, rng: &mut Rng) -> Legacy {
    let (mut pages, mut trees, mut events) = (Vec::new(), Vec::new(), Vec::new());
    let mut t = 1_600_000_000_000;
    for i in 0..rng.range(1, 3) {
        let root = format!("L{i}");
        t += 1000;
        pages.push(LegacyPage {
            key: root.clone(),
            parent: None,
            url: address(rng),
            title: title(rng).to_owned(),
            created: t,
            opened: Some(t),
        });
        trees.push(LegacyTree {
            root: root.clone(),
            place: ["tab", "shelf", "history"][rng.below(3)],
            at: t,
            name: NAMES[rng.below(NAMES.len())],
        });
        let mut opened = vec![root.clone()];
        for j in 0..rng.range(0, 3) {
            t += 1000;
            let key = format!("{root}c{j}");
            let is_opened = rng.chance(0.8);
            pages.push(LegacyPage {
                key: key.clone(),
                parent: rng.pick(&opened),
                url: address(rng),
                title: title(rng).to_owned(),
                created: t,
                opened: is_opened.then_some(t),
            });
            if is_opened {
                opened.push(key);
            }
        }
    }
    for p in &pages {
        if let Some(at) = p.opened {
            events.push((p.key.clone(), at));
        }
    }
    Legacy::build(sim, &pages, &trees, &events)
}

struct Case {
    rng: Rng,
    sim: Sim,
    names: std::vec::IntoIter<char>,
    devices: Vec<Device>,
    backups: Vec<(String, Backup)>,
    ops: Vec<&'static str>,
}

impl Case {
    fn new(seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let sim = Sim::new();
        let mut names = "ABCDEFGHIJKLMNOPQRSTUVWXY"
            .chars()
            .collect::<Vec<_>>()
            .into_iter();
        let count = rng.range(2, 3);
        let devices = if rng.chance(0.25) {
            let legacy = random_legacy(&sim, &mut rng);
            (0..count)
                .map(|_| sim.migrate(&names.next().unwrap().to_string(), &legacy))
                .collect()
        } else {
            (0..count)
                .map(|_| sim.device(&names.next().unwrap().to_string(), 0))
                .collect()
        };
        Self {
            rng,
            sim,
            names,
            devices,
            backups: Vec::new(),
            ops: Vec::new(),
        }
    }

    fn page(&mut self, i: usize) -> Option<VisitId> {
        let pages = self.devices[i].pages();
        self.rng.pick(&pages)
    }

    fn opened(&mut self, i: usize) -> Option<VisitId> {
        let pages = self.devices[i].opened_pages();
        self.rng.pick(&pages)
    }

    fn root(&mut self, i: usize) -> Option<VisitId> {
        let roots = self.devices[i].roots();
        self.rng.pick(&roots)
    }

    fn opened_in(&mut self, i: usize, r: VisitId) -> Option<VisitId> {
        let d = &self.devices[i];
        let pages: Vec<VisitId> = d
            .subtree(r)
            .into_iter()
            .filter(|&p| d.page(p).is_some_and(|v| v.opened_at.is_some()))
            .collect();
        self.rng.pick(&pages)
    }

    fn pick_op(&mut self) -> &'static str {
        let total: u32 = OPS.iter().map(|(_, w)| w).sum();
        let mut roll = self.rng.below(total as usize) as u32;
        for (op, w) in OPS {
            if roll < *w {
                return op;
            }
            roll -= w;
        }
        unreachable!()
    }

    fn step(&mut self) {
        let op = self.pick_op();
        self.ops.push(op);
        let i = self.rng.below(self.devices.len());
        let mut touched = vec![i];
        let cap = [1, 3, BATCH_CAP][self.rng.below(3)];
        match op {
            "open_root" => {
                let (u, t) = (address(&mut self.rng), title(&mut self.rng));
                if self.rng.chance(0.9) {
                    self.devices[i].commit_root(&u, t);
                } else {
                    self.devices[i].add_root(&u);
                }
            }
            "open_child" => {
                if let Some(p) = self.opened(i) {
                    let (u, t) = (address(&mut self.rng), title(&mut self.rng));
                    self.devices[i].commit_child(p, &u, t);
                }
            }
            "queue" => {
                if let Some(p) = self.opened(i) {
                    let (u, t) = (address(&mut self.rng), title(&mut self.rng));
                    self.devices[i].queue(p, &u, t);
                }
            }
            "read" => {
                if let Some(p) = self.page(i) {
                    self.devices[i].read(p);
                }
            }
            "later" => {
                if let Some(p) = self.page(i) {
                    let on = self.rng.chance(0.6);
                    self.devices[i].set_later(p, on);
                }
            }
            "title" => {
                if let Some(p) = self.page(i) {
                    let t = title(&mut self.rng);
                    self.devices[i].set_title(p, t);
                }
            }
            "rename" => {
                if let Some(r) = self.root(i) {
                    let name = NAMES[self.rng.below(NAMES.len())];
                    self.devices[i].rename(r, name);
                }
            }
            "attach" => {
                if let (Some(r), Some(p)) = (self.root(i), self.opened(i)) {
                    self.devices[i].attach(r, p);
                }
            }
            "cross_attach" => touched = self.cross_attach(),
            "detach" => {
                if let Some(p) = self.page(i) {
                    self.devices[i].detach(p);
                }
            }
            "delete" => {
                if let Some(p) = self.page(i) {
                    self.devices[i].delete(p);
                }
            }
            "undo" => {
                self.devices[i].undo();
            }
            "save" => {
                if let Some(r) = self.root(i) {
                    let shelf = self.devices[i].shelf().len();
                    let slot = self.rng.below(shelf + 2).checked_sub(1);
                    self.devices[i].save(r, slot);
                }
            }
            "settle" => {
                if let Some(r) = self.root(i) {
                    self.devices[i].settle(r);
                }
            }
            "open_tree" => {
                if let Some(r) = self.root(i) {
                    self.devices[i].open_tree(r);
                }
            }
            "continue" => {
                if let Some(r) = self.root(i) {
                    self.devices[i].continue_here(r);
                }
            }
            "close_reopen" => {
                if let Some(r) = self.root(i) {
                    if self.rng.chance(0.5) {
                        self.devices[i].settle(r);
                    } else {
                        self.devices[i].save(r, None);
                    }
                    self.devices[i].open_tree(r);
                }
            }
            "push" => {
                let cap = [1, 2, 3, 6, BATCH_CAP][self.rng.below(5)];
                let limit = [None, None, Some(1), Some(2)][self.rng.below(4)];
                let twice = self.rng.chance(0.2);
                self.devices[i].push_with(cap, limit, twice);
            }
            "pull" => {
                let streams: Vec<DeviceId> =
                    self.sim.server(|s| s.streams.keys().copied().collect());
                let only = (!self.rng.chance(0.5)).then(|| {
                    let mut chosen = streams.clone();
                    self.rng.shuffle(&mut chosen);
                    chosen.truncate(self.rng.range(0, streams.len()));
                    chosen.into_iter().collect()
                });
                let limit = [None, None, Some(1), Some(2)][self.rng.below(4)];
                let mut rng = self.rng.clone();
                self.devices[i].pull_with(only.as_ref(), limit, Some(&mut rng));
                self.rng = rng;
            }
            "replay_pull" if self.devices[i].enrolled() => {
                let mut queues: Vec<Vec<_>> = self.sim.server(|s| {
                    s.streams
                        .keys()
                        .map(|&d| s.fetch(d, 0))
                        .filter(|items| !items.is_empty())
                        .collect()
                });
                let mut delivery = Vec::new();
                while !queues.is_empty() {
                    let k = self.rng.below(queues.len());
                    delivery.push(queues[k].remove(0));
                    if queues[k].is_empty() {
                        queues.remove(k);
                    }
                }
                let repeat = self.rng.range(0, delivery.len());
                let again: Vec<_> = delivery[..repeat].to_vec();
                delivery.extend(again);
                self.devices[i].apply(delivery);
            }
            "lost_ack" if self.devices[i].enrolled() => self.devices[i].lost_ack(cap),
            "crash_build" if self.devices[i].enrolled() => {
                self.devices[i].take_batch(cap);
            }
            "snapshot" => self.devices[i].take_snapshot(),
            "clock" => {
                self.sim
                    .advance([1, 1000, 60_000, HOUR, 2 * HOUR][self.rng.below(5)]);
                touched.clear();
            }
            "skew" => {
                let offsets = [-2 * HOUR, -HOUR, 0, HOUR, 2 * HOUR, 26 * HOUR, 9 * DAY];
                self.devices[i].offset = if self.rng.chance(0.9) {
                    offsets[self.rng.below(offsets.len())]
                } else {
                    0
                };
                touched.clear();
            }
            "backup" if self.devices[i].enrolled() => {
                let backup = self.devices[i].backup();
                self.backups.push((self.devices[i].name.clone(), backup));
            }
            "restore" => {
                let mine: Vec<usize> = (0..self.backups.len())
                    .filter(|&k| {
                        let (name, b) = &self.backups[k];
                        self.devices
                            .iter()
                            .any(|d| &d.name == name && d.id() == b.id)
                    })
                    .collect();
                touched.clear();
                if let Some(k) = self.rng.pick(&mine) {
                    let name = self.backups[k].0.clone();
                    let j = self.devices.iter().position(|d| d.name == name).unwrap();
                    let (_, backup) = &self.backups[k];
                    self.devices[j].restore(backup);
                    self.backups.retain(|(n, _)| *n != name);
                    touched.push(j);
                }
            }
            "reenroll" if self.devices[i].enrolled() => self.devices[i].reenroll(),
            "clone" if self.devices[i].enrolled() && self.devices.len() < 4 => {
                let name = self.names.next().unwrap().to_string();
                let twin = self.devices[i].clone_as(&name);
                self.devices.push(twin);
                touched.push(self.devices.len() - 1);
            }
            "join" if self.devices.len() < 4 => {
                let name = self.names.next().unwrap().to_string();
                let offset = [0, HOUR, -HOUR][self.rng.below(3)];
                let d = self.sim.device(&name, offset);
                self.devices.push(d);
                touched.clear();
            }
            "leave" if self.devices.len() > 2 && self.devices[i].enrolled() => {
                self.devices[i].push();
                let id = self.devices[i].id();
                self.sim.retire(id);
                self.devices.remove(i);
                touched.clear();
            }
            "dismiss" => {
                if let Some(p) = self.page(i) {
                    self.devices[i].dismiss(p);
                }
            }
            "put_away" => {
                if let Some(p) = self.page(i) {
                    self.devices[i].put_away(p);
                }
            }
            "undo_put_away" => {
                self.devices[i].undo_put_away();
            }
            "bookmark" => {
                if self.rng.chance(0.6) {
                    let (u, t) = (address(&mut self.rng), title(&mut self.rng));
                    self.devices[i].bookmark(&u, t);
                } else {
                    let mut rng = self.rng.clone();
                    self.devices[i].unbookmark_any(&mut rng);
                    self.rng = rng;
                }
            }
            "reorder_bookmark" => {
                let mut rng = self.rng.clone();
                self.devices[i].reorder_bookmark_any(&mut rng);
                self.rng = rng;
            }
            "capture" => {
                if let Some(p) = self.opened(i) {
                    let note = format!("note-{}", self.rng.below(16));
                    self.devices[i].capture_page(p, &note);
                }
            }
            "decline" => {
                if let Some(r) = self.root(i) {
                    self.devices[i].decline_tree(r);
                }
            }
            _ => {}
        }
        for j in touched {
            self.devices[j].check();
        }
    }

    /// Two devices each drag one shared tree under the other: a cycle once both arrive.
    /// A drag lands only in a tab here, so each first presses Continue here on its target.
    fn cross_attach(&mut self) -> Vec<usize> {
        if self.devices.len() < 2 {
            return Vec::new();
        }
        let i = self.rng.below(self.devices.len());
        let j = (i + 1 + self.rng.below(self.devices.len() - 1)) % self.devices.len();
        let shared: Vec<VisitId> = {
            let theirs = self.devices[j].roots();
            self.devices[i]
                .roots()
                .into_iter()
                .filter(|r| theirs.contains(r))
                .collect()
        };
        if shared.len() < 2 {
            return Vec::new();
        }
        let r1 = self.rng.pick(&shared).unwrap();
        let r2 = loop {
            let r = self.rng.pick(&shared).unwrap();
            if r != r1 {
                break r;
            }
        };
        self.devices[i].continue_here(r2);
        if let Some(x) = self.opened_in(i, r2) {
            self.devices[i].attach(r1, x);
        }
        if self.devices[j].tree(r1).is_some() && self.devices[j].tree(r2).is_some() {
            self.devices[j].continue_here(r1);
            if let Some(x) = self.opened_in(j, r1) {
                self.devices[j].attach(r2, x);
            }
        }
        vec![i, j]
    }

    fn finish(&mut self) {
        for d in &mut self.devices {
            d.offset = [-2 * HOUR, 0, 2 * HOUR][self.rng.below(3)];
        }
        self.sim.advance(10 * DAY);
        {
            let mut all: Vec<&mut Device> = self.devices.iter_mut().collect();
            full_exchange(&mut all);
        }
        assert_converged(&self.devices.iter().collect::<Vec<_>>());
        self.devices.push(self.sim.device("Z", 0));
        {
            let mut all: Vec<&mut Device> = self.devices.iter_mut().collect();
            full_exchange(&mut all);
        }
        assert_converged(&self.devices.iter().collect::<Vec<_>>());
        let rows: Vec<_> = self
            .sim
            .server(|s| s.archive.iter().flat_map(rows_of).collect());
        for d in &mut self.devices {
            let before = (synced_view(d), live_ledger(d));
            let mut shuffled = rows.clone();
            self.rng.shuffle(&mut shuffled);
            d.remerge(&shuffled);
            assert!(
                (synced_view(d), live_ledger(d)) == before,
                "{}: a replayed item changed what it shows",
                d.name
            );
            d.check();
        }
    }
}

/// None when the case passes, else the last operations and the panic message.
fn run_case(seed: u64) -> Option<(Vec<&'static str>, String)> {
    let mut ops = Vec::new();
    let result = catch_unwind(AssertUnwindSafe(|| {
        let mut case = Case::new(seed);
        let steps = case.rng.range(60, 160);
        for _ in 0..steps {
            let outcome = catch_unwind(AssertUnwindSafe(|| case.step()));
            if let Err(e) = outcome {
                ops = case.ops.clone();
                std::panic::resume_unwind(e);
            }
        }
        case.ops.push("finish");
        ops = case.ops.clone();
        case.finish();
    }));
    result.err().map(|e| {
        let message = e
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| (*s).to_owned()))
            .unwrap_or_default();
        let last = ops[ops.len().saturating_sub(8)..].to_vec();
        (last, message)
    })
}

fn env_u64(name: &str) -> Option<u64> {
    std::env::var(name).ok().map(|v| v.parse().expect(name))
}

const TEST: &str = "browser::ledger::convergence::random_devices_converge";

/// Runs `cases` seeds from `first` on this thread and returns the failing ones.
fn run_serial(first: u64, cases: u64) -> Vec<u64> {
    (first..first + cases)
        .filter(|&seed| match run_case(seed) {
            None => false,
            Some((ops, message)) => {
                eprintln!("convergence FAIL seed {seed}, last ops {ops:?}\n{message}");
                true
            }
        })
        .collect()
}

/// Splits the seeds over `shards` child processes of this test binary, one thread each. In
/// one process the workers would share SQLite's allocation-statistics lock and run slower than
/// one thread.
fn run_sharded(first: u64, cases: u64, shards: u64) -> (Vec<u64>, String) {
    let shards = shards.min(cases.max(1));
    let exe = std::env::current_exe().expect("test binary");
    let outputs: Vec<(bool, String)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..shards)
            .map(|k| {
                let start = first + cases * k / shards;
                let end = first + cases * (k + 1) / shards;
                let exe = &exe;
                scope.spawn(move || {
                    let out = std::process::Command::new(exe)
                        .args([TEST, "--exact", "--nocapture", "--test-threads=1", "-q"])
                        .env("CANOPY_FUZZ_SHARD", "1")
                        .env("CANOPY_FUZZ_FIRST", start.to_string())
                        .env("CANOPY_FUZZ_CASES", (end - start).to_string())
                        .output()
                        .expect("run a shard");
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    if out.status.success()
                        && stderr
                            .lines()
                            .any(|line| line == "convergence shard complete")
                    {
                        (true, String::new())
                    } else {
                        (
                            false,
                            format!(
                                "shard {start}..{end} exited {}\n{}\n{stderr}",
                                out.status,
                                String::from_utf8_lossy(&out.stdout)
                            ),
                        )
                    }
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let mut failures = Vec::new();
    let mut report = String::new();
    for (ok, stderr) in outputs {
        for line in stderr.lines() {
            if let Some(rest) = line.strip_prefix("convergence FAIL seed ") {
                failures.push(rest.split(',').next().unwrap().parse().unwrap());
            }
        }
        if !ok {
            report.push_str(&stderr);
        }
    }
    failures.sort_unstable();
    (failures, report)
}

#[test]
fn random_devices_converge() {
    if let Some(seed) = env_u64("CANOPY_FUZZ_SEED") {
        if let Some((ops, message)) = run_case(seed) {
            panic!("convergence seed {seed} failed, last ops {ops:?}\n{message}");
        }
        return;
    }
    let first = env_u64("CANOPY_FUZZ_FIRST").unwrap_or(0);
    if std::env::var_os("CANOPY_FUZZ_SHARD").is_some() {
        let cases = env_u64("CANOPY_FUZZ_CASES").expect("a shard's cases");
        let failures = run_serial(first, cases);
        assert!(failures.is_empty(), "failing seeds: {failures:?}");
        eprintln!("convergence shard complete");
        return;
    }
    let started = Instant::now();
    // Keep the 10,000-operation test's continuous RNG stream intact. The independent
    // convergence seeds can run beside it without sharing its SQLite allocator lock.
    let requested = env_u64("CANOPY_FUZZ_CASES");
    let cases = requested.unwrap_or(40);
    let limit = env_u64("CANOPY_FUZZ_JOBS").unwrap_or(if requested.is_some() { 16 } else { 2 });
    assert!((1..=16).contains(&limit), "CANOPY_FUZZ_JOBS must be 1..16");
    let jobs = std::thread::available_parallelism()
        .map_or(1, |n| n.get() as u64)
        .min(limit);
    let (failures, report) = if jobs == 1 || cases < 2 {
        (run_serial(first, cases), String::new())
    } else {
        run_sharded(first, cases, jobs)
    };
    eprintln!(
        "convergence: {cases} cases from seed {first}, {} failed, {:.0} s; failing seeds: {:?}",
        failures.len(),
        started.elapsed().as_secs_f64(),
        &failures[..failures.len().min(20)]
    );
    assert!(
        failures.is_empty() && report.is_empty(),
        "failing seeds: {failures:?}\n{report}"
    );
}
