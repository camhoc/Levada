//! Checks AltStore-style app sources for newer versions of installed apps, and downloads them.
//! Nothing is installed from here: a download only opens the usual install page.

use std::cmp::Ordering;
use std::io::Write;
use std::time::Duration;

use plume_store::InstalledApp;
use plume_utils::{Package, PlistInfoTrait, SignerMode, SignerOptions};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

const SOURCE_LIMIT: usize = 32 * 1024 * 1024;
const PACKAGE_LIMIT: u64 = 8 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub url: String,
    pub name: String,
    pub apps: Vec<SourceApp>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SourceApp {
    pub name: String,
    pub bundle_id: String,
    pub version: String,
    pub build: Option<String>,
    pub download_url: String,
    pub sha256: Option<String>,
}

impl SourceApp {
    /// Whether this is a newer version of an installed app.
    pub fn updates(&self, install: &InstalledApp) -> bool {
        if self.bundle_id != install.source_id {
            return false;
        }
        match compare_versions(&self.version, &install.version) {
            Ordering::Greater => true,
            Ordering::Equal => match (&self.build, &install.build) {
                (Some(new), Some(old)) => compare_versions(new, old) == Ordering::Greater,
                _ => false,
            },
            Ordering::Less => false,
        }
    }
}

/// Compares the numbers of two versions. Anything after them, such as "-beta", is ignored: it is
/// better to miss an update than to offer an older version as one.
fn compare_versions(a: &str, b: &str) -> Ordering {
    let numbers = |version: &str| -> Vec<u64> {
        version
            .trim()
            .trim_start_matches(['v', 'V'])
            .split('.')
            .map_while(|part| {
                let digits =
                    part.len() - part.trim_start_matches(|c: char| c.is_ascii_digit()).len();
                part[..digits].parse().ok()
            })
            .collect()
    };
    let (a, b) = (numbers(a), numbers(b));
    (0..a.len().max(b.len()))
        .map(|i| {
            let part = |v: &[u64]| v.get(i).copied().unwrap_or(0);
            part(&a).cmp(&part(&b))
        })
        .find(|order| order.is_ne())
        .unwrap_or(Ordering::Equal)
}

#[derive(Deserialize)]
struct RawSource {
    name: Option<String>,
    apps: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawApp {
    name: String,
    bundle_identifier: String,
    #[serde(default)]
    versions: Vec<RawVersion>,
    // Older sources describe their only version on the app itself.
    #[serde(flatten)]
    latest: RawVersion,
}

#[derive(Deserialize)]
struct RawVersion {
    version: Option<String>,
    #[serde(rename = "buildVersion")]
    build: Option<String>,
    #[serde(rename = "downloadURL")]
    download_url: Option<String>,
    sha256: Option<String>,
}

fn parse(url: &str, data: &[u8]) -> Result<Source, String> {
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    let raw: RawSource =
        serde_json::from_slice(data).map_err(|e| format!("This is not an app source ({e})"))?;
    Ok(Source {
        url: url.to_string(),
        name: raw.name.unwrap_or_else(|| url.to_string()),
        // One broken entry must not hide the rest of the source.
        apps: raw.apps.into_iter().filter_map(parse_app).collect(),
    })
}

fn parse_app(value: Value) -> Option<SourceApp> {
    let app: RawApp = serde_json::from_value(value).ok()?;
    // The format lists the newest version first.
    let latest = app
        .versions
        .into_iter()
        .find(|v| v.version.is_some() && v.download_url.is_some())
        .unwrap_or(app.latest);
    Some(SourceApp {
        name: app.name,
        bundle_id: app.bundle_identifier,
        version: latest.version?,
        build: latest.build,
        download_url: latest.download_url?,
        sha256: latest.sha256.filter(|hash| !hash.is_empty()),
    })
}

/// The options an app was installed with, to install a newer version over it. `defaults` are the
/// new version's own, and `account` is the one that will sign it.
pub fn options_for_update(
    install: &InstalledApp,
    defaults: SignerOptions,
    account: Option<&str>,
) -> SignerOptions {
    let Ok(mut options) = serde_json::from_value::<SignerOptions>(install.options.clone()) else {
        return defaults;
    };
    // The new version says what these are.
    options.app = defaults.app;
    options.custom_version = None;
    options.install_mode = defaults.install_mode;
    // Files may have been moved since.
    options.custom_icon.take_if(|path| !path.exists());
    options.custom_entitlements.take_if(|path| !path.exists());
    if let Some(tweaks) = &mut options.tweaks {
        tweaks.retain(|path| path.exists());
    }
    // The same identifier makes it replace the installed app and keep its data. Another Apple
    // account isn't allowed to use it.
    let same_signer = options.mode != SignerMode::Pem || install.account.as_deref() == account;
    options.custom_identifier = same_signer.then(|| install.bundle_id.clone());
    options
}

/// Turns what the user typed into an HTTPS address.
pub fn normalize_url(input: &str) -> Result<String, String> {
    let input = input.trim();
    let url = if input.contains("://") {
        input.to_string()
    } else {
        format!("https://{input}")
    };
    match reqwest::Url::parse(&url) {
        Ok(url) if url.scheme() == "https" && url.has_host() => Ok(url.into()),
        _ => Err("Enter a link that starts with https://".to_string()),
    }
}

/// Only HTTPS is allowed, redirects included: what is downloaded ends up on a device.
fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .https_only(true)
        .user_agent(crate::APP_NAME)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| describe(&e))
}

