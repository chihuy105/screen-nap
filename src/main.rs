mod backlight;
mod config;
mod icon;
mod idle;
mod lid;
mod login;
mod osascript;
mod screenlock;

use backlight::{Dimmer, Step};
use config::Config;
use idle::{Response, Tick, Watcher};
use std::fs::{self, File, TryLockError};
use std::process::exit;
use std::time::{Duration, Instant};
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
use tray_icon::menu::{
    CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};

const TICK: Duration = Duration::from_secs(5);
const DIM_TICK: Duration = Duration::from_secs(1);
const CANNOT_DIM: &str = "cannot dim this display";
const BLOCKER_TTL_SECS: f64 = 30.0;
const BATTERY_TTL_SECS: f64 = 60.0;
const LID_AWAKE_NOTICE: &str = "Stays awake with lid closed";
const LID_REFUSED_NOTICE: &str = "Battery below 20%, lid sleep left on";
const LID_AUTO_OFF_NOTICE: &str = "Lid sleep restored: battery below 20%";
const PRESET_MINUTES: [u32; 6] = [1, 2, 5, 10, 15, 30];
const ID_ENABLED: &str = "enabled";
const ID_NOW: &str = "now";
const ID_LOGIN: &str = "login";
const ID_LID: &str = "lid";
const ID_SCREENLOCK: &str = "screenlock";
const ID_QUIT: &str = "quit";
const ID_MINUTES_PREFIX: &str = "min:";

enum UserEvent {
    Menu(MenuEvent),
    TrayClick,
    LidDone(osascript::Outcome),
    ScreenLockDone(osascript::Outcome),
}

struct Ui {
    status: MenuItem,
    enabled: CheckMenuItem,
    minutes: Vec<(u32, CheckMenuItem)>,
    lid: CheckMenuItem,
    screenlock: CheckMenuItem,
    login: CheckMenuItem,
}

