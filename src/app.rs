//! Application state: histories, animation values and input handling.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};

use crate::anim::{Particles, Spring};
use crate::collect::Snapshot;
use crate::procs::{self, Row, Sort};
use crate::theme::THEMES;

/// Samples kept per graph; enough for a 600 column wide terminal.
const HISTORY: usize = 600;

#[derive(Clone, Default)]
pub struct History(VecDeque<f32>);

impl History {
    pub fn push(&mut self, v: f32) {
        if self.0.len() == HISTORY {
            self.0.pop_front();
        }
        self.0.push_back(v);
    }

    pub fn slice(&mut self) -> &[f32] {
        self.0.make_contiguous()
    }

    pub fn max_of_last(&self, n: usize) -> f32 {
        self.0.iter().rev().take(n).copied().fold(0.0, f32::max)
    }
}

#[derive(Default)]
pub struct GpuState {
    pub util: Spring,
    pub mem: Spring,
    pub history: History,
}

/// Animated position of one process row.
pub struct RowAnim {
    pub y: Spring,
    pub cpu: Spring,
    /// Positive while a row is moving up, negative while moving down.
    pub flash: f32,
}

#[derive(Clone, Debug)]
pub struct Confirm {
    pub pid: u32,
    /// Start time, to notice a pid that was reused.
    pub started: u64,
    pub name: String,
    pub force: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Panel {
    Cpu,
    Mem,
    Net,
    Proc,
    Gpu,
}

/// Screen regions of the last frame, used to resolve mouse clicks.
#[derive(Default)]
pub struct Hits {
    pub proc_rows: Rect,
    /// Process drawn on each line of the list, top to bottom.
    pub lines: Vec<u32>,
    pub headers: Vec<(Rect, Sort)>,
}

pub struct App {
    pub snap: Snapshot,
    pub ready: bool,
    /// Demo mode; signals are disabled.
    pub demo: bool,
    pub cpu: Spring,
    pub cpu_history: History,
    pub cores: Vec<(Spring, History)>,
    pub mem: Spring,
    pub swap: Spring,
    pub mem_history: History,
    pub rx: History,
    pub tx: History,
    pub net_scale: Spring,
    pub iface: Option<String>,
    pub disk_io: History,
    pub gpus: Vec<GpuState>,
    pub sparks: Particles,
    pub row_anim: HashMap<u32, RowAnim>,

    pub rows: Vec<Row>,
    pub sort: Sort,
    pub reverse: bool,
    pub tree: bool,
    pub per_core: bool,
    pub collapsed: HashSet<u32>,
    pub filter: String,
    pub editing_filter: bool,
    /// Cursor line, used for scrolling and paging.
    pub selected: usize,
    /// Selected process, the target of kill commands.
    pub picked: Option<u32>,
    pub scroll: usize,
    pub confirm: Option<Confirm>,
    pub message: Option<(String, f32)>,
    pub help: bool,
    pub hidden: Vec<Panel>,
    pub theme: usize,
    pub animate: bool,
    pub interval: Arc<AtomicU64>,
    pub time: f32,
    pub since_sample: f32,
    pub fps: f32,
    pub hits: Hits,
}

impl App {
    pub fn new(theme: usize, animate: bool, interval: Arc<AtomicU64>) -> Self {
        Self {
            snap: Snapshot::default(),
            ready: false,
            demo: false,
            cpu: Spring::default(),
            cpu_history: History::default(),
            cores: Vec::new(),
            mem: Spring::default(),
            swap: Spring::default(),
            mem_history: History::default(),
            rx: History::default(),
            tx: History::default(),
            net_scale: Spring::new(1024.0),
            iface: None,
            disk_io: History::default(),
            gpus: Vec::new(),
            sparks: Particles::default(),
            row_anim: HashMap::new(),
            rows: Vec::new(),
            sort: Sort::Cpu,
            reverse: false,
            tree: false,
            per_core: false,
            collapsed: HashSet::new(),
            filter: String::new(),
            editing_filter: false,
            selected: 0,
            picked: None,
            scroll: 0,
            confirm: None,
            message: None,
            help: false,
            hidden: Vec::new(),
            theme,
            animate,
            interval,
            time: 0.0,
            since_sample: 0.0,
            fps: 0.0,
            hits: Hits::default(),
        }
    }

