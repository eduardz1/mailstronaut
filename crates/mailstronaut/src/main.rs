//! Native Wayland application and display-independent command entry points.

extern crate gpui_kit as gpui;

mod account_actions;
mod accounts;
mod assets;
mod assistant;
mod attachment_portal;
mod civil;
mod composer;
mod config_cli;
mod config_export;
mod conversation;
mod faces;
mod html_reader;
mod html_worker;
mod indexes;
mod instance;
mod languages;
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
mod onboarding;
#[cfg(test)]
mod portal_fixture;
mod preferences;
mod read_gate;
mod reminders;
mod search_filters;
mod translation;
mod workspace;

use std::{cell::RefCell, env, path::PathBuf, process::ExitCode, rc::Rc, sync::Arc};

use gpui::{
    AppContext as _, Bounds, GraphicalEnvironment, KeyBinding, QuitMode, WindowBounds,
    WindowOptions, WindowingModes, WindowingRequest, px, size,
};

/// Freed memory goes back to the system. The usual allocator keeps the many small pieces of the
/// language model's word list long after the model is gone, a few hundred megabytes in all.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

type SharedStore = Arc<tokio::sync::OnceCell<Arc<mailstronaut_core::worker::Worker>>>;

#[derive(Clone)]
struct Services {
    reminders: gpui::Entity<reminders::Session>,
    sync: gpui::Entity<mail_sync::Session>,
    store: SharedStore,
    previews: attachment_portal::Previews,
    indexes: indexes::Indexes,
    desk: assistant::Desk,
    faces: faces::Faces,
}

gpui::actions!(
    mailstronaut,
    [
        #[derive(Eq)]
        /// Stop the application, including any background work.
        QuitApplication
    ]
);

#[derive(Default)]
struct LifecycleRequests {
    closed: bool,
    activate: bool,
    target: Option<workspace::PendingOpen>,
}

/// The one native window and its retained root view.
type Opened = (
    gpui::AnyWindowHandle,
    gpui::WeakEntity<workspace::Workspace>,
);

type Requests = Rc<RefCell<LifecycleRequests>>;

fn wake_lifecycle(
    requests: &Requests,
    wake: &async_channel::Sender<()>,
    change: impl FnOnce(&mut LifecycleRequests),
) {
    change(&mut requests.borrow_mut());
    _ = wake.try_send(());
}

fn open_main_window(
    config: Option<PathBuf>,
    demo: bool,
    runtime: Arc<tokio::runtime::Runtime>,
    services: Services,
    cx: &mut gpui::App,
) -> gpui::Task<Result<Opened, &'static str>> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1280.), px(840.)),
            cx,
        ))),
        app_id: Some(include_str!("../../../assets/app-id").into()),
        ..gpui::component::TitleBar::window_options()
    };
    let opening = gpui::open_window(options, cx, move |window, cx| {
        cx.new(|cx| workspace::Workspace::new(config, demo, runtime, services, window, cx))
    });
    cx.spawn(async move |_| {
        let (window, view) = opening
            .await
            .map_err(|_| "Unable to open a Wayland window.")?;
        Ok((window, view.downgrade()))
    })
}

