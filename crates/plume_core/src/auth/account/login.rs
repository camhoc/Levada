use omnisette::{AnisetteConfiguration, CLIENT_USER_AGENT};
use plist::{Dictionary, Value};
use reqwest::header::{HeaderMap, HeaderValue};
use sha2::{Digest, Sha256};
use srp::groups::G2048;

use crate::Error;

use crate::auth::account::{check_error, field, parse_response};
use crate::auth::anisette_data::AnisetteData;
use crate::auth::{
    Account, ChallengeRequest, ChallengeRequestBody, GSA_ENDPOINT, InitRequest, InitRequestBody,
    LoginState, RequestHeader, TrustedPhoneNumber, TwoFactorAction, TwoFactorMethod,
    TwoFactorRequest, header_value,
};

/// The app the password exchange says it comes from. Since 2026-12-25 Apple answers a sign-in that
/// names none with -20970, "Your account information was entered incorrectly", without looking at
/// the account. Any name works, so it's our own.
const CLIENT_APP_NAME: &str = "Levada";
const CLIENT_BUNDLE_ID: &str = "io.github.camhoc.Levada";

/// Apple's code for a sign-in whose anisette identity it won't accept. It refuses most new ones,
/// and keeps refusing the same one.
const IDENTITY_REFUSED: i64 = -29004;
/// How many identities to try for one sign-in. SideInstaller measured 27 of 326 new ones accepted on
/// 2026-12-25, so four would fail together in most sign-ins. Each takes a few seconds.
const MAX_IDENTITIES: u32 = 20;

impl Account {
    pub async fn login(
        appleid_closure: impl Fn() -> Result<(String, String), String>,
        tfa_closure: impl Fn(TwoFactorRequest) -> Result<TwoFactorAction, String>,
        config: AnisetteConfiguration,
    ) -> Result<Account, Error> {
        let anisette = AnisetteData::new(config).await?;
        Account::login_with_anisette(appleid_closure, tfa_closure, anisette).await
    }

