mod config;
mod icon;
mod idle;
mod login;

use config::Config;
use idle::{Tick, Watcher};
use std::fs::{self, File, TryLockError};
use std::process::exit;
use std::time::{Duration, Instant};
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
use tray_icon::menu::{
    CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};

const TICK: Duration = Duration::from_secs(5);
const BLOCKER_TTL_SECS: f64 = 30.0;
const PRESET_MINUTES: [u32; 6] = [1, 2, 5, 10, 15, 30];
const ID_ENABLED: &str = "enabled";
const ID_NOW: &str = "now";
const ID_LOGIN: &str = "login";
const ID_QUIT: &str = "quit";
const ID_MINUTES_PREFIX: &str = "min:";

enum UserEvent {
    Menu(MenuEvent),
    TrayClick,
}

struct Ui {
    status: MenuItem,
    enabled: CheckMenuItem,
    minutes: Vec<(u32, CheckMenuItem)>,
    login: CheckMenuItem,
}

struct App {
    config: Config,
    watcher: Watcher,
    ui: Ui,
    _tray: TrayIcon,
    started: Instant,
    blockers: Option<(f64, Vec<String>)>,
    kept_on: Vec<String>,
    error: Option<String>,
}

fn minute_options(current: u32) -> Vec<u32> {
    let mut options = PRESET_MINUTES.to_vec();
    if !options.contains(&current) {
        options.push(current);
        options.sort_unstable();
    }
    options
}

fn minutes_label(minutes: u32) -> String {
    if minutes == 1 {
        "1 minute".into()
    } else {
        format!("{minutes} minutes")
    }
}

impl App {
    fn new(config: Config) -> Result<Self, String> {
        let status = MenuItem::new("", false, None);
        let enabled = CheckMenuItem::with_id(ID_ENABLED, "Enabled", true, config.enabled, None);
        let minutes: Vec<(u32, CheckMenuItem)> = minute_options(config.minutes)
            .into_iter()
            .map(|m| {
                let id = format!("{ID_MINUTES_PREFIX}{m}");
                let item =
                    CheckMenuItem::with_id(id, minutes_label(m), true, m == config.minutes, None);
                (m, item)
            })
            .collect();
        let submenu = Submenu::new("Turn screen off after", true);
        for (_, item) in &minutes {
            submenu.append(item).map_err(|e| e.to_string())?;
        }
        let now = MenuItem::with_id(ID_NOW, "Turn screen off now", true, None);
        let login =
            CheckMenuItem::with_id(ID_LOGIN, "Open at login", true, login::is_enabled(), None);
        let quit = MenuItem::with_id(ID_QUIT, "Quit Screen Nap", true, None);
        let separator = PredefinedMenuItem::separator();

        let menu = Menu::new();
        let items: [&dyn IsMenuItem; 9] = [
            &status, &separator, &enabled, &submenu, &now, &separator, &login, &separator, &quit,
        ];
        menu.append_items(&items).map_err(|e| e.to_string())?;

        let icon =
            Icon::from_rgba(icon::rgba(), icon::SIZE, icon::SIZE).map_err(|e| e.to_string())?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("Screen Nap")
            .with_icon_templated(icon)
            .build()
            .map_err(|e| e.to_string())?;

        let app = Self {
            config,
            watcher: Watcher::new(),
            ui: Ui {
                status,
                enabled,
                minutes,
                login,
            },
            _tray: tray,
            started: Instant::now(),
            blockers: None,
            kept_on: Vec::new(),
            error: None,
        };
        app.refresh_status();
        Ok(app)
    }

    fn refresh_status(&self) {
        let text = if let Some(error) = &self.error {
            format!("Error: {error}")
        } else if !self.config.enabled {
            "Paused".to_string()
        } else if !self.kept_on.is_empty() {
            format!("Kept on by {}", self.kept_on.join(", "))
        } else {
            format!("Screen off after {} min idle", self.config.minutes)
        };
        self.ui.status.set_text(text);
    }

    fn record(&mut self, result: Result<(), String>) {
        self.error = result.err();
        self.refresh_status();
    }

    fn persist(&mut self) {
        let result = config::save(&self.config).map_err(|e| e.to_string());
        self.record(result);
    }