    pub fn shows(&self, p: Panel) -> bool {
        !self.hidden.contains(&p)
    }

    pub fn phase(&self) -> f32 {
        if !self.animate {
            return 1.0;
        }
        let interval = self.interval.load(Ordering::Relaxed) as f32 / 1000.0;
        (self.since_sample / interval).clamp(0.0, 1.0)
    }

    /// Selected network interface, falling back to the busiest one.
    pub fn current_iface(&self) -> Option<&crate::collect::Iface> {
        let named = self
            .iface
            .as_ref()
            .and_then(|n| self.snap.ifaces.iter().find(|i| &i.name == n));
        named.or_else(|| self.snap.ifaces.first())
    }

    pub fn update(&mut self, snap: Snapshot) {
        self.since_sample = 0.0;
        let jump = snap.cpu_total - self.cpu.target;
        if self.animate && self.ready && (jump > 12.0 || snap.cpu_total > 80.0) {
            let heat = snap.cpu_total / 100.0;
            self.sparks
                .burst(0.995, heat, (8.0 + jump.max(0.0) / 2.0) as usize, heat);
        }
        self.cpu.target = snap.cpu_total;
        self.cpu_history.push(snap.cpu_total);
        self.cores.resize_with(snap.cores.len(), Default::default);
        for ((spring, history), v) in self.cores.iter_mut().zip(&snap.cores) {
            spring.target = *v;
            history.push(*v);
        }

        let share = |used: u64, total: u64| used as f32 / total.max(1) as f32;
        self.mem.target = share(snap.mem_used, snap.mem_total);
        self.swap.target = share(snap.swap_used, snap.swap_total);
        self.mem_history.push(self.mem.target * 100.0);

        self.snap = snap;
        let (rx, tx) = self
            .current_iface()
            .map_or((0.0, 0.0), |i| (i.rx as f32, i.tx as f32));
        self.rx.push(rx);
        self.tx.push(tx);
        self.disk_io.push(
            self.snap
                .disks
                .iter()
                .map(|d| (d.read + d.write) as f32)
                .sum(),
        );

        self.gpus
            .resize_with(self.snap.gpus.len(), Default::default);
        for (state, g) in self.gpus.iter_mut().zip(&self.snap.gpus) {
            state.util.target = g.util.unwrap_or(0.0) / 100.0;
            state.mem.target = share(g.mem_used.unwrap_or(0), g.mem_total.unwrap_or(0));
            state.history.push(g.util.unwrap_or(0.0));
        }

        for p in &self.snap.procs {
            if let Some(a) = self.row_anim.get_mut(&p.pid) {
                a.cpu.target = p.cpu;
            }
        }
        self.ready = true;
        if let Some(c) = &self.confirm
            && !self
                .snap
                .procs
                .iter()
                .any(|p| p.pid == c.pid && p.started == c.started)
        {
            self.notify(format!("{} has already exited", c.name));
            self.confirm = None;
        }
        self.rebuild();
    }

    /// Recompute the visible process list; the cursor follows the selection.
    pub fn rebuild(&mut self) {
        self.rows = procs::rows(
            &self.snap.procs,
            &self.filter,
            self.sort,
            self.reverse,
            self.tree,
            &self.collapsed,
        );
        let found = self.picked.and_then(|pid| {
            self.rows
                .iter()
                .position(|r| self.snap.procs.get(r.index).is_some_and(|p| p.pid == pid))
        });
        match found {
            Some(i) => self.selected = i,
            None => {
                // The process exited or was filtered out.
                self.picked = None;
                self.selected = self.selected.min(self.rows.len().saturating_sub(1));
            }
        }
        let alive: HashSet<u32> = self.snap.procs.iter().map(|p| p.pid).collect();
        self.row_anim.retain(|pid, _| alive.contains(pid));
        self.collapsed.retain(|pid| alive.contains(pid));
    }

    fn pid_at(&self, line: usize) -> Option<u32> {
        let row = self.rows.get(line)?;
        self.snap.procs.get(row.index).map(|p| p.pid)
    }

