# Zephyr Sorter

Zephyr Sorter is a small tool built in Rust for one job: Log Scanner. Results go through Snapshot Poller, and nothing on disk changes until you tick the box or pass --apply. It opens in a browser window, also works from the terminal, has no dependencies and is covered by tests.

**Works on:** Windows only. **Edition:** Rust, browser window.

## What it does

| Part | Choice | What it does |
| --- | --- | --- |
| Job | Log Scanner | Parse files for ERROR and WARN lines |
| Output | Snapshot Poller | Compare directory state between ticks |
| Theme | Terminal Mono | Accent colour #C2E843 |

## Use

You need [Rust](https://rustup.rs). Then, in this folder:

```bash
cargo run --release
```

Your browser opens the window. Pick a folder (or press "Try a demo folder"), then press the button to
see what would happen. Nothing changes until you tick the box to change the files. If the browser
does not open, copy the address printed in the terminal. Press `Ctrl+C` in the terminal to quit.

For the terminal:

```bash
cargo run --release -- ./some-folder          # preview, changes nothing
cargo run --release -- --apply ./some-folder  # carry out the changes
```

Run `cargo run --release -- --help` for every option.

## Development

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

## License

MIT, see [LICENSE](LICENSE).
