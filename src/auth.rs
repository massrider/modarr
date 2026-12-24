//! Signed-in requests, and keeping each sign-in fresh.
use crate::model::{Failure, Outcome, Platform};
use reqwest::{Client, Method};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tokio::sync::Mutex;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Tokens {
    pub access: String,
    pub refresh: String,
    #[serde(default)]
    pub account_id: String,
    #[serde(default)]
    pub account_name: String,
}
// Written by hand so that a token can never end up in a log or an error.
impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "Tokens({})", self.account_name) }
}

/// Where secrets live between runs.
pub trait Vault: Send + Sync {
    fn load(&self, name: &str) -> Option<String>;
    fn save(&self, name: &str, value: Option<&str>) -> Outcome<()>;
}

/// Windows Credential Manager.
#[cfg(windows)]
pub struct SystemVault;
#[cfg(windows)]
impl Vault for SystemVault {
    fn load(&self, name: &str) -> Option<String> { keyring::Entry::new("Modarr", name).ok()?.get_password().ok() }
    fn save(&self, name: &str, value: Option<&str>) -> Outcome<()> {
        let entry = keyring::Entry::new("Modarr", name).and_then(|e| match value {
            Some(v) => e.set_password(v),
            None => match e.delete_credential() { Err(keyring::Error::NoEntry) => Ok(()), other => other },
        });
        entry.map_err(|e| Failure::new(format!("Windows could not save the sign-in: {e}")))
    }
}

/// Forgets everything on exit. Used in tests and anywhere that isn't Windows.
#[cfg(any(test, not(windows)))]
#[derive(Default)]
pub struct MemoryVault(std::sync::Mutex<std::collections::HashMap<String, String>>);
#[cfg(any(test, not(windows)))]
impl Vault for MemoryVault {
    fn load(&self, name: &str) -> Option<String> { self.0.lock().unwrap().get(name).cloned() }
    fn save(&self, name: &str, value: Option<&str>) -> Outcome<()> {
        let mut map = self.0.lock().unwrap();
        match value { Some(v) => map.insert(name.into(), v.into()), None => map.remove(name) };
        Ok(())
    }
}

pub fn client() -> Client {
    // Never without encryption, not even when a page redirects. Only the tests' own server has none.
    Client::builder().timeout(Duration::from_secs(15)).https_only(!cfg!(test)).build().expect("the HTTP client has valid settings")
}

/// Who was signed in last time, without starting anything.
pub fn saved_name(vault: &dyn Vault, platform: Platform) -> Option<String> {
    serde_json::from_str::<Tokens>(&vault.load(platform.key())?).ok().map(|t| t.account_name)
}

#[derive(Clone)]
pub struct Auth {
    pub platform: Platform,
    pub http: Client,
    pub token_url: String,
    pub client_id: String,
    pub client_secret: Option<String>,
    vault: Arc<dyn Vault>,
    tokens: Arc<Mutex<Option<Tokens>>>,
}

impl Auth {
    pub fn new(platform: Platform, token_url: &str, client_id: &str, client_secret: Option<String>, vault: Arc<dyn Vault>) -> Self {
        let tokens = vault.load(platform.key()).and_then(|json| serde_json::from_str(&json).ok());
        Self { platform, http: client(), token_url: token_url.into(), client_id: client_id.into(), client_secret, vault, tokens: Arc::new(Mutex::new(tokens)) }
    }

    pub async fn tokens(&self) -> Option<Tokens> { self.tokens.lock().await.clone() }

    pub async fn sign_in(&self, tokens: Tokens) -> Outcome<()> {
        // Locked first, so that a renewal still under way cannot overwrite the new sign-in.
        let mut held = self.tokens.lock().await;
        self.vault.save(self.platform.key(), Some(&serde_json::to_string(&tokens).expect("tokens are plain text")))?;
        *held = Some(tokens);
        Ok(())
    }

    pub async fn sign_out(&self) -> Outcome<()> {
        let old = {
            let mut held = self.tokens.lock().await;
            self.vault.save(self.platform.key(), None)?;
            held.take()
        };
        let Some(old) = old else { return Ok(()) };
        // Forgetting it here is not enough: a copy that someone took would go on working.
        let (name, url) = (self.platform.name(), self.token_url.replace("/token", "/revoke"));
        let form = match self.platform {
            Platform::Twitch => vec![("client_id", &*self.client_id), ("token", &*old.access)],
            // This one cancels both.
            Platform::YouTube => vec![("token", &*old.refresh)],
        };
        match answer(self.http.post(url).form(&form), name).await {
            // 400 means that it no longer worked anyway.
            Ok((200 | 400, _)) => Ok(()),
            _ => Err(Failure::new(format!("Signed out on this PC, but {name} did not confirm it. To be sure, remove your app in your {} account settings.",
                if self.platform == Platform::Twitch { "Twitch" } else { "Google" }))),
        }
    }

    /// Returns once no renewal is under way. Call it before closing: the platform takes the old renewal code
    /// back the moment it answers, so closing halfway would lose the new one.
    pub async fn settled(&self) { drop(self.tokens.lock().await); }