    pub async fn login_with_anisette<
        F: Fn() -> Result<(String, String), String>,
        G: Fn(TwoFactorRequest) -> Result<TwoFactorAction, String>,
    >(
        appleid_closure: F,
        tfa_closure: G,
        anisette: AnisetteData,
    ) -> Result<Account, Error> {
        let mut _self = Account::new_with_anisette(anisette)?;
        let (username, password) = appleid_closure().map_err(|e| {
            Error::AuthSrpWithMessage(0, format!("Failed to get Apple ID credentials: {}", e))
        })?;

        let mut attempt = 1;
        let mut response = loop {
            match _self.login_email_pass(&username, &password).await {
                Err(Error::AuthSrpWithMessage(IDENTITY_REFUSED, message))
                    if attempt < MAX_IDENTITIES =>
                {
                    log::warn!("Apple refused identity {attempt}, trying a new one: {message}");
                    let mut anisette = _self.anisette.lock().await;
                    *anisette = anisette.renew().await?;
                    attempt += 1;
                }
                result => break result?,
            }
        };
        // Cached so the caller can be offered an SMS fallback even when a trusted
        // device handled the push. Fetched lazily the first time 2FA is needed.
        let mut trusted_phone_numbers: Vec<TrustedPhoneNumber> = Vec::new();
        // A mistyped code re-prompts instead of aborting the whole sign-in.
        const MAX_CODE_ATTEMPTS: u32 = 5;
        let mut rejected_codes: u32 = 0;
        let mut code_rejected = false;

        loop {
            match response {
                LoginState::NeedsDevice2FA => {
                    response = _self.send_2fa_to_devices().await?;
                    if trusted_phone_numbers.is_empty() {
                        if let Ok(extras) = _self.get_auth_extras().await {
                            trusted_phone_numbers = extras.trusted_phone_numbers;
                        }
                    }
                }
                LoginState::Needs2FAVerification => {
                    if trusted_phone_numbers.is_empty() {
                        if let Ok(extras) = _self.get_auth_extras().await {
                            trusted_phone_numbers = extras.trusted_phone_numbers;
                        }
                    }
                    let request = TwoFactorRequest {
                        method: TwoFactorMethod::Device,
                        trusted_phone_numbers: trusted_phone_numbers.clone(),
                        previous_code_rejected: std::mem::take(&mut code_rejected),
                    };
                    match tfa_closure(request).map_err(|e| {
                        Error::AuthSrpWithMessage(0, format!("Failed to get 2FA code: {}", e))
                    })? {
                        TwoFactorAction::SubmitCode(code) => match _self.verify_2fa(code).await {
                            Ok(next) => response = next,
                            // -21669: incorrect verification code.
                            Err(Error::AuthSrpWithMessage(-21669, _) | Error::Bad2faCode)
                                if rejected_codes + 1 < MAX_CODE_ATTEMPTS =>
                            {
                                rejected_codes += 1;
                                code_rejected = true;
                                response = LoginState::Needs2FAVerification;
                            }
                            Err(e) => return Err(e),
                        },
                        TwoFactorAction::SendSms(id) => {
                            response = _self.send_sms_2fa_to_devices(id).await?
                        }
                    }
                }
                LoginState::NeedsSMS2FA => {
                    if trusted_phone_numbers.is_empty() {
                        if let Ok(extras) = _self.get_auth_extras().await {
                            trusted_phone_numbers = extras.trusted_phone_numbers;
                            // HTTP 201 from /auth means Apple already texted a code. Asking
                            // for another would invalidate it and leave the user with two
                            // codes, only the second of which works.
                            if let Some(state) = extras.new_state {
                                response = state;
                                continue;
                            }
                        }
                    }
                    let id = trusted_phone_numbers.first().map(|p| p.id).unwrap_or(1);
                    response = _self.send_sms_2fa_to_devices(id).await?;
                }
                LoginState::NeedsSMS2FAVerification(body) => {
                    let request = TwoFactorRequest {
                        method: TwoFactorMethod::Sms,
                        trusted_phone_numbers: trusted_phone_numbers.clone(),
                        previous_code_rejected: std::mem::take(&mut code_rejected),
                    };
                    match tfa_closure(request).map_err(|e| {
                        Error::AuthSrpWithMessage(0, format!("Failed to get SMS 2FA code: {}", e))
                    })? {
                        TwoFactorAction::SubmitCode(code) => {
                            match _self.verify_sms_2fa(code, body.clone()).await {
                                Ok(next) => response = next,
                                Err(Error::Bad2faCode)
                                    if rejected_codes + 1 < MAX_CODE_ATTEMPTS =>
                                {
                                    rejected_codes += 1;
                                    code_rejected = true;
                                    response = LoginState::NeedsSMS2FAVerification(body);
                                }
                                Err(e) => return Err(e),
                            }
                        }
                        TwoFactorAction::SendSms(id) => {
                            response = _self.send_sms_2fa_to_devices(id).await?
                        }
                    }
                }
                LoginState::NeedsLogin => {
                    response = _self.login_email_pass(&username, &password).await?
                }
                LoginState::LoggedIn => return Ok(_self),
                LoginState::NeedsExtraStep(step) => {
                    if _self.get_pet().is_some() {
                        return Ok(_self);
                    } else {
                        return Err(Error::ExtraStep(step));
                    }
                }
            }
        }
    }

    pub async fn login_email_pass(
        &mut self,
        username: &str,
        password: &str,
    ) -> Result<LoginState, Error> {
        self.login_email_pass_at(GSA_ENDPOINT, username, password)
            .await
    }

