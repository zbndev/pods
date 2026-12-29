//! The tray gate against the Plasma widget: placed on a panel it replaces the tray, merely installed it does not.

#[cfg(test)]
#[expect(dead_code, reason = "each suite uses only part of the shared fixture")]
mod support;

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Duration;

    use rustix::fs::{CWD, Mode, mkfifoat};
    use tokio::runtime::Builder as Runtime;

    use super::support::HANG_LIMIT;
    use super::support::bus::owned_connection;
    use super::support::rig::Rig;
    use super::support::tray::{ITEM_PATH, watcher};

    const APPLETS_FILE: &str = "plasma-org.kde.plasma.desktop-appletsrc";
    const QUIET_WINDOW: Duration = Duration::from_millis(300);
    const PLACED: &str = "[Containments][1][Applets][7]\nplugin=com.superwhisper.pods\n";
    const TRAY_WIDGET: &str = "\
[Containments][2][Applets][7]
plugin=org.kde.plasma.systemtray

[Containments][2][Applets][7][Applets][18]
immutability=1
plugin=com.superwhisper.pods
";
    /// Only the applet's Configuration subgroup names the plugin, so nothing is placed.
    const SUBGROUP_ONLY: &str =
        "[Containments][1][Applets][7][Configuration]\nplugin=com.superwhisper.pods\n";
    const OTHER_WIDGET: &str = "[Containments][1][Applets][7]\nplugin=org.kde.plasma.battery\n";
    /// One byte over the largest layout the daemon accepts.
    const OVERSIZED_BYTES: usize = 1024 * 1024 + 1;

    #[test]
    fn placed_plasma_widget_replaces_the_tray() {
        let runtime = Runtime::new_current_thread().enable_all().build().unwrap();
        let oversized = format!("{PLACED}{}", " ".repeat(OVERSIZED_BYTES - PLACED.len()));
        for (desktop, applets, tray) in [
            ("KDE", Some(PLACED), false),
            ("KDE", Some(TRAY_WIDGET), false),
            ("KDE", Some(SUBGROUP_ONLY), true),
            ("KDE", Some(OTHER_WIDGET), true),
            ("KDE", Some(oversized.as_str()), true),
            // Opening a pipe nobody writes to must not hang the tray.
            ("KDE", None, true),
            ("Hyprland", Some(PLACED), true),
        ] {
            let mut rig = Rig::new();
            let config = rig.session().config_home();
            fs::create_dir_all(&config).unwrap();
            let layout = config.join(APPLETS_FILE);
            match applets {
                Some(text) => fs::write(layout, text).unwrap(),
                None => mkfifoat(CWD, layout, Mode::RUSR | Mode::WUSR).unwrap(),
            }
            let applets = applets.map(str::trim_end);
            rig.prepare(move |command| {
                command.env("XDG_CURRENT_DESKTOP", desktop);
            });
            let address = rig.session_bus().to_owned();
            let (_watcher, mut requests) = runtime.block_on(watcher(&address));
            rig.start();
            runtime.block_on(async {
                let _bus = owned_connection(&address, rig.daemon()).await;
                if tray {
                    let requested = tokio::time::timeout(HANG_LIMIT, requests.recv()).await;
                    let path = requested.unwrap();
                    assert_eq!(path.as_deref(), Some(ITEM_PATH), "{desktop} {applets:?}");
                } else {
                    let requested = tokio::time::timeout(QUIET_WINDOW, requests.recv()).await;
                    assert!(requested.is_err(), "{desktop} {applets:?}: {requested:?}");
                }
            });
            rig.finish();
        }
    }
}
