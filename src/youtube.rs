//! YouTube. Chat is read from the public chat page, the way a browser does, so it needs
//! no sign-in and every API unit goes to mod actions. YouTube does not document the page
//! and can change it at any time. Mod actions use the official API.
use crate::auth::Auth;
use crate::model::{Action, Chat, Event, Failure, Outcome, Platform, Said, State, clean};
use base64::{Engine, engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD}};
use iced::futures::{SinkExt, channel::mpsc::Sender};
use reqwest::Method;
use serde_json::{Value, json};
use std::{sync::{Arc, Mutex}, time::Duration};

const READ_EVERY: Duration = Duration::from_secs(3);
const LOOK_FOR_STREAM_EVERY: Duration = Duration::from_secs(60);
const LONGEST_RETRY: Duration = Duration::from_secs(120);
const AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0";
const CHANGED: &str = "YouTube's chat page has changed, so Modarr cannot read all of it.";

#[derive(Debug, Clone, PartialEq)]
pub enum Source { Video(String), Channel(String) }

impl Source {
    pub fn name(&self) -> String { match self { Self::Video(id) => id.clone(), Self::Channel(c) => c.to_lowercase() } }
}

/// Understands a channel link, a link to one stream, or a bare "@name".
pub fn source(input: &str) -> Option<Source> {
    let input = input.trim();
    let is_id = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if is_id(input, 11) { return Some(Source::Video(input.into())); }
    if let Some(name) = input.strip_prefix('@') {
        return (!name.is_empty() && !name.contains(['/', '?', '#', ' '])).then(|| Source::Channel(input.into()));
    }
    let url = reqwest::Url::parse(&if input.contains("://") { input.into() } else { format!("https://{input}") }).ok()?;
    let host = url.host_str()?.trim_start_matches("www.").trim_start_matches("m.").trim_start_matches("studio.");
    let parts: Vec<_> = url.path_segments()?.collect();
    let video = |id: &str| is_id(id, 11).then(|| Source::Video(id.into()));
    match (host, parts.as_slice()) {
        ("youtu.be", [id, ..]) => video(id),
        ("youtube.com", [name, ..]) if name.starts_with('@') && name.len() > 1 => Some(Source::Channel((*name).into())),
        ("youtube.com", ["channel", id, ..]) if id.starts_with("UC") && is_id(id, 24) => Some(Source::Channel(format!("channel/{id}"))),
        ("youtube.com", ["live" | "video" | "embed", id, ..]) => video(id),
        ("youtube.com", _) => url.query_pairs().find(|(k, _)| k == "v").and_then(|(_, id)| video(&id)),
        _ => None,
    }
}

/// The page and the API wrap the same ID differently: only the first byte and the "LCC."
/// prefix differ. Checked against 75 messages read both ways.
pub fn api_id(page_id: &str) -> String {
    let plain = page_id.replace("%3D", "").replace('=', "");
    let bytes = URL_SAFE_NO_PAD.decode(&plain).or_else(|_| STANDARD_NO_PAD.decode(&plain));
    match bytes {
        Ok(mut bytes) if bytes.first() == Some(&0x0a) => { bytes[0] = 0x12; format!("LCC.{}", URL_SAFE_NO_PAD.encode(bytes)) }
        _ => page_id.into(),
    }
}

fn words(part: &Value) -> String {
    if let Some(text) = part["simpleText"].as_str() { return text.into(); }
    part["runs"].as_array().into_iter().flatten().map(|run| {
        let emoji = &run["emoji"];
        let custom = emoji["isCustomEmoji"].as_bool().unwrap_or(false);
        run["text"].as_str().or(if custom { emoji["shortcuts"][0].as_str() } else { emoji["emojiId"].as_str() }).unwrap_or_default()
    }).collect()
}

/// Like `words`, but remembers where the custom emoji are.
fn read(part: &Value, said: &mut Said) {
    let Some(runs) = part["runs"].as_array() else { return said.text(&words(part)) };
    for run in runs {
        let picture = run.pointer("/emoji/image/thumbnails/0/url").and_then(Value::as_str).filter(|_| run["emoji"]["isCustomEmoji"] == true);
        let id = picture.and_then(|url| url.strip_prefix(crate::emotes::YOUTUBE_PICTURES)).map(|path| path.split('=').next().unwrap_or(path));
        let name = words(&json!({ "runs": [run] }));
        match id { Some(id) => said.emote(&name, id), None => said.text(&name) }
    }
}

