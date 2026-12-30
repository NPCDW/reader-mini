# reader-mini agent guidelines

## Product goals

- The reader window is the product's core feature. Keep it lightweight and unobtrusive, able to blend into the desktop like a chameleon and support discreet reading during work breaks.

## Architecture and ownership

- When implementing or changing a feature, inspect the corresponding implementation in `/root/Arke` first and use it as a reference for behavior and design.
- `src/main.rs` initializes the Tokio runtime, GPUI application, assets, and platform windowing. Keep product state and feature behavior in the application modules.
- `src/app/mod.rs` owns the shared `Library` state through `Entity<Library>` and coordinates book loading, reader lifecycle, settings, and progress.
- `src/app/views/` contains GPUI views. Views read entity state and route user actions through GPUI callbacks.
- `src/app/views/reader.rs` renders the reader header, paginated body, footer, selection labels, and custom resize handles. Mount the reader under `gpui_component::Root` for window-scoped text selection and copy.
- `src/services/` owns the remote API, keyboard binding, and ordered progress writer. Run network work asynchronously and return UI changes through GPUI entity updates.
- `src/reading/paging.rs` owns text shaping, page boundaries, and resume positions.
- `src/platform/desktop.rs` owns window lifecycle, tray setup, and OS-specific window operations. Keep platform APIs behind `cfg`-gated implementations in this module.
- `src/config.rs` owns the persisted configuration schema and theme state normalization.
- `build.rs` embeds the Windows application icon from `icons/`. Keep package assets in the root `icons/` directory.

## Library and reading behavior

- Identify books by `bookUrl` throughout shelf actions, chapter loads, and progress writes because remote shelf ordering can change between requests.
- Preserve the existing service response envelope and query encoding when changing `src/services/api.rs`.
- Persist configuration and local line progress under the system configuration directory.
- Keep progress writes ordered. Preserve the current save behavior across reader hide, close, and quit paths.
- Shape and paginate the complete chapter text using the current window size and active theme. Keep UTF-16 resume offsets and paragraph boundaries aligned with the service format.
- Adjacent reading pages share one boundary line. The current page's last line is the next page's first line.

## Reader layout and window behavior

- Keep the title bar, reading body, and footer in one vertical flex layout. The body fills the remaining height and clips to its own bounds. Keep footer controls at the bottom at every window size. Do not position the body absolutely.
- Shape and paginate chapter text to the effective client content size. Account for active client-frame insets and borders before computing line breaks and page capacity. Reflow when the window size or active theme changes.
- Render visible lines as uniquely identified selectable labels. Keep the I-beam cursor over the reading body and let window-level selection and copy actions receive unhandled key events. Constrain each label to the body width and line height, and clip text to the body bounds. Keep text clear of the window edges, resize handles, header, and footer.
- Never make the reader window always-on-top. Do not enable topmost flags or use platform APIs that pin it above other windows.
- Keep the reader window borderless with no visible native or custom frame. Keep it off the taskbar or dock on every supported platform using the platform window mechanism, including `_NET_WM_STATE_SKIP_TASKBAR` on X11. Do not draw a custom shadow. Suppress the native system shadow on every platform whose APIs support it. On Windows, use popup/tool-window styling, disable DWM non-client rendering, and apply any other supported system-shadow suppression.
- Keep window movement on the title bar. Body text supports selection without starting a window move. Keep close and page controls out of the title-bar drag region.
- Keep resize handles on all four edges and corners. On Windows, pass the current screen cursor coordinates in `WM_SYSCOMMAND` move and size messages.

## Development and verification

Rust stable and Cargo are the project build and test entry points. Run these checks before handing off a change.

```bash
cargo fmt --all -- --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --locked --release
```

Linux development builds need X11 or Wayland development libraries and fontconfig. Linux package builds use `cargo-packager`. Windows release builds run on Windows with the Windows SDK available for GPUI shader compilation.

When changing the reader layout or window interactions, validate the visible window in a Linux X11 session when available. Check a compact size near 411×454 as well as the normal size. Verify that text stays within the reading body, the footer stays at the bottom, text selection and the I-beam cursor work, the title bar moves the window, and lower and right resize handles resize it. Restore any temporary test window size after validation.

Place unit tests beside the module they exercise. Use `src/tests.rs` for behavior spanning application state and configuration.
