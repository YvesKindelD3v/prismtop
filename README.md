# A system monitor for the terminal with fluid neon animations

`prismtop` shows CPU, memory, disks, network, GPU and processes with scrolling
gradient graphs, ring gauges, sparks on load spikes and process rows that glide
when they re-sort. One binary for Linux and macOS, written in Rust.

![prismtop](docs/demo.gif)

*`prismtop --demo`*

## Features

- **CPU**: total load curve, per-core meter and history, frequency,
  temperature, load average
- **Memory**: RAM and swap rings, history, disks with fill level and I/O rates
- **Network**: mirrored download and upload waves with automatic scaling
- **GPU**: load, video memory, temperature, power and clock
- **Processes**: sort, filter, tree view, terminate or kill with confirmation,
  mouse support
- Four themes: `prism`, `aurora`, `synthwave`, `ember`
- Truecolor with a 256 colour fallback, `--no-anim` for slow SSH links

## Quick start

Requirements: Rust 1.95 or newer, a terminal of at least 60x18 cells (120x35
recommended) and a font with braille characters.

```sh
cargo install --locked --git https://github.com/YvesKindelD3v/prismtop
prismtop
```

## Keys

| Key | Action |
|---|---|
| `q` | quit |
| `?` | help |
| `1` `2` `3` `4` `5` | show or hide CPU, memory, network, processes, GPU |
| `↑` `↓` `PgUp` `PgDn` `Home` `End`, click | select a process |
| `Esc` | drop the selection and filter |
| `f` or `/` | filter |
| `←` `→` or `s`, `r` | choose the sort column, reverse it |
| `t`, `Space` | tree view, collapse a branch |
| `k`, `K` | terminate (SIGTERM) or kill (SIGKILL), confirm with `y` |
| `c` | CPU percent per core or of the whole machine |
| `b` `n` | previous or next network interface |
| `+` `-` | slower or faster updates |
| `T` | next theme |
| `a` | animations on or off |

## Options

```
prismtop [--theme NAME] [--fps 5-120] [--interval MS] [--no-anim]
         [--no-gpu] [--low-color] [--demo]
```

Defaults can be set in `~/.config/prismtop/config.toml`:

```toml
theme = "prism"
fps = 60
interval_ms = 1000
animations = true
gpu = true
```

On an Intel i7-13800H with a 150x44 terminal, `prismtop` uses about 4 % of one
core at 60 fps, 2.7 % at 30 fps and 1 % with `--no-anim`.

## Platform support

| | Linux | macOS |
|---|---|---|
| CPU, memory, disks, network, processes | yes | yes |
| NVIDIA GPU (NVML) | yes | – |
| AMD GPU (sysfs) | experimental | – |
| Apple GPU (IOReport) | – | experimental |

Querying an NVIDIA GPU can keep a laptop GPU awake; `--no-gpu` avoids that.

## Development

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

## License

[MIT](LICENSE)