/// Turns a chat item into a message, or None for notices that nobody wrote.
fn message(item: &Value) -> Option<Chat> {
    const KINDS: [&str; 6] = ["liveChatTextMessageRenderer", "liveChatPaidMessageRenderer", "liveChatPaidStickerRenderer",
        "liveChatMembershipItemRenderer", "liveChatSponsorshipsGiftPurchaseAnnouncementRenderer", "liveChatSponsorshipsGiftRedemptionAnnouncementRenderer"];
    let outer = KINDS.iter().find_map(|k| item.get(k))?;
    let user_id = outer["authorExternalChannelId"].as_str()?;
    let inner = outer["header"].get("liveChatSponsorshipsHeaderRenderer").unwrap_or(outer);
    let mut said = Said::new(Platform::YouTube);
    for part in [&outer["purchaseAmountText"], &inner["primaryText"], &outer["headerPrimaryText"], &outer["headerSubtext"], &outer["message"]] {
        if words(part).is_empty() { continue; }
        said.text(" ");
        read(part, &mut said);
    }
    let (text, emotes) = said.end();
    if text.is_empty() { return None; }
    let badges: Vec<_> = inner["authorBadges"].as_array().into_iter().flatten().map(|b| &b["liveChatAuthorBadgeRenderer"]).collect();
    let has = |icon: &str| badges.iter().any(|b| b["icon"]["iconType"] == icon);
    let roles = [(has("OWNER"), "host"), (has("MODERATOR"), "mod"), (badges.iter().any(|b| b.get("customThumbnail").is_some()), "member")];
    let name = clean(&words(&inner["authorName"]));
    Some(Chat {
        platform: Platform::YouTube, id: api_id(outer["id"].as_str()?), user_id: user_id.into(),
        user_name: if name.is_empty() { user_id.into() } else { name }, color: None, text, emotes, deleted: false, from: None,
        roles: roles.into_iter().filter(|(on, _)| *on).map(|(_, r)| r.into()).collect(),
        ts: outer["timestampUsec"].as_str()?.parse::<i64>().ok()? / 1000,
    })
}

fn events(action: &Value) -> Vec<Event> {
    let platform = Platform::YouTube;
    let first = |keys: [&str; 2]| keys.into_iter().find_map(|k| action.get(k));
    let mut found = Vec::new();
    let item = action.pointer("/addChatItemAction/item").or(action.pointer("/replaceChatItemAction/replacementItem"));
    if let Some(chat) = item.and_then(message) { found.push(Event::Said(chat)); }
    if let Some(id) = first(["removeChatItemAction", "markChatItemAsDeletedAction"]).and_then(|a| a["targetItemId"].as_str()) {
        found.push(Event::Deleted { platform, id: api_id(id) });
    }
    // The page says that someone's messages went, not whether it was a timeout or a ban, or who did it.
    if let Some(id) = first(["removeChatItemByAuthorAction", "markChatItemsByAuthorAsDeletedAction"]).and_then(|a| a["externalChannelId"].as_str()) {
        found.push(Event::UserCleared { platform, user_id: id.into() });
    }
    found
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let rest = &text[text.find(start)? + start.len()..];
    Some(&rest[..rest.find(end)?])
}

#[derive(Debug, Clone)]
struct Place { version: String, next: String }

#[derive(Default)]
struct Watching { video: Option<String>, chat_id: Option<String>, title: String }

pub struct YouTube { pub site: String, pub api: String, pub source: Source, pub auth: Arc<Auth>, watching: Mutex<Watching> }

impl YouTube {
    pub fn new(source: Source, auth: Arc<Auth>) -> Self {
        Self { site: "https://www.youtube.com".into(), api: "https://www.googleapis.com/youtube/v3".into(), source, auth, watching: Mutex::default() }
    }

    async fn page(&self, request: reqwest::RequestBuilder) -> Outcome<String> {
        let lost = |e: reqwest::Error| Failure::new(format!("Could not reach YouTube: {}", e.without_url()));
        let response = request.header("User-Agent", AGENT).header("Accept-Language", "en-US").send().await.map_err(lost)?;
        if !response.status().is_success() { return Err(Failure::new(format!("YouTube's chat page returned {}.", response.status().as_u16()))); }
        response.text().await.map_err(lost)
    }

