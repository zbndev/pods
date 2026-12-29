//! Whether a Plasma panel or the Plasma system tray holds the Pods widget.

use std::collections::HashSet;
use std::env;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use rustix::fs::{Mode, OFlags, open};

use super::xdg_home;

const PLUGIN: &str = "com.superwhisper.pods";
const SYSTEM_TRAY: &str = "org.kde.plasma.systemtray";
/// Where plasmashell keeps every containment and applet of the desktop shell.
const APPLETS_FILE: &str = "plasma-org.kde.plasma.desktop-appletsrc";
/// Bounds memory when reading the Plasma desktop layout file.
const MAX_APPLETS_FILE_BYTES: u64 = 1024 * 1024;

/// An installed widget only shows in Add Widgets, so this reads what the shell actually placed.
pub(super) async fn widget_placed() -> bool {
    let kde = env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| desktop.contains("KDE"));
    let Some(path) = kde
        .then(|| xdg_home("XDG_CONFIG_HOME", ".config"))
        .flatten()
        .map(|config| config.join(APPLETS_FILE))
    else {
        return false;
    };
    tokio::task::spawn_blocking(move || read_bounded(&path).is_some_and(|text| holds_widget(&text)))
        .await
        .unwrap_or(false)
}

fn read_bounded(path: &Path) -> Option<String> {
    let descriptor = open(
        path,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
    )
    .ok()?;
    let file = File::from(descriptor);
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    file.take(MAX_APPLETS_FILE_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    (u64::try_from(text.len()).ok()? <= MAX_APPLETS_FILE_BYTES).then_some(text)
}

// Sample input: "[Containments][8][Applets][42]\nimmutability=1\nplugin=com.superwhisper.pods\n".
fn holds_widget(text: &str) -> bool {
    let tray_groups: HashSet<_> = plugin_groups(text)
        .filter(|(group, plugin)| *plugin == SYSTEM_TRAY && is_applet_group(group))
        .map(|(group, _)| group)
        .collect();
    plugin_groups(text)
        .filter(|(_, plugin)| *plugin == PLUGIN)
        .any(|(group, _)| {
            is_applet_group(group)
                || applet_parent(group).is_some_and(|parent| tray_groups.contains(parent))
        })
}

// Sample input: "[Containments][2][Applets][7]\nplugin=org.kde.plasma.systemtray\n".
fn plugin_groups(text: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut group = "";
    text.lines().map(str::trim).filter_map(move |line| {
        if line.starts_with('[') {
            group = line;
            return None;
        }
        let (key, value) = line.split_once('=')?;
        (key.trim() == "plugin").then_some((group, value.trim()))
    })
}

// Sample input: `[Containments][2][Applets][7][Applets][18]`, a Plasma 6.4+ tray child.
fn applet_parent(header: &str) -> Option<&str> {
    let (parent, applet) = header.rsplit_once("[Applets][")?;
    numeric(applet.strip_suffix(']')?).then_some(parent)
}

// Sample input: `[Containments][8][Applets][42]`, but not its `[Configuration]` subgroup.
fn is_applet_group(header: &str) -> bool {
    applet_parent(header)
        .and_then(|parent| parent.strip_prefix("[Containments]["))
        .and_then(|id| id.strip_suffix(']'))
        .is_some_and(numeric)
}

fn numeric(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::holds_widget;

    // Excerpt from Fedora 45 / Plasma 6.8.4 after enabling Pods in the System Tray.
    const PLASMA_6_TRAY: &str = "\
[Containments][2][Applets][7]
activityId=
formfactor=0
immutability=1
lastScreen=0
location=0
plugin=org.kde.plasma.systemtray
popupHeight=432
popupWidth=432
wallpaperplugin=org.kde.image

[Containments][2][Applets][7][Applets][18]
immutability=1
plugin=com.superwhisper.pods

[Containments][2][Applets][7][Applets][9]
immutability=1
plugin=org.kde.plasma.notifications
";

    #[test]
    fn panel_applet_counts() {
        let text = "[Containments][1]\nplugin=org.kde.panel\n\n\
            [Containments][1][Applets][7]\nimmutability=1\nplugin=com.superwhisper.pods\n";
        assert!(holds_widget(text));
    }

    #[test]
    fn system_tray_applet_counts() {
        let text = "[Containments][8]\nplugin=org.kde.plasma.private.systemtray\n\n\
            [Containments][8][Applets][42]\nplugin = com.superwhisper.pods\n";
        assert!(holds_widget(text));
    }

    #[test]
    fn plasma_6_nested_tray_applet_counts() {
        assert!(holds_widget(PLASMA_6_TRAY));
    }

    #[test]
    fn disabled_or_unplaced_tray_applet_does_not_count() {
        let disabled = PLASMA_6_TRAY.replace(
            "[Containments][2][Applets][7][Applets][18]\nimmutability=1\nplugin=com.superwhisper.pods\n\n",
            "",
        );
        assert!(!holds_widget(&disabled));
        let preferences_only = format!(
            "{disabled}\n[Containments][2][Applets][7][General]\nknownItems=com.superwhisper.pods\nshownItems=com.superwhisper.pods\n"
        );
        assert!(!holds_widget(&preferences_only));
    }

    #[test]
    fn unrelated_or_partial_nested_groups_do_not_count() {
        for (old, new) in [
            (
                "plugin=org.kde.plasma.systemtray",
                "plugin=org.kde.plasma.folder",
            ),
            ("plugin=org.kde.plasma.systemtray", ""),
            ("[7][Applets][18]", "[8][Applets][18]"),
            ("[7][Applets][18]", "[7][Applets][18][Configuration]"),
            ("[7][Applets][18]", "[7][Applets][18"),
            ("[7][Applets][18]", "[7][Applets][x]"),
            ("plugin=com.superwhisper.pods", "plugin=com.superwhisper"),
        ] {
            assert!(!holds_widget(&PLASMA_6_TRAY.replace(old, new)), "{new:?}");
        }
    }

    #[test]
    fn unreadable_layout_does_not_count() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(super::APPLETS_FILE);
        assert!(super::read_bounded(&path).is_none());
        assert!(super::read_bounded(dir.path()).is_none());
        let pipe = dir.path().join("pipe");
        rustix::fs::mkfifoat(rustix::fs::CWD, &pipe, super::Mode::RUSR).unwrap();
        assert!(super::read_bounded(&pipe).is_none());
        std::fs::write(&path, [0xff]).unwrap();
        assert!(super::read_bounded(&path).is_none());
        if !rustix::process::geteuid().is_root() {
            std::fs::write(&path, PLASMA_6_TRAY).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
            assert!(super::read_bounded(&path).is_none());
        }
    }

    #[test]
    fn other_groups_and_plugins_do_not_count() {
        for text in [
            "",
            "[Containments][1][Applets][7]\nplugin=org.kde.plasma.battery\n",
            "[Containments][1]\nplugin=com.superwhisper.pods\n",
            "[Containments][1][Applets][7][Configuration]\nplugin=com.superwhisper.pods\n",
            "[Containments][1][Applets][x]\nplugin=com.superwhisper.pods\n",
            "[Containments][1][Applets][7]\nextraItems=com.superwhisper.pods\n",
            "[Containments][1][Applets][7]\nplugin=com.superwhisper.pods.extra\n",
            "[Containments][1][Applets][7]\n[General]\nplugin=com.superwhisper.pods\n",
            "plugin=com.superwhisper.pods\n",
        ] {
            assert!(!holds_widget(text), "{text:?}");
        }
    }

    #[test]
    fn a_later_group_still_counts() {
        let text = "[Containments][1][Applets][3]\nplugin=org.kde.plasma.kickoff\n\
            [Containments][1][Applets][3][Configuration][General]\nfavorites=a\n\
            [Containments][1][Applets][9]\nplugin=com.superwhisper.pods\n";
        assert!(holds_widget(text));
    }

    #[test]
    fn only_a_layout_over_the_cap_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(super::APPLETS_FILE);
        let cap = usize::try_from(super::MAX_APPLETS_FILE_BYTES).unwrap();
        let mut body = format!("{PLASMA_6_TRAY}{}", " ".repeat(cap - PLASMA_6_TRAY.len()));
        std::fs::write(&path, &body).unwrap();
        assert_eq!(super::read_bounded(&path).as_ref(), Some(&body));
        body.push(' ');
        std::fs::write(&path, body).unwrap();
        assert!(super::read_bounded(&path).is_none());
    }
}
