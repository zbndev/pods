//! Desktop tray surfaces on the daemon's session connection.

mod item;
mod labels;
mod menu;
mod plasma;

use std::collections::HashMap;
use std::env;
use std::future::{Future, poll_fn};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::time::Duration;

use pods_core::command::{Command, Outcome};
use pods_core::state::State;
use tokio::sync::{mpsc, watch};
use zbus::export::futures_core::Stream;
use zbus::{Connection, MessageStream, OwnedVariant};

use super::{both, hub::Hub, log};
use item::{ITEM_PATH, Item, Presentation};
use menu::{MENU_PATH, Menu};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const REGISTER_TIMEOUT: Duration = Duration::from_secs(2);
const SHELL: &str = "org.gnome.Shell";
const SHELL_PATH: &str = "/org/gnome/Shell";
const SHELL_EXTENSIONS: &str = "org.gnome.Shell.Extensions";
const SHELL_TIMEOUT: Duration = Duration::from_secs(2);
const EXTENSION_UUID: &str = "pods@superwhisper.com";
/// `ExtensionState.ACTIVE` in GNOME Shell 46 to 51, sent as a double.
const EXTENSION_ACTIVE: f64 = 1.0;
/// The same lifetime as the GNOME extension's error banner.
const ERROR_ROW_LIFETIME: Duration = Duration::from_secs(5);
/// Bounds queued tray outcomes so bursts cannot grow memory without limit.
const OUTCOME_QUEUE_CAPACITY: usize = 16;
/// The widget's folder under a configuration directory.
const OMARCHY_PLUGIN: &str = "omarchy/plugins/superwhisper.pods";

/// One submitted command's outcome future, owned and awaited by the tray task.
type PendingOutcome = Pin<Box<dyn Future<Output = Outcome> + Send>>;

/// Queues a command and sends its pending outcome to the tray's owned refusal task.
#[derive(Clone)]
pub(super) struct Commands {
    hub: Hub,
    outcomes: mpsc::Sender<PendingOutcome>,
}

impl std::fmt::Debug for Commands {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Commands")
            .field("hub", &self.hub)
            .finish_non_exhaustive()
    }
}

impl Commands {
    fn state(&self) -> State {
        self.hub.state()
    }

    fn submit(&self, command: Command) {
        // Hub queues synchronously with try_send, so commands keep their order before awaiting.
        let outcome = Box::pin(self.hub.submit(command));
        // Full or closed queue drops only the refusal display; the command itself is already queued.
        drop(self.outcomes.try_send(outcome));
    }
}

fn xdg_home(variable: &str, default: &str) -> Option<PathBuf> {
    env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(default)))
}

/// The Omarchy shell reads plugins under `$HOME/.config` whatever `XDG_CONFIG_HOME` says, so both places count.
fn omarchy_widget_installed(config_home: Option<&Path>, home: Option<&Path>) -> bool {
    let installed = |config: &Path| config.join(OMARCHY_PLUGIN).exists();
    config_home.is_some_and(installed) || home.is_some_and(|home| installed(&home.join(".config")))
}

async fn enabled(connection: &Connection) -> bool {
    match env::var("PODS_TRAY").as_deref() {
        Ok("0") => return false,
        Ok("1") => return true,
        _ => {}
    }
    if plasma::widget_placed().await {
        return false;
    }
    let config_home = xdg_home("XDG_CONFIG_HOME", ".config");
    let home = env::var_os("HOME").map(PathBuf::from);
    let gnome = env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| desktop.contains("GNOME"));
    let extension_path = gnome
        .then(|| {
            xdg_home("XDG_DATA_HOME", ".local/share")
                .map(|path| path.join("gnome-shell/extensions").join(EXTENSION_UUID))
        })
        .flatten();
    let Ok((omarchy, extension_installed)) = tokio::task::spawn_blocking(move || {
        (
            omarchy_widget_installed(config_home.as_deref(), home.as_deref()),
            extension_path.is_some_and(|path| path.exists()),
        )
    })
    .await
    else {
        return false;
    };
    if omarchy {
        return false;
    }
    if !gnome {
        return true;
    }
    // The shell knows whether the extension runs; its folder only says it was installed.
    match extension_active(connection).await {
        Some(active) => !active,
        None => !extension_installed,
    }
}

/// `None` when GNOME Shell does not answer in time, for example before it owns its name.
async fn extension_active(connection: &Connection) -> Option<bool> {
    let call = connection.call_method(
        Some(SHELL),
        SHELL_PATH,
        Some(SHELL_EXTENSIONS),
        "GetExtensionInfo",
        &(EXTENSION_UUID,),
    );
    let reply = tokio::time::timeout(SHELL_TIMEOUT, call).await.ok()?.ok()?;
    // Sample input: {"uuid": <"pods@superwhisper.com">, "state": <1.0>, ...}; an unknown uuid gives {}.
    let info: HashMap<String, OwnedVariant> = reply.body().deserialize().ok()?;
    let state = info
        .get("state")
        .and_then(|state| f64::try_from(&**state).ok());
    Some(state.is_some_and(|state| (state - EXTENSION_ACTIVE).abs() < f64::EPSILON))
}

pub(super) async fn serve(connection: &Connection, hub: Hub) {
    if enabled(connection).await
        && let Err(error) = run(connection, hub).await
    {
        log(&format!("desktop tray: {error}"));
    }
}

