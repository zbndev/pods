use std::env;
use std::path::{Path, PathBuf};

use pods_core::command::{Command, NoiseTarget};
use pods_core::state::State;
use zbus::ObjectPath;
use zbus::object_server::SignalEmitter;
use zbus::{Result, interface};

use super::Commands;
use super::labels::{
    battery_summary, device_label, escape_markup, needs_attention, next_mode, scrolled_level,
};
use super::menu::MENU_PATH;

pub(super) const ITEM_PATH: &str = "/StatusNotifierItem";
/// Each `*.argb` file holds these squares in this order, network-order ARGB32, not premultiplied.
const PIXMAP_SIZES: [i32; 5] = [16, 22, 24, 32, 48];
const ARGB_BYTES: usize = 4;
const ATTENTION_ICON: &str = "battery-caution-symbolic";
const STATUS_ICON_DIR: &str = "icons/hicolor/scalable/status";
const ICON_FILES: [&str; 3] = [
    "pods-buds-symbolic.svg",
    "pods-pro-symbolic.svg",
    "pods-max-symbolic.svg",
];
const DEFAULT_DATA_DIRS: [&str; 2] = ["/usr/local/share", "/usr/share"];
type Pixmaps = Vec<(i32, i32, Vec<u8>)>;

fn has_icons(directory: &Path) -> bool {
    ICON_FILES.iter().all(|file| directory.join(file).is_file())
}

/// Candidate icon theme directories in priority order, ignoring relative XDG data entries.
fn icon_theme_candidates(
    exe: Option<&Path>,
    data_home: Option<&Path>,
    data_dirs: &[PathBuf],
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(root) = exe.and_then(Path::parent).and_then(Path::parent) {
        candidates.push(root.join("icons"));
        candidates.push(root.join("share").join(STATUS_ICON_DIR));
    }
    if let Some(data_home) = data_home {
        candidates.push(data_home.join(STATUS_ICON_DIR));
    }
    candidates.extend(
        data_dirs
            .iter()
            .filter(|directory| directory.is_absolute())
            .map(|directory| directory.join(STATUS_ICON_DIR)),
    );
    candidates
}

/// The first candidate holding every model icon and a UTF-8 path, or the empty string.
fn icon_theme_path(exe: Option<&Path>, data_home: Option<&Path>, data_dirs: &[PathBuf]) -> String {
    for candidate in icon_theme_candidates(exe, data_home, data_dirs) {
        if !has_icons(&candidate) {
            continue;
        }
        if let Some(path) = candidate.to_str() {
            return path.to_owned();
        }
        super::super::log(&format!(
            "desktop tray: IconThemePath skips non-UTF-8 icon directory {}",
            candidate.display()
        ));
    }
    String::new()
}

pub(super) fn resolve_icon_theme_path() -> String {
    let exe = match env::current_exe() {
        Ok(exe) => Some(exe),
        Err(error) => {
            super::super::log(&format!(
                "desktop tray: cannot locate executable for IconThemePath: {error}"
            ));
            None
        }
    };
    let data_home = super::xdg_home("XDG_DATA_HOME", ".local/share");
    let data_dirs: Vec<PathBuf> = match env::var_os("XDG_DATA_DIRS") {
        Some(dirs) if !dirs.is_empty() => env::split_paths(&dirs).collect(),
        _ => DEFAULT_DATA_DIRS.iter().map(PathBuf::from).collect(),
    };
    icon_theme_path(exe.as_deref(), data_home.as_deref(), &data_dirs)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Icon {
    Buds,
    Pro,
    Max,
}

impl Icon {
    fn name(self) -> &'static str {
        match self {
            Self::Buds => "pods-buds-symbolic",
            Self::Pro => "pods-pro-symbolic",
            Self::Max => "pods-max-symbolic",
        }
    }

    fn pixmaps(self) -> Pixmaps {
        // Rasterized from packaging/icons with an ink height of 18/22 of each square.
        let mut rest: &[u8] = match self {
            Self::Buds => include_bytes!("buds.argb"),
            Self::Pro => include_bytes!("pro.argb"),
            Self::Max => include_bytes!("max.argb"),
        };
        let mut pixmaps = Vec::with_capacity(PIXMAP_SIZES.len());
        for size in PIXMAP_SIZES {
            let side = usize::try_from(size).unwrap_or(0);
            let length = side.saturating_mul(side).saturating_mul(ARGB_BYTES);
            let Some((image, tail)) = rest.split_at_checked(length) else {
                break;
            };
            pixmaps.push((size, size, image.to_vec()));
            rest = tail;
        }
        pixmaps
    }
}

#[derive(Debug, Clone)]
pub(super) struct Presentation {
    status: &'static str,
    icon: Icon,
    title: String,
    battery: String,
}

