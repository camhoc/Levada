pub(crate) mod general;
mod package;
mod progress;
pub(crate) mod settings;
pub(crate) mod updates;
mod utilties;
mod windows;

use std::collections::VecDeque;

use iced::Length::Fill;
use iced::widget::operation::{focus_next,focus_previous};
use iced::widget::{button, column, container, pick_list, row, stack, text};
use iced::event::{self, Event, Status};
use iced::keyboard::{self, Key, key};
use iced::window;
use iced::{Element, Subscription, Task};

use plume_store::AccountStore;
use plume_utils::{Device, SignerOptions};
use rust_i18n::t;

use crate::subscriptions;
use crate::tray::ImpactorTray;
use crate::{appearance, defaults};
use windows::login_window;

static REFRESH_DAEMON_DEVICES: std::sync::OnceLock<crate::refresh::ConnectedDevices> =
    std::sync::OnceLock::new();

pub fn set_refresh_daemon_devices(devices: crate::refresh::ConnectedDevices) {
    let _ = REFRESH_DAEMON_DEVICES.set(devices);
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum Message {
    // Navigation
    NavigateToScreen(ImpactorScreenType),
    NextScreen,
    PreviousScreen,
    TabPressed { shift: bool },

    // Device management
    ComboBoxSelected(String),
    DeviceConnected(Device),
    DeviceDisconnected(u32),

    // Tray
    TrayMenuClicked(tray_icon::menu::MenuId),
    TrayIconClicked,
    #[cfg(target_os = "linux")]
    GtkTick,
    #[cfg(target_os = "macos")]
    MacOsActivationTick,

    // Refresh operations
    RefreshAppNow {
        udid: String,
        app_path: String,
    },
    ForgetApp {
        udid: String,
        app_path: String,
    },
    UpdateTrayMenu,

    // Window management
    RelaunchRequested,
    ShowWindow,
    HideWindow,
    Quit,

    // Login window
    LoginWindowMessage(window::Id, login_window::Message),

    // Screen-specific messages
    MainScreen(general::Message),
    UtilitiesScreen(utilties::Message),
    SettingsScreen(settings::Message),
    InstallerScreen(package::Message),
    ProgressScreen(progress::Message),
    UpdatesScreen(updates::Message),
    CertificateResetRequested(crate::certificate_reset::ConfirmationRequest),
    ConfirmCertificateReset,
    CancelCertificateReset,

    // Installation
    StartInstallation,
}

pub struct Impactor {
    current_screen: ImpactorScreen,
    previous_screen: Option<Box<ImpactorScreen>>,
    installer_screen: Option<package::PackageScreen>,
    devices: Vec<Device>,
    selected_device: Option<Device>,
    tray: Option<ImpactorTray>,
    main_window: Option<window::Id>,
    account_store: Option<AccountStore>,
    login_windows: std::collections::HashMap<window::Id, login_window::LoginWindow>,
    pending_installation: bool,
    certificate_reset_queue: VecDeque<crate::certificate_reset::ConfirmationRequest>,
    selected_locale: Option<String>,
    updates: updates::Updates,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ImpactorScreenType {
    Main,
    Utilities,
    Settings,
    Installer,
    Progress,
}

enum ImpactorScreen {
    Main(general::GeneralScreen),
    Utilities(utilties::UtilitiesScreen),
    Settings(settings::SettingsScreen),
    Installer(package::PackageScreen),
    Progress(progress::ProgressScreen),
    Updates,
}

impl Impactor {
    pub fn new() -> (Self, Task<Message>) {
        let mut tray = ImpactorTray::new();
        let store = Self::init_account_store_sync();
        tray.update_refresh_apps(&store);
        let selected_locale = store.locale().map(str::to_string);
        if let Some(code) = &selected_locale {
            rust_i18n::set_locale(code);
        }
        let start_in_tray = crate::startup::start_in_tray_from_args();
        let (main_window, open_task) = if start_in_tray {
            (None, Task::none())
        } else {
            let (id, open_task) = window::open(defaults::default_window_settings());
            (Some(id), open_task.discard())
        };
        crate::macos_app::set_main_window_visible(true);
        crate::macos_app::reset_activation_state();

        (
            Self {
                current_screen: ImpactorScreen::Main(general::GeneralScreen::new()),
                previous_screen: None,
                installer_screen: None,
                devices: Vec::new(),
                selected_device: None,
                tray: Some(tray),
                main_window,
                account_store: Some(store),
                login_windows: std::collections::HashMap::new(),
                pending_installation: false,
                certificate_reset_queue: VecDeque::new(),
                selected_locale,
                updates: updates::Updates::default(),
            },
            open_task,
        )
    }

    fn init_account_store_sync() -> AccountStore {
        subscriptions::load_store().unwrap_or_else(|e| {
            log::error!("Failed to load the accounts: {e}");
            AccountStore::default()
        })
    }

    /// Changes what is stored now rather than our copy: installs and refreshes write to it from
    /// their own threads, and saving our copy would undo that.
    fn change_store(
        &mut self,
        change: impl FnOnce(&mut AccountStore) -> Result<(), plume_core::Error>,
    ) {
        let result = subscriptions::load_store().and_then(|mut store| {
            let result = change(&mut store).map_err(|e| e.to_string());
            self.account_store = Some(store);
            result
        });
        if let Err(e) = result {
            log::error!("Failed to save a change: {e}");
        }
    }

    /// Gives the refresh daemon the best connection to a device. One that is on both USB and
    /// Wi-Fi is listed twice, and stays available when one of them goes away.
    fn sync_daemon_device(&self, udid: &str) {
        let Some(Ok(mut daemon_devices)) = REFRESH_DAEMON_DEVICES.get().map(|d| d.lock()) else {
            return;
        };
        let best = self
            .devices
            .iter()
            .filter(|device| device.udid == udid)
            .max_by_key(|device| {
                device
                    .usbmuxd_device
                    .as_ref()
                    .is_some_and(|d| d.connection_type == idevice::usbmuxd::Connection::Usb)
            });
        match best {
            Some(device) => daemon_devices.insert(udid.to_string(), device.clone()),
            None => daemon_devices.remove(udid),
        };
    }

    fn respond_to_next_certificate_reset(&mut self, accepted: bool) {
        if let Some(request) = self.certificate_reset_queue.pop_front() {
            request.respond(accepted);
        }
    }

    fn cancel_pending_certificate_resets(&mut self) {
        while let Some(request) = self.certificate_reset_queue.pop_front() {
            request.respond(false);
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::ComboBoxSelected(value) => {
                self.selected_device = self
                    .devices
                    .iter()
                    .zip(plume_utils::device_labels(&self.devices))
                    .find(|(_, label)| *label == value)
                    .map(|(device, _)| device.clone());

                if let ImpactorScreen::Utilities(_) = self.current_screen {
                    let rppairing_enabled = match &self.current_screen {
                        ImpactorScreen::Utilities(screen) => screen.rppairing_enabled,
                        _ => false,
                    };
                    self.current_screen = ImpactorScreen::Utilities(
                        utilties::UtilitiesScreen::new(self.selected_device.clone()),
                    );
                    return Task::done(Message::UtilitiesScreen(utilties::Message::RefreshApps(
                        rppairing_enabled,
                    )));
                }

                Task::none()
            }
            Message::DeviceConnected(device) => {
                if !self.devices.iter().any(|d| d.device_id == device.device_id) {
                    self.devices.push(device.clone());

                    if self.selected_device.is_none() && device.device_id != u32::MAX {
                        self.selected_device = Some(device.clone());
                    }
                }

                self.sync_daemon_device(&device.udid);

                if let ImpactorScreen::Utilities(_) = self.current_screen {
                    let rppairing_enabled = match &self.current_screen {
                        ImpactorScreen::Utilities(screen) => screen.rppairing_enabled,
                        _ => false,
                    };
                    self.current_screen = ImpactorScreen::Utilities(
                        utilties::UtilitiesScreen::new(self.selected_device.clone()),
                    );
                    return Task::done(Message::UtilitiesScreen(utilties::Message::RefreshApps(
                        rppairing_enabled,
                    )));
                }

                Task::none()
            }
            Message::DeviceDisconnected(id) => {
                let udid = self
                    .devices
                    .iter()
                    .find(|d| d.device_id == id)
                    .map(|d| d.udid.clone());

                self.devices.retain(|d| d.device_id != id);

                if self.selected_device.as_ref().map(|d| d.device_id) == Some(id) {
                    self.selected_device = self.devices.first().cloned();
                }

                if let Some(udid) = udid {
                    self.sync_daemon_device(&udid);
                }

                if let ImpactorScreen::Utilities(_) = self.current_screen {
                    let rppairing_enabled = match &self.current_screen {
                        ImpactorScreen::Utilities(screen) => screen.rppairing_enabled,
                        _ => false,
                    };
                    self.current_screen = ImpactorScreen::Utilities(
                        utilties::UtilitiesScreen::new(self.selected_device.clone()),
                    );
                    return Task::done(Message::UtilitiesScreen(utilties::Message::RefreshApps(
                        rppairing_enabled,
                    )));
                }

                Task::none()
            }
            Message::NavigateToScreen(screen_type) => {
                if screen_type == ImpactorScreenType::Settings {
                    if !matches!(self.current_screen, ImpactorScreen::Progress(_)) {
                        self.previous_screen = Some(Box::new(std::mem::replace(
                            &mut self.current_screen,
                            ImpactorScreen::Main(general::GeneralScreen::new()),
                        )));
                    }
                }

                self.navigate_to_screen(screen_type.clone());

                if screen_type == ImpactorScreenType::Utilities {
                    let rppairing_enabled = match &self.current_screen {
                        ImpactorScreen::Utilities(screen) => screen.rppairing_enabled,
                        _ => false,
                    };
                    return Task::done(Message::UtilitiesScreen(utilties::Message::RefreshApps(
                        rppairing_enabled,
                    )));
                }

                Task::none()
            }

            Message::TabPressed { shift } => {
                if shift {
                    focus_previous()
                } else {
                    focus_next()
                }
            }
            Message::NextScreen => {
                let next_screen = match self.current_screen {
                    ImpactorScreen::Main(_) => ImpactorScreenType::Installer,
                    ImpactorScreen::Utilities(_) => return Task::none(),
                    ImpactorScreen::Installer(_) => ImpactorScreenType::Progress,
                    ImpactorScreen::Settings(_) => return Task::none(),
                    ImpactorScreen::Progress(_) => return Task::none(),
                    ImpactorScreen::Updates => return Task::none(),
                };

                self.navigate_to_screen(next_screen);
                Task::none()
            }
            Message::PreviousScreen => match &self.current_screen {
                ImpactorScreen::Main(_) => Task::none(),
                ImpactorScreen::Utilities(_) | ImpactorScreen::Updates => {
                    self.navigate_to_screen(ImpactorScreenType::Main);
                    Task::none()
                }
                ImpactorScreen::Installer(_) => {
                    self.navigate_to_screen(ImpactorScreenType::Main);
                    Task::none()
                }
                ImpactorScreen::Progress(_) => {
                    if let Some(installer) = self.installer_screen.take() {
                        self.current_screen = ImpactorScreen::Installer(installer);
                    } else {
                        self.navigate_to_screen(ImpactorScreenType::Main);
                    }
                    Task::none()
                }
                ImpactorScreen::Settings(_) => {
                    if let Some(prev_screen) = self.previous_screen.take() {
                        self.current_screen = *prev_screen;
                    } else {
                        self.navigate_to_screen(ImpactorScreenType::Main);
                    }
                    Task::none()
                }
            },
            Message::TrayIconClicked => Task::done(Message::ShowWindow),
            Message::TrayMenuClicked(id) => {
                if let Some(tray) = &self.tray {
                    if let Some(action) = tray.get_action(&id) {
                        match action {
                            crate::tray::TrayAction::Show => Task::done(Message::ShowWindow),
                            crate::tray::TrayAction::Quit => Task::done(Message::Quit),
                            crate::tray::TrayAction::RefreshApp { udid, app_path } => {
                                Task::done(Message::RefreshAppNow {
                                    udid: udid.clone(),
                                    app_path: app_path.clone(),
                                })
                            }
                            crate::tray::TrayAction::ForgetApp { udid, app_path } => {
                                Task::done(Message::ForgetApp {
                                    udid: udid.clone(),
                                    app_path: app_path.clone(),
                                })
                            }
                        }
                    } else {
                        Task::none()
                    }
                } else {
                    Task::none()
                }
            }
            #[cfg(target_os = "linux")]
            Message::GtkTick => {
                while gtk::glib::MainContext::default().iteration(false) {}
                Task::none()
            }
            #[cfg(target_os = "macos")]
            Message::MacOsActivationTick => {
                if self.main_window.is_none() && crate::macos_app::activation_reopen_requested() {
                    Task::done(Message::RelaunchRequested)
                } else {
                    Task::none()
                }
            }
            Message::RelaunchRequested => {
                if self.main_window.is_none() {
                    Task::done(Message::ShowWindow)
                } else {
                    Task::none()
                }
            }
            Message::CertificateResetRequested(request) => {
                self.certificate_reset_queue.push_back(request);
                if self.main_window.is_none() {
                    Task::done(Message::ShowWindow)
                } else {
                    Task::none()
                }
            }
            Message::ConfirmCertificateReset => {
                self.respond_to_next_certificate_reset(true);
                Task::none()
            }
            Message::CancelCertificateReset => {
                self.respond_to_next_certificate_reset(false);
                Task::none()
            }
            Message::ShowWindow => {
                crate::macos_app::set_main_window_visible(true);
                if let Some(id) = self.main_window {
                    window::gain_focus(id)
                } else {
                    let (id, open_task) = window::open(defaults::default_window_settings());
                    self.main_window = Some(id);
                    open_task.discard()
                }
            }
            Message::HideWindow => {
                if let Some(id) = self.main_window {
                    self.cancel_pending_certificate_resets();
                    self.main_window = None;
                    crate::macos_app::set_main_window_visible(false);
                    window::close(id)
                } else {
                    Task::none()
                }
            }
            Message::Quit => {
                self.tray.take();
                std::process::exit(0);
            }
            Message::LoginWindowMessage(id, msg) => {
                if let Some(login_window) = self.login_windows.get_mut(&id) {
                    let task = login_window.update(msg.clone());

                    if matches!(
                        msg,
                        login_window::Message::LoginSuccess(_)
                            | login_window::Message::LoginCancel
                            | login_window::Message::TwoFactorCancel
                    ) {
                        self.login_windows.remove(&id);
                        self.account_store = Some(Self::init_account_store_sync());

                        if let ImpactorScreen::Settings(_) = self.current_screen {
                            self.current_screen =
                                ImpactorScreen::Settings(settings::SettingsScreen::new());
                        }

                        if self.pending_installation {
                            if matches!(msg, login_window::Message::LoginSuccess(_)) {
                                self.pending_installation = false;
                                return Task::batch(vec![
                                    window::close(id),
                                    Task::done(Message::InstallerScreen(
                                        package::Message::RequestInstallation,
                                    )),
                                ]);
                            }
                        }

                        return window::close(id);
                    }

                    task.map(move |msg| Message::LoginWindowMessage(id, msg))
                } else {
                    Task::none()
                }
            }
            Message::MainScreen(msg) => {
                if let ImpactorScreen::Main(ref mut screen) = self.current_screen {
                    let task = screen.update(msg.clone()).map(Message::MainScreen);

                    if let general::Message::NavigateToInstaller(package) = msg {
                        let mut options = SignerOptions::default();
                        package.load_into_signer_options(&mut options);
                        self.current_screen = ImpactorScreen::Installer(
                            package::PackageScreen::new(Some(package), options),
                        );
                    } else if let general::Message::NavigateToUpdates = msg {
                        self.current_screen = ImpactorScreen::Updates;
                    } else if let general::Message::NavigateToUtilities = msg {
                        let rppairing_enabled = match &self.current_screen {
                            ImpactorScreen::Utilities(screen) => screen.rppairing_enabled,
                            _ => false,
                        };
                        self.current_screen = ImpactorScreen::Utilities(
                            utilties::UtilitiesScreen::new(self.selected_device.clone()),
                        );
                        return Task::done(Message::UtilitiesScreen(
                            utilties::Message::RefreshApps(rppairing_enabled),
                        ));
                    }

                    task
                } else {
                    // The user left while the package was loading.
                    if let general::Message::NavigateToInstaller(package) = &msg {
                        if plume_utils::delete_after_finished() {
                            package.clone().remove_package_stage();
                        }
                    }
                    // Settings return to the page they were opened from.
                    if let Some(ImpactorScreen::Main(screen)) = self.previous_screen.as_deref_mut()
                    {
                        match msg {
                            general::Message::NavigateToInstaller(_) => {
                                *screen = general::GeneralScreen::new();
                            }
                            general::Message::LoadFailed(_) => {
                                return screen.update(msg).map(Message::MainScreen);
                            }
                            _ => {}
                        }
                    }
                    Task::none()
                }
            }
            Message::UpdatesScreen(msg) => self.update_updates(msg),
            Message::UtilitiesScreen(msg) => {
                if let ImpactorScreen::Utilities(ref mut screen) = self.current_screen {
                    screen.update(msg).map(Message::UtilitiesScreen)
                } else {
                    Task::none()
                }
            }
            Message::SettingsScreen(msg) => {
                if let ImpactorScreen::Settings(ref mut screen) = self.current_screen {
                    match msg {
                        settings::Message::ShowLogin => {
                            let (login_window, task) = login_window::LoginWindow::new();
                            let id = login_window.window_id().unwrap();
                            self.login_windows.insert(id, login_window);
                            task.map(move |msg| Message::LoginWindowMessage(id, msg))
                        }
                        settings::Message::SelectAccount(index) => {
                            self.change_store(|store| {
                                let mut emails: Vec<_> = store.accounts().keys().cloned().collect();
                                emails.sort();
                                match emails.get(index) {
                                    Some(email) => store.account_select_sync(email),
                                    None => Ok(()),
                                }
                            });
                            Task::none()
                        }
                        settings::Message::RemoveAccount(index) => {
                            self.change_store(|store| {
                                let mut emails: Vec<_> = store.accounts().keys().cloned().collect();
                                emails.sort();
                                match emails.get(index) {
                                    Some(email) => crate::refresh::remove_account(store, email),
                                    None => Ok(()),
                                }
                            });
                            Task::none()
                        }
                        settings::Message::ExportP12 => {
                            if let Some(account) = self
                                .account_store
                                .as_ref()
                                .and_then(|s| s.selected_account().cloned())
                            {
                                std::thread::spawn(move || {
                                    let rt = tokio::runtime::Builder::new_current_thread()
                                        .enable_all()
                                        .build()
                                        .unwrap();

                                    let _ = rt.block_on(async move {
                                        crate::subscriptions::export_certificate(account).await
                                    });
                                });
                            }
                            Task::none()
                        }
                        settings::Message::ToggleAutoStart(enabled) => {
                            if let Err(err) = crate::startup::set_auto_start_enabled(enabled) {
                                log::error!("Failed to update auto-start: {err}");
                            }
                            Task::none()
                        }
                        settings::Message::FetchTeams(ref email) => {
                            if let Some(account_store) = &self.account_store {
                                if let Some(account) = account_store.accounts().get(email) {
                                    let account_clone = account.clone();
                                    let email_clone = email.clone();

                                    return Task::perform(
                                        async move {
                                            let (tx, rx) = std::sync::mpsc::channel();

                                            std::thread::spawn(move || {
                                                let rt = tokio::runtime::Runtime::new().unwrap();
                                                let result = rt.block_on(async move {
                                                    crate::subscriptions::fetch_teams(
                                                        &account_clone,
                                                    )
                                                    .await
                                                    .unwrap_or_else(|e| {
                                                        log::error!("Failed to fetch teams: {}", e);
                                                        Vec::new()
                                                    })
                                                });
                                                let _ = tx.send(result);
                                            });

                                            rx.recv().unwrap_or_default()
                                        },
                                        move |teams| {
                                            Message::SettingsScreen(settings::Message::TeamsLoaded(
                                                email_clone,
                                                teams,
                                            ))
                                        },
                                    );
                                }
                            }
                            screen.update(msg).map(Message::SettingsScreen)
                        }
                        settings::Message::SelectTeam(ref email, ref team_id) => {
                            let task = screen.update(msg.clone()).map(Message::SettingsScreen);
                            self.change_store(|store| {
                                store.update_account_team_sync(email, team_id.clone())
                            });
                            task
                        }
                        settings::Message::SelectLocale(choice) => {
                            self.selected_locale = choice.clone();
                            let effective = choice
                                .clone()
                                .or_else(|| current_locale::current_locale().ok())
                                .unwrap_or_else(|| "en".to_string());
                            rust_i18n::set_locale(&effective);
                            self.change_store(|store| store.set_locale_sync(choice));
                            Task::none()
                        }
                        _ => screen.update(msg).map(Message::SettingsScreen),
                    }
                } else {
                    Task::none()
                }
            }
            Message::InstallerScreen(msg) => {
                if let ImpactorScreen::Installer(ref mut screen) = self.current_screen {
                    match msg {
                        package::Message::Back => Task::done(Message::PreviousScreen),
                        package::Message::RequestInstallation => {
                            if screen.selected_package.is_none() {
                                return Task::none();
                            }

                            use plume_utils::SignerMode;
                            if matches!(screen.options.mode, SignerMode::Pem) {
                                if self
                                    .account_store
                                    .as_ref()
                                    .and_then(|s| s.selected_account())
                                    .is_none()
                                {
                                    self.pending_installation = true;

                                    let (login_window, task) = login_window::LoginWindow::new();
                                    let id = login_window.window_id().unwrap();
                                    self.login_windows.insert(id, login_window);
                                    return task
                                        .map(move |msg| Message::LoginWindowMessage(id, msg));
                                }
                            }

                            self.start_installation_task()
                        }
                        _ => screen.update(msg).map(Message::InstallerScreen),
                    }
                } else {
                    Task::none()
                }
            }
            Message::ProgressScreen(msg) => {
                if let ImpactorScreen::Progress(ref mut screen) = self.current_screen {
                    match msg {
                        progress::Message::Back => Task::done(Message::PreviousScreen),
                        progress::Message::InstallationFinished => {
                            Task::done(Message::UpdateTrayMenu)
                        }
                        _ => screen.update(msg).map(Message::ProgressScreen),
                    }
                } else {
                    Task::none()
                }
            }
            Message::RefreshAppNow { udid, app_path } => {
                if let Some(daemon_devices) = REFRESH_DAEMON_DEVICES.get() {
                    let daemon_devices = daemon_devices.clone();

                    std::thread::spawn(move || {
                        let rt = tokio::runtime::Builder::new_current_thread()
                            .enable_all()
                            .build()
                            .unwrap();

                        rt.block_on(refresh_now(daemon_devices, udid, app_path));
                    });
                }
                Task::done(Message::UpdateTrayMenu)
            }
            Message::ForgetApp { udid, app_path } => {
                self.change_store(|store| {
                    let Some(mut refresh_device) = store.get_refresh_device(&udid).cloned() else {
                        return Ok(());
                    };
                    let (forgotten, kept): (Vec<_>, Vec<_>) = refresh_device
                        .apps
                        .into_iter()
                        .partition(|app| app.path.to_string_lossy() == app_path);
                    refresh_device.apps = kept;

                    if refresh_device.apps.is_empty() {
                        store.remove_refresh_device_sync(&udid)?;
                    } else {
                        store.add_or_update_refresh_device_sync(refresh_device)?;
                    }

                    std::thread::spawn(move || {
                        for app in forgotten {
                            match std::fs::remove_dir_all(&app.path) {
                                Ok(()) => log::info!("Deleted app at {:?}", app.path),
                                Err(e) => {
                                    log::error!("Failed to delete app at {:?}: {e}", app.path)
                                }
                            }
                        }
                    });
                    Ok(())
                });
                Task::done(Message::UpdateTrayMenu)
            }
            Message::UpdateTrayMenu => {
                self.account_store = Some(Self::init_account_store_sync());

                if let Some(store) = &self.account_store {
                    match &mut self.tray {
                        Some(existing_tray) => {
                            existing_tray.update_refresh_apps(&store);
                        }
                        None => {
                            let mut new_tray = ImpactorTray::new();
                            new_tray.update_refresh_apps(&store);
                            self.tray = Some(new_tray);
                        }
                    }
                }
                Task::none()
            }
            Message::StartInstallation => Task::none(),
        }
    }

    fn update_updates(&mut self, message: updates::Message) -> Task<Message> {
        use updates::Message as Updates;

        match message {
            Updates::EditLink(link) => self.updates.link = link,
            Updates::AddSource => match crate::updates::normalize_url(&self.updates.link) {
                Ok(url) => {
                    self.updates.link.clear();
                    self.updates.error = None;
                    self.change_store(|store| store.source_add_sync(url));
                    return self.update_updates(Updates::Check);
                }
                Err(e) => self.updates.error = Some(e),
            },
            Updates::RemoveSource(url) => {
                self.updates.sources.retain(|source| source.url != url);
                self.updates.failed.retain(|(failed, _)| *failed != url);
                self.change_store(|store| store.source_remove_sync(&url));
            }
            Updates::Check => {
                let urls = self.source_urls();
                if self.updates.checking || urls.is_empty() {
                    return Task::none();
                }
                self.updates.checking = true;
                return background(move |tx| async move {
                    let results = futures::future::join_all(urls.into_iter().map(|url| async {
                        let result = crate::updates::fetch(&url).await;
                        (url, result)
                    }))
                    .await;
                    let _ = tx.unbounded_send(Updates::Checked(results));
                });
            }
            Updates::Checked(results) => {
                self.updates.checking = false;
                let urls = self.source_urls();
                let missed = urls
                    .iter()
                    .any(|url| !results.iter().any(|(checked, _)| checked == url));

                self.updates.failed.clear();
                for (url, result) in results {
                    if !urls.contains(&url) {
                        continue;
                    }
                    match result {
                        Ok(source) => {
                            self.updates.sources.retain(|source| source.url != url);
                            self.updates.sources.push(source);
                        }
                        Err(e) => {
                            log::warn!("Failed to check an app source: {e}");
                            self.updates.failed.push((url, e));
                        }
                    }
                }
                self.announce_updates();

                // A source was added while the others were being checked.
                if missed {
                    return self.update_updates(Updates::Check);
                }
            }
            Updates::Get(app, install) => {
                if self.updates.download.is_some() {
                    return Task::none();
                }
                self.updates.download = Some((app.name.clone(), 0));
                self.updates.error = None;
                return background(move |tx| async move {
                    let result = crate::updates::download(&app, |percent| {
                        let _ = tx.unbounded_send(Updates::Progress(percent));
                    })
                    .await;
                    let _ = tx.unbounded_send(Updates::Downloaded(result, install));
                });
            }
            Updates::Progress(percent) => {
                if let Some((_, current)) = &mut self.updates.download {
                    *current = percent;
                }
            }
            Updates::Downloaded(result, install) => {
                self.updates.download = None;
                match result {
                    Ok(package) => {
                        if let Some((old, _)) = self.updates.ready.replace((package, install)) {
                            old.remove_package_stage();
                        }
                        // Elsewhere, the user finds it on the updates page when they return.
                        if matches!(self.current_screen, ImpactorScreen::Updates) {
                            self.open_downloaded();
                        }
                    }
                    Err(e) => self.updates.error = Some(e),
                }
            }
            Updates::Open => self.open_downloaded(),
            Updates::Back => return Task::done(Message::PreviousScreen),
        }
        Task::none()
    }

    fn source_urls(&self) -> Vec<String> {
        self.account_store
            .as_ref()
            .map(|store| store.sources().to_vec())
            .unwrap_or_default()
    }

    fn update_count(&self) -> usize {
        self.account_store
            .as_ref()
            .map_or(0, |store| self.updates.available(store).count())
    }

    /// Shows one notification for each new version.
    fn announce_updates(&mut self) {
        let Some(store) = &self.account_store else {
            return;
        };
        let updates: Vec<_> = self
            .updates
            .available(store)
            .map(|(app, install)| {
                let key = (
                    install.udid.clone(),
                    install.bundle_id.clone(),
                    app.version.clone(),
                );
                let text = t!(
                    "updates_notification",
                    name = app.name,
                    version = app.version
                );
                (key, text.to_string())
            })
            .collect();

        for (key, text) in updates {
            if self.updates.announced.insert(key) {
                std::thread::spawn(move || {
                    notify_rust::Notification::new()
                        .summary(crate::APP_NAME)
                        .body(&text)
                        .show()
                        .ok();
                });
            }
        }
    }

    /// Opens the install page for the downloaded app, set up as it was installed before.
    fn open_downloaded(&mut self) {
        let Some((package, install)) = self.updates.ready.take() else {
            return;
        };
        let mut options = SignerOptions::default();
        package.load_into_signer_options(&mut options);

        if let Some(install) = install {
            if let Some(device) = self.devices.iter().find(|d| d.udid == install.udid) {
                self.selected_device = Some(device.clone());
            }
            // Another account can't replace the app, it would install a second copy.
            if let Some(email) = &install.account {
                self.change_store(|store| match store.get_account(email) {
                    Some(_) => store.account_select_sync(email),
                    None => Ok(()),
                });
            }
            let selected = self
                .account_store
                .as_ref()
                .and_then(|store| store.selected_account())
                .map(|account| account.email().clone());
            options = crate::updates::options_for_update(&install, options, selected.as_deref());
        }

        self.current_screen =
            ImpactorScreen::Installer(package::PackageScreen::new(Some(package), options));
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let device_subscription = subscriptions::device_listener();

        let tray_subscription = subscriptions::tray_subscription();

        let hover_subscription = if let ImpactorScreen::Main(_) = self.current_screen {
            subscriptions::file_hover_subscription()
        } else {
            Subscription::none()
        };

        let progress_subscription =
            if let ImpactorScreen::Progress(ref progress) = self.current_screen {
                subscriptions::installation_progress_listener(progress.progress_rx.clone()).map(
                    |(status, progress_val)| {
                        Message::ProgressScreen(progress::Message::InstallationProgress(
                            status,
                            progress_val,
                        ))
                    },
                )
            } else {
                Subscription::none()
            };

        let tab_subscription = event::listen_with(|event, status, _window| match (event, status) {
            (
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: Key::Named(key::Named::Tab),
                    modifiers,
                    ..
                }),
                Status::Ignored,
            ) => Some(Message::TabPressed { shift: modifiers.shift() }),
            _ => None,
        });

        let tray_menu_refresh_subscription = subscriptions::tray_menu_refresh_subscription();
        let certificate_reset_subscription = subscriptions::certificate_reset_subscription();
        let relaunch_subscription = subscriptions::relaunch_subscription();

        let close_subscription = iced::event::listen_with(|event, _status, _id| {
            if let iced::Event::Window(window::Event::CloseRequested) = event {
                return Some(Message::HideWindow);
            }
            None
        });

        Subscription::batch(vec![
            device_subscription,
            tray_subscription,
            hover_subscription,
            progress_subscription,
            tray_menu_refresh_subscription,
            certificate_reset_subscription,
            relaunch_subscription,
            close_subscription,
            tab_subscription,
            subscriptions::update_check_subscription(),
        ])
    }

    pub fn view(&self, window_id: window::Id) -> Element<'_, Message> {
        if let Some(login_window) = self.login_windows.get(&window_id) {
            return login_window
                .view()
                .map(move |msg| Message::LoginWindowMessage(window_id, msg));
        }

        let has_device = self.selected_device.is_some();
        let screen_content = self.view_current_screen(has_device);
        let top_bar = self.view_top_bar();
        let base: Element<'_, Message> =
            container(column(vec![top_bar, screen_content]).spacing(appearance::THEME_PADDING))
                .padding(appearance::THEME_PADDING)
                .into();

        if self.certificate_reset_queue.front().is_some() {
            stack![base, self.view_certificate_reset_prompt()].into()
        } else {
            base
        }
    }

    fn view_current_screen(&self, has_device: bool) -> Element<'_, Message> {
        match &self.current_screen {
            ImpactorScreen::Main(screen) => {
                screen.view(self.update_count()).map(Message::MainScreen)
            },
            ImpactorScreen::Utilities(screen) => screen.view().map(Message::UtilitiesScreen),
            ImpactorScreen::Settings(screen) => screen
                .view(&self.account_store, &self.selected_locale)
                .map(Message::SettingsScreen),
            ImpactorScreen::Installer(screen) => {
                screen.view(has_device).map(Message::InstallerScreen)
            }
            ImpactorScreen::Progress(screen) => screen.view().map(Message::ProgressScreen),
            ImpactorScreen::Updates => self
                .updates
                .view(self.account_store.as_ref(), &self.devices)
                .map(Message::UpdatesScreen),
        }
    }

    fn view_top_bar(&self) -> Element<'_, Message> {
        let device_names = plume_utils::device_labels(&self.devices);
        let selected_device_name = self.selected_device.as_ref().and_then(|selected| {
            self.devices
                .iter()
                .position(|device| device.device_id == selected.device_id)
                .map(|index| device_names[index].clone())
        });
        let placeholder_str = selected_device_name
            .as_ref()
            .map(String::as_str)
            .unwrap_or("No Device");

        let right_button = if matches!(self.current_screen, ImpactorScreen::Settings(_)) {
            button(appearance::icon(appearance::CHEVRON_BACK))
                .on_press(Message::PreviousScreen)
                .style(appearance::s_button)
        } else if matches!(
            self.current_screen,
            ImpactorScreen::Utilities(_) | ImpactorScreen::Updates
        ) {
            button(appearance::icon(appearance::CHEVRON_BACK))
                .on_press(Message::PreviousScreen)
                .style(appearance::s_button)
        } else {
            button(appearance::icon(appearance::GEAR))
                .style(appearance::s_button)
                .on_press(Message::NavigateToScreen(ImpactorScreenType::Settings))
        };

        container(
            row![
                container(text("")).width(Fill),
                pick_list(
                    device_names,
                    selected_device_name.clone(),
                    Message::ComboBoxSelected
                )
                .style(appearance::s_pick_list)
                .placeholder(placeholder_str)
                .width(250),
                right_button
            ]
            .spacing(appearance::THEME_PADDING),
        )
        .width(Fill)
        .into()
    }

    fn view_certificate_reset_prompt(&self) -> Element<'_, Message> {
        let Some(request) = self.certificate_reset_queue.front() else {
            return container(text("")).into();
        };

        let actions = row![
            button(text("Cancel"))
                .on_press(Message::CancelCertificateReset)
                .style(appearance::s_button),
            button(text("Continue"))
                .on_press(Message::ConfirmCertificateReset)
                .style(appearance::p_button),
        ]
        .spacing(appearance::THEME_PADDING);

        let dialog = container(
            column![
                text("Certificate reset required").size(appearance::THEME_FONT_SIZE + 2.0),
                text(&request.message),
                actions,
            ]
            .spacing(appearance::THEME_PADDING),
        )
        .padding(appearance::THEME_PADDING * 2.0)
        .max_width(420.0)
        .style(|theme: &iced::Theme| container::Style {
            background: Some(iced::Background::Color(theme.palette().background)),
            border: iced::Border {
                width: 1.0,
                color: theme.palette().warning,
                radius: appearance::THEME_CORNER_RADIUS.into(),
            },
            ..Default::default()
        });

        container(dialog)
            .width(Fill)
            .height(Fill)
            .center(Fill)
            .style(|_theme: &iced::Theme| container::Style {
                background: Some(iced::Background::Color(iced::Color {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.45,
                })),
                ..Default::default()
            })
            .into()
    }

    fn navigate_to_screen(&mut self, screen_type: ImpactorScreenType) {
        match screen_type {
            ImpactorScreenType::Main => {
                if let ImpactorScreen::Installer(installer) = &self.current_screen {
                    Self::cleanup_package_stage(installer);
                }
                if let Some(installer) = self.installer_screen.take() {
                    Self::cleanup_package_stage(&installer);
                }

                self.current_screen = ImpactorScreen::Main(general::GeneralScreen::new());
            }
            ImpactorScreenType::Utilities => {
                self.current_screen = ImpactorScreen::Utilities(utilties::UtilitiesScreen::new(
                    self.selected_device.clone(),
                ));
            }
            ImpactorScreenType::Settings => {
                self.current_screen = ImpactorScreen::Settings(settings::SettingsScreen::new());
            }
            ImpactorScreenType::Progress => {
                self.current_screen = ImpactorScreen::Progress(progress::ProgressScreen::new());
            }
            _ => {}
        }
    }

    fn cleanup_package_stage(installer: &package::PackageScreen) {
        if !plume_utils::delete_after_finished() {
            return;
        }
        if let Some(package) = installer.selected_package.clone() {
            package.remove_package_stage();
        }
    }

    fn start_installation_task(&mut self) -> Task<Message> {
        if let ImpactorScreen::Installer(installer) = &self.current_screen {
            let Some(package) = installer.selected_package.clone() else {
                return Task::none();
            };

            let device = self.selected_device.clone();
            let options = installer.options.clone();
            let account = self
                .account_store
                .as_ref()
                .and_then(|s| s.selected_account().cloned());

            let (tx, rx) = std::sync::mpsc::channel();
            let progress_rx = std::sync::Arc::new(std::sync::Mutex::new(rx));

            let mut progress_screen = progress::ProgressScreen::new();
            progress_screen.start_installation(progress_rx.clone());

            let previous = std::mem::replace(
                &mut self.current_screen,
                ImpactorScreen::Progress(progress_screen),
            );
            if let ImpactorScreen::Installer(installer) = previous {
                if let Some(stale) = self.installer_screen.replace(installer) {
                    Self::cleanup_package_stage(&stale);
                }
            }

            std::thread::spawn(move || {
                let rt = tokio::runtime::Runtime::new().unwrap();
                let tx_error = tx.clone();
                rt.block_on(async move {
                    match subscriptions::run_installation(
                        &package,
                        device.as_ref(),
                        &options,
                        account.as_ref(),
                        &tx,
                    )
                    .await
                    {
                        Ok(_) => {
                            let _ = tx.send(("Installation complete!".to_string(), 100));
                        }
                        Err(e) => {
                            let _ = tx_error.send((format!("Error: {}", e), -1));
                        }
                    }
                });
            });

            Task::none()
        } else {
            Task::none()
        }
    }
}

