# reader-mini agent guidelines

## Architecture

- `src/main.rs` initializes the Tokio runtime, GPUI Application, assets, and platform windowing. Keep product state and feature behavior in the application modules.
- `src/app/mod.rs` owns the `Library` state shared through `Entity<Library>` and coordinates book loading, reader lifecycle, settings, and progress.
- `src/app/views/` contains GPUI views. View rendering reads Entity state, and user actions go through GPUI callbacks.
- `src/services/` owns the remote API, keyboard binding, and ordered progress writer. Network work runs asynchronously and UI changes return through GPUI Entity updates.
- `src/reading/paging.rs` owns text shaping, page boundaries, and resume positions.
- `src/platform/desktop.rs` owns window lifecycle, tray setup, and OS-specific window operations. Keep platform APIs behind `cfg`-gated implementations in this module.
- Keep the Windows reading window free of the system shadow through DWM handling in the Windows-specific implementation.
- `src/config.rs` owns the persisted configuration schema and theme state normalization.
- `build.rs` embeds the Windows application icon from `icons/`. Keep package assets in the root `icons/` directory.

## Behavior and data

- Identify books by `bookUrl` throughout shelf actions, chapter loads, and progress writes. Remote shelf ordering can change between requests.
- Preserve the existing service response envelope and query encoding when changing `src/services/api.rs`.
- Persist configuration and local line progress under the system configuration directory.
- Keep progress writes ordered and keep each reader hide, close, and quit path consistent with the current save behavior.
- Shape and paginate the complete chapter text from the current window size and active theme. Keep UTF-16 resume offsets and paragraph boundaries aligned with the service format.
- Adjacent reading pages share one boundary line, so the current page's last line is the next page's first line.

## Development

Rust stable and Cargo are the project build and test entry points. Use these checks before handing off a change.

```bash
cargo fmt --all -- --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --locked --release
```

Linux development builds need X11 or Wayland development libraries and fontconfig. Linux package builds use `cargo-packager`. Windows release builds run on Windows with the Windows SDK available for GPUI shader compilation.

Place unit tests beside the module they exercise. Use `src/tests.rs` for behavior spanning application state and configuration.
