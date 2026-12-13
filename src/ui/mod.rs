//! Layout and panels.

mod fmt;
mod panels;
mod table;
mod widgets;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::app::{App, Panel};
use crate::canvas::Painter;
use crate::theme::THEMES;
pub use widgets::Frame;

pub const MIN_SIZE: (u16, u16) = (60, 18);

struct Layout {
    cpu: Rect,
    left: Vec<(Panel, Rect)>,
    procs: Rect,
}

fn percent(of: u16, share: u32) -> u16 {
    (of as u32 * share / 100) as u16
}

/// Split `height` by weights, giving the rounding rest to the last part.
fn split(total: u16, weights: &[u16]) -> Vec<u16> {
    let sum: u32 = weights.iter().map(|&w| w as u32).sum::<u32>().max(1);
    let mut out: Vec<u16> = weights
        .iter()
        .map(|&w| (total as u32 * w as u32 / sum) as u16)
        .collect();
    let used: u16 = out.iter().sum();
    if let Some(last) = out.last_mut() {
        *last += total - used;
    }
    out
}

fn layout(app: &App, area: Rect) -> Layout {
    let body = Rect::new(area.x, area.y + 1, area.width, area.height - 1);
    let mut left: Vec<(Panel, u16)> = Vec::new();
    if app.shows(Panel::Gpu) && !app.snap.gpus.is_empty() {
        left.push((Panel::Gpu, 10));
    }
    if app.shows(Panel::Mem) {
        left.push((Panel::Mem, 11));
    }
    if app.shows(Panel::Net) {
        left.push((Panel::Net, 8));
    }
    let procs = app.shows(Panel::Proc);
    let lower = procs || !left.is_empty();
    let cpu_h = match (app.shows(Panel::Cpu), lower) {
        (false, _) => 0,
        (true, false) => body.height,
        (true, true) => percent(body.height, 36).max(7),
    };
    let rest = Rect::new(body.x, body.y + cpu_h, body.width, body.height - cpu_h);
    let left_w = match (left.is_empty(), procs) {
        (true, _) => 0,
        (false, false) => rest.width,
        (false, true) => percent(rest.width, 44).max(32),
    };

    let mut out = Vec::new();
    let mut y = rest.y;
    // Drop panels from the bottom until every remaining one has room.
    while left.len() > 1 && rest.height / (left.len() as u16) < 5 {
        left.pop();
    }
    let weights: Vec<u16> = left.iter().map(|l| l.1).collect();
    for ((panel, _), h) in left.into_iter().zip(split(rest.height, &weights)) {
        out.push((panel, Rect::new(rest.x, y, left_w, h)));
        y += h;
    }
    Layout {
        cpu: Rect::new(body.x, body.y, body.width, cpu_h),
        left: out,
        procs: if procs {
            Rect::new(rest.x + left_w, rest.y, rest.width - left_w, rest.height)
        } else {
            Rect::default()
        },
    }
}

pub fn render(app: &mut App, buf: &mut Buffer, truecolor: bool) {
    let area = buf.area;
    let theme = THEMES[app.theme];
    let f = Frame {
        theme,
        time: app.time,
        phase: app.phase(),
        animate: app.animate,
    };
    let mut p = Painter { buf, truecolor };
    p.fill(area, theme.bg);
    app.hits = Default::default();

    if area.width < MIN_SIZE.0 || area.height < MIN_SIZE.1 {
        // Close dialogs that cannot be shown.
        app.confirm = None;
        let msg = format!(
            "prismtop needs {}x{} cells, got {}x{}",
            MIN_SIZE.0, MIN_SIZE.1, area.width, area.height
        );
        p.text(area.x, area.y, &msg, area.width, theme.text, theme.bg);
        return;
    }
    if !app.ready {
        panels::splash(&mut p, &f, area);
        return;
    }

    let l = layout(app, area);
    panels::header(&mut p, &f, app, Rect::new(area.x, area.y, area.width, 1));
    if l.cpu.height > 0 {
        panels::cpu(&mut p, &f, app, l.cpu);
    }
    for (panel, r) in l.left {
        match panel {
            Panel::Gpu => panels::gpu(&mut p, &f, app, r),
            Panel::Mem => panels::mem(&mut p, &f, app, r),
            Panel::Net => panels::net(&mut p, &f, app, r),
            _ => {}
        }
    }
    if l.procs.height > 0 {
        table::procs(&mut p, &f, app, l.procs);
    }
    panels::overlays(&mut p, &f, app, area);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::{Disk, Gpu, Iface, Proc, Snapshot};
    use std::sync::Arc;
    use std::sync::atomic::AtomicU64;

    #[test]
    fn process_list_has_no_holes_while_rows_move() {
        let mut app = App::new(0, true, Arc::new(AtomicU64::new(1000)));
        let snap = |flip: bool| Snapshot {
            procs: (1..=20u32)
                .map(|i| Proc {
                    pid: i,
                    name: "proc".into(),
                    cpu: if flip { 21 - i } else { i } as f32,
                    ..Proc::default()
                })
                .collect(),
            ..Snapshot::default()
        };
        app.update(snap(false));
        let mut buf = Buffer::empty(Rect::new(0, 0, 100, 40));
        render(&mut app, &mut buf, true);
        app.update(snap(true));
        for _ in 0..30 {
            app.tick(1.0 / 60.0);
            render(&mut app, &mut buf, true);
            let list = app.hits.proc_rows;
            for y in list.y..list.y + 20 {
                let line: String = (list.x..list.right())
                    .map(|x| buf[(x, y)].symbol())
                    .collect();
                assert!(line.contains("proc"), "empty row {y}: {line:?}");
            }
        }
    }

    #[test]
    fn splits_without_losing_rows() {
        assert_eq!(split(20, &[1, 1, 1]), [6, 6, 8]);
        assert!(split(0, &[]).is_empty());
    }

    #[test]
    fn renders_at_any_size() {
        let mut app = App::new(0, true, Arc::new(AtomicU64::new(1000)));
        let snap = Snapshot {
            cores: vec![50.0; 64],
            mem_total: 1 << 34,
            ifaces: vec![Iface {
                name: "eth0".into(),
                ..Iface::default()
            }],
            disks: vec![
                Disk {
                    mount: "/".into(),
                    total: 100,
                    used: 40,
                    ..Disk::default()
                };
                8
            ],
            gpus: vec![
                Gpu {
                    name: "GPU".into(),
                    util: Some(30.0),
                    ..Gpu::default()
                };
                3
            ],
            procs: (1..300)
                .map(|i| Proc {
                    pid: i,
                    ppid: Some(i / 2),
                    name: "x".into(),
                    ..Proc::default()
                })
                .collect(),
            ..Snapshot::default()
        };
        app.update(snap.clone());
        app.update(snap);
        app.help = true;
        let sizes = [
            (1, 1),
            (2000, 40),
            (60, 1800),
            (60, 18),
            (61, 19),
            (80, 24),
            (100, 30),
            (300, 90),
            (60, 90),
            (300, 18),
        ];
        for (w, h) in sizes {
            for hidden in 0..32u8 {
                app.hidden = [Panel::Cpu, Panel::Mem, Panel::Net, Panel::Proc, Panel::Gpu]
                    .into_iter()
                    .enumerate()
                    .filter(|(i, _)| hidden & (1 << i) != 0)
                    .map(|(_, p)| p)
                    .collect();
                app.tree = hidden % 2 == 0;
                app.tick(0.1);
                let mut buf = Buffer::empty(Rect::new(0, 0, w, h));
                render(&mut app, &mut buf, hidden % 3 == 0);
            }
        }
    }
}
