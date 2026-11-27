# lowram-shell

Low-RAM Rust replacements for GTK/Python/Qt shell components on wlroots compositors (developed on [labwc](https://github.com/labwc/labwc)). Same look and behavior, a fraction of the memory: each component uses about 4 MB instead of 45–60 MB.

| Crate | Replaces | What it is |
|---|---|---|
| `crates/system-menu` | GTK4/Python quick-settings popover, swayosd | Volume, Wi-Fi, Bluetooth, power mode and power actions popover; volume OSD |
| `crates/dock` | ironbar + dock-hotspot + dock-intellihide | Dock with pinned favorites, running apps, intellihide and a bottom-edge hover strip |
| `crates/topbar` | lxqt-panel top bar | Custom text (left), centered clock + date with calendar popup, system tray with menus, power button |
| `crates/gfx` | | Shared software-rendering kit (tiny-skia shapes, variable-font text, SVG/PNG icons) |

Stack: Rust 2024, `smithay-client-toolkit`, `calloop`, `tiny-skia`, `ab_glyph`, `resvg`. No GTK, no GPU context.

## Build and run

```sh
cargo build --release
./target/release/system-menu --preload   # resident, hidden; run without flags to toggle
./target/release/dock                    # favorites: ~/.config/lowram-shell/dock-favorites
./target/release/topbar                  # text from ~/.cache/bartext, power button runs `system-menu`
```

Needs a compositor with `wlr-layer-shell` and `wlr-foreign-toplevel-management`, plus `wpctl`, `nmcli`, `bluetoothctl`, `powerprofilesctl`, `upower` for the system menu. See `CLAUDE.md` for architecture notes.
