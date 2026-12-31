//! Uses the application in a real window with a large mailbox, counts what it does for each thing,
//! and fails if that is more than `speed/limits.rs` allows. `checks/speed.sh` gives it a desktop.
#![expect(
    clippy::future_not_send,
    reason = "Windows live on the one thread of the interface."
)]

use std::{
    cell::RefCell,
    fs,
    num::NonZeroU32,
    path::Path,
    process::Command,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Entity, Keystroke, MouseMoveEvent,
    PlatformInput, ScrollDelta, ScrollEvent, Window, WindowingModes, point, px,
};
use mailstronaut_config::Config;
use mailstronaut_core::{
    store::{
        Store, flags,
        mailbox::{Flags, Membership},
    },
    threads::Groups,
    worker::Worker,
};

use super::Workspace;
use crate::counts::{self, Count, Counts};
use limits::{IDLE, LIMITS, MEMORY, ROWS_AT_ONCE, ROWS_IN_MEMORY};

mod limits;

const MESSAGES: u32 = 2000;
/// When the last of them came.
const NEWEST: i64 = 1_790_000_000;

/// Longer than a scroll bar takes to go.
const REST: Duration = Duration::from_millis(2800);

fn letter(number: u32) -> Vec<u8> {
    use std::fmt::Write as _;
    let sender = number % 40;
    let subject = if number.is_multiple_of(50) {
        "About the budget"
    } else {
        "Synthetic letter"
    };
    let mut text = format!(
        "From: Sender {sender} <sender{sender}@example.test>\r\nTo: Robin <a@example.test>\r\n\
         Subject: {subject} {number}\r\nMessage-ID: <{number}@example.test>\r\n\
         Content-Type: text/html; charset=utf-8\r\n\r\n<h1>Letter {number}</h1>"
    );
    for part in 0..60 {
        _ = write!(
            text,
            "<p>Paragraph {part} of ordinary words, <b>some</b> of them <i>marked</i>, to have \
             something to lay out that is longer than the window.</p>"
        );
    }
    text.into_bytes()
}

fn configuration() -> Config {
    let config = serde_json::from_value(serde_json::json!({
        "schemaVersion": 1, "sync": {"automatic": false}, "notifications": {"enabled": false},
        "timeZone": "UTC",
        "accounts": [{"id": "a", "provider": "icloud", "address": "a@example.test",
            "displayName": "A", "userName": "a", "auth": {"kind": "password", "secretRef": "a"}}]
    }));
    config.expect("synthetic configuration")
}

fn fill(root: &Path) {
    let mut store = Store::open(root).expect("synthetic store");
    store.ensure_account("a").expect("account");
    // As the first connection does. Without it no message can be marked as read.
    let context = flags::context(&configuration().accounts[0]).expect("context");
    store.bind_mailbox_context("a", &context).expect("server");
    let folder = store.ensure_folder("a", "INBOX", true).expect("inbox").id;
    let validity = NonZeroU32::MIN;
    store.select_folder("a", folder, validity).expect("select");
    for number in 1..=MESSAGES {
        let place = Membership {
            folder,
            uid_validity: validity,
            uid: NonZeroU32::new(number).expect("UID"),
            flags: Flags::default(),
        };
        let received = NEWEST - i64::from(MESSAGES - number) * 1800;
        store
            .cache_message("a", place, received, None, &letter(number))
            .expect("letter");
    }
    // The program that finds conversations is the application, which these tests are not.
    let snapshot = store.conversation_snapshot("a").expect("snapshot");
    let snapshot = snapshot.expect("new mail");
    let groups = snapshot.messages.iter().map(|message| vec![message.id]);
    let groups = Groups {
        groups: groups.collect(),
    };
    store
        .commit_conversations(&snapshot, &groups)
        .expect("conversations");
}

/// Seconds of work that the thread of the window has done.
fn worked() -> f64 {
    let times = fs::read_to_string("/proc/thread-self/schedstat").expect("times of this thread");
    let done = times.split_whitespace().next().expect("time at work");
    Duration::from_nanos(done.parse().expect("nanoseconds")).as_secs_f64()
}

/// Seconds of work and pauses of all threads.
fn everywhere() -> (f64, u64) {
    let tasks = fs::read_dir("/proc/self/task").expect("threads");
    tasks.flatten().fold((0., 0), |(work, pauses), task| {
        let times = fs::read_to_string(task.path().join("schedstat")).unwrap_or_default();
        let done = times.split_whitespace().next().and_then(|n| n.parse().ok());
        let work = work + Duration::from_nanos(done.unwrap_or(0)).as_secs_f64();
        let status = fs::read_to_string(task.path().join("status")).unwrap_or_default();
        let slept = status.lines().find(|line| line.starts_with("voluntary"));
        let slept = slept.and_then(|line| line.split_whitespace().nth(1)?.parse::<u64>().ok());
        (work, pauses + slept.unwrap_or(0))
    })
}

