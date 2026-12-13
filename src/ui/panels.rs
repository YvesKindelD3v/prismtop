//! Header, CPU, memory, network and GPU panels plus overlays.

use ratatui::layout::Rect;

use super::fmt;
use super::widgets::{Frame, Graph, bar, graph, panel, ring};
use crate::app::{App, History};
use crate::canvas::{Braille, Painter, columns as width_of};
use crate::theme::{Rgb, gradient};

const WHITE: Rgb = Rgb(255, 255, 255);

fn logo(p: &mut Painter, f: &Frame, x: u16, y: u16) -> u16 {
    let t = f.theme;
    let mut n = 0;
    for (i, ch) in "◆ prismtop".chars().enumerate() {
        let shift = if f.animate {
            (f.time * 0.35 - i as f32 * 0.07).rem_euclid(1.0)
        } else {
            i as f32 / 10.0
        };
        // Triangle wave so the colour cycle has no hard edge.
        let c = gradient(&t.load, 1.0 - (shift * 2.0 - 1.0).abs());
        n += p.text(x + n, y, ch.encode_utf8(&mut [0; 4]), 1, c, t.bg);
    }
    n
}

pub fn splash(p: &mut Painter, f: &Frame, r: Rect) {
    let t = f.theme;
    let y = r.y + r.height / 2;
    let x = r.x + r.width / 2 - 5;
    logo(p, f, x, y - 1);
    for i in 0..20u16 {
        let wave = ((f.time * 8.0 - i as f32 * 0.5).sin() * 0.5 + 0.5).powi(3);
        p.put(
            r.x + r.width / 2 - 10 + i,
            y + 1,
            '━',
            t.border.mix(t.accent, wave),
            t.bg,
        );
    }
}

pub fn header(p: &mut Painter, f: &Frame, app: &App, r: Rect) {
    let t = f.theme;
    let mut x = r.x + 1 + logo(p, f, r.x + 1, r.y);
    let s = &app.snap;
    let parts = [
        s.host.clone(),
        format!("up {}", fmt::duration(s.uptime)),
        format!("load {:.2} {:.2} {:.2}", s.load.0, s.load.1, s.load.2),
    ];
    for part in parts.iter().filter(|s| !s.is_empty()) {
        x += p.text(x, r.y, "  │  ", r.right().saturating_sub(x), t.border, t.bg);
        x += p.text(x, r.y, part, r.right().saturating_sub(x), t.dim, t.bg);
    }
    let own = s
        .procs
        .iter()
        .find(|p| p.pid == std::process::id())
        .map_or(0.0, |p| p.cpu);
    let right = if app.demo {
        format!("demo data · {:.0} fps · ? help", app.fps)
    } else {
        format!("self {own:.1}% · {:.0} fps · ? help", app.fps)
    };
    let len = right.chars().count() as u16;
    if x + len + 2 < r.right() {
        p.text(r.right() - len - 1, r.y, &right, len, t.dim, t.bg);
    }
}