#[expect(
    clippy::too_many_lines,
    reason = "Application initialization wires its retained services and lifecycle callbacks together."
)]
fn main() -> ExitCode {
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    if arguments.as_slice() == ["--internal-project-threads"] {
        return mailstronaut_core::threads::helper::run();
    }
    let demo = arguments.as_slice() == ["--demo"];
    let background = arguments.first().is_some_and(|arg| arg == "--background");
    if !demo && let Some(status) = config_cli::dispatch(&arguments) {
        return status;
    }
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    else {
        eprintln!("Unable to start mail runtime.");
        return ExitCode::FAILURE;
    };
    let runtime = Arc::new(runtime);
    let config = config_cli::selected_path(&arguments);
    let link = config_cli::mail_link(&arguments);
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
    let mut environment = GraphicalEnvironment::detect();
    if environment
        .wayland_display
        .as_ref()
        .is_none_or(|value| value.is_empty())
    {
        eprintln!("Mailstronaut requires a native Wayland session (WAYLAND_DISPLAY).");
        _ = runtime.block_on(instance.close());
        return ExitCode::FAILURE;
    }
    // Never fall back to X11, even when a session exports DISPLAY as well.
    environment.x11_display = None;
    let startup = if background {
        let result = runtime.block_on(async {
            if ashpd::is_sandboxed() {
                return Err("Background startup is unavailable in the sandbox.");
            }
            let path = config
                .clone()
                .ok_or("Unable to locate the native configuration.")?;
            let executable =
                env::current_exe().map_err(|_| "Unable to locate configuration helper.")?;
            let declaration = mailstronaut_config::source::load(
                path,
                &executable,
                &tokio_util::sync::CancellationToken::new(),
            )
            .await
            .map_err(|_| "Unable to load native configuration.")?
            .ok_or("Native configuration is missing.")?;
            if !declaration.background.enabled {
                return Err("Background operation is disabled in the native configuration.");
            }
            let root = directories::BaseDirs::new()
                .ok_or("Unable to locate local mail storage.")?
                .data_local_dir()
                .join("mailstronaut");
            let owner = mailstronaut_core::worker::Worker::open(root)
                .await
                .map_err(|_| "Unable to open local mail storage.")?;
            Ok((Arc::new(declaration), Arc::new(owner)))
        });
        match result {
            Ok(startup) => Some(startup),
            Err(error) => {
                eprintln!("{error}");
                _ = runtime.block_on(instance.close());
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };
    let ui_runtime = runtime.clone();
    let root = directories::BaseDirs::new()
        .map(|directories| directories.data_local_dir().join("mailstronaut"));
    let faces = faces::Faces::new(
        runtime.handle().clone(),
        root.as_ref().map(|root| root.join("faces")),
    );
    let indexes = indexes::Indexes::new(runtime.clone(), root);
    let (desk, drafts) = assistant::Desk::new(runtime.clone(), indexes.clone());
    if runtime.block_on(instance.serve(desk.clone())).is_err() {
        eprintln!("Assistants cannot reach Mailstronaut.");
    }
    let activations = instance.activations();
    let links = instance.links();
    let disconnected = instance.disconnected();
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
            cx.on_action(|_: &QuitApplication, cx| cx.quit());
            let services = Services {
                reminders: cx.new(|_| reminders::Session::new(ui_runtime.clone())),
                sync: cx.new(|_| mail_sync::Session::new(ui_runtime.clone())),
                store: Arc::new(tokio::sync::OnceCell::new()),
                previews: crate::attachment_portal::Previews::default(),
                indexes: indexes.clone(),
                desk,
                faces,
            };
            if let Some((declaration, owner)) = &startup {
                assert!(services.store.set(owner.clone()).is_ok(), "new store owner");
                let handle = Some(owner.handle());
                services.reminders.update(cx, |session, cx| {
                    session.configure(declaration, handle.clone(), cx);
                });
                services.desk.configure(declaration, handle.clone());
                services
                    .sync
                    .update(cx, |session, cx| session.configure(declaration, handle, cx));
            }
            let initial = (!background).then(|| {
                open_main_window(
                    config.clone(),
                    demo,
                    ui_runtime.clone(),
                    services.clone(),
                    cx,
                )
            });
            let requests = Rc::new(RefCell::new(LifecycleRequests::default()));
            let (wake, receiver) = async_channel::bounded(1);
            listen_for(links, workspace::PendingOpen::Compose, &requests, &wake, cx);
            listen_for(drafts, workspace::PendingOpen::Draft, &requests, &wake, cx);
            let close_requests = requests.clone();
            let close_wake = wake.clone();
            cx.on_window_closed(move |cx, _| {
                if cx.windows().is_empty() {
                    wake_lifecycle(&close_requests, &close_wake, |requests| {
                        requests.closed = true;
                    });
                }
            })
            .detach();
            let sync_requests = requests.clone();
            let sync_wake = wake.clone();
            cx.subscribe(&services.sync, move |_, event: &mail_sync::Event, cx| {
                // An open window does all of this itself.
                if !cx.windows().is_empty() {
                    return;
                }
                match event {
                    mail_sync::Event::Open(click) => {
                        wake_lifecycle(&sync_requests, &sync_wake, |requests| {
                            requests.target = Some(workspace::PendingOpen::Mail(click.clone()));
                        });
                    }
                    mail_sync::Event::Sync(_) => indexes.wake(),
                }
            })
            .detach();
            let reminder_requests = requests.clone();
            let reminder_wake = wake.clone();
            cx.subscribe(
                &services.reminders,
                move |_, event: &reminders::SessionEvent, cx| {
                    if cx.windows().is_empty()
                        && let reminders::SessionEvent::Open(record) = event
                    {
                        wake_lifecycle(&reminder_requests, &reminder_wake, |requests| {
                            requests.target =
                                Some(workspace::PendingOpen::Reminder(record.clone()));
                        });
                    }
                },
            )
            .detach();
            listen_for_activation(activations, disconnected, requests.clone(), wake, cx);
            run_lifecycle(
                receiver,
                requests,
                initial,
                services,
                config,
                demo,
                ui_runtime,
                environment,
                cx,
            );
        });
    // Keep the session name until the platform and its window-owned work stop.
    _ = runtime.block_on(instance.close());
    ExitCode::SUCCESS
}