/// Memory of our own, in MiB: without the programs and files that are only mapped.
fn memory() -> u64 {
    let status = fs::read_to_string("/proc/self/status").expect("own status");
    let line = status.lines().find(|line| line.starts_with("RssAnon"));
    let size = line.and_then(|line| line.split_whitespace().nth(1)?.parse::<u64>().ok());
    size.expect("memory in use") / 1024
}

/// The time that a fixed piece of work takes here and now, to measure other work with.
fn yardstick() -> f64 {
    let mut least = f64::MAX;
    for _ in 0..5 {
        let began = worked();
        let mut numbers: Vec<u64> = (0..200_000u64)
            .map(|number| number.wrapping_mul(0x9e37_79b9_7f4a_7c15))
            .collect();
        numbers.sort_unstable();
        std::hint::black_box(&numbers);
        least = least.min(worked() - began);
    }
    least
}

struct Visit {
    cx: AsyncApp,
    window: AnyWindowHandle,
    workspace: Entity<Workspace>,
    yardstick: f64,
    before: (Counts, f64),
    problems: Vec<String>,
}

impl Visit {
    fn update<T>(
        &mut self,
        act: impl FnOnce(&mut Workspace, &mut Window, &mut gpui::Context<Workspace>) -> T,
    ) -> T {
        let workspace = self.workspace.clone();
        self.with(|window, cx| workspace.update(cx, |this, cx| act(this, window, cx)))
    }

    fn with<T>(&mut self, act: impl FnOnce(&mut Window, &mut App) -> T) -> T {
        self.window
            .update(&mut self.cx, |_, window, cx| act(window, cx))
            .expect("the window")
    }

    fn keys(&mut self, keys: &'static str) {
        self.with(|window, cx| {
            for key in keys.split(' ') {
                window.dispatch_keystroke(Keystroke::parse(key).expect("key"), cx);
            }
        });
    }

    fn point(&mut self, x: f32, y: f32) {
        let position = point(px(x), px(y));
        self.with(|window, cx| {
            let moved = MouseMoveEvent {
                position,
                ..MouseMoveEvent::default()
            };
            window.dispatch_event(PlatformInput::MouseMove(moved), cx);
        });
    }

    fn scroll(&mut self, x: f32, y: f32, down: f32) {
        self.with(|window, cx| {
            let turned = ScrollEvent {
                position: point(px(x), px(y)),
                delta: ScrollDelta::Pixels(point(px(0.), px(-down))),
                ..ScrollEvent::default()
            };
            window.dispatch_event(PlatformInput::Scroll(turned), cx);
        });
    }

    async fn pause(&self, time: Duration) {
        self.cx.background_executor().timer(time).await;
    }

    /// Until it has been drawn again, or there was nothing to draw.
    async fn drawn(&self) {
        let before = counts::all()[Count::Frame as usize];
        let began = Instant::now();
        while counts::all()[Count::Frame as usize] == before
            && began.elapsed() < Duration::from_millis(100)
        {
            self.pause(Duration::from_millis(2)).await;
        }
    }

    /// Until this is so and nothing has happened since for a while.
    async fn rest(
        &mut self,
        step: &str,
        ready: impl Fn(&Workspace, &App) -> bool,
    ) -> Result<(), String> {
        let began = Instant::now();
        // The caret of a field goes on blinking, for which only what is around it is drawn.
        let blinking = matches!(step, "search" | "begin to write" | "write");
        let count = || {
            let mut counts = counts::all();
            if blinking {
                counts[Count::Frame as usize] = 0;
                counts[Count::Head as usize] = 0;
            }
            counts
        };
        let (mut seen, mut since) = (count(), Instant::now());
        loop {
            self.pause(Duration::from_millis(20)).await;
            let now = count();
            if now != seen {
                (seen, since) = (now, Instant::now());
            }
            let ready = self
                .workspace
                .read_with(&self.cx, |this, cx| ready(this, cx));
            if ready && since.elapsed() > REST {
                break;
            }
            if began.elapsed() > Duration::from_mins(1) {
                let state = if ready { "never rests" } else { "is not done" };
                let status = self
                    .workspace
                    .read_with(&self.cx, |this, _| this.status.clone());
                return Err(format!("{step}: the window {state}, {seen:?} {status}"));
            }
        }
        self.compare(step);
        Ok(())
    }

