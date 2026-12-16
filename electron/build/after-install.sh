#!/bin/bash
# Dieser Hook läuft nach der Installation UND nach einem Upgrade: das Pacman-Paket
# bekommt ihn für post_install (über electron-builder) und für post_upgrade (über
# die fpm-Rohoption --after-upgrade, siehe electron/package.json). electron-builder
# selbst kennt nur den Install-Hook, von einem Upgrade würde er sonst nie laufen —
# genau deshalb fehlte der Rechtsklick-Eintrag nach einem Upgrade.
# fpm reicht diese Datei unverändert durch, es stehen hier also feste Pfade statt
# electron-builder-Platzhaltern. Sie gehören zu "executableName": "horsti" und
# "productName": "Horst" in package.json — beide dort ändern und hier mitziehen.

if type update-alternatives >/dev/null 2>&1; then
    # Remove previous link if it doesn't use update-alternatives
    if [ -L '/usr/bin/horsti' -a -e '/usr/bin/horsti' -a "`readlink '/usr/bin/horsti'`" != '/etc/alternatives/horsti' ]; then
        rm -f '/usr/bin/horsti'
    fi
    update-alternatives --install '/usr/bin/horsti' 'horsti' '/opt/Horst/horsti' 100 || ln -sf '/opt/Horst/horsti' '/usr/bin/horsti'
else
    ln -sf '/opt/Horst/horsti' '/usr/bin/horsti'
fi

# Check if user namespaces are supported by the kernel and working with a quick test:
if ! { [[ -L /proc/self/ns/user ]] && unshare --user true; }; then
    # Use SUID chrome-sandbox only on systems without user namespaces:
    chmod 4755 '/opt/Horst/chrome-sandbox' || true
else
    chmod 0755 '/opt/Horst/chrome-sandbox' || true
fi

# ── Horst: Dateimanager-Eintrag „In Horst öffnen" für Ordner ─────────────────
# Horst gehört zu genau einem Projektordner. Dieser Eintrag übergibt den
# rechtsgeklickten Ordner als Argument, Horst startet darin. NoDisplay=true →
# nur im Rechtsklick-Menü, nicht in der Anwendungsliste. Muss VOR
# update-desktop-database installiert werden, damit der Menüpunkt sofort da ist.
HORST_ORDNER_DESKTOP='/opt/Horst/resources/horsti-ordner.desktop'
if [ -f "$HORST_ORDNER_DESKTOP" ]; then
    install -m 644 "$HORST_ORDNER_DESKTOP" '/usr/share/applications/horsti-ordner.desktop' || true
fi

if hash update-mime-database 2>/dev/null; then
    update-mime-database /usr/share/mime || true
fi

if hash update-desktop-database 2>/dev/null; then
    update-desktop-database /usr/share/applications || true
fi

# Install apparmor profile. (Ubuntu 24+)
# First check if the version of AppArmor running on the device supports our profile.
# This is in order to keep backwards compatibility with Ubuntu 22.04 which does not support abi/4.0.
# In that case, we just skip installing the profile since the app runs fine without it on 22.04.
#
# Those apparmor_parser flags are akin to performing a dry run of loading a profile.
# https://wiki.debian.org/AppArmor/HowToUse#Dumping_profiles
#
# Unfortunately, at the moment AppArmor doesn't have a good story for backwards compatibility.
# https://askubuntu.com/questions/1517272/writing-a-backwards-compatible-apparmor-profile
if apparmor_status --enabled > /dev/null 2>&1; then
  APPARMOR_PROFILE_SOURCE='/opt/Horst/resources/apparmor-profile'
  APPARMOR_PROFILE_TARGET='/etc/apparmor.d/horsti'
  if apparmor_parser --skip-kernel-load --debug "$APPARMOR_PROFILE_SOURCE" > /dev/null 2>&1; then
    cp -f "$APPARMOR_PROFILE_SOURCE" "$APPARMOR_PROFILE_TARGET"

    # Updating the current AppArmor profile is not possible and probably not meaningful in a chroot'ed environment.
    # Use cases are for example environments where images for clients are maintained.
    # There, AppArmor might correctly be installed, but live updating makes no sense.
    if ! { [ -x '/usr/bin/ischroot' ] && /usr/bin/ischroot; } && hash apparmor_parser 2>/dev/null; then
      # Extra flags taken from dh_apparmor:
      # > By using '-W -T' we ensure that any abstraction updates are also pulled in.
      # https://wiki.debian.org/AppArmor/Contribute/FirstTimeProfileImport
      apparmor_parser --replace --write-cache --skip-read-cache "$APPARMOR_PROFILE_TARGET"
    fi
  else
    echo "Skipping the installation of the AppArmor profile as this version of AppArmor does not seem to support the bundled profile"
  fi
fi

# ── Horst: Desktop-Sitzung vor Unterversorgung durch schwere Hintergrundlast ──
# schützen. Hintergrund: ein ungebremster Scan/eine schwere Shell-Operation kann
# CPU/Platten-I/O so weit auslasten, dass der Sitzungsstapel (D-Bus, Desktop-Shell)
# minutenlang keine Ressourcen mehr bekommt und vom System als "abgestorben"
# behandelt wird — beobachtet und diagnostiziert am 11.07.2026 (unerklärte
# Abmeldungen). CPUWeight/IOWeight sind reine RELATIVE Gewichte (Default 100,
# hier 500) — sie greifen nur bei tatsächlicher Konkurrenz um die Ressource und
# schränken im Leerlauf nichts ein. Nur setzen, wenn NICHT bereits gesetzt (weder
# von einer früheren Horst-Installation noch von woanders) — bestehende, bewusst
# gewählte Werte werden nicht überschrieben.
if hash systemctl >/dev/null 2>&1 && systemctl show session.slice >/dev/null 2>&1; then
  current_cpu=$(systemctl show session.slice -p CPUWeight --value 2>/dev/null)
  current_io=$(systemctl show session.slice -p IOWeight --value 2>/dev/null)
  if [ -z "$current_cpu" ] || [ "$current_cpu" = "[not set]" ] || \
     [ -z "$current_io" ] || [ "$current_io" = "[not set]" ]; then
    mkdir -p /etc/systemd/system/session.slice.d
    cat > /etc/systemd/system/session.slice.d/50-horst-desktop-priority.conf <<'HORSTPRIOEOF'
[Slice]
CPUWeight=500
IOWeight=500
HORSTPRIOEOF
    systemctl daemon-reload || true
    # Sofort auf eine evtl. schon laufende Sitzung anwenden, nicht erst beim naechsten Login.
    systemctl set-property --runtime session.slice CPUWeight=500 IOWeight=500 >/dev/null 2>&1 || true
  fi
fi