    async fn login_email_pass_at(
        &mut self,
        endpoint: &str,
        username: &str,
        password: &str,
    ) -> Result<LoginState, Error> {
        let username_for_spd = username.to_string().to_lowercase();
        let srp_client = srp::Client::<G2048, Sha256>::new_with_options(false);
        let a: Vec<u8> = (0..32).map(|_| rand::random::<u8>()).collect();
        let a_pub = srp_client.compute_public_ephemeral(&a);

        let anisette = self.get_anisette().await?;

        let mut gsa_headers = HeaderMap::new();
        gsa_headers.insert(
            "Content-Type",
            HeaderValue::from_str("text/x-xml-plist").unwrap(),
        );
        gsa_headers.insert("Accept", HeaderValue::from_str("*/*").unwrap());
        gsa_headers.insert(
            "User-Agent",
            HeaderValue::from_static(CLIENT_USER_AGENT),
        );
        gsa_headers.insert(
            "X-MMe-Client-Info",
            header_value(&anisette.get_header("x-mme-client-info")?)?,
        );
        gsa_headers.insert(
            "X-Apple-Client-App-Name",
            HeaderValue::from_static(CLIENT_APP_NAME),
        );
        gsa_headers.insert(
            "X-Apple-I-Client-Bundle-Id",
            HeaderValue::from_static(CLIENT_BUNDLE_ID),
        );

        let header = RequestHeader {
            version: "1.0.1".to_string(),
        };
        let init_body = InitRequestBody {
            a_pub: plist::Value::Data(a_pub),
            cpd: anisette.to_plist(true, false, false),
            operation: "init".to_string(),
            ps: vec!["s2k".to_string(), "s2k_fo".to_string()],
            username: username_for_spd.clone(),
        };

        let init_packet = InitRequest {
            header: header.clone(),
            request: init_body,
        };

        let mut buffer = Vec::new();
        plist::to_writer_xml(&mut buffer, &init_packet)?;

        let res = self
            .client
            .post(endpoint)
            .headers(gsa_headers.clone())
            .body(buffer)
            .send()
            .await;

        let res = parse_response(res).await?;
        check_error(&res)?;

        let salt = field(&res, "s", |v| v.as_data())?;
        let b_pub = field(&res, "B", |v| v.as_data())?;
        let iters = field(&res, "i", |v| v.as_signed_integer())?;
        let c = field(&res, "c", |v| v.as_string())?;

        let hashed_password = Sha256::digest(password.as_bytes());

        let mut password_buf = [0u8; 32];
        pbkdf2::pbkdf2::<hmac::Hmac<Sha256>>(
            &hashed_password,
            salt,
            iters as u32,
            &mut password_buf,
        )?;

        let verifier = srp_client
            .process_reply(&a, username_for_spd.as_bytes(), &password_buf, salt, b_pub)
            .map_err(|e| Error::AuthSrpWithMessage(0, format!("Invalid server reply: {e}")))?;

        let challenge_body = ChallengeRequestBody {
            m: plist::Value::Data(verifier.proof().to_vec()),
            c: c.to_string(),
            cpd: anisette.to_plist(true, false, false),
            operation: "complete".to_string(),
            username: username_for_spd.clone(),
        };

        let challenge_packet = ChallengeRequest {
            header,
            request: challenge_body,
        };

        let mut buffer = Vec::new();
        plist::to_writer_xml(&mut buffer, &challenge_packet)?;

        gsa_headers.insert("Connection", HeaderValue::from_static("close"));

        let res = self
            .client
            .post(endpoint)
            .headers(gsa_headers)
            .body(buffer)
            .send()
            .await;

        let res = parse_response(res).await?;
        check_error(&res)?;

        let m2 = field(&res, "M2", |v| v.as_data())?;
        verifier
            .verify_server(m2)
            .map_err(|e| Error::AuthSrpWithMessage(0, format!("Invalid server proof: {e}")))?;

        let spd_encrypted = field(&res, "spd", |v| v.as_data())?;
        let spd_decrypted = super::decrypt_cbc(&verifier, spd_encrypted)?;
        let mut spd: Dictionary = plist::from_bytes(&spd_decrypted)?;

        if !spd.contains_key("appleId") {
            spd.insert(
                "appleId".to_string(),
                plist::Value::String(username_for_spd),
            );
        }

        self.spd = Some(spd);

        let status = field(&res, "Status", |v| v.as_dictionary())?;
        if let Some(Value::String(auth_type)) = status.get("au") {
            return match auth_type.as_str() {
                "trustedDeviceSecondaryAuth" => Ok(LoginState::NeedsDevice2FA),
                "secondaryAuth" => Ok(LoginState::NeedsSMS2FA),
                other => Ok(LoginState::NeedsExtraStep(other.to_string())),
            };
        }

        if status.get("hsc").and_then(|v| v.as_signed_integer()) == Some(409) {
            return Ok(LoginState::Needs2FAVerification);
        }

        Ok(LoginState::LoggedIn)
    }