    fn compare(&mut self, step: &str) {
        let (before, began) = self.before;
        let mut spent = counts::all();
        for (spent, before) in spent.iter_mut().zip(before) {
            *spent -= before;
        }
        let work = (worked() - began) / self.yardstick;
        println!("    ({step:?}, {spent:?}, {work:.1}),");
        let limit = LIMITS.iter().find(|limit| limit.0 == step);
        let (_, allowed, most) = limit.expect("a limit for each step");
        for ((name, spent), allowed) in limits::NAMES.iter().zip(spent).zip(allowed) {
            if spent > *allowed {
                self.problems.push(format!(
                    "{step}: {spent} {name}, and at most {allowed} are allowed"
                ));
            }
        }
        let lists = spent[Count::List as usize].max(1);
        let rows = spent[Count::Row as usize] / lists;
        if rows > ROWS_AT_ONCE {
            self.problems.push(format!(
                "{step}: {rows} rows for a drawing of the list, and at most {ROWS_AT_ONCE} are allowed"
            ));
        }
        // A build for debugging does everything slowly, but not equally so.
        if work > *most && !cfg!(debug_assertions) {
            self.problems.push(format!(
                "{step}: work for {work:.1} yardsticks, and at most {most} are allowed"
            ));
        }
        self.before = (counts::all(), worked());
    }

    async fn use_everything(&mut self) -> Result<(), String> {
        self.rest("start", |this, cx| {
            let searchable = this.words.as_ref().is_some_and(|words| words.queued() == 0);
            searchable && !this.list.read(cx).delegate().items.is_empty()
        })
        .await?;
        let rows = self.update(|this, _, cx| this.list.read(cx).delegate().items.len());
        println!("    rows in memory: {rows}");
        if rows > ROWS_IN_MEMORY {
            self.problems.push(format!(
                "start: {rows} rows in memory, and at most {ROWS_IN_MEMORY} are allowed"
            ));
        }
        for _ in 0..40 {
            self.scroll(700., 500., 60.);
            self.drawn().await;
        }
        self.rest("scroll the list", |_, _| true).await?;
        for line in 0..20u8 {
            self.point(700., f32::from(line).mul_add(25., 200.));
            self.drawn().await;
        }
        self.rest("point at rows", |_, _| true).await?;
        self.keys("ctrl-l");
        for _ in 0..20 {
            self.keys("down");
            self.drawn().await;
        }
        self.rest("choose rows", |_, _| true).await?;
        self.keys("enter");
        self.rest("open a message", |this, _| this.open.message.is_some())
            .await?;
        for _ in 0..40 {
            self.scroll(1000., 500., 60.);
            self.drawn().await;
        }
        self.rest("scroll a message", |_, _| true).await?;
        self.keys("alt-down");
        self.rest("open the next one", |this, _| this.open.message.is_some())
            .await?;
        for size in ["900x840", "1280x840"] {
            let mode = ["output", "HEADLESS-1", "mode", size];
            let done = Command::new("swaymsg").args(mode).output();
            assert!(done.expect("the compositor").status.success());
            self.pause(Duration::from_millis(600)).await;
        }
        self.rest("change the window", |_, _| true).await?;
        self.keys("escape");
        self.rest("close it", |this, _| this.open.row.is_none())
            .await?;
        self.keys("ctrl-k b u d g e t");
        self.rest("search", |this, _| {
            this.query == "budget" && this.found.contains("40")
        })
        .await?;
        self.keys("escape");
        self.rest("leave the search", |this, _| this.query.is_empty())
            .await?;
        self.keys("ctrl-n");
        self.rest("begin to write", |_, _| true).await?;
        for _ in 0..40 {
            self.keys("w");
            self.drawn().await;
        }
        self.rest("write", |_, _| true).await?;
        self.keys("ctrl-1");
        self.rest("go back to the inbox", |_, _| true).await?;
        Ok(())
    }

    /// With nothing to do there are no frames, no questions and next to no work.
    async fn idle(&mut self) {
        let (before, began) = (counts::all(), everywhere());
        self.pause(Duration::from_secs(5)).await;
        let (after, end) = (counts::all(), everywhere());
        let work = (end.0 - began.0) * 1000. / 5.;
        let pauses = end.1.saturating_sub(began.1) / 5;
        println!("    idle: {work:.2} ms of work and {pauses} pauses of threads in a second");
        if before != after {
            self.problems
                .push(format!("idle: {before:?} became {after:?}"));
        }
        if work > IDLE.0 || pauses > IDLE.1 {
            self.problems.push(format!(
                "idle: {work:.2} ms of work and {pauses} pauses in a second, and at most {} and {} are allowed",
                IDLE.0, IDLE.1
            ));
        }
    }