    /// The video ID of what is live right now, if anything is, and the ID of the channel.
    async fn find_live(&self) -> Outcome<Option<(String, Option<String>)>> {
        let owner = |html: &str| between(html, r#""externalChannelId":""#, "\"").map(Into::into);
        let channel = match &self.source {
            // Only the emotes need the channel, so the chat goes on without it.
            Source::Video(id) => {
                let html = self.page(self.auth.http.get(format!("{}/watch", self.site)).query(&[("v", id)])).await.unwrap_or_default();
                return Ok(Some((id.clone(), owner(&html))));
            }
            Source::Channel(c) => c,
        };
        let html = self.page(self.auth.http.get(format!("{}/{channel}/live", self.site))).await?;
        let id = between(&html, r#"<link rel="canonical" href="https://www.youtube.com/watch?v="#, "\"");
        Ok(id.filter(|_| html.contains(r#""isLiveNow":true"#)).map(|id| (id.into(), owner(&html))))
    }

    /// None when the stream has no running chat.
    async fn open(&self, video: &str) -> Outcome<Option<Place>> {
        let html = self.page(self.auth.http.get(format!("{}/live_chat", self.site)).query(&[("is_popout", "1"), ("v", video)])).await?;
        let changed = || Failure::new(CHANGED);
        let start = html.find("ytInitialData").and_then(|i| Some(i + html[i..].find('{')?)).ok_or_else(changed)?;
        let data: Value = serde_json::Deserializer::from_str(&html[start..]).into_iter().next().and_then(Result::ok).ok_or_else(changed)?;
        let version = between(&html, r#""INNERTUBE_CLIENT_VERSION":""#, "\"").ok_or_else(changed)?;
        let Some(chat) = data.pointer("/contents/liveChatRenderer").filter(|c| c["isReplay"] != true) else { return Ok(None) };
        // The page opens on "Top chat", which hides messages. The second view has them all.
        let all = chat.pointer("/header/liveChatHeaderRenderer/viewSelector/sortFilterSubMenuRenderer/subMenuItems/1/continuation/reloadContinuationData/continuation");
        let next = all.and_then(Value::as_str).ok_or_else(changed)?;
        Ok(Some(Place { version: version.into(), next: next.into() }))
    }

    /// One look at the chat. The second part is None once the chat has closed.
    async fn look(&self, place: &Place) -> Outcome<(Vec<Event>, Option<String>)> {
        let body = json!({ "context": { "client": { "clientName": "WEB", "clientVersion": place.version, "hl": "en" } }, "continuation": place.next });
        let text = self.page(self.auth.http.post(format!("{}/youtubei/v1/live_chat/get_live_chat?prettyPrint=false", self.site)).json(&body)).await?;
        let json: Value = serde_json::from_str(&text).map_err(|_| Failure::new(CHANGED))?;
        let chat = &json["continuationContents"]["liveChatContinuation"];
        let next = chat["continuations"][0].as_object().and_then(|kinds| kinds.values().find_map(|k| k["continuation"].as_str())).map(Into::into);
        Ok((chat["actions"].as_array().into_iter().flatten().flat_map(events).collect(), next))
    }

    /// Watches until it is dropped, or until the one stream it was given has ended.
    pub async fn watch(self: Arc<Self>, mut out: Sender<Event>) {
        let mut place: Option<Place> = None;
        let mut failures = 0;
        let mut told: Option<(State, String)> = None;
        loop {
            let (state, detail, wait) = match self.step(&mut place, &mut out).await {
                Ok(true) => { failures = 0; (State::Live, self.watching.lock().unwrap().title.clone(), READ_EVERY) }
                Ok(false) => {
                    place = None;
                    *self.watching.lock().unwrap() = Watching::default();
                    match self.source {
                        Source::Channel(_) => (State::Waiting, "Waiting for the channel to go live.".into(), LOOK_FOR_STREAM_EVERY),
                        Source::Video(_) => (State::Ended, "That stream has ended, or has no live chat.".into(), Duration::MAX),
                    }
                }
                Err(e) => {
                    // Start again from the page: the place we had may be what went wrong.
                    place = None;
                    failures += 1;
                    (State::Connecting, format!("{e} Trying again."), (READ_EVERY * 2_u32.pow(failures.min(6))).min(LONGEST_RETRY))
                }
            };
            if told.as_ref() != Some(&(state, detail.clone())) {
                told = Some((state, detail.clone()));
                if out.send(Event::Status { platform: Platform::YouTube, state, detail }).await.is_err() { return; }
            }
            if wait == Duration::MAX { return; }
            tokio::time::sleep(wait).await;
        }
    }

    /// False when nothing is live.
    async fn step(&self, place: &mut Option<Place>, out: &mut Sender<Event>) -> Outcome<bool> {
        if place.is_none() {
            let Some((video, owner)) = self.find_live().await? else { return Ok(false) };
            if let Some(id) = owner { let _ = out.send(Event::Channel { platform: Platform::YouTube, id }).await; }
            let Some(found) = self.open(&video).await? else { return Ok(false) };
            *place = Some(found);
            let is_new = { let mut w = self.watching.lock().unwrap(); let new = w.video.as_ref() != Some(&video); if new { *w = Watching { video: Some(video), ..Watching::default() }; } new };
            // Reading does not need the API. A failure here shows up when a mod action is tried.
            if is_new && self.auth.tokens().await.is_some() && self.chat_id().await.is_ok() { let _ = out.send(Event::Spent(1)).await; }
        }
        let here = place.as_mut().expect("set above");
        let (events, next) = self.look(here).await?;
        for event in events { let _ = out.send(event).await; }
        Ok(next.map(|next| here.next = next).is_some())
    }

    /// Mod actions need the API's ID for this chat.
    async fn chat_id(&self) -> Outcome<String> {
        let video = { let w = self.watching.lock().unwrap(); if let Some(id) = &w.chat_id { return Ok(id.clone()); } w.video.clone() };
        let video = video.ok_or_else(|| Failure::new("YouTube is not live."))?;
        let json = self.auth.call(Method::GET, &format!("{}/videos", self.api), &[("part", "liveStreamingDetails,snippet"), ("id", &video)], None).await?;
        let id = json.pointer("/items/0/liveStreamingDetails/activeLiveChatId").and_then(Value::as_str)
            .ok_or_else(|| Failure::new("YouTube did not give this account access to the chat."))?;
        let mut w = self.watching.lock().unwrap();
        // A new stream may have started meanwhile, and a ban must not go to the old one's chat.
        if w.video.as_ref() != Some(&video) { return Err(Failure::new("The stream has just changed. Try again.")); }
        w.title = json.pointer("/items/0/snippet/title").and_then(Value::as_str).unwrap_or_default().into();
        w.chat_id = Some(id.into());
        Ok(id.into())
    }

    /// Returns YouTube's ID for a new ban, which is the only way to lift it later.
    pub async fn act(&self, action: &Action) -> Outcome<Option<String>> {
        let (bans, messages) = (format!("{}/liveChat/bans", self.api), format!("{}/liveChat/messages", self.api));
        let restrict = async |user: &str, mut rule: Value| {
            rule["liveChatId"] = self.chat_id().await?.into();
            rule["bannedUserDetails"] = json!({ "channelId": user });
            let json = self.auth.call(Method::POST, &bans, &[("part", "snippet")], Some(&json!({ "snippet": rule }))).await?;
            Ok(json["id"].as_str().map(Into::into))
        };
        match action {
            Action::Delete { message } => self.auth.call(Method::DELETE, &messages, &[("id", &message.id)], None).await.map(|_| None),
            Action::Timeout { user_id, seconds, .. } => restrict(user_id, json!({ "type": "temporary", "banDurationSeconds": seconds })).await,
            Action::Ban { user_id, .. } => restrict(user_id, json!({ "type": "permanent" })).await,
            Action::Lift { external_id: Some(id), .. } => self.auth.call(Method::DELETE, &bans, &[("id", id)], None).await.map(|_| None),
            Action::Lift { .. } => Err(Failure::new("YouTube only lets Modarr lift bans that Modarr made. Use YouTube Studio for this one.")),
        }
    }

    pub async fn send(&self, text: &str) -> Outcome<()> {
        let body = json!({ "snippet": { "liveChatId": self.chat_id().await?, "type": "textMessageEvent", "textMessageDetails": { "messageText": text } } });
        self.auth.call(Method::POST, &format!("{}/liveChat/messages", self.api), &[("part", "snippet")], Some(&body)).await.map(drop)
    }
}

/// YouTube's daily allowance starts again at midnight Pacific time.
pub fn quota_day() -> String { chrono::Utc::now().with_timezone(&chrono_tz::America::Los_Angeles).format("%Y-%m-%d").to_string() }