pub fn cpu(p: &mut Painter, f: &Frame, app: &mut App, r: Rect) {
    let t = f.theme;
    let s = &app.snap;
    let mut info = s.cpu_name.clone();
    if s.freq_mhz > 0 {
        info += &format!(" · {:.2} GHz", s.freq_mhz as f32 / 1000.0);
    }
    let inner = panel(p, f, r, "¹", "cpu", &info);
    if inner.width < 20 || inner.height == 0 {
        return;
    }

    // Core grid on the right.
    let n = app.cores.len().min(u16::MAX as usize) as u16;
    let rows = inner.height.saturating_sub(1).max(1);
    let percent = |share: u32| (inner.width as u32 * share / 100) as u16;
    let needed = n.div_ceil(rows).max(1);
    let core_w = (percent(45) / needed).clamp(9, 22);
    let widest = percent(55).max(9);
    // Heat tiles when full core lines do not fit.
    let compact = needed.saturating_mul(core_w) > widest;
    let core_w = if compact { 3 } else { core_w };
    let columns = if compact {
        n.div_ceil(rows).clamp(8, (widest / core_w).max(8))
    } else {
        needed
    };
    let grid_w = columns.saturating_mul(core_w).min(widest);
    let columns = (grid_w / core_w).max(1);
    let graph_area = Rect::new(inner.x, inner.y, inner.width - grid_w - 1, inner.height);

    let history = app.cpu_history.slice();
    let g = Graph {
        history,
        max: 100.0,
        stops: &t.load,
        flip: false,
    };
    graph(p, f, graph_area, &g, Some(&app.sparks));
    let value = app.cpu.value.clamp(0.0, 100.0);
    big_number(p, f, graph_area, value);

    let gx = graph_area.right() + 1;
    for y in inner.top()..inner.bottom() {
        p.put(graph_area.right(), y, '│', t.border.mix(t.bg, 0.4), t.bg);
    }
    let temp = app.snap.cpu_temp.map(|c| format!("{c:.0}°C"));
    let mut summary = format!("{:>3} cores  {}", n, temp.unwrap_or_default());
    let room = columns as usize * rows as usize;
    let hidden = app.cores.len().saturating_sub(room);
    if hidden > 0 {
        summary += &format!("  +{hidden} hidden");
    }
    p.text(gx, inner.y, &summary, grid_w, t.dim, t.bg);

    for (i, (spring, history)) in app.cores.iter_mut().take(room).enumerate() {
        if inner.height < 2 {
            break;
        }
        let i16 = i as u16;
        if compact {
            // Tiles read left to right, like text.
            let (x, y) = (gx + (i16 % columns) * core_w, inner.y + 1 + i16 / columns);
            let share = (spring.value / 100.0).clamp(0.0, 1.0);
            let colour = t.bg.mix(gradient(&t.load, share), 0.25 + share * 0.75);
            p.text(x, y, "██", 2, colour, t.bg);
        } else {
            let (x, y) = (gx + (i16 / rows) * core_w, inner.y + 1 + i16 % rows);
            core(p, f, x, y, core_w - 1, i, spring.value, history);
        }
    }
}

/// One core: label, scrolling sparkline and percentage on a heat tinted line.
#[allow(clippy::too_many_arguments)]
fn core(
    p: &mut Painter,
    f: &Frame,
    x: u16,
    y: u16,
    w: u16,
    i: usize,
    value: f32,
    history: &mut History,
) {
    let t = f.theme;
    let share = (value / 100.0).clamp(0.0, 1.0);
    let colour = gradient(&t.load, share);
    let back = t.bg.mix(colour, share * share * 0.28);
    p.text(x, y, &format!("{i:<3}"), 3, t.dim, back);
    // Current load meter, if the column is wide enough.
    let meter_w = if w >= 18 { (w - 8) / 3 } else { 0 };
    if meter_w > 0 {
        bar(p, f, x + 3, y, meter_w, share, &t.load, back);
    }
    let spark_w = w.saturating_sub(8 + meter_w + (meter_w > 0) as u16);
    let spark_x = x + 3 + meter_w + (meter_w > 0) as u16;
    if spark_w > 0 {
        let mut c = Braille::new(spark_w, 1);
        let h = history.slice();
        for px in 0..c.width() {
            let Some(v) = super::widgets::sample_at(h, px, c.width(), 1.0, f.phase) else {
                c.dot(px, 3, back.mix(t.border, 0.8), -0.5);
                continue;
            };
            let level = (v / 100.0 * 3.0).round().clamp(0.0, 3.0) as i32;
            let tone = gradient(&t.load, v / 100.0);
            for l in 0..=level {
                c.dot(px, 3 - l, tone, l as f32);
            }
        }
        c.blit(p, spark_x, y, back);
    }
    let text = format!("{value:>4.0}%");
    p.text(
        x + w.saturating_sub(5),
        y,
        &text,
        5,
        colour.mix(WHITE, share * 0.4),
        back,
    );
}

