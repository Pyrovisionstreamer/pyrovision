# Engine package removal scriptlet (deb postrm remove, rpm postun on the last erase): Arch's
# post_remove (engine/packaging/arch/pyrovision.install) minus the root auto-installer, which
# these packages don't carry. No percent sign in this file: rpm would read it as a macro. It
# deletes nothing; every printed line is a command or a # comment, so it pastes whole.
cat <<'END'
# Pyrovision is removed. The package manager does not remove the items below, and
# nothing was deleted for you. Each command removes one: run the ones you want, or
# paste them all, in your own account, without sudo.

# First quit Pyrovision (tray icon, Quit): a running app writes its settings again.
# These two do the same.
pkill -x pyrovision
pkill -x pyrovision-host
# Then stop the engine, if it still runs
systemctl --user stop pyrovision-engine.service
# The engine's start-at-login link, now pointing at nothing
rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/graphical-session.target.wants/pyrovision-engine.service"
# The app's "Start Pyrovision at login" entry
rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/pyrovision-host.desktop"
# Reports and stream markers
rm -rf "${XDG_STATE_HOME:-$HOME/.local/state}/pyrovision"
# The app window's web data
rm -rf "${XDG_DATA_HOME:-$HOME/.local/share}/app.pyrovision.host"
# The engine's pairing identity (its certificate and the paired devices) and settings,
# and the app's settings. Removing it means pairing every TV and phone again, so it
# stays unless you take the # off the next line yourself.
# rm -rf "${XDG_CONFIG_HOME:-$HOME/.config}/pyrovision"

# If you opened the firewall for Pyrovision, "sudo ufw status numbered" (Debian) or
# "sudo firewall-cmd --list-all" (Fedora) shows its rules.
END