/// Runs work that needs its own runtime, and passes on the messages it sends.
fn background<F>(
    work: impl FnOnce(iced::futures::channel::mpsc::UnboundedSender<updates::Message>) -> F
    + Send
    + 'static,
) -> Task<Message>
where
    F: Future<Output = ()>,
{
    let (tx, rx) = iced::futures::channel::mpsc::unbounded();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(work(tx));
    });
    Task::run(rx, Message::UpdatesScreen)
}

/// Refreshes one app because the user asked, waiting a minute for its device to show up.
async fn refresh_now(
    daemon_devices: crate::refresh::ConnectedDevices,
    udid: String,
    app_path: String,
) {
    let store = match subscriptions::load_store() {
        Ok(store) => store,
        Err(e) => {
            log::error!("Failed to load the accounts: {e}");
            return;
        }
    };
    let Some(refresh_device) = store.get_refresh_device(&udid) else {
        return;
    };
    let Some(app) = refresh_device
        .apps
        .iter()
        .find(|app| app.path.to_string_lossy() == app_path)
    else {
        return;
    };

    log::info!("Waiting for device {udid} to refresh {:?}", app.path);
    let start = std::time::Instant::now();
    let device = loop {
        let found = daemon_devices
            .lock()
            .ok()
            .and_then(|devices| devices.get(&udid).cloned());
        if let Some(device) = found {
            break device;
        }
        if start.elapsed() > std::time::Duration::from_secs(60) {
            crate::refresh::notify_failure(app, refresh_device, "the device is not connected");
            return;
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    };

    if let Err(e) = crate::refresh::RefreshDaemon::new()
        .refresh_app(&store, refresh_device, app, &device)
        .await
    {
        log::error!("Failed to refresh {:?} on device {udid}: {e}", app.path);
        crate::refresh::notify_failure(app, refresh_device, &e);
    }
}
