//! Animated process table: rows glide to their new position after re-sorting.

use ratatui::layout::Rect;

use super::fmt;
use super::widgets::{Frame, bar, panel};
use crate::anim::Spring;
use crate::app::{App, RowAnim};
use crate::canvas::Painter;
use crate::procs::Sort;
use crate::theme::{Rgb, gradient};

const WHITE: Rgb = Rgb(255, 255, 255);

struct Columns {
    pid: u16,
    name: u16,
    cmd: u16,
    user: u16,
    mem: u16,
    bar: u16,
    cpu: u16,
}

impl Columns {
    /// Optional columns appear as the table gets wider.
    fn new(width: u16, tree: bool) -> Self {
        let pid = 8;
        let mem = 7;
        let cpu = 7;
        let user = if width >= 64 { 9 } else { 0 };
        let bar = if width >= 52 { (width / 10).min(14) } else { 0 };
        let free = width.saturating_sub(pid + mem + cpu + user + bar + 1);
        let name = if free >= 40 {
            (free * 2 / 5).min(if tree { 40 } else { 22 })
        } else {
            free
        };
        Self {
            pid,
            name,
            cmd: free - name,
            user,
            mem,
            bar,
            cpu,
        }
    }
}

pub fn procs(p: &mut Painter, f: &Frame, app: &mut App, r: Rect) {
    let t = f.theme;
    let mut info = format!("{} of {}", app.rows.len(), app.snap.procs.len());
    info += &format!(
        " · by {}{}",
        app.sort.label(),
        if app.reverse { " ▲" } else { " ▼" }
    );
    if app.tree {
        info += " · tree";
    }
    let inner = panel(p, f, r, "⁴", "processes", &info);
    if inner.height < 3 || inner.width < 26 {
        return;
    }
    let col = Columns::new(inner.width, app.tree);

    let mut x = inner.x;
    let mut head =
        |p: &mut Painter, app: &mut App, label: &str, w: u16, sort: Option<Sort>, right: bool| {
            if w == 0 {
                return;
            }
            let active = sort == Some(app.sort);
            let colour = if active { t.accent } else { t.dim };
            let text = if right {
                format!("{label:>0$} ", w as usize - 1)
            } else {
                label.to_string()
            };
            p.text(x, inner.y, &text, w, colour, t.bg);
            if let Some(sort) = sort {
                app.hits.headers.push((Rect::new(x, inner.y, w, 1), sort));
            }
            x += w;
        };
    head(p, app, "pid", col.pid, Some(Sort::Pid), true);
    head(p, app, "program", col.name, Some(Sort::Name), false);
    head(p, app, "command", col.cmd, None, false);
    head(p, app, "user", col.user, Some(Sort::User), false);
    head(p, app, "mem", col.mem, Some(Sort::Mem), true);
    head(p, app, "", col.bar, None, false);
    head(p, app, "cpu%", col.cpu, Some(Sort::Cpu), true);

    let filtering = app.editing_filter || !app.filter.is_empty();
    let list = Rect::new(
        inner.x,
        inner.y + 1,
        inner.width,
        inner.height - 1 - filtering as u16,
    );
    app.hits.proc_rows = list;
    if filtering {
        let cursor = if app.editing_filter && (f.time * 2.0).fract() < 0.5 {
            "▏"
        } else {
            ""
        };
        let text = format!(" filter: {}{cursor}", app.filter);
        p.text(
            inner.x,
            inner.bottom() - 1,
            &text,
            inner.width,
            t.accent,
            t.bg,
        );
    }
    let visible = list.height as usize;
    if visible == 0 {
        return;
    }
    app.scroll = app
        .scroll
        .min(app.selected)
        .max((app.selected + 1).saturating_sub(visible));
    app.scroll = app.scroll.min(app.rows.len().saturating_sub(visible));

    let cores = app.cores.len().max(1) as f32;
    let scale = if app.per_core { 1.0 } else { 1.0 / cores };
    let max_mem = app.snap.mem_total.max(1) as f32;

    // Order rows by animated position and fill the list line by line.
    let mut draw: Vec<(f32, usize)> = Vec::with_capacity(visible);
    for (i, row) in app.rows.iter().enumerate().skip(app.scroll).take(visible) {
        let Some(proc_) = app.snap.procs.get(row.index) else {
            continue;
        };
        let target = (i - app.scroll) as f32;
        let a = app.row_anim.entry(proc_.pid).or_insert_with(|| RowAnim {
            // New rows slide in from below.
            y: Spring::new(if app.animate { target + 2.0 } else { target }),
            cpu: Spring::new(proc_.cpu),
            flash: 0.0,
        });
        a.y.target = target;
        a.cpu.target = proc_.cpu;
        // Jump instead of gliding across more than one screen.
        if !app.animate || (a.y.value - target).abs() > visible as f32 {
            a.y.snap();
            a.cpu.snap();
        }
        let moving = a.y.target - a.y.value;
        if moving.abs() > 0.7 {
            a.flash = -moving.signum();
        }
        draw.push((a.y.value, i));
    }
    draw.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));

    for (slot, (_, i)) in draw.into_iter().enumerate() {
        let row = &app.rows[i];
        let proc_ = &app.snap.procs[row.index];
        let y = list.y + slot as u16;
        app.hits.lines.push(proc_.pid);
        let a = &app.row_anim[&proc_.pid];
        let load = (a.cpu.value / 100.0).clamp(0.0, 1.0);
        let selected = app.picked == Some(proc_.pid);
        let mut back = if i % 2 == 0 {
            t.bg
        } else {
            t.bg.mix(t.border, 0.12)
        };
        if a.flash != 0.0 {
            let tone = if a.flash > 0.0 { t.load[0] } else { t.load[2] };
            back = back.mix(tone, a.flash.abs() * 0.18);
        }
        if selected {
            back = t.bg.mix(t.accent, 0.30);
        }
        // The list fades out towards its end.
        let depth = 1.0 - ((i - app.scroll) as f32 / visible as f32) * 0.35;
        let text = if selected {
            WHITE
        } else {
            back.mix(t.text, depth)
        };
        let dim = if selected {
            t.text
        } else {
            back.mix(t.dim, depth)
        };
        let hot = back.mix(gradient(&t.load, load), depth.max(0.8));

        p.fill(Rect::new(list.x, y, list.width, 1), back);
        let mut x = list.x;
        p.text(x, y, &format!("{:>7} ", proc_.pid), col.pid, dim, back);
        x += col.pid;
        let mark = match row.collapsed {
            Some(true) => "▸ ",
            Some(false) => "▾ ",
            None => "",
        };
        let used = p.text(
            x,
            y,
            &row.prefix,
            col.name,
            t.border.mix(t.accent, 0.3),
            back,
        );
        let name = format!("{mark}{}", proc_.name);
        let tone = if load > 0.05 { hot } else { text };
        p.text(
            x + used,
            y,
            &name,
            col.name.saturating_sub(used + 1),
            tone,
            back,
        );
        x += col.name;
        p.text(x, y, &proc_.cmd, col.cmd.saturating_sub(1), dim, back);
        x += col.cmd;
        if col.user > 0 {
            p.text(x, y, &proc_.user, col.user - 1, dim, back);
            x += col.user;
        }
        let weight = (proc_.mem as f32 / max_mem * 8.0).clamp(0.0, 1.0);
        let mem = format!("{:>6} ", fmt::bytes(proc_.mem as f64));
        p.text(x, y, &mem, col.mem, text.mix(t.down[1], weight), back);
        x += col.mem;
        if col.bar > 0 {
            // Square root keeps small loads visible.
            let share = (a.cpu.value * scale / 100.0).max(0.0).sqrt();
            bar(p, f, x, y, col.bar - 1, share, &t.load, back);
            x += col.bar;
        }
        let cpu = format!("{:>6.1} ", a.cpu.value.max(0.0) * scale);
        p.text(x, y, &cpu, col.cpu, hot, back);
    }
}
