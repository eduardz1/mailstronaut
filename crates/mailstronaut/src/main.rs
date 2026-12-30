//! Starts the application, or runs one of its commands.

extern crate gpui_kit as gpui;

mod account_actions;
mod accounts;
mod assets;
mod assistant;
mod attachment_portal;
mod cancellable_send;
mod civil;
mod composer;
mod config_cli;
mod config_export;
mod conversation;
mod countdown;
#[cfg(test)]
mod counts;
mod faces;
mod html_reader;
mod html_worker;
mod hues;
mod idle;
mod indexes;
mod instance;
mod languages;
mod lifecycle;
#[cfg(test)]
mod lifecycle_tests;
mod link_portal;
mod local_model;
mod look;
mod mail_notify;
mod mail_priority;
mod mail_search;
mod mail_semantic;
mod mail_sync;
mod mailbox;
mod motion;
mod notices;
mod numbers;
mod onboarding;
#[cfg(test)]
mod portal_fixture;
mod preferences;
mod read_gate;
mod reminders;
mod rules;
mod scene;
mod search_filters;
mod translation;
mod workspace;

use std::{env, path::PathBuf, process::ExitCode, sync::Arc, time::Duration};

use gpui::{
    App, AppContext as _, Entity, GraphicalEnvironment, KeyBinding, QuitMode, WindowingModes,
    WindowingRequest,
};
use mailstronaut_config::Config;
use mailstronaut_core::worker::Worker;
use tokio::{runtime::Runtime, sync::OnceCell};

/// Freed memory goes back to the system. The usual allocator keeps the many small pieces of the
/// language model's word list long after the model is gone, a few hundred megabytes in all.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

type SharedStore = Arc<OnceCell<Arc<Worker>>>;

/// What outlives a window.
#[derive(Clone)]
struct Services {
    reminders: Entity<reminders::Session>,
    sync: Entity<mail_sync::Session>,
    store: SharedStore,
    previews: attachment_portal::Previews,
    indexes: indexes::Indexes,
    desk: assistant::Desk,
    faces: faces::Faces,
}

impl Services {
    /// Work for the accounts of a configuration before any window has loaded it.
    fn configure(&self, startup: &Startup, cx: &mut App) {
        let Startup { config, owner } = startup;
        assert!(self.store.set(owner.clone()).is_ok(), "new store owner");
        let handle = Some(owner.handle());
        self.reminders.update(cx, |session, cx| {
            session.configure(config, handle.clone(), cx);
        });
        self.desk.configure(config, handle.clone());
        self.sync
            .update(cx, |session, cx| session.configure(config, handle, cx));
    }
}

gpui::actions!(
    mailstronaut,
    [
        #[derive(Eq)]
        /// Stop the application, including any background work.
        QuitApplication
    ]
);

fn main() -> ExitCode {
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    let config_cli::Launch {
        demo,
        background,
        config,
        link,
    } = match config_cli::launch(&arguments) {
        Ok(launch) => launch,
        Err(status) => return status,
    };
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    else {
        eprintln!("Unable to start mail runtime.");
        return ExitCode::FAILURE;
    };
    let runtime = Arc::new(runtime);
    // Claim the session name before creating a toolkit, window or store owner.
    // A second launch only asks the existing process to activate its window.
    let instance =
        match runtime.block_on(instance::launch(config.as_deref(), demo, background, link)) {
            Ok(Some(instance)) => instance,
            Ok(None) => return ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("{message}");
                return ExitCode::FAILURE;
            }
        };
    let result = run(&runtime, &instance, config, demo, background);
    // Keep the session name until the platform and its window-owned work stop.
    _ = runtime.block_on(instance.close());
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

