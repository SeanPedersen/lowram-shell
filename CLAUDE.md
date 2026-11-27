# lowram-shell

Low-RAM Rust replacements for GTK/Python/Qt shell components on labwc (wlroots). Goal: same UX and design, a fraction of the memory.

## Layout

- `crates/gfx` — shared software-rendering kit on `tiny-skia`: rounded shapes (`draw`), variable-font text via `ab_glyph` (`text`), SVG icons via `resvg` cached per size (`icons`), icon-theme lookup for app icons (`app_icons`, shared by dock and topbar), ARGB tray pixmaps (`icons::from_argb_bytes`).
- `crates/system-menu` — quick-settings popover (volume, Wi-Fi, Bluetooth, power mode, power actions) plus the volume OSD (replaces swayosd-server). Port of `~/.local/lib/system-menu` (GTK4 + Python).
  - `ui.rs` pure model/layout/paint/hit-test (no Wayland), `theme.rs` design tokens from the old `style.css`, `backends.rs` CLI wrappers (wpctl, nmcli, bluetoothctl, powerprofilesctl, upower, systemctl), `app.rs` Wayland + calloop, `ipc.rs` single-instance command socket (`$XDG_RUNTIME_DIR/system-menu.sock`, one line per connection: `toggle` or `volume raise|lower|mute`, empty = liveness probe), `osd.rs` pure layout/paint of the bottom-centre volume pill, `render.rs` fonts/icons loading and `--dump`, `osd.rs` transient volume OSD pill (replaces swayosd; `--volume raise|lower|mute`, `--dump-osd`).

- `crates/dock` — ironbar + dock-hotspot + dock-intellihide replacement in one process. Pinned favorites (default list in `config.rs`, override `~/.config/lowram-shell/dock-favorites`) then other running apps; running dot (brighter when focused); click focuses/cycles windows or launches, middle click launches a new instance.
  - `visibility.rs` pure intellihide state machine (always shown unless a window is maximized/fullscreen; then a 2px bottom-edge strip reveals it, hides 600 ms after the pointer leaves), `toplevels.rs`/`items.rs` wlr-foreign-toplevel windows mapped to items, `desktop.rs` .desktop lookup, `app_icons.rs` icon lookup (Papirus-Dark, hicolor, pixmaps), `ui.rs` layout/paint, `app.rs` Wayland. Icon size defaults to 52 px (tight paddings, dock height ~72 px); `icon-size = <px>` in `~/.config/lowram-shell/dock.conf` (24–128, read once at start) scales icons and dock together (`config.rs`). Only one surface exists at a time (dock or strip). `dock --dump out.png` renders offscreen.
  - Window list: hovering an item with 2+ windows for 280 ms (or moving from another item, instantly) opens a popup layer surface (`dock-windows`) above it: header "App · N windows", one row per window (icon, ellipsized title, focused = highlighted/bold, minimized = dimmed). Click focuses (un-minimizes), middle click or the × (visible on row hover) closes the window. Closes 350 ms after the pointer leaves dock and list; the dock stays revealed while the pointer is on the list. `window_list.rs` is pure layout/paint/hit-test; titles come from wlr-foreign-toplevel `Title`. No thumbnails (would need screencopy buffers = RAM). `dock --dump-windows out.png` renders it offscreen.

- `crates/topbar` — top bar replacing the lxqt-panel layout: custom text left, clock + date centered on the screen, power button right (toggles `system-menu`). One full-width `wlr-layer-shell` surface (top, exclusive zone 32); one popup layer surface at a time (month calendar on clock click, or a tray context menu), freed on close. Tray icons sit left of the power button.
  - `ui.rs` pure bar layout/paint/hit-test (the clock block is centered on the output width, so it never shifts when the text changes), `calendar.rs` pure month math (Monday first) + locale names, `calendar_ui.rs` popup layout/paint/hit-test (prev/next month, title resets to today), `clock.rs` local time via libc `strftime` (locale-aware), `bartext.rs` path/reader of `~/.cache/bartext` (written by the `bartext` shell function, which also drives the GNOME panel-note extension), `watch.rs` inotify on that file, `app.rs` Wayland + calloop, `theme.rs` tokens. `topbar --dump out.png` / `--dump-calendar out.png` render offscreen. `menu_ui.rs` pure tray-menu layout/paint/hit-test. `tray/` = StatusNotifier + dbusmenu: `bus.rs` runs zbus on a worker thread (owns `org.kde.StatusNotifierWatcher`, or joins an existing watcher as host), tracks items, fetches properties and menus, forwards clicks; `menu.rs` flattens the dbusmenu tree (pure); `mod.rs` event/command types exchanged with the main loop over a calloop channel / futures channel. Left click = `Activate`, right click (or `ItemIsMenu`) = dbusmenu popup, items without a menu get `ContextMenu`. Submenus are flattened with indentation, not nested popups.
  - Fully reactive, zero idle wakeups: inotify (`IN_CLOSE_WRITE`) for the text, a timer aligned to the minute for the clock. The calendar closes on clock click, or 500 ms after the pointer leaves bar and popup.