    pub fn tick(&mut self, dt: f32) {
        self.time += dt;
        self.since_sample += dt;
        let rescale = self
            .rx
            .max_of_last(120)
            .max(self.tx.max_of_last(120))
            .max(10.0 * 1024.0);
        self.net_scale.target = rescale * 1.15;

        let mut springs: Vec<&mut Spring> = vec![
            &mut self.cpu,
            &mut self.mem,
            &mut self.swap,
            &mut self.net_scale,
        ];
        springs.extend(self.cores.iter_mut().map(|(s, _)| s));
        springs.extend(self.gpus.iter_mut().flat_map(|g| [&mut g.util, &mut g.mem]));
        for s in springs {
            if self.animate {
                s.step(dt, 9.0);
            } else {
                s.snap();
            }
        }
        for a in self.row_anim.values_mut() {
            a.y.step(dt, 16.0);
            a.cpu.step(dt, 9.0);
            a.flash *= (-3.0 * dt).exp();
        }
        self.sparks.step(dt);
        if let Some((_, left)) = &mut self.message {
            *left -= dt;
            if *left <= 0.0 {
                self.message = None;
            }
        }
    }

    fn notify(&mut self, text: String) {
        self.message = Some((text, 4.0));
    }

    fn select(&mut self, delta: isize) {
        // The first key press selects the current line.
        let delta = if self.picked.is_none() && delta.unsigned_abs() == 1 {
            0
        } else {
            delta
        };
        let last = self.rows.len().saturating_sub(1) as isize;
        self.selected = (self.selected as isize)
            .saturating_add(delta)
            .clamp(0, last) as usize;
        self.picked = self.pid_at(self.selected);
    }

    fn toggle(&mut self, p: Panel) {
        match self.hidden.iter().position(|h| *h == p) {
            Some(i) => {
                self.hidden.remove(i);
            }
            None => self.hidden.push(p),
        }
    }

    fn ask_kill(&mut self, force: bool) {
        let picked = self
            .picked
            .and_then(|pid| self.snap.procs.iter().find(|p| p.pid == pid));
        let Some(p) = picked else {
            self.notify("select a process first (arrows or click)".into());
            return;
        };
        self.confirm = Some(Confirm {
            pid: p.pid,
            started: p.started,
            name: p.name.clone(),
            force,
        });
    }

    fn step_iface(&mut self, step: isize) {
        let n = self.snap.ifaces.len() as isize;
        if n == 0 {
            return;
        }
        let current = self.current_iface().map(|i| i.name.clone());
        let at = self
            .snap
            .ifaces
            .iter()
            .position(|i| Some(&i.name) == current.as_ref())
            .unwrap_or(0) as isize;
        self.iface = Some(
            self.snap.ifaces[(at + step).rem_euclid(n) as usize]
                .name
                .clone(),
        );
        self.rx = History::default();
        self.tx = History::default();
    }