    fn blockers(&mut self, now: f64) -> &[String] {
        let stale = self
            .blockers
            .as_ref()
            .is_none_or(|(at, _)| now - at >= BLOCKER_TTL_SECS);
        if stale {
            self.blockers = Some((now, idle::display_blockers()));
        }
        self.blockers.as_ref().map_or(&[], |(_, names)| names)
    }

    fn on_tick(&mut self) {
        let now = self.started.elapsed().as_secs_f64();
        let threshold = f64::from(self.config.minutes) * 60.0;
        let tick = self.watcher.tick(
            now,
            idle::idle_seconds(),
            idle::display_asleep(),
            self.config.enabled,
            threshold,
        );
        match tick {
            Tick::Idle => self.kept_on.clear(),
            Tick::Due => {
                let ignore = self.config.ignore.clone();
                let holding: Vec<String> = self
                    .blockers(now)
                    .iter()
                    .filter(|name| !ignore.contains(name))
                    .cloned()
                    .collect();
                if holding.is_empty() {
                    self.kept_on.clear();
                    let result = idle::sleep_display_now();
                    self.watcher.mark_fired();
                    self.record(result);
                } else {
                    self.kept_on = holding;
                }
            }
        }
        self.refresh_status();
    }

    fn on_menu(&mut self, id: &str) {
        match id {
            ID_ENABLED => {
                self.config.enabled = !self.config.enabled;
                self.ui.enabled.set_checked(self.config.enabled);
                self.persist();
            }
            ID_NOW => self.record(idle::sleep_display_now()),
            ID_LOGIN => self.toggle_login(),
            _ => {
                if let Some(minutes) = id
                    .strip_prefix(ID_MINUTES_PREFIX)
                    .and_then(|m| m.parse::<u32>().ok())
                {
                    self.config.minutes = minutes;
                    for (m, item) in &self.ui.minutes {
                        item.set_checked(*m == minutes);
                    }
                    self.persist();
                }
            }
        }
    }

    fn toggle_login(&mut self) {
        let result = if self.ui.login.is_checked() {
            login::enable()
        } else {
            login::disable()
        };
        self.ui.login.set_checked(login::is_enabled());
        self.record(result);
    }

    fn sync_login(&self) {
        self.ui.login.set_checked(login::is_enabled());
    }
}

fn acquire_lock() -> File {
    let file = config::app_dir()
        .ok_or_else(|| "HOME is not set".to_string())
        .and_then(|dir| {
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            File::create(dir.join("screen-nap.lock")).map_err(|e| e.to_string())
        })
        .unwrap_or_else(|e| {
            eprintln!("Screen Nap cannot start: {e}");
            exit(1);
        });
    match file.try_lock() {
        Ok(()) => file,
        Err(TryLockError::WouldBlock) => {
            eprintln!("Screen Nap is already running");
            exit(0);
        }
        Err(TryLockError::Error(e)) => {
            eprintln!("Screen Nap cannot start: {e}");
            exit(1);
        }
    }
}

fn main() {
    let _lock = acquire_lock();

    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    event_loop.set_activation_policy(ActivationPolicy::Accessory);

    let proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event| {
        let _ = proxy.send_event(UserEvent::Menu(event));
    })));
    let proxy = event_loop.create_proxy();
    TrayIconEvent::set_event_handler(Some(move |event| {
        if matches!(event, TrayIconEvent::Click { .. }) {
            let _ = proxy.send_event(UserEvent::TrayClick);
        }
    }));

    let mut app: Option<App> = None;
    let mut next_tick = Instant::now() + TICK;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::WaitUntil(next_tick);
        match event {
            Event::NewEvents(StartCause::Init) => match App::new(config::load()) {
                Ok(created) => app = Some(created),
                Err(e) => {
                    eprintln!("Screen Nap cannot start: {e}");
                    exit(1);
                }
            },
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                if let Some(app) = app.as_mut() {
                    app.on_tick();
                }
                next_tick = Instant::now() + TICK;
                *control_flow = ControlFlow::WaitUntil(next_tick);
            }
            Event::UserEvent(UserEvent::Menu(event)) => {
                if event.id == ID_QUIT {
                    *control_flow = ControlFlow::Exit;
                } else if let Some(app) = app.as_mut() {
                    app.on_menu(event.id.as_ref());
                }
            }
            Event::UserEvent(UserEvent::TrayClick) => {
                if let Some(app) = app.as_ref() {
                    app.sync_login();
                }
            }
            _ => {}
        }
    });
}