/// Run the application until it is told to stop.
fn run(
    runtime: &Arc<Runtime>,
    instance: &instance::Primary,
    config: Option<PathBuf>,
    demo: bool,
    background: bool,
) -> Result<(), &'static str> {
    let mut environment = GraphicalEnvironment::detect();
    if environment
        .wayland_display
        .as_ref()
        .is_none_or(|value| value.is_empty())
    {
        return Err("Mailstronaut requires a native Wayland session (WAYLAND_DISPLAY).");
    }
    // Never fall back to X11, even when a session exports DISPLAY as well.
    environment.x11_display = None;
    let startup = background
        .then(|| runtime.block_on(Startup::load(config.clone())))
        .transpose()?;
    // Looked up now, so that no window waits for the disk.
    let installed = runtime.handle().clone();
    runtime.spawn_blocking(move || {
        _ = mailstronaut_spelling::installed();
        _ = translation::Translation::shared(&installed);
    });
    let root = data_folder();
    let faces = faces::Faces::new(
        runtime.handle().clone(),
        root.as_ref().map(|root| root.join("faces")),
    );
    let indexes = indexes::Indexes::new(runtime.clone(), root);
    let (desk, drafts) = assistant::Desk::new(runtime.clone(), indexes.clone());
    if runtime.block_on(instance.serve(desk.clone())).is_err() {
        eprintln!("Assistants cannot reach Mailstronaut.");
    }
    let outside = lifecycle::Outside {
        activations: instance.activations(),
        links: instance.links(),
        drafts,
        disconnected: instance.disconnected(),
    };
    let runtime = runtime.clone();
    gpui::platform::linux(WindowingModes::WAYLAND | WindowingModes::HEADLESS)
        .with_windowing(if background {
            WindowingRequest::Headless
        } else {
            WindowingRequest::Windowed(environment.clone())
        })
        .with_quit_mode(QuitMode::Explicit)
        .with_assets(assets::Assets)
        .run(move |cx| {
            gpui::init(cx);
            look::init(cx);
            cx.bind_keys([KeyBinding::new("ctrl-q", QuitApplication, None)]);
            let services = Services {
                reminders: cx.new(|_| reminders::Session::new(runtime.clone())),
                sync: cx.new(|_| mail_sync::Session::new(runtime.clone())),
                store: SharedStore::default(),
                previews: attachment_portal::Previews::default(),
                indexes,
                desk,
                faces,
            };
            if let Some(startup) = &startup {
                services.configure(startup, cx);
            }
            let launch = lifecycle::Launch {
                config,
                demo,
                runtime,
                services,
                environment,
            };
            lifecycle::start(launch, background, outside, cx);
        });
    Ok(())
}

/// Where mail, search indexes and pictures are kept.
fn data_folder() -> Option<PathBuf> {
    directories::BaseDirs::new()
        .map(|directories| directories.data_local_dir().join("mailstronaut"))
}

/// Open the mail on this computer, and see to what older versions did not yet write down.
async fn open_store(root: PathBuf) -> Result<Arc<Worker>, String> {
    let owner = Worker::open(root)
        .await
        .map_err(|error| error.to_string())?;
    let store = owner.handle();
    tokio::spawn(async move {
        // A few at a time, so that opening mail never waits for this.
        while matches!(store.look_for_files(10).await, Ok(true)) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // Not while somebody waits for the first window.
        tokio::time::sleep(Duration::from_mins(1)).await;
        _ = store.tidy().await;
    });
    Ok(Arc::new(owner))
}

/// What the background service needs before it can work without a window.
struct Startup {
    config: Arc<Config>,
    owner: Arc<Worker>,
}

impl Startup {
    async fn load(path: Option<PathBuf>) -> Result<Self, &'static str> {
        let path = path.ok_or("Unable to find the folder for the configuration.")?;
        let executable =
            env::current_exe().map_err(|_| "Unable to locate configuration helper.")?;
        let config = mailstronaut_config::source::load(
            path,
            &executable,
            &tokio_util::sync::CancellationToken::new(),
        )
        .await
        .map_err(|_| "Unable to read the configuration.")?
        .ok_or("Native configuration is missing.")?;
        if !config.background.enabled {
            return Err("Background operation is switched off in the configuration.");
        }
        let root = data_folder().ok_or("Unable to locate local mail storage.")?;
        let owner = open_store(root)
            .await
            .map_err(|_| "Unable to open local mail storage.")?;
        Ok(Self {
            config: Arc::new(config),
            owner,
        })
    }
}