    /// Reading more messages does not take more memory.
    async fn read_many(&mut self) {
        self.keys("ctrl-l down enter");
        let mut held = [0; 3];
        for held in &mut held {
            for way in ["alt-down", "alt-up"] {
                for _ in 0..30 {
                    self.keys(way);
                    self.pause(Duration::from_millis(60)).await;
                }
            }
            self.pause(REST).await;
            *held = memory();
        }
        println!("    memory after 60, 120 and 180 messages: {held:?} MiB");
        let grown = held[2].saturating_sub(held[0]);
        if held[2] > MEMORY.0 || grown > MEMORY.1 {
            self.problems.push(format!(
                "memory: {} MiB, {grown} more than before, and at most {} and {} are allowed",
                held[2], MEMORY.0, MEMORY.1
            ));
        }
    }
}

/// Everything that outlives a window, without a way to any server.
fn services(
    runtime: &Arc<tokio::runtime::Runtime>,
    owner: Worker,
    root: &Path,
    cx: &mut App,
) -> crate::Services {
    let indexes = crate::indexes::Indexes::new(runtime.clone(), Some(root.to_owned()));
    let (desk, _) = crate::assistant::Desk::new(runtime.clone(), indexes.clone());
    let store = crate::SharedStore::default();
    assert!(store.set(Arc::new(owner)).is_ok());
    crate::Services {
        reminders: cx.new(|_| crate::reminders::Session::new(runtime.clone())),
        sync: cx.new(|_| crate::mail_sync::Session::new(runtime.clone())),
        store,
        previews: crate::attachment_portal::Previews::default(),
        indexes,
        desk,
        faces: crate::faces::Faces::new(runtime.handle().clone(), None),
    }
}

/// Go through everything, and return what cost too much.
async fn visit(
    cx: AsyncApp,
    runtime: Arc<tokio::runtime::Runtime>,
    owner: Worker,
    root: &Path,
) -> Vec<String> {
    let yardstick = yardstick();
    println!("    a yardstick is {:.1} ms", yardstick * 1000.);
    let before = (counts::all(), worked());
    let opening = cx.update(|cx| {
        let services = services(&runtime, owner, root, cx);
        let options = gpui::WindowOptions {
            app_id: Some(include_str!("../../../../assets/app-id").into()),
            ..gpui::component::TitleBar::window_options()
        };
        gpui::open_window(options, cx, |window, cx| {
            cx.new(|cx| Workspace::new(None, false, runtime, services, window, cx))
        })
    });
    let (window, workspace) = opening.await.expect("a window");
    let mut visit = Visit {
        cx: cx.clone(),
        window,
        workspace,
        yardstick,
        before,
        problems: Vec::new(),
    };
    visit.update(|this, window, cx| this.adopt_made_up(configuration(), window, cx));
    if let Err(problem) = visit.use_everything().await {
        visit.problems.push(problem);
        return visit.problems;
    }
    visit.idle().await;
    visit.read_many().await;
    visit.problems
}

#[test]
#[ignore = "needs the desktop of checks/speed.sh"]
fn nothing_costs_more_than_it_may() {
    let root = std::env::var_os("MAILSTRONAUT_SPEED_ROOT").expect("an empty folder");
    let root = Path::new(&root).to_owned();
    fill(&root);
    let runtime = Arc::new(tokio::runtime::Runtime::new().expect("runtime"));
    let owner = runtime.block_on(async {
        let owner = Worker::open(root.clone()).await.expect("store");
        let count = || counts::add(Count::Statement);
        owner.handle().trace(count).await.expect("trace");
        owner
    });
    let problems = Rc::new(RefCell::new(vec!["the application ended".to_owned()]));
    let result = problems.clone();
    gpui::platform::linux(WindowingModes::WAYLAND)
        .with_assets(crate::assets::Assets)
        .run(move |cx| {
            gpui::init(cx);
            crate::look::init(cx);
            crate::keymap::init(cx);
            cx.spawn(async move |cx| {
                *result.borrow_mut() = visit(cx.clone(), runtime, owner, &root).await;
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    let problems = problems.take().join("\n");
    assert!(
        problems.is_empty(),
        "This takes more than workspace/speed/limits.rs allows:\n{problems}"
    );
}