async fn get(url: &str) -> Result<reqwest::Response, String> {
    client()?
        .get(url)
        .send()
        .await
        .and_then(|response| response.error_for_status())
        .map_err(|e| describe(&e))
}

/// The error with its causes: reqwest's own message leaves out why a request failed.
fn describe(error: &reqwest::Error) -> String {
    let mut message = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        message = format!("{message}: {cause}");
        source = cause.source();
    }
    message
}

pub async fn fetch(url: &str) -> Result<Source, String> {
    let mut response = get(url).await?;
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| describe(&e))? {
        if data.len() + chunk.len() > SOURCE_LIMIT {
            return Err("This app source is too large".to_string());
        }
        data.extend_from_slice(&chunk);
    }
    parse(url, &data)
}

/// Downloads and opens a package. `on_progress` gets a percentage when the size is known.
pub async fn download(app: &SourceApp, on_progress: impl FnMut(u8)) -> Result<Package, String> {
    let path = std::env::temp_dir().join(format!("plume_download_{}.ipa", uuid::Uuid::new_v4()));
    let result = download_to(app, &path, on_progress)
        .await
        .and_then(|()| Package::new(path.clone()).map_err(|e| e.to_string()));
    // The package keeps its own copy.
    std::fs::remove_file(path).ok();

    // It may replace an installed app, so it must be the app that the source promised.
    let package = result?;
    if package.get_bundle_identifier().as_deref() != Some(app.bundle_id.as_str()) {
        package.remove_package_stage();
        return Err("The download is a different app than the source says".to_string());
    }
    Ok(package)
}

async fn download_to(
    app: &SourceApp,
    path: &std::path::Path,
    mut on_progress: impl FnMut(u8),
) -> Result<(), String> {
    let mut response = get(&app.download_url).await?;
    let total = response.content_length().filter(|total| *total > 0);

    let mut file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut received = 0;
    let mut last_percent = 0;
    while let Some(chunk) = response.chunk().await.map_err(|e| describe(&e))? {
        received += chunk.len() as u64;
        if received > PACKAGE_LIMIT {
            return Err("This app is too large".to_string());
        }
        file.write_all(&chunk).map_err(|e| e.to_string())?;
        hasher.update(&chunk);

        let percent = total.map_or(0, |total| (received * 100 / total).min(100) as u8);
        if percent != last_percent {
            on_progress(percent);
            last_percent = percent;
        }
    }

    verify_hash(&hasher.finalize(), app.sha256.as_deref())
}