    /// One request with this access token, whoever it belongs to.
    pub async fn ask(&self, access: &str, method: &Method, url: &str, query: &[(&str, &str)], body: Option<&Value>) -> Outcome<(u16, Value)> {
        let mut request = self.http.request(method.clone(), url).query(query).bearer_auth(access);
        if self.platform == Platform::Twitch { request = request.header("Client-Id", &self.client_id); }
        if let Some(body) = body { request = request.json(body); }
        // Only a change can be left half known. Reading again is always safe.
        answer(request, self.platform.name()).await.map_err(|e| Failure { unsure: e.unsure && *method != Method::GET, ..e })
    }

    /// Asks as the signed-in person, and renews the sign-in once if it has run out.
    pub async fn call(&self, method: Method, url: &str, query: &[(&str, &str)], body: Option<&Value>) -> Outcome<Value> {
        let name = self.platform.name();
        for attempt in 0.. {
            let Some(tokens) = self.tokens().await else {
                return Err(Failure { status: Some(401), message: format!("Sign in to {name} first."), unsure: false });
            };
            let (status, json) = self.ask(&tokens.access, &method, url, query, body).await?;
            if status == 401 && attempt == 0 {
                // In a task of its own: a renewal that is dropped halfway (by Reconnect, say) would lose the sign-in.
                let me = self.clone();
                tokio::spawn(async move { me.renew(&tokens.access).await }).await.map_err(|e| Failure::new(format!("{name} could not renew the sign-in: {e}")))?
                    .map_err(|e| Failure { unsure: false, ..e })?;
                continue;
            }
            if (200..300).contains(&status) { return Ok(json); }
            let why = json["error"]["message"].as_str().or(json["message"].as_str()).unwrap_or_default();
            let colon = if why.is_empty() { "." } else { ": " };
            return Err(Failure { status: Some(status), message: format!("{name} refused this ({status}){colon}{why}"), unsure: status >= 500 && method != Method::GET });
        }
        unreachable!("the second attempt always returns")
    }

    /// Renewal tokens can work only once, so requests that fail together must share one renewal.
    async fn renew(&self, expired: &str) -> Outcome<()> {
        let mut held = self.tokens.lock().await;
        let Some(old) = held.clone() else { return Ok(()) };
        if old.access != expired { return Ok(()); }
        let name = self.platform.name();
        let mut form = vec![("grant_type", "refresh_token"), ("refresh_token", &old.refresh), ("client_id", &self.client_id)];
        if let Some(secret) = &self.client_secret { form.push(("client_secret", secret)); }
        let (status, json) = answer(self.http.post(&self.token_url).form(&form), name).await?;
        // The app's ID or secret is wrong. The sign-in itself may be fine, so it stays.
        if json["error"] == "invalid_client" {
            return Err(Failure { status: Some(401), message: format!("{name} did not accept the client ID and secret. Check them in Settings."), unsure: false });
        }
        // Only a renewal code that is no good any more ends the sign-in. Anything else may be the app's setup,
        // and deleting the sign-in for it would log the person out at every renewal.
        let is_dead = match self.platform {
            Platform::Twitch => json["message"].as_str().is_some_and(|m| m.eq_ignore_ascii_case("Invalid refresh token")),
            Platform::YouTube => json["error"] == "invalid_grant",
        };
        if is_dead {
            *held = None;
            let _ = self.vault.save(self.platform.key(), None);
            return Err(Failure { status: Some(401), message: format!("Your {name} sign-in ran out. Sign in again."), unsure: false });
        }
        if status == 400 || status == 401 {
            let why = json["message"].as_str().or(json["error_description"].as_str()).or(json["error"].as_str()).unwrap_or("no reason given");
            // Twitch renews without a secret only for apps of the Public type.
            let hint = match (self.platform, &self.client_secret) {
                (Platform::Twitch, None) => " If your Twitch app's client type is Confidential, enter its client secret in Settings.",
                (Platform::Twitch, Some(_)) => " Check the client secret in Settings.",
                _ => "",
            };
            return Err(Failure { status: Some(401), message: format!("{name} would not renew the sign-in ({status}): {why}.{hint}"), unsure: false });
        }
        let Some(access) = json["access_token"].as_str().filter(|_| status == 200) else {
            return Err(Failure::new(format!("{name} could not renew the sign-in ({status}).")));
        };
        let new = Tokens { access: access.into(), refresh: json["refresh_token"].as_str().unwrap_or(&old.refresh).into(), ..old };
        // Saved before anything else can go wrong: the old one no longer works.
        let saved = self.vault.save(self.platform.key(), Some(&serde_json::to_string(&new).expect("tokens are plain text")));
        *held = Some(new);
        saved
    }
}

/// The status and the JSON of an answer, or Null when there is none.
pub async fn answer(request: reqwest::RequestBuilder, name: &str) -> Outcome<(u16, Value)> {
    // `without_url` keeps codes and tokens in a query out of the message.
    // Unless the connection itself failed, the request may have arrived.
    let lost = |e: reqwest::Error| Failure { unsure: !e.is_connect() && !e.is_builder(), ..Failure::new(format!("Lost contact with {name}: {}", e.without_url())) };
    let response = request.send().await.map_err(lost)?;
    let status = response.status().as_u16();
    let text = response.text().await.map_err(lost)?;
    Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)))
}
