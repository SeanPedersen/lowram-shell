#!/bin/sh
# Runs the login screen's compositor. greetd connects this script to the login console, which is
# visible for a moment between the login screen and the session: keep it empty and send all
# compositor output to the journal.
blank_console() { printf '\033[2J\033[3J\033[H\033[?25l'; }

blank_console
systemd-cat --identifier=lowram-greeter labwc -C /etc/lowram-greeter -S /usr/local/bin/lowram-greeter
blank_console