impl From<&State> for Presentation {
    fn from(state: &State) -> Self {
        let battery = battery_summary(state);
        let capabilities = state.capabilities();
        let icon = if capabilities.is_headset {
            Icon::Max
        } else if capabilities.is_pro_series {
            Icon::Pro
        } else {
            Icon::Buds
        };
        let status = if !state.connected && battery.is_empty() {
            "Passive"
        } else if needs_attention(state) {
            "NeedsAttention"
        } else {
            "Active"
        };
        Self {
            status,
            icon,
            title: escape_markup(&device_label(state)),
            battery,
        }
    }
}

impl Presentation {
    pub(super) async fn announce(
        &self,
        emitter: &SignalEmitter<'_>,
        previous: &Self,
    ) -> Result<()> {
        if self.status != previous.status {
            Item::new_status(emitter, self.status).await?;
        }
        if self.icon != previous.icon {
            Item::new_icon(emitter).await?;
        }
        if self.icon != previous.icon
            || self.title != previous.title
            || self.battery != previous.battery
        {
            Item::new_tool_tip(emitter).await?;
        }
        Ok(())
    }
}

#[derive(Debug)]
pub(super) struct Item {
    presentation: Presentation,
    commands: Commands,
    icon_theme_path: String,
}

impl Item {
    pub(super) fn new(commands: Commands, state: &State, icon_theme_path: String) -> Self {
        Self {
            presentation: Presentation::from(state),
            commands,
            icon_theme_path,
        }
    }

    pub(super) fn replace(&mut self, next: Presentation) -> Presentation {
        std::mem::replace(&mut self.presentation, next)
    }
}

