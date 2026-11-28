#!/usr/bin/env bash
# Copyright (C) 2026 Bruno Macherel
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Installs vcam for the current user (no sudo), from an unpacked release folder.
#
#   ./install.sh              install or upgrade: ~/.local/opt/vcam-<version>, linked as ~/.local/bin/vcam
#   ./install.sh --service    same, and start vcam at login (systemd user service)
#   ./install.sh --uninstall  remove vcam, its link and its service (keeps settings in ~/.config/vcam)
#
# Upgrading: run the install.sh of the new release; the link moves to the new version and a
# running service is restarted. Older versions stay in ~/.local/opt until you delete them.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
opt="$HOME/.local/opt"
bin="$HOME/.local/bin"
units="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
link="$bin/vcam"
unit="$units/vcam.service"

say() { printf '%s\n' "$*"; }
warn() { printf 'warning: %s\n' "$*" >&2; }
have_systemd() { command -v systemctl >/dev/null && systemctl --user show-environment >/dev/null 2>&1; }

uninstall() {
    if have_systemd && [[ -f "$unit" ]]; then
        systemctl --user disable --now vcam.service >/dev/null 2>&1 || true
        rm -f "$unit"
        systemctl --user daemon-reload
        say "removed the vcam service"
    fi
    if [[ -L "$link" ]]; then
        rm -f "$link"
        say "removed $link"
    fi
    shopt -s nullglob
    for d in "$opt"/vcam-*/; do
        rm -rf "$d"
        say "removed $d"
    done
    say "vcam is uninstalled. Your settings are still in ${XDG_CONFIG_HOME:-$HOME/.config}/vcam (delete it to reset)."
}

service=0
case "${1:-}" in
    "") ;;
    --service) service=1 ;;
    --uninstall) uninstall; exit 0 ;;
    -h|--help) sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) say "unknown option: $1 (see --help)"; exit 2 ;;
esac

[[ -x "$here/vcam" && -d "$here/lib" && -d "$here/models" ]] || {
    say "run this script from an unpacked vcam release folder (it needs vcam, lib/ and models/ next to it)"
    exit 1
}
version="$("$here/vcam" --version | awk '{print $2}')"
target="$opt/vcam-$version"

# 1. Copy the release folder (unless we're running from the installed copy already).
mkdir -p "$opt" "$bin"
if [[ "$(readlink -f "$here")" != "$(readlink -f "$target" 2>/dev/null || true)" ]]; then
    rm -rf "$target.new"
    cp -a "$here" "$target.new"
    rm -rf "$target"
    mv "$target.new" "$target"
fi
ln -sfn "$target/vcam" "$link"
say "installed vcam $version in $target"
say "  command: $link"
case ":$PATH:" in
    *":$bin:"*) ;;
    *) warn "$bin is not in your PATH yet: log out and back in (Ubuntu's ~/.profile adds it), or run $link" ;;
esac

# 2. The service.
if (( service )); then
    if ! have_systemd; then
        warn "systemd user services aren't available here: start vcam yourself (run: vcam)"
    else
        mkdir -p "$units"
        install -m 644 "$here/vcam.service" "$unit"
        systemctl --user daemon-reload
        if pgrep -u "$USER" -x vcam >/dev/null && ! systemctl --user is-active --quiet vcam.service; then
            warn "a vcam started by hand is running: stop it (Ctrl+C) so the service can use the camera"
            systemctl --user enable vcam.service >/dev/null
            say "vcam will start at login; start it now with: systemctl --user start vcam"
        else
            systemctl --user enable vcam.service >/dev/null
            systemctl --user restart vcam.service
            say "vcam service enabled and started (it will also start at login)"
            say "  log:  journalctl --user -u vcam -f"
        fi
    fi
elif have_systemd && systemctl --user is-active --quiet vcam.service 2>/dev/null; then
    # Upgrade with the service already set up: run the new version.
    [[ -f "$unit" ]] && install -m 644 "$here/vcam.service" "$unit" && systemctl --user daemon-reload
    systemctl --user restart vcam.service
    say "restarted the vcam service with version $version"
fi

# 3. Things vcam needs from the system.
if ! grep -q '^v4l2loopback ' /proc/modules 2>/dev/null; then
    warn "the v4l2loopback module isn't loaded, so there is no virtual camera yet. See README.txt, step 1:"
    say  '  sudo modprobe v4l2loopback devices=1 video_nr=10 card_label="VCam" exclusive_caps=1'
fi
command -v ffmpeg >/dev/null || say "note: video backgrounds need ffmpeg (sudo apt install ffmpeg); images and GIFs work without it"
say "web UI (while vcam runs): http://127.0.0.1:8137/"