- `crates/settings` — settings window (replaces nm-connection-editor / blueman for everyday use): sidebar with Wi-Fi and Bluetooth pages, on/off switch, refresh/scan button, scrollable rows. A regular xdg-toplevel (server-side decorations), exits when closed. binary `lowram-settings [wifi|bluetooth]` (opened by the gear button in the system-menu power row); `lowram-settings --dump wifi|bluetooth out.png [--prompt]` renders offscreen with live state.
  - Wi-Fi: list (strongest per SSID, connected first), click connects (saved profile, open network, or inline password prompt for new secured ones; password goes via `nmcli --ask` stdin, never argv), Disconnect / Forget buttons. Bluetooth: "My devices" / "Nearby devices", click connects or pairs (pair + trust + connect), Disconnect / Remove; scans for 15 s on open and on refresh. No PIN/passkey confirmation (no BlueZ agent): such devices report an error.
  - Details: each row has a chevron button that expands an inline details panel (one open at a time, hairline + dim label / right-aligned value). Wi-Fi: security flags, signal %, band + channel, link speed, profile (saved / auto-join), IP, router, DNS (active connection via `nmcli connection show id`), BSSID, and for saved personal-security networks a "Password · Show" line (stored PSK read on demand via `nmcli -s -g 802-11-wireless-security.psk`, never polled or logged; click the key to hide, cleared on collapse or page switch; a "Copy" link puts it on the Wayland clipboard via our own `wl_data_source`, no wl-copy — it is dropped when another client takes the selection, and lost when the window closes without a clipboard manager). Bluetooth: type (BlueZ icon), status, battery, RSSI, trusted, services, address — `bluetoothctl info` is read for paired devices only (one spawn each per poll). Row subtitles summarise state · strongest security protocol · band / device type · battery. `--dump <page> out.png --expand` renders the first connected (else first) row expanded.
  - `model.rs` pure state + `Row` model (backend data -> rows with `Command`s) + password-field editing, `ui.rs` pure layout/paint/hit-test (rows painted first, opaque header/footer bands cover the overflow: no clip mask or second buffer), `wifi.rs` / `bluetooth.rs` nmcli / bluetoothctl parsers (unit-tested) + command wrappers, `cmd.rs` subprocess runner with timeouts, `app.rs` Wayland + calloop (backend calls on short-lived threads, results over a channel; 2 s poll of the visible page).

## Usage

- `system-menu --preload` start resident and hidden (login); `system-menu` toggles (starts visible if none is running).
- `system-menu --dump out.png` renders the popover offscreen at 2x for visual checks (no screenshot tool on this machine).
- `system-menu --volume raise|lower|mute` (labwc media keys in `rc.xml`): the resident instance runs wpctl (5% steps, capped at 100%, raise unmutes), then shows a click-through overlay pill for 1.5 s (second layer surface, freed on hide). Without a resident instance it only changes the volume. `--dump-osd out.png` renders the OSD offscreen.
- The surface, shm pool and icon cache exist only while visible; hiding frees them.

- `topbar` runs once per session (autostart); single-instance lock in `$XDG_RUNTIME_DIR/lowram-topbar.lock`. `bartext "text"` updates the left text immediately (inotify).

## Stack

Rust 2024, cargo workspace, `smithay-client-toolkit` 0.20 (0.21 dropped the `delegate_*` macros), `calloop`, `tiny-skia`, `ab_glyph`, `resvg` (no text/image features). No GTK. D-Bus: only `topbar` uses `zbus` (tray); other backends shell out as before.

## Measured (PSS)

Python/GTK4 system-menu: ~58 MB, Rust: ~4 MB. ironbar ~61 MB + dock-hotspot ~44 MB + dock-intellihide ~8 MB, Rust dock: ~4 MB. swayosd-server ~88 MB RSS replaced by ~0 MB extra in system-menu (resident ~3.5 MB PSS with OSD visible).

Settings window: ~6 MB PSS while open (0 when closed; not resident).

## Conventions

Pure functions where possible, early returns, named constants for design tokens, module docstrings at file top. Release profile is size-optimised (`opt-level = "s"`, LTO, `panic = "abort"`).
