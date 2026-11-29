# yakin profile: DankMaterialShell bar widget

Shows the active yakin profile as a bar pill (`yakin off`, dimmed, while the daemon is
down). Updates live from `yakin-cli watch profile`; a click runs `yakin-cli menu toggle`.
Needs `yakin-cli` on the shell's `PATH` and the daemon's socket in the same session.

Install (manual):

    cp -r dms-plugin ~/.config/DankMaterialShell/plugins/yakinProfile

Then in DMS settings, Plugins, scan for plugins, enable "yakin profile" and add it to the
bar under Widgets. Edits need `dms restart` (or toggle the plugin).
