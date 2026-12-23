//! Signing in without a server: a code for Twitch, and the browser for Google.
use crate::auth::{Auth, Tokens, answer};
use crate::model::{Failure, Outcome};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::{Method, Url};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::{TcpListener, TcpStream}, time::{sleep, timeout}};

const SCOPES: &str = "user:read:chat user:write:chat moderator:manage:chat_messages moderator:manage:banned_users";
const PATIENCE: Duration = Duration::from_secs(600);

/// Twitch's sign-in page, and the code it asks for.
#[derive(Debug, Clone)]
pub struct Code { pub url: String, pub code: String, device: String, every: u64, expires: u64 }

pub async fn twitch_code(auth: &Auth, url: &str) -> Outcome<Code> {
    let (status, json) = answer(auth.http.post(url).form(&[("client_id", &*auth.client_id), ("scopes", SCOPES)]), "Twitch").await?;
    let text = |key: &str| json[key].as_str().map(str::to_owned);
    match (text("verification_uri"), text("user_code"), text("device_code")) {
        (Some(url), Some(code), Some(device)) if status == 200 && url.starts_with("https://www.twitch.tv/") =>
            Ok(Code { url, code, device, every: json["interval"].as_u64().unwrap_or(5).max(1), expires: json["expires_in"].as_u64().unwrap_or(600) }),
        _ => Err(Failure::new(format!("Twitch refused the sign-in: {}", json["message"].as_str().unwrap_or("no reason given")))),
    }
}

/// Waits for the person to finish in the browser.
pub async fn twitch_wait(auth: &Auth, code: &Code, users: &str) -> Outcome<String> {
    let form = [("client_id", &*auth.client_id), ("scopes", SCOPES), ("device_code", &*code.device), ("grant_type", "urn:ietf:params:oauth:grant-type:device_code")];
    let asking = async {
        let mut every = code.every;
        loop {
            sleep(Duration::from_secs(every)).await;
            // A network blip is not a no: keep asking until the code runs out.
            let Ok((status, json)) = answer(auth.http.post(&auth.token_url).form(&form), "Twitch").await else { continue };
            if status == 200 { return tokens(&json); }
            // Asked too often. The device sign-in standard (RFC 8628) says to wait 5 seconds longer from then on.
            if json["message"] == "slow_down" { every += 5; continue; }
            if json["message"] != "authorization_pending" {
                return Err(Failure::new(format!("Twitch refused the sign-in: {}", json["message"].as_str().unwrap_or("no reason given"))));
            }
        }
    };
    let new = timeout(Duration::from_secs(code.expires), asking).await.map_err(|_| Failure::new("The sign-in code ran out. Try again."))??;
    finish(auth, new, users, &[], "/data/0/id", "/data/0/display_name").await
}

/// Google sends the browser back to a port that only this PC can reach.
pub struct Return { listener: TcpListener, pub url: String, back: String, state: String, verifier: String }

fn secret() -> String { URL_SAFE_NO_PAD.encode(rand::random::<[u8; 48]>()) }

pub async fn google_start(auth: &Auth, page: &str) -> Outcome<Return> {
    let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| Failure::new(format!("Could not wait for Google's answer: {e}")))?;
    let back = format!("http://127.0.0.1:{}", listener.local_addr().map_err(|e| Failure::new(e.to_string()))?.port());
    let (state, verifier) = (secret(), secret());
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier));
    let url = Url::parse_with_params(page, [("client_id", &*auth.client_id), ("response_type", "code"), ("redirect_uri", &back),
        ("scope", "https://www.googleapis.com/auth/youtube.force-ssl"), ("state", &state), ("code_challenge_method", "S256"),
        ("code_challenge", &challenge), ("access_type", "offline"), ("prompt", "consent")]).expect("the address is fixed");
    Ok(Return { listener, url: url.into(), back, state, verifier })
}

pub async fn google_wait(auth: &Auth, wait: Return, channels: &str) -> Outcome<String> {
    let code = timeout(PATIENCE, async {
        loop {
            let Ok((mut stream, _)) = wait.listener.accept().await else { continue };
            // One slow or silent connection must not hold up the real one for long.
            let Ok(Some(url)) = timeout(Duration::from_secs(5), request_line(&mut stream)).await else { continue };
            let find = |key: &str| url.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned());
            let ours = find("state").as_deref() == Some(&*wait.state);
            let (page, result) = match (ours, find("code")) {
                (false, _) => ("Not found", None),
                (true, Some(code)) => ("Signed in. You can close this tab and go back to Modarr.", Some(Ok(code))),
                (true, None) => ("Sign-in was cancelled. You can close this tab.", Some(Err(Failure::new("Google sign-in was cancelled.")))),
            };
            let status = if ours { "200 OK" } else { "404 Not Found" };
            let _ = stream.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len()).as_bytes()).await;
            let _ = stream.shutdown().await;
            if let Some(result) = result { return result; }
        }
    }).await.map_err(|_| Failure::new("Google sign-in took too long. Try again."))??;
    let mut form = vec![("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", &wait.back), ("code_verifier", &wait.verifier), ("client_id", &auth.client_id)];
    if let Some(secret) = &auth.client_secret { form.push(("client_secret", secret)); }
    let (status, json) = answer(auth.http.post(&auth.token_url).form(&form), "Google").await?;
    if status != 200 {
        return Err(Failure::new(format!("Google refused the sign-in: {}. Check the Google client ID and secret.",
            json["error_description"].as_str().or(json["error"].as_str()).unwrap_or("no reason given"))));
    }
    finish(auth, tokens(&json)?, channels, &[("part", "snippet"), ("mine", "true")], "/items/0/id", "/items/0/snippet/title").await
}

async fn request_line(stream: &mut TcpStream) -> Option<Url> {
    let mut seen = Vec::new();
    while !seen.windows(2).any(|w| w == b"\r\n") && seen.len() < 8192 {
        let mut part = [0; 1024];
        let n = stream.read(&mut part).await.ok().filter(|n| *n > 0)?;
        seen.extend_from_slice(&part[..n]);
    }
    let line = String::from_utf8_lossy(&seen).lines().next()?.to_owned();
    Url::parse("http://127.0.0.1").ok()?.join(line.strip_prefix("GET ")?.split(' ').next()?).ok()
}

fn tokens(json: &Value) -> Outcome<Tokens> {
    match (json["access_token"].as_str(), json["refresh_token"].as_str()) {
        (Some(access), Some(refresh)) => Ok(Tokens { access: access.into(), refresh: refresh.into(), account_id: String::new(), account_name: String::new() }),
        _ => Err(Failure::new("The sign-in answer was incomplete. Try again.")),
    }
}

/// Finds out who signed in, then keeps the sign-in. Until then the one before it stays in use.
async fn finish(auth: &Auth, new: Tokens, url: &str, query: &[(&str, &str)], id: &str, name: &str) -> Outcome<String> {
    let (status, found) = auth.ask(&new.access, &Method::GET, url, query, None).await?;
    let platform = auth.platform.name();
    if status != 200 {
        let why = found["error"]["message"].as_str().or(found["message"].as_str()).unwrap_or("no reason given");
        return Err(Failure::new(format!("{platform} did not say who signed in ({status}): {why}")));
    }
    let text = |at: &str| found.pointer(at).and_then(Value::as_str).map(str::to_owned);
    let (Some(account_id), Some(account_name)) = (text(id), text(name)) else {
        return Err(Failure::new(format!("That account has no {platform} channel.")));
    };
    auth.sign_in(Tokens { account_id, account_name: account_name.clone(), ..new }).await?;
    Ok(account_name)
}