/// Large 3x5 block digits in the upper left corner of the CPU graph.
fn big_number(p: &mut Painter, f: &Frame, r: Rect, value: f32) {
    const FONT: [[u8; 5]; 10] = [
        [7, 5, 5, 5, 7],
        [2, 6, 2, 2, 7],
        [7, 1, 7, 4, 7],
        [7, 1, 7, 1, 7],
        [5, 5, 7, 1, 1],
        [7, 4, 7, 1, 7],
        [7, 4, 7, 5, 7],
        [7, 1, 1, 1, 1],
        [7, 5, 7, 5, 7],
        [7, 5, 7, 1, 7],
    ];
    let t = f.theme;
    let text = format!("{value:.0}");
    let glyphs: Vec<usize> = text
        .chars()
        .filter_map(|c| c.to_digit(10).map(|d| d as usize))
        .collect();
    if r.height < 6 || r.width < glyphs.len() as u16 * 4 + 4 {
        p.text(
            r.x + 1,
            r.y,
            &format!(" {value:.0}% "),
            r.width,
            t.text,
            t.bg,
        );
        return;
    }
    let base = gradient(&t.load, value / 100.0);
    // Background behind the digits.
    p.fill(Rect::new(r.x, r.y, glyphs.len() as u16 * 4 + 4, 6), t.bg);
    for (n, &g) in glyphs.iter().enumerate() {
        for (row, bits) in FONT[g].iter().enumerate() {
            let shade = base.mix(WHITE, 0.55 - row as f32 * 0.11);
            for col in 0..3u16 {
                if bits & (4 >> col) != 0 {
                    p.put(
                        r.x + 2 + n as u16 * 4 + col,
                        r.y + row as u16,
                        '█',
                        shade,
                        t.bg,
                    );
                }
            }
        }
    }
    let x = r.x + 2 + glyphs.len() as u16 * 4;
    p.text(x, r.y + 4, "%", 1, base.mix(WHITE, 0.2), t.bg);
}

pub fn mem(p: &mut Painter, f: &Frame, app: &mut App, r: Rect) {
    let t = f.theme;
    let s = &app.snap;
    let info = format!(
        "{} of {}",
        fmt::bytes(s.mem_used as f64),
        fmt::bytes(s.mem_total as f64)
    );
    let inner = panel(p, f, r, "²", "memory", &info);
    if inner.height < 2 || inner.width < 20 {
        return;
    }
    // Small panels drop the rings, so disks may use all but the RAM line.
    let spare = if inner.height < 6 {
        inner.height - 1
    } else {
        inner.height.saturating_sub(4) / 2
    };
    let disk_lines = (app.snap.disks.len() as u16).min(spare);
    let more = app.snap.disks.len() - disk_lines as usize;
    if more > 0 {
        let noun = if more == 1 { "disk" } else { "disks" };
        let note = format!(" +{more} {noun} hidden ");
        let len = note.len() as u16;
        if len + 4 < r.width {
            p.text(r.right() - len - 2, r.bottom() - 1, &note, len, t.dim, t.bg);
        }
    }
    let top_h = inner.height - disk_lines;
    let ring_w = (top_h * 3).clamp(10, (inner.width / 3).max(10));
    let mem_label = format!("ram {}", fmt::bytes(app.snap.mem_used as f64));
    let swap_label = format!("swap {}", fmt::bytes(app.snap.swap_used as f64));
    let history_x = if top_h >= 4 {
        ring(
            p,
            f,
            Rect::new(inner.x, inner.y, ring_w, top_h),
            app.mem.value,
            &mem_label,
            &t.load,
        );
        ring(
            p,
            f,
            Rect::new(inner.x + ring_w, inner.y, ring_w, top_h),
            app.swap.value,
            &swap_label,
            &t.up,
        );
        inner.x + ring_w * 2 + 1
    } else {
        p.text(inner.x, inner.y, "ram", 4, t.dim, t.bg);
        bar(
            p,
            f,
            inner.x + 4,
            inner.y,
            inner.width - 9,
            app.mem.value,
            &t.load,
            t.bg,
        );
        p.text(
            inner.right() - 4,
            inner.y,
            &format!("{:>3.0}%", app.mem.value * 100.0),
            4,
            t.text,
            t.bg,
        );
        inner.right()
    };
    if history_x + 6 < inner.right() {
        let area = Rect::new(history_x, inner.y, inner.right() - history_x, top_h);
        let history = app.mem_history.slice();
        graph(
            p,
            f,
            area,
            &Graph {
                history,
                max: 100.0,
                stops: &t.load,
                flip: false,
            },
            None,
        );
    }

    let io: f64 = app.snap.disks.iter().map(|d| d.read + d.write).sum();
    for (i, d) in app.snap.disks.iter().take(disk_lines as usize).enumerate() {
        let y = inner.y + top_h + i as u16;
        let name_w = (inner.width / 4).clamp(6, 16);
        p.text(inner.x, y, &d.mount, name_w, t.text, t.bg);
        let share = d.used as f32 / d.total.max(1) as f32;
        let tail = format!(
            "{:>3.0}% {:>5} r{:>6} w{:>6}",
            share * 100.0,
            fmt::bytes(d.total as f64),
            fmt::bytes(d.read),
            fmt::bytes(d.write)
        );
        let tail_w = (tail.len() as u16).min(inner.width.saturating_sub(name_w + 8));
        let bar_w = inner.width.saturating_sub(name_w + tail_w + 2);
        bar(p, f, inner.x + name_w + 1, y, bar_w, share, &t.down, t.bg);
        // Disks that are busy light up their numbers.
        let busy = if io > 0.0 {
            ((d.read + d.write) / (1024.0 * 1024.0)).min(1.0) as f32
        } else {
            0.0
        };
        p.text(
            inner.right() - tail_w,
            y,
            &tail,
            tail_w,
            t.dim.mix(t.accent, busy),
            t.bg,
        );
    }
}

