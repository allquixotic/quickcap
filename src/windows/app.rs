use super::{
    audio,
    capture::{self, Target},
    paths, recording,
    shell::{self, Event, Shell},
};
use crate::{
    config::{COUNTDOWNS, Config, FRAME_RATES, Input, LIMITS, QUALITIES, Recording},
    geometry::Rect,
    state::{Phase, VideoAction},
};
use anyhow::Result;
use slint::{
    ComponentHandle,
    winit_030::{
        WinitWindowAccessor,
        winit::{event::WindowEvent, window::WindowLevel},
    },
};
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

slint::slint! {
    import { Button, CheckBox, ComboBox, VerticalBox, Palette } from "std-widgets.slint";

    component Label inherits Text {
        color: #46586a;
        font-size: 13px;
        vertical-alignment: center;
    }

    component Shortcut inherits Rectangle {
        in property <string> label;
        in property <string> shortcut;
        in property <bool> enabled;
        in property <bool> primary: false;
        callback clicked();
        accessible-role: button;
        accessible-label: root.label + " " + root.shortcut;
        accessible-enabled: root.enabled;
        accessible-action-default => { if root.enabled { root.clicked(); } }
        background: !enabled ? #edf0f3 : primary ?
            (hit.pressed ? #0c456e : hit.has-hover ? #14649c : #125587) :
            (hit.pressed ? #dae6ed : hit.has-hover ? #eaf3fa : #ffffff);
        border-radius: 7px;
        border-width: focus.has-focus ? 2px : 1px;
        border-color: focus.has-focus ? #e19325 : primary && enabled ? #125587 : #d3dce4;
        horizontal-stretch: 1;
        VerticalLayout {
            alignment: center;
            spacing: 3px;
            Text {
                text: root.label;
                font-weight: 600;
                font-size: root.primary ? 16px : 13px;
                color: !root.enabled ? #748393 : root.primary ? white : #162e42;
                horizontal-alignment: center;
            }
            Text {
                text: root.shortcut;
                color: !root.enabled ? #748393 : root.primary ? #d6ebfc : #53677a;
                font-size: 12px;
                horizontal-alignment: center;
                overflow: elide;
            }
        }
        focus := FocusScope {
            enabled: root.enabled;
            key-pressed(event) => {
                if event.text == Key.Return || event.text == " " {
                    root.clicked();
                    return accept;
                }
                return reject;
            }
        }
        hit := TouchArea {
            enabled: root.enabled;
            mouse-cursor: pointer;
            clicked => { root.clicked(); }
        }
    }

    export component Controls inherits Window {
        title: "quickcap";
        width: 596px;
        height: 548px;
        background: #f4f7fa;
        in property <string> status;
        in property <[string]> bindings;
        in property <bool> busy;
        in property <bool> recording;
        in property <bool> can-stop;
        in property <string> clock;
        in property <[string]> devices;
        in-out property <int> input-index;
        in-out property <int> limit-index;
        in-out property <int> rate-index;
        in-out property <int> delay-index;
        in-out property <int> quality-index;
        in-out property <bool> system-audio;
        in-out property <bool> cursor;
        callback action(int);
        callback changed-settings();
        callback refresh();
        init => { Palette.color-scheme = ColorScheme.light; }
        VerticalLayout {
            padding: 18px;
            spacing: 10px;
            HorizontalLayout {
                height: 34px;
                spacing: 10px;
                Rectangle {
                    width: 30px; height: 30px; y: 2px;
                    background: #125587; border-radius: 8px;
                    Rectangle { width: 14px; height: 14px; border-radius: 7px; background: white; }
                }
                Text { text: "quickcap"; font-size: 23px; font-weight: 700; color: #162e42; vertical-alignment: center; }
                Rectangle { horizontal-stretch: 1; }
                Button { text: "Open captures"; clicked => { root.action(101); } }
            }
            HorizontalLayout {
                height: 22px;
                Text { text: "Record screen"; font-size: 16px; font-weight: 600; color: #162e42; vertical-alignment: center; }
                Label { text: "MP4  ·  H.264" + (root.input-index > 0 || root.system-audio ? "  +  AAC" : "  ·  Silent"); horizontal-alignment: right; }
            }
            if !root.busy: HorizontalLayout {
                height: 66px;
                spacing: 8px;
                for item[i] in ["Desktop", "Region", "Window"]: Shortcut {
                    primary: true; enabled: true;
                    label: item; shortcut: root.bindings[4+i];
                    clicked => { root.action(4+i); }
                }
            }
            if root.busy: Rectangle {
                height: 66px;
                background: #ffeded;
                border-radius: 7px;
                HorizontalLayout {
                    padding: 14px;
                    spacing: 14px;
                    Rectangle { width: 12px; height: 12px; y: 13px; border-radius: 6px; background: #ba2836; }
                    Text { text: root.clock; color: #92242c; font-size: 20px; font-weight: 600; vertical-alignment: center; }
                    Rectangle { horizontal-stretch: 1; }
                    if root.can-stop: Button {
                        text: root.recording ? "Stop and save" : "Cancel";
                        clicked => { root.action(104); }
                    }
                }
            }
            Rectangle {
                height: 178px;
                background: #ffffff; border-width: 1px; border-color: #d8e1e9; border-radius: 8px;
                VerticalLayout {
                    padding: 12px;
                    spacing: 8px;
                    HorizontalLayout {
                        spacing: 10px;
                        VerticalLayout {
                            spacing: 4px;
                            Label { text: "Size limit"; }
                            ComboBox { min-width: 0px; model: ["720p", "1080p"]; current-index <=> root.limit-index; enabled: !root.busy; selected => { root.changed-settings(); } }
                        }
                        VerticalLayout {
                            spacing: 4px;
                            Label { text: "Frame rate"; }
                            ComboBox { min-width: 0px; model: ["10 fps", "15 fps", "20 fps", "30 fps"]; current-index <=> root.rate-index; enabled: !root.busy; selected => { root.changed-settings(); } }
                        }
                        VerticalLayout {
                            spacing: 4px;
                            Label { text: "Quality"; }
                            ComboBox { min-width: 0px; model: ["Compact", "Balanced", "Detail"]; current-index <=> root.quality-index; enabled: !root.busy; selected => { root.changed-settings(); } }
                        }
                        VerticalLayout {
                            spacing: 4px;
                            Label { text: "Countdown"; }
                            ComboBox { min-width: 0px; model: ["Off", "3 seconds", "5 seconds", "10 seconds"]; current-index <=> root.delay-index; enabled: !root.busy; selected => { root.changed-settings(); } }
                        }
                    }
                    HorizontalLayout {
                        spacing: 8px;
                        Label { text: "Audio input"; }
                        ComboBox {
                            min-width: 0px;
                            model: root.devices;
                            current-index <=> root.input-index;
                            enabled: !root.busy;
                            selected => { root.changed-settings(); }
                        }
                        Button { text: "Refresh"; enabled: !root.busy; clicked => { root.refresh(); } }
                    }
                    HorizontalLayout {
                        spacing: 26px;
                        CheckBox { text: "System audio"; checked <=> root.system-audio; enabled: !root.busy; toggled => { root.changed-settings(); } }
                        CheckBox { text: "Show cursor"; checked <=> root.cursor; enabled: !root.busy; toggled => { root.changed-settings(); } }
                        Rectangle { horizontal-stretch: 1; }
                    }
                }
            }
            Text { text: "Screenshot"; height: 22px; font-weight: 600; font-size: 16px; color: #162e42; vertical-alignment: center; }
            HorizontalLayout {
                height: 54px;
                spacing: 8px;
                for item[i] in ["Copy desktop", "Desktop JPEG", "Copy region", "Region JPEG"]: Shortcut {
                    enabled: !root.busy; label: item; shortcut: root.bindings[i];
                    clicked => { root.action(i); }
                }
            }
            Label { text: root.status; wrap: word-wrap; overflow: elide; vertical-stretch: 1; min-height: 0px; }
            HorizontalLayout {
                height: 32px;
                spacing: 8px;
                Button { text: "Show config.json"; clicked => { root.action(102); } enabled: !root.busy; }
                Button { text: "Reload settings"; clicked => { root.action(103); } enabled: !root.busy; }
                Rectangle { horizontal-stretch: 1; }
                Button { text: "Exit"; clicked => { root.action(105); } }
            }
        }
    }
    export component About inherits Window {
        title: "About quickcap";
        width: 440px;
        height: 230px;
        background: #f3f3f3;
        in property <string> details;
        callback dismiss();
        init => { Palette.color-scheme = ColorScheme.light; }
        VerticalBox {
            padding: 16px;
            spacing: 12px;
            Text { text: "quickcap"; font-size: 24px; font-weight: 700; color: #151515; }
            Text { text: root.details; wrap: word-wrap; color: #151515; }
            Button { text: "Close"; clicked => { root.dismiss(); } }
        }
    }
}

fn index_of<T: PartialEq>(items: &[T], value: &T) -> i32 {
    items
        .iter()
        .position(|v| v == value)
        .expect("validated setting") as i32
}

enum Message {
    SaveSettings,
    Refresh,
    Inputs(Result<Vec<(String, String)>>),
    Shell(Event),
    Selected(u64, usize, Result<Option<Target>>),
    Tick(u64, Target, u8),
    Start(u64, Target),
    RecordingStarted,
    Recorded(Result<recording::Outcome>),
    Screenshot(Result<String>),
    CheckHover,
    PinControls,
    ConfigRevealed(Result<()>),
}
struct App {
    ui: Controls,
    about: Option<About>,
    shell: Shell,
    config: Config,
    pending_config: Option<Config>,
    config_path: PathBuf,
    folder: PathBuf,
    phase: Phase,
    generation: u64,
    cancel: Arc<AtomicBool>,
    selection: Option<JoinHandle<()>>,
    recording: Option<JoinHandle<()>>,
    screenshots: Vec<JoinHandle<()>>,
    quitting: bool,
    hover_preview: bool,
    hover_last_inside: Instant,
    hover_timer: slint::Timer,
    clock: slint::Timer,
    inputs: Vec<(String, String)>,
    discovering: bool,
    requested_inputs: bool,
}
thread_local! {static APP:RefCell<Option<Rc<RefCell<App>>>>=const{RefCell::new(None)};}

fn post(message: Message) {
    let _ = slint::invoke_from_event_loop(move || dispatch(message));
}
fn dispatch(message: Message) {
    APP.with(|app| {
        let app = app.borrow().clone();
        if let Some(app) = app {
            let mut app = app.borrow_mut();
            if let Err(e) = app.message(message) {
                app.error(format!("{e:#}"));
            }
        }
    });
}

pub fn run() -> Result<()> {
    let _instance = shell::Instance::acquire()?;
    let config_path = paths::config_file()?;
    let config = Config::load(&config_path)?;
    let folder = paths::output_dir()?;
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_window_attributes_hook(|attributes| attributes.with_active(false))
        .select()?;
    let ui = Controls::new()?;
    ui.on_changed_settings(|| dispatch(Message::SaveSettings));
    ui.on_refresh(|| dispatch(Message::Refresh));
    ui.on_action(|action| {
        dispatch(Message::Shell(if action < 7 {
            Event::Hotkey(action as usize)
        } else {
            Event::Menu(action as u32)
        }))
    });
    let weak = ui.as_weak();
    ui.window().on_close_requested(move || {
        if let Some(ui) = weak.upgrade() {
            let _ = ui.hide();
        }
        slint::CloseRequestResponse::KeepWindowShown
    });
    ui.window().on_winit_window_event(|_, event| {
        if matches!(event, WindowEvent::Focused(true)) {
            post(Message::PinControls);
        }
        slint::winit_030::EventResult::Propagate
    });
    let shell = Shell::start(
        config.bindings()?,
        Arc::new(|event| post(Message::Shell(event))),
    )?;
    let app = App {
        ui,
        about: None,
        shell,
        config,
        pending_config: None,
        config_path,
        folder,
        phase: Phase::Idle,
        generation: 0,
        cancel: Arc::new(AtomicBool::new(false)),
        selection: None,
        recording: None,
        screenshots: Vec::new(),
        quitting: false,
        hover_preview: false,
        hover_last_inside: Instant::now(),
        hover_timer: slint::Timer::default(),
        clock: slint::Timer::default(),
        inputs: Vec::new(),
        discovering: false,
        requested_inputs: false,
    };
    app.update_settings();
    app.status("Ready — use a hotkey or click the tray icon.");
    log::info!(
        "Ready; config: {}; captures: {}",
        app.config_path.display(),
        app.folder.display()
    );
    APP.with(|slot| *slot.borrow_mut() = Some(Rc::new(RefCell::new(app))));
    slint::run_event_loop_until_quit()?;
    APP.with(|slot| {
        if let Some(app) = slot.borrow_mut().take() {
            app.borrow_mut().shutdown();
        }
    });
    Ok(())
}

impl App {
    fn pin_controls(&mut self) {
        if self.hover_preview {
            self.hover_preview = false;
            self.hover_timer.stop();
            self.ui.window().with_winit_window(|window| {
                window.set_window_level(WindowLevel::Normal);
            });
        }
    }
    fn controls_size(&self) -> (u32, u32) {
        self.ui
            .window()
            .with_winit_window(|window| {
                let size = window.outer_size();
                (size.width, size.height)
            })
            .unwrap_or_else(|| {
                let size = self.ui.window().size();
                (size.width, size.height)
            })
    }
    fn show_controls(&mut self, preview: bool) -> Result<()> {
        if !self.requested_inputs {
            self.refresh_inputs();
            self.requested_inputs = true;
        }
        if preview && self.ui.window().is_visible() {
            return Ok(());
        }
        if !preview {
            self.pin_controls();
        }
        if !self.ui.window().is_visible() {
            self.hover_preview = preview;
            self.ui.show()?;
            let (width, height) = self.controls_size();
            if let Some((x, y)) = self.shell.popup_position(width, height) {
                self.ui
                    .window()
                    .set_position(slint::PhysicalPosition::new(x, y));
            }
            if preview {
                self.hover_last_inside = Instant::now();
                self.hover_timer.start(
                    slint::TimerMode::Repeated,
                    Duration::from_millis(150),
                    || dispatch(Message::CheckHover),
                );
            }
        }
        self.ui.window().with_winit_window(|window| {
            window.set_content_protected(self.phase == Phase::Recording);
            if preview {
                window.set_window_level(WindowLevel::AlwaysOnTop);
            } else {
                window.set_minimized(false);
                window.focus_window();
            }
        });
        Ok(())
    }
    fn check_hover(&mut self) -> Result<()> {
        if !self.hover_preview || !self.ui.window().is_visible() {
            self.pin_controls();
            return Ok(());
        }
        let position = self.ui.window().position();
        let (width, height) = self.controls_size();
        if self.shell.pointer_over_icon()
            || shell::pointer_inside(position.x, position.y, width, height)
        {
            self.hover_last_inside = Instant::now();
        } else if self.hover_last_inside.elapsed() >= Duration::from_millis(600) {
            self.pin_controls();
            self.ui.hide()?;
        }
        Ok(())
    }
    fn show_about(&mut self) -> Result<()> {
        if self.hover_preview {
            self.pin_controls();
            self.ui.hide()?;
        }
        if self.about.is_none() {
            let about = About::new()?;
            about.set_details(
                format!(
                    "Version {}\nJPEG screenshots and H.264 + AAC recordings\n\nGPL-3.0-only\n{}",
                    env!("CARGO_PKG_VERSION"),
                    env!("CARGO_PKG_REPOSITORY")
                )
                .into(),
            );
            let weak = about.as_weak();
            about.on_dismiss(move || {
                if let Some(about) = weak.upgrade() {
                    let _ = about.hide();
                }
            });
            let weak = about.as_weak();
            about.window().on_close_requested(move || {
                if let Some(about) = weak.upgrade() {
                    let _ = about.hide();
                }
                slint::CloseRequestResponse::KeepWindowShown
            });
            self.about = Some(about);
        }
        let about = self.about.as_ref().unwrap();
        about.show()?;
        about.window().with_winit_window(|window| {
            window.set_window_level(WindowLevel::AlwaysOnTop);
            window.focus_window();
        });
        Ok(())
    }
    fn update_settings(&self) {
        let keys = self.config.strings().map(slint::SharedString::from);
        self.ui.set_bindings(slint::ModelRc::from(keys.as_slice()));
        let r = &self.config.recording;
        self.ui.set_rate_index(index_of(&FRAME_RATES, &r.fps));
        self.ui.set_limit_index(index_of(&LIMITS, &r.max_height));
        self.ui.set_quality_index(index_of(&QUALITIES, &r.quality));
        self.ui.set_delay_index(index_of(&COUNTDOWNS, &r.countdown));
        self.ui.set_cursor(r.cursor);
        self.ui.set_system_audio(r.system_audio);
        let mut names = vec!["Off".to_string(), "Default input".to_string()];
        for (_, name) in &self.inputs {
            let mut label = name.clone();
            let mut suffix = 2;
            while names.contains(&label) {
                label = format!("{name} ({suffix})");
                suffix += 1;
            }
            names.push(label);
        }
        let index = match &r.input {
            Input::Off => 0,
            Input::Default => 1,
            Input::Device(id) => match self.inputs.iter().position(|(key, _)| key == id) {
                Some(i) => i + 2,
                None => {
                    names.push(
                        if self.discovering {
                            "Checking selected input…"
                        } else {
                            "Selected input unavailable"
                        }
                        .to_string(),
                    );
                    names.len() - 1
                }
            },
        };
        let names = names
            .into_iter()
            .map(slint::SharedString::from)
            .collect::<Vec<_>>();
        self.ui.set_devices(slint::ModelRc::from(names.as_slice()));
        self.ui.set_input_index(index as i32);
    }

    fn save_settings(&mut self) -> Result<()> {
        let input = match self.ui.get_input_index() {
            0 => Input::Off,
            1 => Input::Default,
            i if i >= 2 => self
                .inputs
                .get((i - 2) as usize)
                .map(|(id, _)| Input::Device(id.clone()))
                .unwrap_or_else(|| self.config.recording.input.clone()),
            _ => anyhow::bail!("Choose an audio input"),
        };
        let settings = Recording {
            fps: FRAME_RATES[self.ui.get_rate_index() as usize],
            max_height: LIMITS[self.ui.get_limit_index() as usize],
            quality: QUALITIES[self.ui.get_quality_index() as usize],
            countdown: COUNTDOWNS[self.ui.get_delay_index() as usize],
            cursor: self.ui.get_cursor(),
            system_audio: self.ui.get_system_audio(),
            input,
        };
        self.config.save_recording(&self.config_path, settings)?;
        self.status("Recording settings saved.");
        Ok(())
    }

    fn refresh_inputs(&mut self) {
        if self.discovering {
            return;
        }
        self.discovering = true;
        thread::spawn(|| post(Message::Inputs(audio::list_inputs())));
    }
    fn status(&self, text: &str) {
        self.ui.set_status(if self.phase == Phase::Countdown {
            "Any recording hotkey cancels.".into()
        } else {
            text.into()
        });
        self.shell.status(self.phase == Phase::Recording, text);
        self.ui.set_busy(self.phase != Phase::Idle);
        self.ui.set_recording(self.phase == Phase::Recording);
        self.ui.set_can_stop(
            matches!(self.phase, Phase::Countdown | Phase::Recording)
                || (self.phase == Phase::Selecting && self.selection.is_some()),
        );
        if self.phase != Phase::Recording {
            self.clock.stop();
            self.ui
                .set_clock(text.lines().next().unwrap_or_default().into());
        }
    }
    fn error(&mut self, text: String) {
        log::error!("{text}");
        self.show_error(text);
    }
    fn show_error(&mut self, text: String) {
        self.status(&text);
        let _ = self.show_controls(false);
    }
    fn idle(&mut self, text: &str) {
        self.phase = Phase::Idle;
        self.status(text);
    }
    fn message(&mut self, message: Message) -> Result<()> {
        match message {
            Message::SaveSettings => {
                self.pin_controls();
                if self.phase == Phase::Idle && self.pending_config.is_none() {
                    if let Err(e) = self.save_settings() {
                        self.update_settings();
                        return Err(e);
                    }
                } else {
                    self.update_settings();
                }
            }
            Message::Refresh => self.refresh_inputs(),
            Message::Inputs(devices) => {
                self.discovering = false;
                match devices {
                    Ok(devices) => self.inputs = devices,
                    Err(e) => {
                        log::warn!("Enumerate inputs: {e:#}");
                        if self.phase == Phase::Idle {
                            self.status("Could not list inputs. Check audio devices and refresh.");
                        }
                    }
                }
                self.update_settings();
            }
            Message::PinControls => self.pin_controls(),
            Message::CheckHover => self.check_hover()?,
            Message::ConfigRevealed(result) => {
                result?;
                self.status(
                    "Config file shown in File Explorer. Edit it, then click Reload settings.",
                );
            }
            Message::Shell(Event::Hover(inside)) => {
                if inside && matches!(self.phase, Phase::Idle | Phase::Recording) {
                    self.show_controls(true)?;
                }
            }
            Message::Shell(Event::MenuOpening) => {
                if self.hover_preview {
                    self.pin_controls();
                    self.ui.hide()?;
                }
                if let Some(about) = &self.about {
                    about.hide()?;
                }
            }
            Message::Shell(Event::Hotkey(action)) => self.action(action)?,
            Message::Shell(Event::Error(error)) => {
                self.pending_config = None;
                self.error(error);
            }
            Message::Shell(Event::Reloaded) => {
                if let Some(config) = self.pending_config.take() {
                    self.config = config;
                    self.update_settings();
                }
                self.status("Settings reloaded");
                log::info!("Settings reloaded");
            }
            Message::Shell(Event::Menu(menu)) => match menu {
                shell::SHOW => self.show_controls(false)?,
                shell::ABOUT => self.show_about()?,
                shell::FOLDER => shell::open(&self.folder)?,
                shell::CONFIG => {
                    let path = self.config_path.clone();
                    thread::spawn(move || post(Message::ConfigRevealed(shell::reveal(&path))));
                }
                shell::RELOAD if self.phase == Phase::Idle && self.pending_config.is_none() => {
                    let config = Config::load(&self.config_path)?;
                    self.shell.reload(config.bindings()?);
                    self.pending_config = Some(config);
                    self.status("Reloading settings…");
                }
                shell::STOP => self.stop(),
                shell::QUIT => {
                    log::info!("Exit requested");
                    self.quitting = true;
                    self.stop();
                    if self.recording.is_none() {
                        slint::quit_event_loop()?;
                    }
                }
                _ => {}
            },
            Message::Selected(generation, action, result) => {
                if generation != self.generation {
                    return Ok(());
                }
                if let Some(worker) = self.selection.take() {
                    let _ = worker.join();
                }
                if self.cancel.load(Ordering::Acquire) {
                    self.idle("Selection cancelled");
                    return Ok(());
                }
                match result {
                    Ok(Some(rect)) => {
                        if action >= 4 {
                            self.countdown(rect)?;
                        } else {
                            self.screenshot(rect.bounds()?, action % 2 == 0);
                        }
                    }
                    Ok(None) => self.idle("Selection cancelled"),
                    Err(e) => {
                        self.idle("Selection failed");
                        return Err(e);
                    }
                }
            }
            Message::Tick(generation, rect, seconds)
                if generation == self.generation && self.phase == Phase::Countdown =>
            {
                if seconds == 0 {
                    self.ui.hide()?;
                    self.status("Starting recording…");
                    slint::Timer::single_shot(Duration::from_millis(150), move || {
                        dispatch(Message::Start(generation, rect))
                    });
                } else {
                    self.status(&format!(
                        "Recording starts in {seconds}…\nAny recording hotkey cancels."
                    ));
                    slint::Timer::single_shot(Duration::from_secs(1), move || {
                        dispatch(Message::Tick(generation, rect, seconds - 1))
                    });
                }
            }
            Message::Start(generation, rect)
                if generation == self.generation && self.phase == Phase::Countdown =>
            {
                self.record(rect)
            }
            Message::RecordingStarted => {
                if self.phase == Phase::Recording {
                    self.status("Recording — any recording hotkey stops and saves");
                    self.ui.set_clock("Recording   00:00".into());
                    let epoch = Instant::now();
                    let ui = self.ui.as_weak();
                    self.clock.start(
                        slint::TimerMode::Repeated,
                        Duration::from_secs(1),
                        move || {
                            if let Some(ui) = ui.upgrade() {
                                let secs = epoch.elapsed().as_secs();
                                ui.set_clock(
                                    format!("Recording   {:02}:{:02}", secs / 60, secs % 60).into(),
                                );
                            }
                        },
                    );
                }
            }
            Message::Recorded(result) => {
                self.ui
                    .window()
                    .with_winit_window(|window| window.set_content_protected(false));
                if let Some(worker) = self.recording.take() {
                    let _ = worker.join();
                }
                self.phase = Phase::Idle;
                match result {
                    Ok(o) => {
                        let mut text = format!(
                            "Saved {}",
                            o.path.file_name().unwrap_or_default().to_string_lossy()
                        );
                        if o.dropped > 0 {
                            text.push_str(&format!(" · {} frames skipped", o.dropped));
                        }
                        if !o.warnings.is_empty() {
                            text.push_str(&format!("\n{}", o.warnings.join(" · ")));
                            if !self.quitting {
                                self.show_controls(false)?;
                            }
                        }
                        self.status(&text);
                    }
                    Err(e) => self.show_error(format!(
                        "Recording failed: {e:#}. Any partial MP4 was retained."
                    )),
                }
                if self.quitting {
                    slint::quit_event_loop()?;
                }
            }
            Message::Screenshot(result) => {
                self.phase = Phase::Idle;
                match result {
                    Ok(text) => self.status(&text),
                    Err(e) => self.show_error(format!("Screenshot failed: {e:#}")),
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn action(&mut self, action: usize) -> Result<()> {
        if action >= 7 || self.pending_config.is_some() {
            return Ok(());
        }
        if action >= 4 && self.phase != Phase::Idle {
            self.stop();
            return Ok(());
        }
        if self.phase != Phase::Idle {
            return Ok(());
        }
        self.ui.hide()?;
        self.pin_controls();
        if let Some(about) = &self.about {
            about.hide()?;
        }
        if matches!(action, 2 | 3 | 5 | 6) {
            self.generation += 1;
            let generation = self.generation;
            self.phase = Phase::Selecting;
            self.status(if action == 6 {
                "Click a window to record. Esc cancels."
            } else {
                "Drag to select a region. Esc cancels."
            });
            self.cancel = Arc::new(AtomicBool::new(false));
            let cancel = self.cancel.clone();
            self.selection = Some(thread::spawn(move || {
                thread::sleep(Duration::from_millis(150));
                post(Message::Selected(
                    generation,
                    action,
                    shell::select(cancel, action == 6),
                ));
            }));
        } else if action == 4 {
            self.countdown(Target::Area(capture::desktop()?))?;
        } else {
            // Let the compositor remove our controls before capturing pixels.
            let region = capture::desktop()?;
            self.phase = Phase::Selecting;
            self.screenshot(region, action == 0);
        }
        Ok(())
    }
    fn screenshot(&mut self, rect: Rect, clipboard: bool) {
        self.phase = Phase::Selecting;
        self.status("Taking screenshot…");
        let folder = self.folder.clone();
        self.screenshots.retain(|w| !w.is_finished());
        self.screenshots.push(thread::spawn(move || {
            thread::sleep(Duration::from_millis(150));
            let result = (|| -> Result<String> {
                let frame = capture::Grabber::new(rect, false)?.grab(true)?;
                if clipboard {
                    capture::clipboard(&frame)?;
                    Ok("Image copied to clipboard".into())
                } else {
                    Ok(format!(
                        "Saved {}",
                        capture::jpeg(&frame, &folder)?.display()
                    ))
                }
            })();
            match &result {
                Ok(text) => log::info!("{text}"),
                Err(error) => log::error!("Screenshot failed: {error:#}"),
            }
            post(Message::Screenshot(result));
        }));
    }
    fn countdown(&mut self, rect: Target) -> Result<()> {
        self.phase = Phase::Countdown;
        self.status("Starting…");
        self.generation += 1;
        self.cancel = Arc::new(AtomicBool::new(false));
        let seconds = self.config.recording.countdown;
        if seconds != 0 {
            self.show_controls(false)?;
        }
        let generation = self.generation;
        // The first update is queued to avoid reentering App's RefCell borrow.
        post(Message::Tick(generation, rect, seconds));
        Ok(())
    }
    fn record(&mut self, rect: Target) {
        self.phase = Phase::Recording;
        self.ui.set_clock("Starting…".into());
        self.status("Preparing software encoder…");
        let folder = self.folder.clone();
        let stop = self.cancel.clone();
        let options = self.config.recording.clone();
        self.recording = Some(thread::spawn(move || {
            let result = recording::record(rect, options, &folder, stop, || {
                post(Message::RecordingStarted)
            });
            if let Err(error) = &result {
                log::error!("Recording failed: {error:#}. Any partial MP4 was retained.");
            }
            post(Message::Recorded(result));
        }));
    }
    fn stop(&mut self) {
        match self.phase.video_action() {
            VideoAction::StopAndSave => {
                log::info!("Recording stop requested; saving MP4");
                self.cancel.store(true, Ordering::Release);
                self.phase = Phase::Stopping;
                self.status("Saving MP4…");
            }
            VideoAction::CancelCountdown => {
                log::info!("Recording countdown cancelled");
                self.cancel.store(true, Ordering::Release);
                self.generation += 1;
                let _ = self.ui.hide();
                self.idle("Cancelled");
            }
            VideoAction::CancelSelection if self.selection.is_some() => {
                self.cancel.store(true, Ordering::Release);
                self.phase = Phase::Stopping;
                self.status("Cancelling selection…");
            }
            _ => {}
        }
    }
    fn shutdown(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(w) = self.selection.take() {
            let _ = w.join();
        }
        if let Some(w) = self.recording.take() {
            let _ = w.join();
        }
        for w in self.screenshots.drain(..) {
            let _ = w.join();
        }
    }
}