fn verify_hash(actual: &[u8], expected: Option<&str>) -> Result<(), String> {
    let actual: String = actual.iter().map(|byte| format!("{byte:02x}")).collect();
    match expected {
        Some(expected) if !expected.trim().eq_ignore_ascii_case(&actual) => Err(
            "The download doesn't match the checksum in the app source, so it was thrown away"
                .to_string(),
        ),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn install(version: &str, build: Option<&str>) -> InstalledApp {
        InstalledApp {
            udid: "udid".to_string(),
            device: "iPhone".to_string(),
            bundle_id: "a.b.TEAM".to_string(),
            source_id: "a.b".to_string(),
            name: "App".to_string(),
            version: version.to_string(),
            build: build.map(str::to_string),
            account: None,
            options: Value::Null,
        }
    }

    #[test]
    fn only_a_newer_version_of_the_same_app_is_an_update() {
        let app = |id: &str, version: &str, build: Option<&str>| SourceApp {
            name: "App".to_string(),
            bundle_id: id.to_string(),
            version: version.to_string(),
            build: build.map(str::to_string),
            download_url: String::new(),
            sha256: None,
        };
        for (version, build, expected) in [
            ("0.3.19", None, true),
            ("0.3.9", None, false),
            ("0.3.13", None, false),
            ("0.3.13", Some("314"), true),
            ("0.3.13", Some("313"), false),
            ("v0.4", None, true),
            ("0.3.13-beta", None, false),
            ("nightly", None, false),
        ] {
            assert_eq!(
                app("a.b", version, build).updates(&install("0.3.13", Some("313"))),
                expected,
                "{version} {build:?}"
            );
        }
        assert!(!app("a.c", "9.0", None).updates(&install("0.3.13", None)));
    }

    #[test]
    fn reads_new_and_old_entries_and_skips_broken_ones() {
        let source = parse(
            "https://example.com",
            br#"{"name": "Test", "apps": [
                {"name": "New", "bundleIdentifier": "n", "versions": [
                    {"version": "2.0", "buildVersion": "20", "downloadURL": "https://a/2.ipa", "sha256": "ab"},
                    {"version": "1.0", "downloadURL": "https://a/1.ipa"}]},
                {"name": "Old", "bundleIdentifier": "o", "version": "1.1", "downloadURL": "https://a/old.ipa", "size": "?"},
                {"name": "No download", "bundleIdentifier": "x"},
                {"bundleIdentifier": "no.name"}
            ]}"#,
        )
        .unwrap();
        let summary: Vec<_> = source
            .apps
            .iter()
            .map(|a| {
                (
                    a.bundle_id.as_str(),
                    a.version.as_str(),
                    a.build.as_deref(),
                    a.sha256.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            [
                ("n", "2.0", Some("20"), Some("ab")),
                ("o", "1.1", None, None)
            ]
        );
        assert!(parse("https://example.com", b"<html></html>").is_err());
    }

    #[test]
    fn an_update_keeps_the_options_and_replaces_the_app() {
        let installed_with = SignerOptions {
            custom_name: Some("Mine".to_string()),
            custom_version: Some("9".to_string()),
            tweaks: Some(vec!["/does/not/exist.dylib".into()]),
            refresh: true,
            ..Default::default()
        };
        let install = InstalledApp {
            account: Some("a@example.com".to_string()),
            options: serde_json::to_value(installed_with).unwrap(),
            ..install("1.0", None)
        };

        let options = options_for_update(&install, SignerOptions::default(), Some("a@example.com"));
        assert_eq!(options.custom_name.as_deref(), Some("Mine"));
        assert_eq!(options.custom_version, None);
        assert_eq!(options.tweaks, Some(vec![]));
        assert!(options.refresh);
        assert_eq!(options.custom_identifier.as_deref(), Some("a.b.TEAM"));

        let other = options_for_update(&install, SignerOptions::default(), Some("b@example.com"));
        assert_eq!(other.custom_identifier, None);
    }

    #[test]
    fn addresses_must_be_https() {
        assert_eq!(
            normalize_url(" example.com/a.json ").unwrap(),
            "https://example.com/a.json"
        );
        for bad in ["http://example.com", "file:///etc/passwd", "", "https://"] {
            assert!(normalize_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_wrong_checksum_is_refused() {
        let hash = Sha256::digest(b"data");
        let hex: String = hash.iter().map(|b| format!("{b:02X}")).collect();
        assert!(verify_hash(&hash, None).is_ok());
        assert!(verify_hash(&hash, Some(&hex)).is_ok());
        assert!(verify_hash(&hash, Some("00")).is_err());
    }
}