    pub fn get_pet(&self) -> Option<String> {
        let tokens = self.spd.as_ref()?.get("t")?.as_dictionary()?;
        let pet = tokens.get("com.apple.gs.idms.pet")?.as_dictionary()?;

        Some(pet.get("token")?.as_string()?.to_string())
    }

    pub fn get_name(&self) -> (String, String) {
        // Only used for display, and Apple leaves these out for some accounts.
        let name = |key: &str| {
            self.spd
                .as_ref()
                .and_then(|spd| spd.get(key))
                .and_then(|v| v.as_string())
                .unwrap_or_default()
                .to_string()
        };
        (name("fn"), name("ln"))
    }

    pub async fn get_anisette(&self) -> Result<AnisetteData, Error> {
        let mut locked = self.anisette.lock().await;
        if locked.needs_refresh() {
            *locked = locked.refresh().await?;
        }
        Ok(locked.clone())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use std::time::SystemTime;

    use omnisette::AnisetteConfiguration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    /// Answers like Apple since 2026-12-25: -20970 to a request that names no app. A named `init`
    /// gets a challenge and a named `complete` gets -22406, a wrong password. Notes each operation.
    async fn serve() -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut request = String::new();
                let mut buffer = [0; 8192];
                while !request.contains("</plist>") {
                    let read = stream.read(&mut buffer).await.unwrap();
                    assert_ne!(read, 0, "the request ended early");
                    request.push_str(&String::from_utf8_lossy(&buffer[..read]));
                }
                let named = request.lines().any(|line| {
                    line.split_once(':').is_some_and(|(name, value)| {
                        name.eq_ignore_ascii_case("X-Apple-Client-App-Name")
                            && !value.trim().is_empty()
                    })
                });
                let init = request.contains("<string>init</string>");
                log.lock()
                    .unwrap()
                    .push(if init { "init" } else { "complete" }.to_string());
                let (code, challenge) = match (named, init) {
                    (false, _) => (-20970, ""),
                    (true, true) => (
                        0,
                        "<key>s</key><data>c2FsdHNhbHRzYWx0c2FsdA==</data>\
                         <key>B</key><data>BQ==</data>\
                         <key>i</key><integer>1000</integer>\
                         <key>c</key><string>cookie</string>",
                    ),
                    (true, false) => (-22406, ""),
                };
                let body = format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
                     <key>Response</key><dict>{challenge}<key>Status</key><dict>\
                     <key>ec</key><integer>{code}</integer><key>em</key><string>refused</string>\
                     </dict></dict></dict></plist>"
                );
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(answer.as_bytes()).await.unwrap();
            }
        });
        (url, seen)
    }

    #[tokio::test]
    async fn the_password_exchange_names_the_app() {
        let (url, seen) = serve().await;
        let mut account = Account::new_with_anisette(AnisetteData {
            base_headers: HashMap::from([(
                "X-Mme-Client-Info".to_string(),
                omnisette::CLIENT_INFO.to_string(),
            )]),
            generated_at: SystemTime::now(),
            config: AnisetteConfiguration::default(),
        })
        .unwrap();

        let result = account
            .login_email_pass_at(&url, "nobody@example.com", "password")
            .await;

        assert_eq!(*seen.lock().unwrap(), ["init", "complete"]);
        assert!(
            matches!(result, Err(Error::AuthSrpWithMessage(-22406, _))),
            "{:?}",
            result.err()
        );
    }
}