    /// Handle a key press. Returns `true` when the program should quit.
    pub fn key(&mut self, k: KeyEvent) -> bool {
        if k.kind == KeyEventKind::Release {
            return false;
        }
        if k.modifiers.contains(KeyModifiers::CONTROL) && k.code == KeyCode::Char('c') {
            return true;
        }
        let chord = k
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        if let Some(c) = self.confirm.take() {
            if !chord && matches!(k.code, KeyCode::Char('y' | 'Y')) {
                let name = c.name.clone();
                if self.demo {
                    self.notify("demo mode: no signal sent".into());
                    return false;
                }
                match procs::signal(c.pid, c.started, c.force) {
                    Ok(()) => self.notify(format!("signal sent to {name} ({})", c.pid)),
                    Err(e) => self.notify(format!("{name} ({}): {e}", c.pid)),
                }
            }
            return false;
        }
        if chord {
            return false;
        }
        if self.editing_filter {
            match k.code {
                KeyCode::Enter => self.editing_filter = false,
                KeyCode::Esc => {
                    self.editing_filter = false;
                    self.filter.clear();
                }
                KeyCode::Backspace => {
                    self.filter.pop();
                }
                KeyCode::Char(c) => self.filter.push(c),
                KeyCode::Up => self.select(-1),
                KeyCode::Down => self.select(1),
                _ => return false,
            }
            self.rebuild();
            return false;
        }
        if self.help {
            self.help = false;
            return false;
        }
        match k.code {
            KeyCode::Char('q') => return true,
            KeyCode::Char('?' | 'h') | KeyCode::F(1) => self.help = true,
            KeyCode::Char('1') => self.toggle(Panel::Cpu),
            KeyCode::Char('2') => self.toggle(Panel::Mem),
            KeyCode::Char('3') => self.toggle(Panel::Net),
            KeyCode::Char('4') => self.toggle(Panel::Proc),
            KeyCode::Char('5') => self.toggle(Panel::Gpu),
            KeyCode::Char('f' | '/') => self.editing_filter = true,
            KeyCode::Esc | KeyCode::Delete => {
                self.filter.clear();
                self.picked = None;
            }
            KeyCode::Char('s') | KeyCode::Right => self.sort = self.sort.cycle(1),
            KeyCode::Left => self.sort = self.sort.cycle(-1),
            KeyCode::Char('r') => self.reverse = !self.reverse,
            KeyCode::Char('t' | 'e') => self.tree = !self.tree,
            KeyCode::Char('c') => self.per_core = !self.per_core,
            KeyCode::Char(' ') => {
                if self.tree
                    && let Some(pid) = self.picked
                    && !self.collapsed.remove(&pid)
                {
                    self.collapsed.insert(pid);
                }
            }
            KeyCode::Up => self.select(-1),
            KeyCode::Down => self.select(1),
            KeyCode::PageUp => self.select(-(self.hits.proc_rows.height as isize)),
            KeyCode::PageDown => self.select(self.hits.proc_rows.height as isize),
            KeyCode::Home => self.select(isize::MIN),
            KeyCode::End => self.select(isize::MAX),
            KeyCode::Char('k') => self.ask_kill(false),
            KeyCode::Char('K') => self.ask_kill(true),
            KeyCode::Char('T') => {
                self.theme = (self.theme + 1) % THEMES.len();
                self.notify(format!("theme: {}", THEMES[self.theme].name));
            }
            KeyCode::Char('a') => {
                self.animate = !self.animate;
                self.sparks.items.clear();
                self.notify(format!(
                    "animations {}",
                    if self.animate { "on" } else { "off" }
                ));
            }
            KeyCode::Char('b') => self.step_iface(-1),
            KeyCode::Char('n') => self.step_iface(1),
            KeyCode::Char('+' | '=') => self.change_interval(250),
            KeyCode::Char('-') => self.change_interval(-250),
            _ => return false,
        }
        self.rebuild();
        false
    }

    fn change_interval(&mut self, delta: i64) {
        let now = self.interval.load(Ordering::Relaxed) as i64;
        let next = (now + delta).clamp(250, 10_000) as u64;
        self.interval.store(next, Ordering::Relaxed);
        self.notify(format!("update every {next} ms"));
    }

    pub fn paste(&mut self, text: &str) {
        if self.editing_filter && self.confirm.is_none() {
            self.filter.extend(text.chars().filter(|c| !c.is_control()));
            self.rebuild();
        }
    }

