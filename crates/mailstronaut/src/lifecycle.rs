//! One window at a time over services that can outlive it.

use std::{cell::RefCell, path::PathBuf, rc::Rc, sync::Arc};

use ashpd::desktop::background::Background;
use gpui::Styled as _;
use gpui::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Bounds, GraphicalEnvironment, Task,
    WeakEntity, WindowBounds, WindowOptions, WindowingRequest, px, size,
};
use mailstronaut_core::mailto::Mailto;
use tokio::runtime::Runtime;

use crate::{
    QuitApplication, Services,
    assistant::Prepared,
    mail_sync, reminders,
    workspace::{PendingOpen, Workspace},
};

/// What has been asked of the application since it last looked.
#[derive(Default)]
struct Requests {
    closed: bool,
    quit: bool,
    activate: bool,
    /// The leave of the desktop to take the focus.
    token: Option<String>,
    target: Option<PendingOpen>,
}

/// Lets a callback ask something of the application, which looks when it is ready.
#[derive(Clone)]
struct Bell {
    requests: Rc<RefCell<Requests>>,
    wake: async_channel::Sender<()>,
}

impl Bell {
    fn ring(&self, change: impl FnOnce(&mut Requests)) {
        change(&mut self.requests.borrow_mut());
        _ = self.wake.try_send(());
    }

    fn open(&self, target: PendingOpen) {
        self.ring(|requests| requests.target = Some(target));
    }

    /// Keep what a window could not show for the next one, unless something newer came.
    fn put_back(&self, target: Option<PendingOpen>) {
        let mut pending = self.requests.borrow_mut();
        if pending.target.is_none() {
            pending.target = target;
        }
    }
}

/// Whether the desktop lets the application go on without a window. It only asks about a sandbox.
async fn may_stay() -> bool {
    if !ashpd::is_sandboxed() {
        return true;
    }
    let answer = Background::request()
        .reason("Check for mail and show reminders while the window is closed")
        .send()
        .await
        .and_then(|request| request.response());
    // Some desktops have no opinion about it, and then nobody stops the application.
    answer.map_or_else(
        |error| !matches!(error, ashpd::Error::Response(_)),
        |answer| answer.run_in_background(),
    )
}

type Window = (AnyWindowHandle, WeakEntity<Workspace>);

/// What a window is opened with.
#[derive(Clone)]
pub struct Launch {
    pub config: Option<PathBuf>,
    pub demo: bool,
    pub runtime: Arc<Runtime>,
    pub services: Services,
    pub environment: GraphicalEnvironment,
}

impl Launch {
    fn open_window(&self, cx: &mut App) -> Task<Result<Window, &'static str>> {
        let Self {
            config,
            demo,
            runtime,
            services,
            ..
        } = self.clone();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1280.), px(840.)),
                cx,
            ))),
            app_id: Some(include_str!("../../../assets/app-id").into()),
            // The panes have the title bar. A desktop asked for one would put it above them.
            window_decorations: Some(gpui::WindowDecorations::Client),
            ..gpui::component::TitleBar::window_options()
        };
        let opening = gpui::open_window(options, cx, move |window, cx| {
            cx.new(|cx| Workspace::new(config, demo, runtime, services, window, cx))
        });
        cx.spawn(async move |cx| {
            let (window, view) = opening
                .await
                .map_err(|_| "Unable to open a Wayland window.")?;
            // The workspace has a background of its own, through which one can see.
            _ = window.update(cx, |root, _, cx| {
                if let Ok(root) = root.downcast::<gpui::base::Root>() {
                    root.update(cx, |root, _| {
                        root.style().background = Some(gpui::transparent_black().into());
                    });
                }
            });
            Ok((window, view.downgrade()))
        })
    }
}

/// Ways other programs reach this one.
pub struct Outside<Disconnected> {
    /// A second launch, which shows the window of the first.
    pub activations: async_channel::Receiver<Option<String>>,
    pub links: async_channel::Receiver<Mailto>,
    pub drafts: async_channel::Receiver<Prepared>,
    /// Resolves when the session bus closes.
    pub disconnected: Disconnected,
}

/// Open the first window, unless starting in the background, and keep going until told to
/// stop.
pub fn start(
    launch: Launch,
    background: bool,
    outside: Outside<impl Future<Output = ()> + 'static>,
    cx: &mut App,
) {
    let first = (!background).then(|| launch.open_window(cx));
    let (wake, woken) = async_channel::bounded(1);
    let bell = Bell {
        requests: Rc::default(),
        wake,
    };
    listen(outside.links, PendingOpen::Compose, &bell, cx);
    listen(outside.drafts, PendingOpen::Draft, &bell, cx);
    listen_for_activation(outside.activations, outside.disconnected, bell.clone(), cx);
    listen_without_window(&launch.services, &bell, cx);
    let quit = bell.clone();
    cx.on_action(move |_: &QuitApplication, _| quit.ring(|requests| requests.quit = true));
    let closed = bell.clone();
    cx.on_window_closed(move |cx, _| {
        if cx.windows().is_empty() {
            closed.ring(|requests| requests.closed = true);
        }
    })
    .detach();
    cx.spawn(async move |cx| {
        let mut application = Application {
            launch,
            bell,
            headless: first.is_none(),
            leaving: false,
            window: None,
        };
        if let Err(error) = application.run(first, &woken, cx).await {
            eprintln!("{error}");
        }
        cx.update(|cx| cx.quit());
    })
    .detach();
}

