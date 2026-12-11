#!/usr/bin/env bash
# Installs the login screen for greetd. Run with sudo from anywhere after `cargo build --release`.
# Without --enable the current display manager stays untouched.
set -euo pipefail

SOURCE_DIR=$(dirname "$(readlink -f "$0")")
BINARY="$SOURCE_DIR/../../target/release/lowram-greeter"
CONFIG_DIR=/etc/lowram-greeter
CACHE_DIR=/var/cache/lowram-greeter
GREETER_USER=greeter

fail() { echo "install.sh: $1" >&2; exit 1; }

[[ $EUID -eq 0 ]] || fail "run with sudo"
[[ -x $BINARY ]] || fail "build first: cargo build --release"
command -v greetd >/dev/null || fail "greetd is missing: pacman -S greetd"
command -v labwc >/dev/null || fail "labwc is missing"
id "$GREETER_USER" >/dev/null 2>&1 || fail "user '$GREETER_USER' does not exist"

# Keeps the first original next to the replaced file.
replace() {
  local source=$1 target=$2
  [[ -e $target && ! -e $target.orig ]] && cp -a "$target" "$target.orig"
  install -Dm644 "$source" "$target"
}

install -Dm755 "$BINARY" /usr/local/bin/lowram-greeter
install -Dm755 "$SOURCE_DIR/session.sh" /usr/local/bin/lowram-greeter-session
install -Dm644 "$SOURCE_DIR/rc.xml" "$CONFIG_DIR/rc.xml"
{
  layout=$(localectl status | sed -n 's/.*X11 Layout: *//p')
  variant=$(localectl status | sed -n 's/.*X11 Variant: *//p')
  echo "XKB_DEFAULT_LAYOUT=${layout:-us}"
  [[ -n $variant ]] && echo "XKB_DEFAULT_VARIANT=$variant"
  echo "XCURSOR_THEME=Adwaita"
  grep -E '^(LANG|LC_[A-Z]+)=' /etc/locale.conf || true
} > "$CONFIG_DIR/environment"
install -d -o "$GREETER_USER" -g "$GREETER_USER" "$CACHE_DIR"
# Carry over the session GDM remembered for the installing user, until the greeter has its own memory.
if [[ -n ${SUDO_USER:-} && ! -e $CACHE_DIR/state ]]; then
  session=$(sed -n 's/^Session=//p' "/var/lib/AccountsService/users/$SUDO_USER" 2>/dev/null || true)
  if [[ -n $session && -e /usr/share/wayland-sessions/$session.desktop ]]; then
    printf 'last-user=%s\nsession.%s=%s\n' "$SUDO_USER" "$SUDO_USER" "$session" > "$CACHE_DIR/state"
    chown "$GREETER_USER:$GREETER_USER" "$CACHE_DIR/state"
    echo "Preselected session for $SUDO_USER: $session"
  fi
fi
replace "$SOURCE_DIR/config.toml" /etc/greetd/config.toml
replace "$SOURCE_DIR/greetd.pam" /etc/pam.d/greetd
echo "Installed."

if [[ ${1:-} != --enable ]]; then
  echo "GDM is still active. Run again with --enable to switch from the next boot."
  exit 0
fi
systemctl disable gdm.service
systemctl enable greetd.service
echo "greetd takes over from the next boot."
echo "Way back (Ctrl+Alt+F3 console): sudo systemctl disable greetd && sudo systemctl enable gdm && reboot"