#[interface(name = "org.kde.StatusNotifierItem")]
#[expect(
    clippy::unused_self,
    reason = "D-Bus exposes constants and no-ops as instance members"
)]
impl Item {
    #[zbus(property(emits_changed_signal = "const"))]
    fn category(&self) -> &'static str {
        "Hardware"
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn id(&self) -> &'static str {
        "superwhisper-pods"
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn title(&self) -> &'static str {
        "Pods"
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn status(&self) -> &'static str {
        self.presentation.status
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn item_is_menu(&self) -> bool {
        true
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn menu(&self) -> Result<ObjectPath<'static>> {
        ObjectPath::try_from(MENU_PATH)
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn icon_name(&self) -> &'static str {
        self.presentation.icon.name()
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn icon_theme_path(&self) -> &str {
        &self.icon_theme_path
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn icon_pixmap(&self) -> Pixmaps {
        self.presentation.icon.pixmaps()
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn attention_icon_name(&self) -> &'static str {
        ATTENTION_ICON
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn tool_tip(&self) -> (&str, Pixmaps, &str, &str) {
        (
            self.presentation.icon.name(),
            Vec::new(),
            &self.presentation.title,
            &self.presentation.battery,
        )
    }

    fn activate(&self, x: i32, y: i32) {
        let _ = (x, y);
    }

    /// Middle click on KDE and Waybar, cycling the listening mode as the Omarchy right click does.
    fn secondary_activate(&self, x: i32, y: i32) {
        let _ = (x, y);
        if let Some(mode) = next_mode(&self.commands.state()) {
            self.commands
                .submit(Command::SetNoise(NoiseTarget::Mode(mode)));
        }
    }

    fn context_menu(&self, x: i32, y: i32) {
        let _ = (x, y);
    }

    fn scroll(&self, delta: i32, orientation: &str) {
        if let Some(level) = scrolled_level(&self.commands.state(), delta, orientation) {
            self.commands.submit(Command::SetAdaptiveLevel(level));
        }
    }

    #[zbus(signal)]
    async fn new_status(emitter: &SignalEmitter<'_>, status: &str) -> Result<()>;

    #[zbus(signal)]
    async fn new_icon(emitter: &SignalEmitter<'_>) -> Result<()>;

    #[zbus(signal)]
    async fn new_tool_tip(emitter: &SignalEmitter<'_>) -> Result<()>;
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs;
    use std::os::unix::ffi::OsStringExt;
    use std::path::{Path, PathBuf};

    use super::*;

    fn write_icons(directory: &Path, files: &[&str]) {
        fs::create_dir_all(directory).unwrap();
        for file in files {
            fs::write(
                directory.join(file),
                "<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
            )
            .unwrap();
        }
    }

    fn status_icons(root: &Path) -> PathBuf {
        root.join(STATUS_ICON_DIR)
    }

    #[test]
    fn every_mark_ships_every_size_with_nothing_left_over() {
        for (icon, bytes) in [
            (Icon::Buds, include_bytes!("buds.argb").len()),
            (Icon::Pro, include_bytes!("pro.argb").len()),
            (Icon::Max, include_bytes!("max.argb").len()),
        ] {
            let pixmaps = icon.pixmaps();
            let sizes: Vec<_> = pixmaps.iter().map(|(w, h, _)| (*w, *h)).collect();
            assert_eq!(sizes, [(16, 16), (22, 22), (24, 24), (32, 32), (48, 48)]);
            let total: usize = pixmaps.iter().map(|(_, _, data)| data.len()).sum();
            assert_eq!(total, bytes, "{icon:?} file holds exactly the listed sizes");
            for (size, _, data) in &pixmaps {
                let side = usize::try_from(*size).unwrap();
                assert_eq!(data.len(), side * side * ARGB_BYTES);
                let rows: Vec<bool> = data
                    .chunks(side * ARGB_BYTES)
                    .map(|row| row.chunks(ARGB_BYTES).any(|argb| argb[0] > 0))
                    .collect();
                assert!(
                    !rows[0] && !rows[side - 1],
                    "{icon:?} {size} px ink never touches the top or bottom edge"
                );
            }
        }
    }

    #[test]
    fn the_bundle_sibling_icons_beat_the_prefix_and_data_home() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("bundle/bin/pods");
        let sibling = temp.path().join("bundle/icons");
        let prefix = temp.path().join("bundle/share").join(STATUS_ICON_DIR);
        let data_home = temp.path().join("data");
        write_icons(&sibling, &ICON_FILES);
        write_icons(&prefix, &ICON_FILES);
        write_icons(&status_icons(&data_home), &ICON_FILES);
        assert_eq!(
            icon_theme_path(Some(&exe), Some(&data_home), &[]),
            sibling.to_str().unwrap().to_owned()
        );
    }

    #[test]
    fn the_prefix_icons_beat_data_home() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("prefix/bin/pods");
        let prefix = temp.path().join("prefix/share").join(STATUS_ICON_DIR);
        let data_home = temp.path().join("data");
        write_icons(&prefix, &ICON_FILES);
        write_icons(&status_icons(&data_home), &ICON_FILES);
        assert_eq!(
            icon_theme_path(Some(&exe), Some(&data_home), &[]),
            prefix.to_str().unwrap().to_owned()
        );
    }

    #[test]
    fn data_home_beats_data_dirs() {
        let temp = tempfile::tempdir().unwrap();
        let data_home = temp.path().join("data");
        let data_dir = temp.path().join("usr");
        write_icons(&status_icons(&data_home), &ICON_FILES);
        write_icons(&status_icons(&data_dir), &ICON_FILES);
        assert_eq!(
            icon_theme_path(None, Some(&data_home), &[data_dir]),
            status_icons(&data_home).to_str().unwrap().to_owned()
        );
    }

    #[test]
    fn a_partial_directory_is_skipped_for_a_complete_one() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("bundle/bin/pods");
        let sibling = temp.path().join("bundle/icons");
        let data_home = temp.path().join("data");
        write_icons(
            &sibling,
            &["pods-buds-symbolic.svg", "pods-pro-symbolic.svg"],
        );
        write_icons(&status_icons(&data_home), &ICON_FILES);
        assert_eq!(
            icon_theme_path(Some(&exe), Some(&data_home), &[]),
            status_icons(&data_home).to_str().unwrap().to_owned()
        );
    }

    #[test]
    fn relative_data_dirs_entries_are_ignored() {
        let temp = tempfile::tempdir().unwrap();
        let absolute = temp.path().join("usr");
        assert_eq!(
            icon_theme_candidates(
                None,
                None,
                &[PathBuf::from("relative/share"), absolute.clone()]
            ),
            vec![absolute.join(STATUS_ICON_DIR)]
        );
    }

    #[test]
    fn a_non_utf8_icon_directory_is_skipped_for_a_later_one() {
        let temp = tempfile::tempdir().unwrap();
        let bad = temp
            .path()
            .join(OsString::from_vec(vec![b'b', b'a', b'd', 0xff]));
        let good = temp.path().join("data");
        write_icons(&status_icons(&bad), &ICON_FILES);
        write_icons(&status_icons(&good), &ICON_FILES);
        assert!(bad.to_str().is_none());
        assert_eq!(
            icon_theme_path(None, Some(&bad), std::slice::from_ref(&good)),
            status_icons(&good).to_str().unwrap().to_owned()
        );
    }

    #[test]
    fn missing_icons_everywhere_give_an_empty_path() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("bundle/bin/pods");
        let data_home = temp.path().join("data");
        let data_dir = temp.path().join("usr");
        fs::create_dir_all(&data_home).unwrap();
        fs::create_dir_all(&data_dir).unwrap();
        assert_eq!(
            icon_theme_path(Some(&exe), Some(&data_home), &[data_dir]),
            String::new()
        );
    }
}