struct App {
    config: Config,
    watcher: Watcher,
    dimmer: Dimmer,
    ui: Ui,
    _tray: TrayIcon,
    started: Instant,
    blockers: Option<(f64, Vec<String>)>,
    kept_on: Vec<String>,
    error: Option<String>,
    proxy: EventLoopProxy<UserEvent>,
    battery: Option<(f64, lid::Battery)>,
    lid_on: bool,
    lid_busy: bool,
    lid_notice: Option<String>,
    screenlock_on: bool,
    screenlock_busy: bool,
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
    fn new(config: Config, proxy: EventLoopProxy<UserEvent>) -> Result<Self, String> {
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
        let lid_on = lid::sleep_disabled().unwrap_or(false);
        let lid = CheckMenuItem::with_id(ID_LID, "Stay awake with lid closed", true, lid_on, None);
        let screenlock_on = screenlock::status().unwrap_or(false);
        let screenlock = CheckMenuItem::with_id(
            ID_SCREENLOCK,
            "Require password after screen turns off",
            true,
            screenlock_on,
            None,
        );
        let quit = MenuItem::with_id(ID_QUIT, "Quit Screen Nap", true, None);
        let separator = PredefinedMenuItem::separator();

        let menu = Menu::new();
        let items: [&dyn IsMenuItem; 12] = [
            &status,
            &separator,
            &enabled,
            &submenu,
            &now,
            &separator,
            &lid,
            &screenlock,
            &separator,
            &login,
            &separator,
            &quit,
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

        let mut app = Self {
            config,
            watcher: Watcher::new(),
            dimmer: Dimmer::default(),
            ui: Ui {
                status,
                enabled,
                minutes,
                lid,
                screenlock,
                login,
            },
            _tray: tray,
            started: Instant::now(),
            blockers: None,
            kept_on: Vec::new(),
            error: None,
            proxy,
            battery: None,
            lid_on,
            lid_busy: false,
            lid_notice: None,
            screenlock_on,
            screenlock_busy: false,
        };
        app.restore_saved();
        Ok(app)
    }

    fn refresh_status(&self) {
        let text = if let Some(error) = &self.error {
            format!("Error: {error}")
        } else if let Some(notice) = &self.lid_notice {
            notice.clone()
        } else if self.is_dimmed() {
            "Screen dimmed during remote session".to_string()
        } else if !self.config.enabled {
            "Paused".to_string()
        } else if !self.kept_on.is_empty() {
            format!("Kept on by {}", self.kept_on.join(", "))
        } else if self.lid_on {
            LID_AWAKE_NOTICE.to_string()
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
        let idle = idle::idle_seconds();
        let asleep = idle::display_asleep();
        if !asleep {
            self.step_dim(now, idle);
        }
        self.guard_lid(now);
        let threshold = f64::from(self.config.minutes) * 60.0;
        let tick = self
            .watcher
            .tick(now, idle, asleep, self.config.enabled, threshold);
        match tick {
            Tick::Idle => self.kept_on.clear(),
            Tick::Due => {
                let holders = self.blockers(now).to_vec();
                match idle::respond_when_due(&holders, &self.config.ignore) {
                    Response::Blocked(names) => self.kept_on = names,
                    Response::Dim => {
                        self.kept_on.clear();
                        let result = self.dim(now, idle);
                        self.watcher.mark_fired();
                        self.record(result);
                    }
                    Response::Sleep => {
                        self.kept_on.clear();
                        let result = idle::sleep_display_now();
                        self.watcher.mark_fired();
                        self.record(result);
                    }
                }
            }
        }
        self.refresh_status();
    }

    fn dim(&mut self, now: f64, idle: f64) -> Result<(), String> {
        let current = backlight::get()
            .filter(|_| backlight::can_change())
            .ok_or(CANNOT_DIM)?;
        let was_dimmed = self.dimmer.is_dimmed();
        let from = self.dimmer.start(now, idle, current);
        self.config.dimmed_from = Some(from);
        config::save(&self.config).map_err(|e| e.to_string())?;
        if backlight::set(0.0).is_err() {
            if !was_dimmed {
                self.dimmer.clear();
                self.config.dimmed_from = None;
                let _ = config::save(&self.config);
            }
            return Err(CANNOT_DIM.into());
        }
        Ok(())
    }

    fn step_dim(&mut self, now: f64, idle: f64) {
        let brightness = backlight::get().unwrap_or(0.0);
        match self.dimmer.step(now, idle, brightness) {
            Step::Hold => {}
            Step::Redim => {
                let result = backlight::set(0.0);
                self.record(result);
            }
            Step::Restore(value) => self.restore(value),
        }
    }

    fn restore(&mut self, value: f32) {
        match backlight::set(value) {
            Ok(()) => {
                self.dimmer.clear();
                self.config.dimmed_from = None;
                self.persist();
            }
            Err(e) => self.record(Err(e)),
        }
    }

    fn restore_saved(&mut self) {
        if let Some(from) = self.config.dimmed_from {
            self.restore(backlight::restore_target(from));
        }
        self.refresh_status();
    }

    fn restore_before_quit(&mut self) {
        if let Some(value) = self.dimmer.restore_value() {
            self.restore(value);
        }
    }

    fn is_dimmed(&self) -> bool {
        self.dimmer.is_dimmed()
    }

    fn tick_interval(&self) -> Duration {
        if self.is_dimmed() { DIM_TICK } else { TICK }
    }

    fn sleep_or_dim_now(&mut self) {
        let now = self.started.elapsed().as_secs_f64();
        let holders = idle::display_blockers();
        let result = match idle::respond_manually(&holders, &self.config.ignore) {
            Response::Dim => self.dim(now, idle::idle_seconds()),
            _ => idle::sleep_display_now(),
        };
        self.record(result);
    }

    fn on_menu(&mut self, id: &str) {
        match id {
            ID_ENABLED => {
                self.config.enabled = !self.config.enabled;
                self.ui.enabled.set_checked(self.config.enabled);
                self.persist();
            }
            ID_NOW => self.sleep_or_dim_now(),
            ID_LID => self.toggle_lid(),
            ID_SCREENLOCK => self.toggle_screenlock(),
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

    fn battery(&mut self, now: f64) -> Option<lid::Battery> {
        let stale = self
            .battery
            .as_ref()
            .is_none_or(|(at, _)| now - at >= BATTERY_TTL_SECS);
        if stale && let Ok(battery) = lid::battery() {
            self.battery = Some((now, battery));
        }
        self.battery.map(|(_, battery)| battery)
    }

    fn sync_lid(&mut self) {
        match lid::sleep_disabled() {
            Ok(on) => self.lid_on = on,
            Err(e) => self.error = Some(e),
        }
        self.ui.lid.set_checked(self.lid_on);
        self.refresh_status();
    }

    fn toggle_lid(&mut self) {
        if self.lid_busy {
            return;
        }
        let on = self.ui.lid.is_checked();
        self.lid_notice = None;
        if on {
            match lid::battery() {
                Ok(battery) if lid::may_turn_on(&battery) => {}
                Ok(_) => {
                    self.lid_notice = Some(LID_REFUSED_NOTICE.into());
                    self.sync_lid();
                    return;
                }
                Err(e) => {
                    self.sync_lid();
                    self.record(Err(e));
                    return;
                }
            }
        }
        self.lid_busy = true;
        self.spawn_job(move || UserEvent::LidDone(lid::apply(on)));
    }

    fn on_lid_done(&mut self, outcome: osascript::Outcome) {
        self.lid_busy = false;
        self.record_outcome(outcome);
        self.sync_lid();
    }

    fn spawn_job(&self, job: impl FnOnce() -> UserEvent + Send + 'static) {
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let _ = proxy.send_event(job());
        });
    }

    fn record_outcome(&mut self, outcome: osascript::Outcome) {
        match outcome {
            osascript::Outcome::Done => self.record(Ok(())),
            osascript::Outcome::Cancelled => {}
            osascript::Outcome::Failed(e) => self.record(Err(e)),
        }
    }

    fn sync_screenlock(&mut self) {
        match screenlock::status() {
            Ok(on) => self.screenlock_on = on,
            Err(e) => self.error = Some(e),
        }
        self.ui.screenlock.set_checked(self.screenlock_on);
        self.refresh_status();
    }

    fn toggle_screenlock(&mut self) {
        if self.screenlock_busy {
            return;
        }
        let on = self.ui.screenlock.is_checked();
        self.screenlock_busy = true;
        self.spawn_job(move || UserEvent::ScreenLockDone(screenlock::apply(on)));
    }

    fn on_screenlock_done(&mut self, outcome: osascript::Outcome) {
        self.screenlock_busy = false;
        self.record_outcome(outcome);
        self.sync_screenlock();
    }

    fn guard_lid(&mut self, now: f64) {
        if self.lid_busy {
            return;
        }
        let Some(battery) = self.battery(now).filter(lid::Battery::is_low) else {
            return;
        };
        let Ok(on) = lid::sleep_disabled() else {
            return;
        };
        if !lid::should_auto_off(on, &battery) {
            return;
        }
        match lid::set(false) {
            Ok(()) => {
                self.lid_notice = Some(LID_AUTO_OFF_NOTICE.into());
                self.sync_lid();
            }
            Err(e) => self.record(Err(e)),
        }
    }

    fn shutdown(&mut self) {
        self.restore_before_quit();
        if lid::sleep_disabled().unwrap_or(false) && lid::rule_allows() {
            let _ = lid::set(false);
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

    let app_proxy = event_loop.create_proxy();
    let mut app: Option<App> = None;
    let mut next_tick = Instant::now() + TICK;

    event_loop.run(move |event, _, control_flow| {
        match event {
            Event::NewEvents(StartCause::Init) => {
                match App::new(config::load(), app_proxy.clone()) {
                    Ok(created) => app = Some(created),
                    Err(e) => {
                        eprintln!("Screen Nap cannot start: {e}");
                        exit(1);
                    }
                }
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                if let Some(app) = app.as_mut() {
                    app.on_tick();
                    next_tick = Instant::now() + app.tick_interval();
                }
            }
            Event::UserEvent(UserEvent::Menu(event)) => {
                if event.id == ID_QUIT {
                    *control_flow = ControlFlow::Exit;
                    return;
                }
                if let Some(app) = app.as_mut() {
                    app.on_menu(event.id.as_ref());
                    if app.is_dimmed() {
                        next_tick = next_tick.min(Instant::now() + DIM_TICK);
                    }
                }
            }
            Event::UserEvent(UserEvent::TrayClick) => {
                if let Some(app) = app.as_mut() {
                    app.sync_login();
                    if !app.lid_busy {
                        app.sync_lid();
                    }
                    if !app.screenlock_busy {
                        app.sync_screenlock();
                    }
                }
            }
            Event::UserEvent(UserEvent::LidDone(outcome)) => {
                if let Some(app) = app.as_mut() {
                    app.on_lid_done(outcome);
                }
            }
            Event::UserEvent(UserEvent::ScreenLockDone(outcome)) => {
                if let Some(app) = app.as_mut() {
                    app.on_screenlock_done(outcome);
                }
            }
            Event::LoopDestroyed => {
                if let Some(app) = app.as_mut() {
                    app.shutdown();
                }
                return;
            }
            _ => {}
        }
        *control_flow = ControlFlow::WaitUntil(next_tick);
    });
}
