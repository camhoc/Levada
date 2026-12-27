use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct RefreshDevice {
    pub udid: String,          // Device UDID
    pub name: String,          // Device name
    pub account: String,       // Email
    pub apps: Vec<RefreshApp>, // Device apps to refresh
    pub is_mac: bool,          // m1 sideloading
}

impl RefreshDevice {
    /// Email of the account that signs `app`.
    pub fn account_for<'a>(&'a self, app: &'a RefreshApp) -> &'a str {
        app.account.as_deref().unwrap_or(&self.account)
    }
}

// custom entitlements not supported
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct RefreshApp {
    pub path: PathBuf,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub bundle_id: Option<String>,
    pub scheduled_refresh: DateTime<Utc>, // the scheduled refresh time will happen a day before expiration
    /// Email of the account that signed this app; None falls back to the device's.
    #[serde(default)]
    pub account: Option<String>,
    #[serde(default)]
    pub single_profile: bool,
    /// Certificate the stored copy was signed with; a different one needs a reinstall.
    #[serde(default)]
    pub certificate_serial: Option<String>,
}

/// An app Levada installed, remembered so a newer version can be offered and installed over it.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct InstalledApp {
    pub udid: String,
    /// The name of the device.
    pub device: String,
    /// The identifier it has on the device.
    pub bundle_id: String,
    /// The identifier it had before signing, which is what app sources list.
    pub source_id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub build: Option<String>,
    /// Email of the account that signed it.
    #[serde(default)]
    pub account: Option<String>,
    /// The signing options it was installed with.
    #[serde(default)]
    pub options: serde_json::Value,
}

// to support autorefreshing of apps we need to store a modified copy of the app first
// MISAGENT:
//   for this, we can just reregister the bundle and collect the provisioning profiles,
//
// MANUAL (CERTIFICATE REVOKED):
//   we have a modified copy of the app already, we can just resign and register the bundle and attempt to install it

// TODO: replace substrate with ellekit
// TODO: maybe some 26.0 macho fixes.