/// Show each thing another program sends, such as a mail link, once the window can.
fn listen_for<T: 'static>(
    sent: async_channel::Receiver<T>,
    open: impl Fn(T) -> workspace::PendingOpen + 'static,
    requests: &Requests,
    wake: &async_channel::Sender<()>,
    cx: &gpui::App,
) {
    let (requests, wake) = (requests.clone(), wake.clone());
    cx.spawn(async move |_| {
        while let Ok(sent) = sent.recv().await {
            wake_lifecycle(&requests, &wake, |requests| {
                requests.target = Some(open(sent));
            });
        }
    })
    .detach();
}

/// Forward passive activation on the UI thread and stop if session ownership ends.
fn listen_for_activation(
    activations: async_channel::Receiver<()>,
    disconnected: impl std::future::Future<Output = ()> + 'static,
    requests: Requests,
    wake: async_channel::Sender<()>,
    cx: &gpui::App,
) {
    let shutdown = activations.clone();
    cx.on_app_quit(move |_| {
        shutdown.close();
        std::future::ready(())
    })
    .detach();
    cx.spawn(async move |cx| {
        tokio::pin!(disconnected);
        loop {
            tokio::select! {
                () = &mut disconnected => {
                    eprintln!("The session bus closed. Mailstronaut is stopping.");
                    cx.update(|cx| cx.quit());
                    break;
                }
                request = activations.recv() => {
                    if request.is_err() { break; }
                    wake_lifecycle(&requests, &wake, |requests| requests.activate = true);
                }
            }
        }
    })
    .detach();
}