pub fn net(p: &mut Painter, f: &Frame, app: &mut App, r: Rect) {
    let t = f.theme;
    let (name, rx, tx, rx_total, tx_total) = app
        .current_iface()
        .map(|i| (i.name.clone(), i.rx, i.tx, i.rx_total, i.tx_total))
        .unwrap_or_else(|| ("no interface".into(), 0.0, 0.0, 0, 0));
    let inner = panel(p, f, r, "³", "network", &format!("‹b {name} n›"));
    if inner.height < 2 || inner.width < 20 {
        return;
    }
    let max = app.net_scale.value.max(1.0);
    let upper = inner.height.div_ceil(2);
    let down_area = Rect::new(inner.x, inner.y, inner.width, upper);
    let up_area = Rect::new(inner.x, inner.y + upper, inner.width, inner.height - upper);
    let down = app.rx.slice();
    graph(
        p,
        f,
        down_area,
        &Graph {
            history: down,
            max,
            stops: &t.down,
            flip: false,
        },
        None,
    );
    let up = app.tx.slice();
    graph(
        p,
        f,
        up_area,
        &Graph {
            history: up,
            max,
            stops: &t.up,
            flip: true,
        },
        None,
    );

    let line = format!(
        " ▼ {} · {} total ",
        fmt::rate(rx),
        fmt::bytes(rx_total as f64)
    );
    p.text(inner.x, inner.y, &line, inner.width, t.down[2], t.bg);
    let line = format!(
        " ▲ {} · {} total ",
        fmt::rate(tx),
        fmt::bytes(tx_total as f64)
    );
    p.text(
        inner.x,
        inner.bottom() - 1,
        &line,
        inner.width,
        t.up[2],
        t.bg,
    );
    let scale = format!(" {} ", fmt::rate(max as f64));
    let len = scale.len() as u16;
    p.text(
        inner.right().saturating_sub(len),
        inner.y,
        &scale,
        len,
        t.dim,
        t.bg,
    );
}