/// Show each thing another program sends, such as a mail link, once the window can.
fn listen<T: 'static>(
    sent: async_channel::Receiver<T>,
    open: impl Fn(T) -> PendingOpen + 'static,
    bell: &Bell,
    cx: &App,
) {
    let bell = bell.clone();
    cx.spawn(async move |_| {
        while let Ok(sent) = sent.recv().await {
            bell.open(open(sent));
        }
    })
    .detach();
}

/// Come to the front when asked, and stop if the session bus closes.
fn listen_for_activation(
    activations: async_channel::Receiver<Option<String>>,
    disconnected: impl Future<Output = ()> + 'static,
    bell: Bell,
    cx: &App,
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
                    let Ok(token) = request else { break };
                    bell.ring(|requests| {
                        requests.activate = true;
                        requests.token = token;
                    });
                }
            }
        }
    })
    .detach();
}

/// Act on clicked notifications and new mail while no window is there to do it.
fn listen_without_window(services: &Services, bell: &Bell, cx: &mut App) {
    let indexes = services.indexes.clone();
    let mail = bell.clone();
    cx.subscribe(&services.sync, move |_, event: &mail_sync::Event, cx| {
        if !cx.windows().is_empty() {
            return;
        }
        match event {
            mail_sync::Event::Open(click) => mail.open(PendingOpen::Mail(click.clone())),
            mail_sync::Event::Sync(_) => indexes.wake(),
            mail_sync::Event::Attention => {}
        }
    })
    .detach();
    let reminder = bell.clone();
    cx.subscribe(
        &services.reminders,
        move |_, event: &reminders::SessionEvent, cx| {
            if cx.windows().is_empty()
                && let reminders::SessionEvent::Open(record) = event
            {
                reminder.open(PendingOpen::Reminder(record.clone()));
            }
        },
    )
    .detach();
}

struct Application {
    launch: Launch,
    bell: Bell,
    /// Running without a connection to the display.
    headless: bool,
    /// It ends as soon as every message on its way has gone out.
    leaving: bool,
    window: Option<Window>,
}

#[expect(clippy::future_not_send, reason = "Windows belong to the main thread.")]
impl Application {
    /// Until it is time to stop.
    async fn run(
        &mut self,
        first: Option<Task<Result<Window, &'static str>>>,
        woken: &async_channel::Receiver<()>,
        cx: &mut AsyncApp,
    ) -> Result<(), &'static str> {
        if let Some(opening) = first {
            self.window = Some(opening.await?);
            cx.update(|cx| cx.activate(true));
        }
        let sends = cx.update(|cx| self.launch.services.sync.read(cx).access().sends);
        // It can go on counting; waiting for none needs this.
        sends.close();
        loop {
            tokio::select! {
                biased;
                asked = woken.recv() => if asked.is_err() { break },
                () = sends.wait(), if self.leaving => break,
            }
            let request = std::mem::take(&mut *self.bell.requests.borrow_mut());
            let empty = cx.update(|cx| cx.windows().is_empty());
            if request.quit {
                self.leaving = true;
                cx.update(|cx| {
                    for window in cx.windows() {
                        _ = window.update(cx, |_, window, _| window.remove_window());
                    }
                });
            } else if request.activate || request.target.is_some() {
                self.leaving = false;
                if empty && let Err(error) = self.reopen(request.token, cx).await {
                    eprintln!("{error}");
                    self.bell.put_back(request.target);
                    self.leave_display(cx).await?;
                    continue;
                }
                self.show(request.target, cx);
            } else if request.closed && empty {
                self.window = None;
                if self.leaving {
                    continue;
                }
                let enabled =
                    cx.update(|cx| self.launch.services.sync.read(cx).background_enabled());
                self.leaving = !enabled || self.launch.demo;
                if !self.leaving {
                    let allowed = self.launch.runtime.spawn(may_stay());
                    self.leaving = !allowed.await.unwrap_or(false);
                }
                if self.leaving {
                    continue;
                }
                self.leave_display(cx).await?;
            }
        }
        Ok(())
    }

    async fn reopen(&mut self, token: Option<String>, cx: &AsyncApp) -> Result<(), &'static str> {
        if self.headless {
            let environment = GraphicalEnvironment {
                activation_token: token,
                ..self.launch.environment.clone()
            };
            cx.update(|cx| cx.request_windowing(WindowingRequest::Windowed(environment)))
                .await
                .map_err(|_| "Unable to reconnect to the native Wayland session.")?;
            self.headless = false;
        }
        let opening = cx.update(|cx| self.launch.open_window(cx));
        self.window = Some(opening.await?);
        Ok(())
    }

    async fn leave_display(&mut self, cx: &AsyncApp) -> Result<(), &'static str> {
        if !self.headless {
            cx.update(|cx| cx.request_windowing(WindowingRequest::Headless))
                .await
                .map_err(|_| "Unable to continue without a window.")?;
            self.headless = true;
        }
        Ok(())
    }

    /// Bring the window to the front, at what was asked for.
    fn show(&self, target: Option<PendingOpen>, cx: &mut AsyncApp) {
        let Some((window, view)) = &self.window else {
            return;
        };
        _ = window.update(cx, |_, window, cx| {
            window.activate_window();
            if let (Some(target), Some(view)) = (target, view.upgrade()) {
                view.update(cx, |view, cx| view.open_pending(target, window, cx));
            }
        });
    }
}