#[expect(
    clippy::too_many_arguments,
    reason = "The application lifecycle retains the existing session, display and activation inputs."
)]
fn run_lifecycle(
    receiver: async_channel::Receiver<()>,
    requests: Requests,
    initial: Option<gpui::Task<Result<Opened, &'static str>>>,
    services: Services,
    config: Option<PathBuf>,
    demo: bool,
    runtime: Arc<tokio::runtime::Runtime>,
    environment: GraphicalEnvironment,
    cx: &gpui::App,
) {
    cx.spawn(async move |cx| {
        let mut headless = initial.is_none();
        let mut current = None;
        if let Some(opening) = initial {
            match opening.await {
                Ok(opened) => {
                    current = Some(opened);
                    cx.update(|cx| cx.activate(true));
                }
                Err(error) => {
                    eprintln!("{error}");
                    cx.update(|cx| cx.quit());
                    return;
                }
            }
        }
        while receiver.recv().await.is_ok() {
            let request = std::mem::take(&mut *requests.borrow_mut());
            if request.activate || request.target.is_some() {
                let empty = cx.update(|cx| cx.windows().is_empty());
                if empty {
                    if headless {
                        let attach = cx.update(|cx| {
                            cx.request_windowing(WindowingRequest::Windowed(environment.clone()))
                        });
                        if attach.await.is_err() {
                            eprintln!("Unable to reconnect to the native Wayland session.");
                            let mut pending = requests.borrow_mut();
                            if pending.target.is_none() {
                                pending.target = request.target;
                            }
                            continue;
                        }
                        headless = false;
                    }
                    let opening = cx.update(|cx| {
                        open_main_window(
                            config.clone(),
                            demo,
                            runtime.clone(),
                            services.clone(),
                            cx,
                        )
                    });
                    let Ok(opened) = opening.await else {
                        eprintln!("Unable to reopen the native Wayland window.");
                        {
                            let mut pending = requests.borrow_mut();
                            if pending.target.is_none() {
                                pending.target = request.target;
                            }
                        }
                        let detach =
                            cx.update(|cx| cx.request_windowing(WindowingRequest::Headless));
                        if detach.await.is_err() {
                            cx.update(|cx| cx.quit());
                            break;
                        }
                        headless = true;
                        continue;
                    };
                    current = Some(opened);
                }
                if let Some((handle, view)) = &current {
                    let target = request.target;
                    _ = handle.update(cx, |_, window, cx| {
                        window.activate_window();
                        if let (Some(target), Some(view)) = (target, view.upgrade()) {
                            view.update(cx, |view, cx| view.open_notification(target, window, cx));
                        }
                    });
                }
            } else if request.closed && cx.update(|cx| cx.windows().is_empty()) {
                current = None;
                let enabled = cx.update(|cx| services.sync.read(cx).background_enabled());
                if !enabled || demo || ashpd::is_sandboxed() {
                    cx.update(|cx| cx.quit());
                    break;
                }
                if !headless {
                    let detach = cx.update(|cx| cx.request_windowing(WindowingRequest::Headless));
                    if detach.await.is_err() {
                        eprintln!("Unable to continue without the native window.");
                        cx.update(|cx| cx.quit());
                        break;
                    }
                    headless = true;
                }
            }
        }
    })
    .detach();
}

mod cancellable_send {
    // Bounded service updates must not prevent shutdown when a consumer stalls.

    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    pub async fn send<T>(sender: &mpsc::Sender<T>, value: T, cancel: &CancellationToken) -> bool {
        tokio::select! {
            biased;
            () = cancel.cancelled() => false,
            result = sender.send(value) => result.is_ok(),
        }
    }

    #[cfg(test)]
    mod tests {
        use std::time::Duration;

        use tokio::sync::mpsc;
        use tokio_util::sync::CancellationToken;

        #[tokio::test]
        async fn stalled_updates_do_not_prevent_shutdown() {
            let (sender, mut receiver) = mpsc::channel(1);
            let cancel = CancellationToken::new();
            assert!(super::send(&sender, 1, &cancel).await);
            let pending = tokio::spawn({
                let sender = sender.clone();
                let cancel = cancel.clone();
                async move { super::send(&sender, 2, &cancel).await }
            });
            tokio::task::yield_now().await;
            assert!(
                !pending.is_finished(),
                "the full channel applies backpressure"
            );
            cancel.cancel();
            assert!(
                !tokio::time::timeout(Duration::from_secs(1), pending)
                    .await
                    .expect("shutdown must not hang")
                    .expect("task")
            );
            assert_eq!(receiver.recv().await, Some(1));
            assert!(receiver.try_recv().is_err());
            assert!(!super::send(&sender, 3, &cancel).await);
        }

        #[tokio::test]
        async fn closed_consumer_stops_the_service() {
            let (sender, receiver) = mpsc::channel(1);
            drop(receiver);
            assert!(!super::send(&sender, 1, &CancellationToken::new()).await);
        }
    }
}