pub fn gpu(p: &mut Painter, f: &Frame, app: &mut App, r: Rect) {
    let t = f.theme;
    let count = app.snap.gpus.len() as u16;
    let name = app
        .snap
        .gpus
        .first()
        .map(|g| g.name.clone())
        .unwrap_or_default();
    let inner = panel(p, f, r, "⁵", "gpu", &name);
    if inner.height < 2 || inner.width < 20 || count == 0 {
        return;
    }
    let shown = count.min(inner.height / 2).max(1);
    let each = inner.height / shown;
    for (i, (g, state)) in app
        .snap
        .gpus
        .iter()
        .zip(app.gpus.iter_mut())
        .take(shown as usize)
        .enumerate()
    {
        let a = Rect::new(inner.x, inner.y + i as u16 * each, inner.width, each);
        let mut facts = Vec::new();
        if let Some(v) = g.temp {
            facts.push(format!("{v:.0}°C"));
        }
        match (g.power_w, g.power_limit_w) {
            (Some(w), Some(l)) => facts.push(format!("{w:.0}/{l:.0} W")),
            (Some(w), None) => facts.push(format!("{w:.1} W")),
            _ => {}
        }
        if let Some(c) = g.clock_mhz {
            facts.push(format!("{c} MHz"));
        }
        let body = Rect::new(a.x, a.y, a.width, a.height - 1);
        let mut x = body.x;
        if body.height >= 4 {
            let ring_w = (body.height * 3).clamp(10, (body.width / 3).max(10));
            if g.util.is_some() {
                ring(
                    p,
                    f,
                    Rect::new(x, body.y, ring_w, body.height),
                    state.util.value,
                    "load",
                    &t.load,
                );
                x += ring_w;
            }
            if let (Some(used), Some(total)) = (g.mem_used, g.mem_total) {
                let label = format!("{}/{}", fmt::bytes(used as f64), fmt::bytes(total as f64));
                ring(
                    p,
                    f,
                    Rect::new(x, body.y, ring_w, body.height),
                    state.mem.value,
                    &label,
                    &t.down,
                );
                x += ring_w;
            }
        } else {
            let mut text = format!("load {:>3.0}%  ", state.util.value * 100.0);
            if let (Some(used), Some(total)) = (g.mem_used, g.mem_total) {
                let (used, total) = (fmt::bytes(used as f64), fmt::bytes(total as f64));
                text += &format!("vram {used}/{total} ");
            }
            x += p.text(x, body.y, &text, body.width, t.text, t.bg);
        }
        if x + 6 < body.right() {
            let area = Rect::new(x + 1, body.y, body.right() - x - 1, body.height);
            let history = state.history.slice();
            graph(
                p,
                f,
                area,
                &Graph {
                    history,
                    max: 100.0,
                    stops: &t.load,
                    flip: false,
                },
                None,
            );
        }
        let heat = g.temp.map_or(0.0, |c| ((c - 50.0) / 40.0).clamp(0.0, 1.0));
        p.text(
            a.x + 1,
            a.bottom() - 1,
            &facts.join("  ·  "),
            a.width - 1,
            t.dim.mix(t.load[3], heat),
            t.bg,
        );
    }
}

pub fn overlays(p: &mut Painter, f: &Frame, app: &App, area: Rect) {
    let t = f.theme;
    if let Some((msg, left)) = &app.message {
        let text = format!(" {msg} ");
        let len = width_of(&text).min(area.width);
        let fade = left.clamp(0.0, 1.0);
        p.text(
            area.right() - len,
            area.bottom() - 1,
            &text,
            len,
            t.bg,
            t.bg.mix(t.accent, fade),
        );
    }
    if let Some(c) = &app.confirm {
        let how = if c.force {
            "Force kill (SIGKILL)"
        } else {
            "Terminate (SIGTERM)"
        };
        let lines = [
            format!("{how} {} (pid {})?", c.name, c.pid),
            "y = yes    any other key = no".into(),
        ];
        dialog(p, f, area, "confirm", &lines);
    }
    if app.help {
        const HELP: [&str; 16] = [
            "q          quit",
            "↑ ↓ PgUp PgDn Home End   select process",
            "f  /       filter      Esc  clear filter",
            "← → s      sort column  r   reverse",
            "t          tree view    space collapse",
            "k          terminate    K    force kill",
            "c          cpu % per core / of total",
            "1 2 3 4 5  show/hide cpu mem net proc gpu",
            "b  n       previous/next network interface",
            "+  -       slower/faster updates",
            "T          next theme",
            "a          animations on/off",
            "mouse      click rows and headers, scroll",
            "? h F1     this help",
            "",
            "press any key to close",
        ];
        let lines: Vec<String> = HELP.iter().map(|s| s.to_string()).collect();
        dialog(p, f, area, "help", &lines);
    }
}

fn dialog(p: &mut Painter, f: &Frame, area: Rect, title: &str, lines: &[String]) {
    let longest = lines.iter().map(|l| width_of(l)).max().unwrap_or(0);
    let w = longest.saturating_add(4).min(area.width);
    let h = (lines.len() as u16 + 2).min(area.height);
    let r = Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    );
    let inner = panel(p, f, r, "◆", title, "");
    for (i, line) in lines.iter().take(inner.height as usize).enumerate() {
        p.text(
            inner.x + 1,
            inner.y + i as u16,
            line,
            inner.width.saturating_sub(1),
            f.theme.text,
            f.theme.bg,
        );
    }
}
