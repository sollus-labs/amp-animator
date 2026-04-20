# amp-animator

Live-rendered terminal orb animation built with simplex noise, mirroring the
visualization shown by the Amp agent CLI. Renders a procedural "orb" plus
optional cached `fastfetch` output side-by-side, suitable for shell-startup
greetings.

## Quick start

```sh
cargo run --release
```

Press any key to exit. The orb samples an animated 2D simplex-noise field,
mapping intensity through an ASCII ramp (`" .:-=+*#%@"`) and an orange
temperature gradient.

## Architecture

```
src/
├── main.rs       CLI + orchestration
├── cli.rs        clap argument parser
├── palette.rs    orange gradient (pure, tested)
├── orb.rs        simplex noise → colored cells (pure, tested)
├── fetch.rs      fastfetch cache + ANSI CHA shifting (pure, tested)
└── ui.rs         terminal driver (alt-screen, raw mode, paint loop)
```

Side effects are isolated at the boundary: `ui.rs` owns the terminal and the
animation loop; everything else is pure and property-tested.

## Configuration

See `amp-animator --help` for runtime flags (width, height, scale, speed,
delay, info column, seed).

## License

MIT — see `LICENSE`.