    pub fn mouse(&mut self, m: MouseEvent) {
        if self.confirm.is_some() || self.help {
            return;
        }
        let at = Position::new(m.column, m.row);
        match m.kind {
            MouseEventKind::ScrollUp => self.select(-3),
            MouseEventKind::ScrollDown => self.select(3),
            MouseEventKind::Down(MouseButton::Left) => {
                if self.hits.proc_rows.contains(at) {
                    let line = (m.row - self.hits.proc_rows.y) as usize;
                    if let Some(&pid) = self.hits.lines.get(line) {
                        self.picked = Some(pid);
                        self.rebuild();
                    }
                } else if let Some(&(_, sort)) =
                    self.hits.headers.iter().find(|(r, _)| r.contains(at))
                {
                    if self.sort == sort {
                        self.reverse = !self.reverse;
                    }
                    self.sort = sort;
                    self.rebuild();
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::Proc;

    fn app() -> App {
        let mut a = App::new(0, true, Arc::new(AtomicU64::new(1000)));
        let procs = (1..=5)
            .map(|i| Proc {
                pid: 1000 + i,
                name: format!("p{i}"),
                cpu: i as f32,
                ..Proc::default()
            })
            .collect();
        a.update(Snapshot {
            procs,
            ..Snapshot::default()
        });
        a
    }

    fn press(a: &mut App, code: KeyCode) -> bool {
        a.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    #[test]
    fn kill_needs_confirmation_and_any_other_key_cancels() {
        let mut a = app();
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Char('k'));
        assert_eq!(a.confirm.as_ref().map(|c| c.pid), Some(1005));

        press(&mut a, KeyCode::Char('x'));
        assert!(a.confirm.is_none() && a.message.is_none());
    }

    #[test]
    fn demo_mode_never_signals() {
        let mut a = app();
        a.demo = true;
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Char('K'));
        press(&mut a, KeyCode::Char('y'));
        assert_eq!(
            a.message.map(|m| m.0).as_deref(),
            Some("demo mode: no signal sent")
        );
    }

    #[test]
    fn filter_mode_swallows_command_keys() {
        let mut a = app();
        press(&mut a, KeyCode::Char('f'));
        assert!(!press(&mut a, KeyCode::Char('q')));
        assert_eq!(a.filter, "q");
        assert!(a.rows.is_empty());
        press(&mut a, KeyCode::Esc);
        assert_eq!(a.rows.len(), 5);
        assert!(press(&mut a, KeyCode::Char('q')));
    }

    fn snap(pids: &[u32]) -> Snapshot {
        let procs = pids
            .iter()
            .map(|&pid| Proc {
                pid,
                cpu: pid as f32,
                ..Proc::default()
            })
            .collect();
        Snapshot {
            procs,
            ..Snapshot::default()
        }
    }

    #[test]
    fn selection_stays_on_its_process_when_others_come_and_go() {
        let mut a = app();
        a.update(snap(&[1, 2, 3, 4]));
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Down);
        assert_eq!(a.picked, Some(3));
        a.update(snap(&[2, 3, 4, 9]));
        assert_eq!(a.pid_at(a.selected), Some(3));
        a.update(snap(&[2, 4, 9]));
        assert_eq!(a.picked, None);
        press(&mut a, KeyCode::Char('k'));
        assert!(a.confirm.is_none(), "nothing picked, nothing to kill");
    }

    #[test]
    fn vim_keys_and_chords_never_confirm_a_kill() {
        for (code, mods) in [
            (KeyCode::Char('j'), KeyModifiers::NONE),
            (KeyCode::Char('j'), KeyModifiers::CONTROL),
            (KeyCode::Char('y'), KeyModifiers::CONTROL),
            (KeyCode::Enter, KeyModifiers::NONE),
        ] {
            let mut a = app();
            a.demo = true;
            press(&mut a, KeyCode::Down);
            press(&mut a, KeyCode::Char('k'));
            a.key(KeyEvent::new(code, mods));
            assert!(
                a.confirm.is_none() && a.message.is_none(),
                "{code:?} {mods:?}"
            );
        }
    }

    #[test]
    fn dialog_closes_when_its_process_exits() {
        let mut a = app();
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Char('k'));
        a.update(snap(&[1]));
        assert!(a.confirm.is_none());
    }

    #[test]
    fn paste_fills_the_filter_and_nothing_else() {
        let mut a = app();
        a.paste("q");
        assert!(a.filter.is_empty());
        press(&mut a, KeyCode::Char('f'));
        a.paste("p3\n");
        assert_eq!((a.filter.as_str(), a.rows.len()), ("p3", 1));
    }

    #[test]
    fn home_without_a_selection_places_the_cursor() {
        let mut a = app();
        press(&mut a, KeyCode::Home);
        assert_eq!(a.picked, Some(1005));
    }

    #[test]
    fn interval_stays_in_bounds() {
        let mut a = app();
        for _ in 0..100 {
            press(&mut a, KeyCode::Char('-'));
        }
        assert_eq!(a.interval.load(Ordering::Relaxed), 250);
    }
}
