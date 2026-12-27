use iced::widget::{button, column, container, row, scrollable, text, text_input};
use iced::{Center, Color, Element, Fill};
use plume_store::{AccountStore, InstalledApp};
use plume_utils::{Device, Package, PlistInfoTrait};
use rust_i18n::t;

use crate::appearance;
use crate::updates::{Source, SourceApp};

#[derive(Debug, Clone)]
pub enum Message {
    EditLink(String),
    AddSource,
    RemoveSource(String),
    Check,
    /// The answers of the sources, by address.
    Checked(Vec<(String, Result<Source, String>)>),
    /// Downloads an app, to replace this installed one if there is one.
    Get(SourceApp, Option<InstalledApp>),
    Progress(u8),
    Downloaded(Result<Package, String>, Option<InstalledApp>),
    /// Opens the install page for the downloaded app.
    Open,
    Back,
}

/// What is known about the app sources. It outlives the page, so a check or a download goes on
/// while the user is elsewhere.
#[derive(Debug, Default)]
pub struct Updates {
    pub link: String,
    pub sources: Vec<Source>,
    /// The addresses that failed, and why.
    pub failed: Vec<(String, String)>,
    pub checking: bool,
    /// The name of the app being downloaded, and its percentage.
    pub download: Option<(String, u8)>,
    /// The downloaded app, until its install page is opened.
    pub ready: Option<(Package, Option<InstalledApp>)>,
    pub error: Option<String>,
    /// The updates that a notification was already shown for.
    pub announced: std::collections::HashSet<(String, String, String)>,
}

impl Updates {
    /// The installed apps that have a newer version, with that version.
    pub fn available<'a>(
        &'a self,
        store: &'a AccountStore,
    ) -> impl Iterator<Item = (&'a SourceApp, &'a InstalledApp)> {
        self.sources
            .iter()
            .flat_map(|source| &source.apps)
            .flat_map(|app| store.installs().iter().map(move |install| (app, install)))
            .filter(|(app, install)| app.updates(install))
    }

    pub fn view<'a>(
        &'a self,
        store: Option<&'a AccountStore>,
        devices: &'a [Device],
    ) -> Element<'a, Message> {
        let Some(store) = store else {
            return text(t!("utilities_loading")).into();
        };

        let link = text_input("https://example.com/apps.json", &self.link)
            .on_input(Message::EditLink)
            .on_submit(Message::AddSource)
            .padding(8)
            .width(Fill);
        let add = button(text(t!("updates_add")))
            .on_press_maybe((!self.link.trim().is_empty()).then_some(Message::AddSource))
            .style(appearance::s_button);

        let mut content = column![
            text(t!("updates_helper")),
            row![link, add]
                .spacing(appearance::THEME_PADDING)
                .align_y(Center),
        ]
        .spacing(appearance::THEME_PADDING);

        if let Some(error) = &self.error {
            content = content.push(error_text(error));
        }
        if let Some((name, percent)) = &self.download {
            content = content.push(text(t!(
                "updates_downloading",
                name = name,
                percent = percent
            )));
        }

        if let Some((package, _)) = &self.ready {
            content = content.push(app_row(
                package.get_name().unwrap_or_default(),
                Some(t!("updates_downloaded").to_string()),
                t!("install").to_string(),
                Some(Message::Open),
                true,
            ));
        }

        for (app, install) in self.available(store) {
            let connected = devices.iter().any(|device| device.udid == install.udid);
            let detail = if connected {
                install.device.clone()
            } else {
                t!("updates_connect", device = install.device).to_string()
            };
            let get = Message::Get(app.clone(), Some(install.clone()));
            content = content.push(app_row(
                format!("{}: {} → {}", app.name, install.version, app.version),
                Some(detail),
                t!("updates_update").to_string(),
                (connected && self.download.is_none()).then_some(get),
                true,
            ));
        }

        for address in store.sources() {
            let source = self.sources.iter().find(|source| source.url == *address);
            let failure = self.failed.iter().find(|(url, _)| url == address);

            content = content.push(
                row![
                    text(source.map_or(address.as_str(), |source| &source.name))
                        .size(appearance::THEME_FONT_SIZE + 2.0)
                        .width(Fill),
                    button(text(t!("updates_remove")))
                        .on_press(Message::RemoveSource(address.clone()))
                        .style(appearance::s_button),
                ]
                .spacing(appearance::THEME_PADDING)
                .align_y(Center),
            );
            if let Some((_, error)) = failure {
                content = content.push(error_text(error));
            }
            for app in source.into_iter().flat_map(|source| &source.apps) {
                let installs = || {
                    store
                        .installs()
                        .iter()
                        .filter(|install| install.source_id == app.bundle_id)
                };
                // Listed above.
                if installs().any(|install| app.updates(install)) {
                    continue;
                }
                let (label, get) = if installs().next().is_some() {
                    (t!("updates_up_to_date"), None)
                } else {
                    let get = Message::Get(app.clone(), None);
                    (t!("install"), self.download.is_none().then_some(get))
                };
                content = content.push(app_row(
                    format!("{} {}", app.name, app.version),
                    None,
                    label.to_string(),
                    get,
                    false,
                ));
            }
        }

        let check_label = if self.checking {
            t!("updates_checking")
        } else {
            t!("updates_check")
        };
        let can_check = !self.checking && !store.sources().is_empty();
        let buttons = row![
            button(appearance::icon_text(
                appearance::CHEVRON_BACK,
                t!("back"),
                None
            ))
            .on_press(Message::Back)
            .style(appearance::s_button)
            .width(Fill),
            button(text(check_label).align_x(Center).width(Fill))
                .on_press_maybe(can_check.then_some(Message::Check))
                .style(appearance::s_button)
                .width(Fill),
        ]
        .spacing(appearance::THEME_PADDING);

        column![
            container(scrollable(content.width(Fill)).spacing(appearance::THEME_PADDING))
                .width(Fill)
                .height(Fill),
            buttons
        ]
        .spacing(appearance::THEME_PADDING)
        .into()
    }
}

fn app_row<'a>(
    title: String,
    detail: Option<String>,
    label: String,
    message: Option<Message>,
    is_primary: bool,
) -> Element<'a, Message> {
    let style = if is_primary {
        appearance::p_button
    } else {
        appearance::s_button
    };
    let mut description = column![text(title)].spacing(2).width(Fill);
    if let Some(detail) = detail {
        description = description.push(text(detail).color(Color::from_rgb(0.7, 0.7, 0.7)));
    }
    row![
        description,
        button(text(label)).on_press_maybe(message).style(style),
    ]
    .spacing(appearance::THEME_PADDING)
    .align_y(Center)
    .into()
}

fn error_text(error: &str) -> Element<'_, Message> {
    text(error).color(Color::from_rgb(0.9, 0.2, 0.2)).into()
}
