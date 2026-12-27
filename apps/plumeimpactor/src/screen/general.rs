use iced::widget::{button, column, container, image, row, text};
use iced::{Center, Color, Element, Fill, Task};
use plume_utils::Package;
use rust_i18n::t;

use crate::appearance;
use std::sync::OnceLock;

const INSTALL_IMAGE: &[u8] = include_bytes!("./general.png");
const INSTALL_IMAGE_HEIGHT: f32 = 130.0;
const GITHUB_URL: &str = "https://github.com/camhoc/Levada";
const ORIGINAL_URL: &str = "https://github.com/claration/Impactor";

#[derive(Debug, Clone)]
pub enum Message {
    FilesHovered,
    FilesHoveredLeft,
    FilesDropped(Vec<std::path::PathBuf>),
    OpenFileDialog,
    FileSelected(Option<std::path::PathBuf>),
    LoadFailed(String),
    NavigateToInstaller(plume_utils::Package),
    NavigateToUtilities,
    NavigateToUpdates,
    OpenGitHub,
    OpenOriginal,
}

#[derive(Debug, Clone, Default)]
pub struct GeneralScreen {
    error: Option<String>,
    loading: bool,
}

impl GeneralScreen {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::OpenFileDialog => {
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .add_filter(t!("ipa"), &["ipa", "tipa"])
                            .set_title(t!("select_ipa"))
                            .pick_file()
                            .await
                            .map(|file| file.path().to_path_buf())
                    },
                    Message::FileSelected,
                );
            }
            Message::FileSelected(Some(path)) => self.load_package(path),
            Message::FilesDropped(paths) => {
                let package = paths.into_iter().find(|path| {
                    path.extension().is_some_and(|e| {
                        e.eq_ignore_ascii_case("ipa") || e.eq_ignore_ascii_case("tipa")
                    })
                });
                match package {
                    Some(path) => self.load_package(path),
                    None => {
                        self.error = Some(t!("home_unsupported_file").to_string());
                        Task::none()
                    }
                }
            }
            Message::LoadFailed(reason) => {
                self.loading = false;
                self.error = Some(t!("home_invalid_file", reason = reason).to_string());
                Task::none()
            }
            Message::OpenGitHub => {
                let _ = open::that(GITHUB_URL);
                Task::none()
            }
            Message::OpenOriginal => {
                let _ = open::that(ORIGINAL_URL);
                Task::none()
            }
            _ => Task::none(),
        }
    }

    /// Reads the package on its own thread: copying a large IPA would freeze the window.
    fn load_package(&mut self, path: std::path::PathBuf) -> Task<Message> {
        if self.loading {
            return Task::none();
        }
        self.loading = true;
        self.error = None;

        let (tx, rx) = futures::channel::oneshot::channel();
        std::thread::spawn(move || {
            let _ = tx.send(Package::new(path).map_err(|e| e.to_string()));
        });
        Task::perform(
            async move {
                rx.await
                    .unwrap_or_else(|_| Err("Failed to read the package".to_string()))
            },
            |result| match result {
                Ok(package) => Message::NavigateToInstaller(package),
                Err(e) => Message::LoadFailed(e),
            },
        )
    }

    /// `updates` is how many installed apps have a newer version.
    pub fn view(&self, updates: usize) -> Element<'_, Message> {
        static INSTALL_IMAGE_HANDLE: OnceLock<image::Handle> = OnceLock::new();
        let image_handle =
            INSTALL_IMAGE_HANDLE.get_or_init(|| image::Handle::from_bytes(INSTALL_IMAGE));

        let screen_content = column![
            container(text("")).height(appearance::THEME_PADDING * 2.0),
            image(image_handle.clone()).height(INSTALL_IMAGE_HEIGHT),
            text(if self.loading {
                t!("utilities_loading")
            } else {
                t!("drag_and_drop")
            })
                .size(appearance::THEME_FONT_SIZE + 7.0)
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.3))
        ]
        .spacing(10)
        .align_x(Center);

        let screen_content = match &self.error {
            Some(error) => {
                screen_content.push(text(error).color(Color::from_rgb(1.0, 0.3, 0.3)))
            }
            None => screen_content,
        };

        let footer_links = row![
            button(appearance::icon_text(
                appearance::STAR,
                t!("star_us"),
                Some(Color::from_rgb(1.0, 0.75, 0.8)),
            ))
            .on_press(Message::OpenGitHub)
            .style(iced::widget::button::text),
            button(text("Based on Impactor by CLARATION").size(appearance::THEME_FONT_SIZE))
                .on_press(Message::OpenOriginal)
                .style(iced::widget::button::text)
        ];

        column![
            container(screen_content).center(Fill).height(Fill),
            container(footer_links).width(Fill),
            self.view_buttons(updates)
        ]
        .into()
    }

    fn view_buttons(&self, updates: usize) -> Element<'_, Message> {
        let (updates_label, updates_style): (_, fn(&_, _) -> _) = match updates {
            0 => (t!("updates_title"), appearance::s_button),
            count => (
                t!("updates_title_count", count = count),
                appearance::p_button,
            ),
        };

        container(
            row![
                button(appearance::icon_text(
                    appearance::WRENCH,
                    t!("utilities"),
                    None
                ))
                .on_press(Message::NavigateToUtilities)
                .width(Fill)
                .style(appearance::s_button),
                button(text(updates_label).align_x(Center).width(Fill))
                    .on_press(Message::NavigateToUpdates)
                    .width(Fill)
                    .style(updates_style),
                button(appearance::icon_text(
                    appearance::DOWNLOAD,
                    t!("import_ipa"),
                    None
                ))
                .on_press_maybe((!self.loading).then_some(Message::OpenFileDialog))
                .width(Fill)
                .style(appearance::s_button)
            ]
            .spacing(appearance::THEME_PADDING),
        )
        .width(Fill)
        .into()
    }
}
