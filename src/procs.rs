//! Pure process list logic: filtering, sorting, tree layout and signals.

use std::collections::{HashMap, HashSet};

use crate::collect::Proc;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Sort {
    #[default]
    Cpu,
    Mem,
    Pid,
    Name,
    User,
}

impl Sort {
    pub const ALL: [Sort; 5] = [Sort::Cpu, Sort::Mem, Sort::Pid, Sort::Name, Sort::User];

    pub fn label(self) -> &'static str {
        match self {
            Sort::Cpu => "cpu",
            Sort::Mem => "memory",
            Sort::Pid => "pid",
            Sort::Name => "program",
            Sort::User => "user",
        }
    }

    pub fn cycle(self, step: isize) -> Sort {
        let n = Sort::ALL.len() as isize;
        let i = Sort::ALL.iter().position(|s| *s == self).unwrap_or(0) as isize;
        Sort::ALL[(i + step).rem_euclid(n) as usize]
    }
}

/// One visible line: index into the process slice plus its tree prefix.
#[derive(Debug, PartialEq)]
pub struct Row {
    pub index: usize,
    pub prefix: String,
    /// `Some(true)` for a collapsed node, `Some(false)` for an open one.
    pub collapsed: Option<bool>,
}

fn matches(p: &Proc, needle: &str) -> bool {
    needle.is_empty()
        || p.name.to_lowercase().contains(needle)
        || p.cmd.to_lowercase().contains(needle)
        || p.user.to_lowercase().contains(needle)
        || p.pid.to_string() == needle
}

fn order(procs: &[Proc], idx: &mut [usize], sort: Sort, reverse: bool) {
    idx.sort_by(|&a, &b| {
        let (a, b) = (&procs[a], &procs[b]);
        let o = match sort {
            Sort::Cpu => b.cpu.total_cmp(&a.cpu).then(b.mem.cmp(&a.mem)),
            Sort::Mem => b.mem.cmp(&a.mem),
            Sort::Pid => a.pid.cmp(&b.pid),
            Sort::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            Sort::User => a.user.cmp(&b.user),
        }
        .then(a.pid.cmp(&b.pid));
        if reverse { o.reverse() } else { o }
    });
}

pub fn rows(
    procs: &[Proc],
    filter: &str,
    sort: Sort,
    reverse: bool,
    tree: bool,
    collapsed: &HashSet<u32>,
) -> Vec<Row> {
    let needle = filter.to_lowercase();
    let mut idx: Vec<usize> = (0..procs.len())
        .filter(|&i| matches(&procs[i], &needle))
        .collect();
    order(procs, &mut idx, sort, reverse);

    if !tree {
        return idx
            .into_iter()
            .map(|index| Row {
                index,
                prefix: String::new(),
                collapsed: None,
            })
            .collect();
    }

    let shown: HashSet<u32> = idx.iter().map(|&i| procs[i].pid).collect();
    let mut children: HashMap<u32, Vec<usize>> = HashMap::new();
    let mut roots = Vec::new();
    for &i in &idx {
        match procs[i].ppid {
            Some(pp) if pp != procs[i].pid && shown.contains(&pp) => {
                children.entry(pp).or_default().push(i)
            }
            _ => roots.push(i),
        }
    }

    // Iterative depth first walk.
    let mut out = Vec::with_capacity(idx.len());
    let mut visited = HashSet::new();
    // Members of a parent cycle become additional roots.
    let mut reachable: HashSet<u32> = HashSet::new();
    let mut extra = Vec::new();
    let mark = |start: usize, reachable: &mut HashSet<u32>| {
        let mut todo = vec![start];
        while let Some(i) = todo.pop() {
            if reachable.insert(procs[i].pid) {
                todo.extend(children.get(&procs[i].pid).into_iter().flatten().copied());
            }
        }
    };
    for &i in &roots {
        mark(i, &mut reachable);
    }
    for &i in &idx {
        if !reachable.contains(&procs[i].pid) {
            extra.push(i);
            mark(i, &mut reachable);
        }
    }
    roots.extend(extra);
    let mut stack: Vec<(usize, String, Option<bool>)> = roots
        .iter()
        .rev()
        .map(|&i| (i, String::new(), None))
        .collect();
    while let Some((i, indent, last)) = stack.pop() {
        let pid = procs[i].pid;
        if !visited.insert(pid) {
            continue;
        }
        let kids = children.get(&pid);
        let closed = collapsed.contains(&pid);
        let branch = match last {
            None => "",
            Some(true) => "└─",
            Some(false) => "├─",
        };
        out.push(Row {
            index: i,
            prefix: format!("{indent}{branch}"),
            collapsed: kids.map(|_| closed),
        });
        if closed {
            continue;
        }
        let Some(kids) = kids else { continue };
        let next = match last {
            None => indent.clone(),
            Some(true) => format!("{indent}  "),
            Some(false) => format!("{indent}│ "),
        };
        for (n, &k) in kids.iter().enumerate().rev() {
            stack.push((k, next.clone(), Some(n + 1 == kids.len())));
        }
    }
    out
}

