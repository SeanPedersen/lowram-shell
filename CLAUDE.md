# lowram-shell

Low-RAM Rust replacements for GTK/Python/Qt shell components on labwc (wlroots). Goal: same UX and design, a fraction of the memory.

## Layout

- `crates/gfx` — shared software-rendering kit on `tiny-skia`: rounded shapes (`draw`), variable-font text via `ab_glyph` (`text`), SVG icons via `resvg` cached per size (`icons`).
- `crates/system-menu` — quick-settings popover (volume, Wi-Fi, Bluetooth, power mode, power actions) plus the volume OSD (replaces swayosd-server). Port of `~/.local/lib/system-menu` (GTK4 + Python).
  - `ui.rs` pure model/layout/paint/hit-test (no Wayland), `theme.rs` design tokens from the old `style.css`, `backends.rs` CLI wrappers (wpctl, nmcli, bluetoothctl, powerprofilesctl, upower, systemctl), `app.rs` Wayland + calloop, `ipc.rs` single-instance command socket (`$XDG_RUNTIME_DIR/system-menu.sock`, one line per connection: `toggle` or `volume raise|lower|mute`, empty = liveness probe), `osd.rs` pure layout/paint of the bottom-centre volume pill, `render.rs` fonts/icons loading and `--dump`, `osd.rs` transient volume OSD pill (replaces swayosd; `--volume raise|lower|mute`, `--dump-osd`).

- `crates/dock` — ironbar + dock-hotspot + dock-intellihide replacement in one process. Pinned favorites (default list in `config.rs`, override `~/.config/lowram-shell/dock-favorites`) then other running apps; running dot (brighter when focused); click focuses/cycles windows or launches, middle click launches a new instance.
  - `visibility.rs` pure intellihide state machine (always shown unless a window is maximized/fullscreen; then a 2px bottom-edge strip reveals it, hides 600 ms after the pointer leaves), `toplevels.rs`/`items.rs` wlr-foreign-toplevel windows mapped to items, `desktop.rs` .desktop lookup, `app_icons.rs` icon lookup (Papirus-Dark, hicolor, pixmaps), `ui.rs` layout/paint, `app.rs` Wayland. Only one surface exists at a time (dock or strip). `dock --dump out.png` renders offscreen.

## Usage

- `system-menu --preload` start resident and hidden (login); `system-menu` toggles (starts visible if none is running).
- `system-menu --dump out.png` renders the popover offscreen at 2x for visual checks (no screenshot tool on this machine).
- `system-menu --volume raise|lower|mute` (labwc media keys in `rc.xml`): the resident instance runs wpctl (5% steps, capped at 100%, raise unmutes), then shows a click-through overlay pill for 1.5 s (second layer surface, freed on hide). Without a resident instance it only changes the volume. `--dump-osd out.png` renders the OSD offscreen.
- The surface, shm pool and icon cache exist only while visible; hiding frees them.

## Stack

Rust 2024, cargo workspace, `smithay-client-toolkit` 0.20 (0.21 dropped the `delegate_*` macros), `calloop`, `tiny-skia`, `ab_glyph`, `resvg` (no text/image features). No GTK, no D-Bus library (backends shell out as before).

## Measured (PSS)

Python/GTK4 system-menu: ~58 MB, Rust: ~4 MB. ironbar ~61 MB + dock-hotspot ~44 MB + dock-intellihide ~8 MB, Rust dock: ~4 MB. swayosd-server ~88 MB RSS replaced by ~0 MB extra in system-menu (resident ~3.5 MB PSS with OSD visible).

## Conventions

Pure functions where possible, early returns, named constants for design tokens, module docstrings at file top. Release profile is size-optimised (`opt-level = "s"`, LTO, `panic = "abort"`).
