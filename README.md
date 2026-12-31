# lowram-shell

Low-RAM Rust replacements for GTK/Python/Qt shell components on wlroots compositors (developed on [labwc](https://github.com/labwc/labwc)). Same look and behavior, a fraction of the memory: the desktop components use about 4 MB each instead of 45–60 MB.

| Crate | Replaces | What it is |
|---|---|---|
| `crates/system-menu` | GTK4/Python quick-settings popover, swayosd | Volume, Wi-Fi, Bluetooth, power mode and power actions popover; volume OSD |
| `crates/dock` | ironbar + dock-hotspot + dock-intellihide | Dock with pinned favorites, running apps, intellihide and a bottom-edge hover strip |
| `crates/topbar` | lxqt-panel top bar | Custom text (left), centered clock + date with calendar popup, system tray with menus, power button |
| `crates/notifications` | mako | Notification daemon (`org.freedesktop.Notifications`): cards top-right with icons, actions, close button, "Clear all"; hover pauses expiry |
| `crates/greeter` | GDM login screen | GNOME-style greeter for greetd: user list, password, session picker, power menu |
| `crates/lock` | GNOME lock screen | `lowram-lock`: session locker with blurred wallpaper; daemon locks on idle and suspend |
| `crates/polkit-dialog` | GNOME's / lxqt-policykit's password dialog | `lowram-polkit-dialog`: asks for your password when a program needs administrator rights; started on demand by `topbar`, which is the session's polkit agent |
| `crates/auth-ui` | | Login UI and session-lock window shared by greeter and locker |
| `crates/gfx` | | Shared software-rendering kit (tiny-skia shapes, variable-font text, SVG/PNG icons) |

Stack: Rust 2024, `smithay-client-toolkit`, `calloop`, `tiny-skia`, `ab_glyph`, `resvg`. No GTK, no GPU context.

## Install

Written for Arch-based distributions with labwc. Other wlroots compositors need `wlr-layer-shell`, `wlr-foreign-toplevel-management` and, for the lock screen, `ext-session-lock`, `ext-idle-notify` and `wlr-output-power-management`.

### 1. Dependencies

```sh
sudo pacman -S --needed rust labwc swaybg libxkbcommon adwaita-fonts adwaita-icon-theme papirus-icon-theme \
  wireplumber networkmanager bluez bluez-utils power-profiles-daemon upower polkit
```

The gear beside a saved Wi-Fi network opens its profile, including Wi-Fi security,
in `nm-connection-editor`. Install that package for the graphical editor. If it is
absent, Settings can open NetworkManager's `nmtui-edit` in a supported terminal.

### 2. Build and copy the programs

```sh
git clone https://github.com/SeanPedersen/lowram-shell.git
cd lowram-shell
cargo build --release
for program in system-menu dock topbar notifications lowram-settings lowram-lock lowram-polkit-dialog; do
  install -Dm755 target/release/$program ~/.local/bin/$program
done
install -Dm644 packaging/settings/lowram-settings.svg \
  "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps/lowram-settings.svg"
install -Dm644 packaging/settings/lowram-settings.desktop \
  "${XDG_DATA_HOME:-$HOME/.local/share}/applications/lowram-settings.desktop"
```

### 3. Check that unlocking works

Do this before enabling the lock screen. It asks for your password without locking anything and must print `password accepted`:

```sh
~/.local/bin/lowram-lock --check-password
```

### 4. Start with the session

Add to `~/.config/labwc/autostart` (stop mako first, it owns the same D-Bus name as `notifications`; and other polkit agents such as lxqt-policykit, `topbar` takes that role):

```sh
~/.local/bin/topbar &
~/.local/bin/dock &
~/.local/bin/notifications &
~/.local/bin/system-menu --preload &
~/.local/bin/lowram-lock --daemon &
```

Try the password dialog with `pkexec true`. `sudo` in a terminal keeps asking in the terminal.

### 5. Key bindings

Inside `<keyboard>` in `~/.config/labwc/rc.xml` (keep `<default />`; replace `/home/YOU`):

```xml
<keybind key="W-l" allowWhenLocked="yes">
  <action name="Execute" command="/home/YOU/.local/bin/lowram-lock" />
</keybind>
<keybind key="XF86AudioRaiseVolume">
  <action name="Execute" command="/home/YOU/.local/bin/system-menu --volume raise" />
</keybind>
<keybind key="XF86AudioLowerVolume">
  <action name="Execute" command="/home/YOU/.local/bin/system-menu --volume lower" />
</keybind>
<keybind key="XF86AudioMute">
  <action name="Execute" command="/home/YOU/.local/bin/system-menu --volume mute" />
</keybind>
```

Log out and back in. `allowWhenLocked` lets Super+L start a new locker if one ever crashes (the screen stays locked meanwhile).

### 6. Login screen (optional, replaces GDM)

```sh
sudo pacman -S --needed greetd
sudo packaging/greeter/install.sh            # installs the files, GDM stays active
sudo packaging/greeter/install.sh --enable   # greetd instead of GDM from the next boot
sudo reboot
```

The originals of `/etc/greetd/config.toml` and `/etc/pam.d/greetd` are kept as `*.orig`. The GNOME keyring unlocks with your login password. After rebuilding, run `install.sh` again.

Keyboard: Tab / Shift+Tab move between controls, arrows move in lists and menus, Enter or Space activates, Esc goes back. The session picker lists the Wayland sessions and preselects your last one.

**If the login screen fails:** switch to a console with Ctrl+Alt+F3, log in and run
`sudo systemctl disable greetd && sudo systemctl enable gdm && reboot` (the same command removes the login screen again).

Limits: Wayland sessions only, no switching users while one is logged in, no accessibility menu, no fingerprint login.

## Configuration

All files are optional and live in `~/.config/lowram-shell/`.

| File | Content |
|---|---|
| `lock.conf` | `idle.battery-seconds = 300`, `idle.ac-seconds = 0`, `lock-on-suspend = yes` (defaults; `0` = never). Restart the daemon after editing. |
| `power.conf` | Lid behaviour per power profile, written by `lowram-settings power` |
| `dock.conf` | `icon-size = 52` |
| `dock-favorites` | Pinned apps, one desktop id per line |

The top bar shows the text in `~/.cache/bartext` on its left side.

## Notes

The notification daemon is not a RAM win over mako (~3 MB PSS vs mako's shared C libraries) but matches the shell's look and interaction. The login screen peaked at 384 MB for the whole greeter user (compositor included), GDM's at 1.1 GB on the same laptop. See `CLAUDE.md` for architecture notes; every program with a UI has a `--dump` mode that renders it to a PNG.
