//! prismtop: an animated system monitor for the terminal.

mod anim;
mod app;
mod canvas;
mod collect;
mod config;
mod procs;
mod theme;
mod ui;

use std::io::{self, IsTerminal, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use clap::Parser;
use crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    Event,
};
use crossterm::execute;
use crossterm::terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate};

use app::App;
use collect::Snapshot;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Colour theme: prism, aurora, synthwave or ember
    #[arg(short, long)]
    theme: Option<String>,
    /// Frames per second while animating (5-120)
    #[arg(long)]
    fps: Option<u16>,
    /// Milliseconds between measurements (250-10000)
    #[arg(short, long)]
    interval: Option<u64>,
    /// Draw only when data or input changes (saves CPU, good over SSH)
    #[arg(long)]
    no_anim: bool,
    /// Do not touch the GPU (lets a laptop GPU stay asleep)
    #[arg(long)]
    no_gpu: bool,
    /// Show generated sample data instead of this machine
    #[arg(long)]
    demo: bool,
    /// Use the 256 colour palette instead of truecolor
    #[arg(long)]
    low_color: bool,
}

fn main() -> io::Result<()> {
    let cli = Cli::parse();
    let config = config::load().unwrap_or_else(|e| {
        eprintln!("prismtop: {e}");
        std::process::exit(2);
    });

    let name = cli.theme.unwrap_or(config.theme);
    let Some(theme) = theme::theme_index(&name) else {
        let names: Vec<_> = theme::THEMES.iter().map(|t| t.name).collect();
        eprintln!("unknown theme '{name}', available: {}", names.join(", "));
        std::process::exit(2);
    };
    let animate = config.animations && !cli.no_anim;
    let fps = cli.fps.unwrap_or(config.fps).clamp(5, 120);
    let interval = Arc::new(AtomicU64::new(
        cli.interval
            .unwrap_or(config.interval_ms)
            .clamp(250, 10_000),
    ));
    let truecolor = !cli.low_color
        && std::env::var("COLORTERM").is_ok_and(|v| v.contains("truecolor") || v.contains("24bit"));

    if !io::stdout().is_terminal() {
        eprintln!("prismtop needs an interactive terminal");
        std::process::exit(2);
    }
    let samples = collect::spawn(interval.clone(), config.gpu && !cli.no_gpu, cli.demo);
    let mut app = App::new(theme, animate, interval);
    app.demo = cli.demo;

    // Signals end the main loop so that the terminal gets restored.
    let stop = Arc::new(AtomicBool::new(false));
    #[cfg(unix)]
    {
        use signal_hook::consts::{SIGHUP, SIGINT, SIGQUIT, SIGTERM};
        for signal in [SIGHUP, SIGINT, SIGQUIT, SIGTERM] {
            signal_hook::flag::register(signal, stop.clone())?;
        }
    }

    #[cfg(unix)]
    watch_terminal(stop.clone());

    // Extend the panic hook installed by `try_init`.
    let mut terminal = ratatui::try_init()?;
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        release_input();
        previous(info);
    }));
    let result = execute!(io::stdout(), EnableMouseCapture, EnableBracketedPaste)
        .and_then(|()| run(&mut terminal, &mut app, &samples, fps, truecolor, &stop));
    release_input();
    let _ = terminal.show_cursor();
    let _ = ratatui::try_restore();
    // Skip the destructor: it writes to the terminal, which may be gone.
    std::mem::forget(terminal);
    if stop.load(Ordering::Relaxed) {
        return Ok(());
    }
    result
}

/// Ends the process if the terminal hangs up or the main loop is stuck after a
/// signal.
#[cfg(unix)]
fn watch_terminal(stop: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let mut waited = 0;
        loop {
            std::thread::sleep(Duration::from_millis(200));
            let mut out = libc::pollfd {
                fd: libc::STDOUT_FILENO,
                events: 0,
                revents: 0,
            };
            // SAFETY: one valid pollfd and a zero timeout.
            let ready = unsafe { libc::poll(&mut out, 1, 0) };
            let hung_up = ready > 0 && out.revents & (libc::POLLHUP | libc::POLLERR) != 0;
            if hung_up || stop.load(Ordering::Relaxed) {
                // Grace period for a regular exit.
                waited += 1;
                if waited > 5 {
                    abandon_terminal();
                }
            }
        }
    });
}

#[cfg(unix)]
fn abandon_terminal() -> ! {
    // Mouse reporting, bracketed paste, alternate screen, cursor.
    const RESET: &[u8] =
        b"\x1b[?1006l\x1b[?1015l\x1b[?1003l\x1b[?1002l\x1b[?1000l\x1b[?2004l\x1b[?1049l\x1b[?25h";
    let _ = crossterm::terminal::disable_raw_mode();
    // SAFETY: fcntl and write on stdout with a valid buffer, then `_exit`.
    unsafe {
        let flags = libc::fcntl(libc::STDOUT_FILENO, libc::F_GETFL);
        libc::fcntl(libc::STDOUT_FILENO, libc::F_SETFL, flags | libc::O_NONBLOCK);
        libc::write(libc::STDOUT_FILENO, RESET.as_ptr().cast(), RESET.len());
        libc::fcntl(libc::STDOUT_FILENO, libc::F_SETFL, flags);
        libc::_exit(0)
    }
}

fn release_input() {
    let _ = execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste);
}

fn run(
    terminal: &mut ratatui::DefaultTerminal,
    app: &mut App,
    samples: &Receiver<Snapshot>,
    fps: u16,
    truecolor: bool,
    stop: &AtomicBool,
) -> io::Result<()> {
    let frame = Duration::from_secs_f32(1.0 / fps as f32);
    let mut last = Instant::now();
    let mut dirty = true;
    let (mut frames, mut counted) = (0u32, Instant::now());
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        loop {
            match samples.try_recv() {
                Ok(s) => {
                    app.update(s);
                    dirty = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    return Err(io::Error::other("sampler thread stopped"));
                }
            }
        }

        let dt = last.elapsed();
        last = Instant::now();
        app.tick(dt.as_secs_f32().min(0.25));

        // Without animations, redraw only on changes.
        if app.animate || dirty || app.message.is_some() || !app.ready {
            execute!(io::stdout(), BeginSynchronizedUpdate)?;
            terminal.draw(|f| ui::render(app, f.buffer_mut(), truecolor))?;
            execute!(io::stdout(), EndSynchronizedUpdate)?;
            io::stdout().flush()?;
            frames += 1;
            dirty = false;
        }
        if counted.elapsed() >= Duration::from_secs(1) {
            app.fps = frames as f32 / counted.elapsed().as_secs_f32();
            frames = 0;
            counted = Instant::now();
        }

        let idle = if app.animate || !app.ready {
            frame
        } else {
            Duration::from_millis(100)
        };
        let deadline = last + idle;
        // Wait for the next frame or input.
        while event::poll(deadline.saturating_duration_since(Instant::now()))? {
            match event::read()? {
                Event::Key(k) => {
                    if app.key(k) {
                        return Ok(());
                    }
                }
                Event::Mouse(m) => app.mouse(m),
                Event::Resize(..) => {}
                Event::Paste(text) => app.paste(&text),
                _ => continue,
            }
            dirty = true;
            if !event::poll(Duration::ZERO)? {
                break;
            }
        }
    }
}