async fn run(connection: &Connection, hub: Hub) -> zbus::Result<()> {
    let icon_theme_path = tokio::task::spawn_blocking(item::resolve_icon_theme_path)
        .await
        .unwrap_or_else(|error| {
            log(&format!(
                "desktop tray: cannot resolve IconThemePath: {error}"
            ));
            String::new()
        });
    let mut updates = hub.subscribe();
    let initial = updates.borrow_and_update().clone();
    let (outcomes_tx, outcomes) = mpsc::channel(OUTCOME_QUEUE_CAPACITY);
    let commands = Commands {
        hub,
        outcomes: outcomes_tx,
    };
    let objects = connection.object_server();
    objects
        .at(MENU_PATH, Menu::new(commands.clone(), &initial))
        .await?;
    objects
        .at(ITEM_PATH, Item::new(commands, &initial, icon_theme_path))
        .await?;
    both(
        async {
            if let Err(error) = announce(connection, updates).await {
                log(&format!("desktop tray: cannot announce changes: {error}"));
            }
        },
        both(watch_host(connection), async {
            if let Err(error) = show_refusals(connection, outcomes).await {
                log(&format!("desktop tray: cannot show a refusal: {error}"));
            }
        }),
    )
    .await;
    Ok(())
}

/// Shows the last refusal as a menu row until a command succeeds or the row times out.
async fn show_refusals(
    connection: &Connection,
    mut outcomes: mpsc::Receiver<PendingOutcome>,
) -> zbus::Result<()> {
    let menu = connection
        .object_server()
        .interface::<_, Menu>(MENU_PATH)
        .await?;
    let mut showing = false;
    loop {
        let next = if showing {
            tokio::time::timeout(ERROR_ROW_LIFETIME, outcomes.recv()).await
        } else {
            Ok(outcomes.recv().await)
        };
        let report = match next {
            Ok(Some(pending)) => match pending.await {
                Outcome::Refused(error) => Some(error.message()),
                Outcome::Sent | Outcome::Confirmed => None,
            },
            Ok(None) => return Ok(()),
            Err(_) => None,
        };
        showing = report.is_some();
        let revision = menu.get_mut().await.set_error(report);
        if let Some(revision) = revision {
            Menu::layout_updated(menu.signal_emitter(), revision, 0).await?;
        }
    }
}

async fn announce(
    connection: &Connection,
    mut updates: watch::Receiver<State>,
) -> zbus::Result<()> {
    let objects = connection.object_server();
    let item = objects.interface::<_, Item>(ITEM_PATH).await?;
    let menu = objects.interface::<_, Menu>(MENU_PATH).await?;
    while updates.changed().await.is_ok() {
        let state = updates.borrow_and_update().clone();
        let next = Presentation::from(&state);
        let previous = item.get_mut().await.replace(next.clone());
        let revision = menu.get_mut().await.update(&state);
        next.announce(item.signal_emitter(), &previous).await?;
        if let Some(revision) = revision {
            Menu::layout_updated(menu.signal_emitter(), revision, 0).await?;
        }
    }
    Ok(())
}

async fn watch_host(connection: &Connection) {
    if let Err(error) = register_with_watchers(connection).await {
        log(&format!("desktop tray: cannot watch {WATCHER}: {error}"));
    }
}

async fn register_with_watchers(connection: &Connection) -> zbus::Result<()> {
    const BUS: &str = "org.freedesktop.DBus";
    const BUS_PATH: &str = "/org/freedesktop/DBus";
    // Subscribe before checking the current owner so startup cannot miss a watcher.
    let rule = format!(
        "type='signal',sender='{BUS}',path='{BUS_PATH}',interface='{BUS}',member='NameOwnerChanged',arg0='{WATCHER}'"
    );
    let mut changes = MessageStream::for_match_rule(rule.as_str(), connection, None).await?;
    let current = connection
        .call_method(Some(BUS), BUS_PATH, Some(BUS), "GetNameOwner", &(WATCHER,))
        .await;
    let mut registered: String = match current {
        Ok(reply) => reply.body().deserialize()?,
        Err(zbus::Error::FDO(error)) if matches!(*error, zbus::fdo::Error::NameHasNoOwner(_)) => {
            String::new()
        }
        Err(error) => return Err(error),
    };
    if !registered.is_empty() {
        register(connection, &registered).await;
    }
    // Sample input: ("org.kde.StatusNotifierWatcher", ":1.4", ":1.8"); an empty owner means no watcher.
    while let Some(change) = poll_fn(|cx| Pin::new(&mut changes).poll_next(cx)).await {
        let (_, _, owner): (String, String, String) = change?.body().deserialize()?;
        if owner != registered {
            if !owner.is_empty() {
                register(connection, &owner).await;
            }
            registered = owner;
        }
    }
    Ok(())
}

async fn register(connection: &Connection, owner: &str) {
    let call = connection.call_method(
        Some(owner),
        WATCHER_PATH,
        Some(WATCHER),
        "RegisterStatusNotifierItem",
        &(ITEM_PATH,),
    );
    // A watcher can exit after its owner was announced or stop responding.
    drop(tokio::time::timeout(REGISTER_TIMEOUT, call).await);
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{OMARCHY_PLUGIN, omarchy_widget_installed};

    #[test]
    fn the_widget_under_home_counts_beside_an_empty_xdg_folder() {
        let config_home = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        fs::create_dir_all(home.path().join(".config").join(OMARCHY_PLUGIN)).unwrap();
        assert!(omarchy_widget_installed(
            Some(config_home.path()),
            Some(home.path())
        ));
    }

    #[test]
    fn without_home_only_the_xdg_folder_counts() {
        let config_home = tempfile::tempdir().unwrap();
        assert!(!omarchy_widget_installed(Some(config_home.path()), None));
        fs::create_dir_all(config_home.path().join(OMARCHY_PLUGIN)).unwrap();
        assert!(omarchy_widget_installed(Some(config_home.path()), None));
    }
}