/// Current start time of a process.
fn started(pid: u32) -> Option<u64> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let pid = Pid::from_u32(pid);
    let mut sys = System::new().ok()?;
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing().without_tasks(),
    );
    sys.process(pid).map(|p| p.start_time())
}

/// Send SIGTERM or SIGKILL to the process with this pid and start time.
#[cfg(unix)]
pub fn signal(pid: u32, start: u64, force: bool) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    // Zero and negative values would address process groups.
    let raw = i32::try_from(pid)
        .ok()
        .filter(|&p| p > 0)
        .ok_or_else(|| Error::from(ErrorKind::InvalidInput))?;
    // Allow for small clock adjustments.
    if !started(pid).is_some_and(|now| now.abs_diff(start) <= 5) {
        return Err(Error::new(
            ErrorKind::NotFound,
            "process has already exited",
        ));
    }
    let sig = if force { libc::SIGKILL } else { libc::SIGTERM };
    // SAFETY: kill(2) takes plain integers.
    if unsafe { libc::kill(raw, sig) } == 0 {
        Ok(())
    } else {
        Err(Error::last_os_error())
    }
}

#[cfg(not(unix))]
pub fn signal(_pid: u32, _start: u64, _force: bool) -> std::io::Result<()> {
    Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, ppid: Option<u32>, name: &str, cpu: f32, mem: u64) -> Proc {
        Proc {
            pid,
            ppid,
            name: name.into(),
            cmd: name.into(),
            user: "me".into(),
            cpu,
            mem,
            started: 0,
        }
    }

    fn sample() -> Vec<Proc> {
        vec![
            p(1, None, "init", 0.0, 10),
            p(20, Some(1), "shell", 5.0, 30),
            p(30, Some(20), "Editor", 50.0, 20),
            p(40, Some(1), "daemon", 1.0, 90),
        ]
    }

    fn pids(procs: &[Proc], rows: &[Row]) -> Vec<u32> {
        rows.iter().map(|r| procs[r.index].pid).collect()
    }

    #[test]
    fn sorts_by_cpu_memory_and_reverse() {
        let s = sample();
        let none = HashSet::new();
        assert_eq!(
            pids(&s, &rows(&s, "", Sort::Cpu, false, false, &none)),
            [30, 20, 40, 1]
        );
        assert_eq!(
            pids(&s, &rows(&s, "", Sort::Mem, false, false, &none)),
            [40, 20, 30, 1]
        );
        assert_eq!(
            pids(&s, &rows(&s, "", Sort::Pid, true, false, &none)),
            [40, 30, 20, 1]
        );
    }

    #[test]
    fn filters_case_insensitively() {
        let s = sample();
        let r = rows(&s, "edit", Sort::Cpu, false, false, &HashSet::new());
        assert_eq!(pids(&s, &r), [30]);
    }

    #[test]
    fn builds_and_collapses_the_tree() {
        let s = sample();
        let r = rows(&s, "", Sort::Pid, false, true, &HashSet::new());
        assert_eq!(pids(&s, &r), [1, 20, 30, 40]);
        let prefixes: Vec<_> = r.iter().map(|r| r.prefix.as_str()).collect();
        assert_eq!(prefixes, ["", "├─", "│ └─", "└─"]);

        let r = rows(&s, "", Sort::Pid, false, true, &HashSet::from([20]));
        assert_eq!(pids(&s, &r), [1, 20, 40]);
        assert_eq!(r[1].collapsed, Some(true));
    }

    #[test]
    fn survives_parent_cycles() {
        let s = vec![p(5, Some(6), "a", 0.0, 0), p(6, Some(5), "b", 0.0, 0)];
        let r = rows(&s, "", Sort::Pid, false, true, &HashSet::new());
        assert_eq!(r.len(), 2);
    }

    #[test]
    fn refuses_to_signal_process_groups() {
        assert!(signal(0, 0, true).is_err());
        assert!(signal(u32::MAX, 0, true).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn signals_only_the_process_with_the_matching_start_time() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let start = started(child.id()).unwrap();
        assert!(signal(child.id(), start + 60, true).is_err());
        assert!(child.try_wait().unwrap().is_none());
        signal(child.id(), start, true).unwrap();
        assert!(!child.wait().unwrap().success());
    }

    #[test]
    fn cycles_sort_keys() {
        assert_eq!(Sort::Cpu.cycle(-1), Sort::User);
        assert_eq!(Sort::User.cycle(1), Sort::Cpu);
    }
}
