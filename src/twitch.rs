//! Twitch: chat over EventSub, mod actions over Helix.
use crate::auth::{Auth, answer};
use crate::model::{Action, Chat, Event, Failure, Outcome, Platform, Said, State, clean};
use iced::futures::{SinkExt, StreamExt, channel::mpsc::Sender, future::{join_all, try_join_all}};
use reqwest::Method;
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet}, sync::Arc, time::Duration};
use tokio::{net::TcpStream, sync::{OnceCell, watch}, time::timeout};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message as Frame};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
const EVENTS: [&str; 4] = ["channel.chat.message", "channel.chat.message_delete", "channel.chat.clear_user_messages", "channel.chat.clear"];
/// Twitch requires apps to check a sign-in at least hourly.
const CHECK_EVERY: Duration = Duration::from_secs(3600);
const LOOK_FOR_STREAM_EVERY: Duration = Duration::from_secs(60);
const LONGEST_RETRY: Duration = Duration::from_secs(30);

pub struct Twitch { pub helix: String, pub socket: String, pub validate: String, pub channel: String, pub auth: Arc<Auth>, pub look_every: Duration, broadcaster: OnceCell<String> }

/// The bare name from a name or a link.
pub fn channel_name(input: &str) -> String {
    let input = input.trim().trim_start_matches(['#', '@']);
    let Some((_, path)) = input.split_once("twitch.tv/") else { return input.to_lowercase() };
    // Links to a popped-out chat or the mod view have the name in second place.
    path.split(['/', '?', '#']).find(|part| !["", "popout", "moderator", "embed", "u"].contains(part)).unwrap_or_default().to_lowercase()
}

impl Twitch {
    pub fn new(channel: &str, auth: Arc<Auth>) -> Self {
        Self {
            helix: "https://api.twitch.tv/helix".into(), socket: "wss://eventsub.wss.twitch.tv/ws?keepalive_timeout_seconds=30".into(),
            validate: "https://id.twitch.tv/oauth2/validate".into(), channel: channel_name(channel), auth, look_every: LOOK_FOR_STREAM_EVERY, broadcaster: OnceCell::new(),
        }
    }

    async fn broadcaster(&self) -> Outcome<&str> {
        self.broadcaster.get_or_try_init(|| async {
            let json = self.auth.call(Method::GET, &format!("{}/users", self.helix), &[("login", &self.channel)], None).await?;
            json["data"][0]["id"].as_str().map(Into::into)
                .ok_or_else(|| Failure { status: Some(404), message: format!("There is no Twitch channel called \"{}\".", self.channel), unsure: false })
        }).await.map(String::as_str)
    }
    async fn me(&self) -> Outcome<String> {
        self.auth.tokens().await.map(|t| t.account_id).ok_or_else(|| Failure { status: Some(401), message: "Sign in to Twitch first.".into(), unsure: false })
    }

    /// Watches this one channel. The same as `watch_all` with only it. The app always uses `watch_all`.
    #[cfg(test)]
    pub async fn watch(self: Arc<Self>, out: Sender<Event>) {
        let (tagged, mut from) = iced::futures::channel::mpsc::channel(200);
        let forward = async move { let mut out = out; while let Some((_, event)) = from.next().await { if out.send(event).await.is_err() { return; } } };
        let (_keep, wanted) = watch::channel(vec![self]);
        tokio::join!(watch_all(wanted, tagged), forward);
    }

    /// Returns Twitch's IDs for the subscriptions, which are needed to end them.
    async fn subscribe(&self, session: &str) -> Outcome<Vec<String>> {
        let (host, me, url) = (self.broadcaster().await?, self.me().await?, format!("{}/eventsub/subscriptions", self.helix));
        let bodies = EVENTS.map(|kind| json!({ "type": kind, "version": "1", "condition": { "broadcaster_user_id": host, "user_id": me },
            "transport": { "method": "websocket", "session_id": session } }));
        let made = try_join_all(bodies.iter().map(|body| self.auth.call(Method::POST, &url, &[], Some(body)))).await?;
        Ok(made.iter().filter_map(|json| json["data"][0]["id"].as_str().map(str::to_owned)).collect())
    }

    async fn check(&self) -> Outcome<()> {
        let Some(tokens) = self.auth.tokens().await else { return self.me().await.map(drop) };
        let request = self.auth.http.get(&self.validate).header("Authorization", format!("OAuth {}", tokens.access));
        // Any normal request renews a sign-in that has run out.
        if let Ok((401, _)) = answer(request, "Twitch").await { self.auth.call(Method::GET, &format!("{}/users", self.helix), &[], None).await?; }
        Ok(())
    }

    pub async fn act(&self, action: &Action) -> Outcome<Option<String>> {
        let (host, me) = (self.broadcaster().await?, self.me().await?);
        let who = [("broadcaster_id", host), ("moderator_id", &*me)];
        let bans = format!("{}/moderation/bans", self.helix);
        let ban = async |data: Value| self.auth.call(Method::POST, &bans, &who, Some(&json!({ "data": data }))).await;
        match action {
            Action::Delete { message } => self.auth.call(Method::DELETE, &format!("{}/moderation/chat", self.helix), &[who[0], who[1], ("message_id", &message.id)], None).await,
            Action::Timeout { user_id, seconds, .. } => ban(json!({ "user_id": user_id, "duration": seconds })).await,
            Action::Ban { user_id, .. } => ban(json!({ "user_id": user_id })).await,
            Action::Lift { user_id, .. } => self.auth.call(Method::DELETE, &bans, &[who[0], who[1], ("user_id", user_id)], None).await,
        }.map(|_| None)
    }

    pub async fn send(&self, text: &str) -> Outcome<()> {
        let body = json!({ "broadcaster_id": self.broadcaster().await?, "sender_id": self.me().await?, "message": text });
        let json = self.auth.call(Method::POST, &format!("{}/chat/messages", self.helix), &[], Some(&body)).await?;
        // Twitch answers 200 even when it drops the message.
        if json["data"][0]["is_sent"] == true { return Ok(()); }
        Err(Failure::new(format!("Twitch dropped the message: {}", json["data"][0]["drop_reason"]["message"].as_str().unwrap_or("no reason given"))))
    }
}

/// The channels to watch. The app changes it as tabs open, change and close.
pub type Wanted = watch::Receiver<Vec<Arc<Twitch>>>;

/// Watches the wanted channels on one connection, since Twitch allows only 3 per sign-in. Each event comes
/// with the name of its channel. A channel that is added or dropped changes what the connection is subscribed
/// to, so the others miss nothing. A channel that Twitch refuses for good drops out alone; the rest go on.
pub async fn watch_all(mut wanted: Wanted, mut out: Sender<(String, Event)>) {
    let mut gone = HashSet::new();
    let mut tries = 0;
    loop {
        let channels = wanted.borrow_and_update().clone();
        // A channel that is no longer wanted may be tried again when it comes back.
        gone.retain(|name: &String| channels.iter().any(|c| c.channel == *name));
        if !channels.is_empty() {
            let failure = match run(&channels, &mut wanted, &mut gone, &mut out, &mut tries).await { Ok(()) => continue, Err(failure) => failure };
            let is_final = failure.is_final();
            let (state, detail) = if is_final { (State::Problem, failure.message) }
                else { (State::Connecting, format!("{failure} Reconnecting; messages sent meanwhile will be missing.")) };
            for c in channels.iter().filter(|c| !gone.contains(&c.channel)) {
                if out.send((c.channel.clone(), Event::Status { platform: Platform::Twitch, state, detail: detail.clone() })).await.is_err() { return; }
            }
            if !is_final && !channels.iter().all(|c| gone.contains(&c.channel)) {
                let pause = Duration::from_secs(1 << tries.min(5)).min(LONGEST_RETRY);
                tries += 1;
                tokio::select! {
                    () = tokio::time::sleep(pause) => continue,
                    changed = wanted.changed() => if changed.is_ok() { continue } else { return },
                }
            }
        }
        // Nothing to do until the channels change. A new sign-in sends them again.
        if wanted.changed().await.is_err() { return; }
    }
}

/// Takes a channel out for good, and says why.
async fn drop_out(c: &Twitch, failure: Failure, gone: &mut HashSet<String>, out: &mut Sender<(String, Event)>) {
    gone.insert(c.channel.clone());
    let _ = out.send((c.channel.clone(), Event::Status { platform: Platform::Twitch, state: State::Problem, detail: failure.message })).await;
}
/// Refused for this channel alone. A sign-in that is no good is everyone's problem.
fn only_this(failure: &Failure) -> bool { failure.is_final() && failure.status != Some(401) }

/// What one connection is subscribed to, by Twitch's own ID for each channel, which is what its events name.
#[derive(Default)]
struct Joined { by_id: HashMap<String, Arc<Twitch>>, subscriptions: HashMap<String, Vec<String>> }

impl Joined {
    /// Subscribes one channel on the connection. A channel that Twitch refuses for good drops out alone.
    async fn join(&mut self, c: &Arc<Twitch>, session: &str, gone: &mut HashSet<String>, out: &mut Sender<(String, Event)>) -> Outcome<()> {
        let id = match c.broadcaster().await {
            Ok(id) => id.to_owned(),
            Err(failure) if only_this(&failure) => { drop_out(c, failure, gone, out).await; return Ok(()); }
            Err(failure) => return Err(failure),
        };
        let _ = out.send((c.channel.clone(), Event::Channel { platform: Platform::Twitch, id: id.clone() })).await;
        match c.subscribe(session).await {
            Ok(ids) => { self.by_id.insert(id.clone(), c.clone()); self.subscriptions.insert(id, ids); Ok(()) }
            Err(failure) if only_this(&failure) => { drop_out(c, failure, gone, out).await; Ok(()) }
            Err(failure) => Err(failure),
        }
    }
    /// Stops a channel's events. They would go nowhere, but would still count towards Twitch's limit.
    async fn leave(&mut self, name: &str) {
        let Some(id) = self.by_id.iter().find(|(_, c)| c.channel == name).map(|(id, _)| id.clone()) else { return };
        let c = self.by_id.remove(&id).expect("found above");
        let url = format!("{}/eventsub/subscriptions", c.helix);
        // A failure changes nothing that matters: the events go nowhere, and the subscriptions end with the connection.
        let ids = self.subscriptions.remove(&id).unwrap_or_default();
        let (c, url) = (&c, &url);
        join_all(ids.iter().map(|s| async move { c.auth.call(Method::DELETE, url, &[("id", s.as_str())], None).await })).await;
    }
}

/// One connection, from hello to whatever ended it. Ok means that it has to start again: new channels came with a new sign-in.
async fn run(channels: &[Arc<Twitch>], wanted: &mut Wanted, gone: &mut HashSet<String>, out: &mut Sender<(String, Event)>, tries: &mut u32) -> Outcome<()> {
    let first = channels.first().ok_or_else(|| Failure::new("No Twitch channel."))?.clone();
    let (mut socket, mut session, mut silence) = hello(&first.socket).await?;
    let mut joined = Joined::default();
    let open: Vec<_> = channels.iter().filter(|c| !gone.contains(&c.channel)).cloned().collect();
    for c in &open { joined.join(c, &session, gone, out).await?; }
    if joined.by_id.is_empty() { return Err(Failure { status: Some(404), message: String::new(), unsure: false }); }
    *tries = 0;
    let mut known = channels.to_vec();
    let mut live: HashMap<String, bool> = HashMap::new();
    // The first tick comes at once.
    let mut look = tokio::time::interval(first.look_every);
    let mut check = tokio::time::interval(CHECK_EVERY);
    check.tick().await;
    loop {
        let json = tokio::select! {
            biased;
            changed = wanted.changed() => {
                if changed.is_err() { return Ok(()); }
                let new = wanted.borrow_and_update().clone();
                // The same channel as another object: it comes with another sign-in.
                if new.iter().any(|c| known.iter().any(|k| k.channel == c.channel && !Arc::ptr_eq(k, c))) { return Ok(()); }
                for k in known.iter().filter(|k| !new.iter().any(|c| c.channel == k.channel)) { gone.remove(&k.channel); joined.leave(&k.channel).await; }
                for c in new.iter().filter(|c| !known.iter().any(|k| k.channel == c.channel)) { joined.join(c, &session, gone, out).await?; }
                known = new;
                live.retain(|id, _| joined.by_id.contains_key(id));
                if joined.by_id.is_empty() { return Ok(()); }
                // The new ones say at once whether they are live.
                look.reset_immediately();
                continue;
            }
            _ = look.tick() => {
                // A failed look changes nothing: the chat itself is fine.
                let Ok(on) = is_live(&first, joined.by_id.keys()).await else { continue };
                for (id, c) in &joined.by_id {
                    let now = on.contains(id);
                    if live.insert(id.clone(), now) != Some(now) {
                        let state = if now { State::Live } else { State::Offline };
                        let _ = out.send((c.channel.clone(), Event::Status { platform: Platform::Twitch, state, detail: format!("#{}", c.channel) })).await;
                    }
                }
                continue;
            }
            json = next(&mut socket, silence) => json?,
            _ = check.tick() => { first.check().await?; continue; }
        };
        match json["metadata"]["message_type"].as_str() {
            Some("notification") => send(&joined.by_id, &json, out).await,
            Some("session_reconnect") => {
                // Twitch keeps sending on the old connection until the new one says hello, and the
                // subscriptions move over by themselves. What is left on the old one is read last.
                let url = json["payload"]["session"]["reconnect_url"].as_str().unwrap_or(&first.socket);
                let (new, id, wait) = hello(url).await?;
                let mut old = std::mem::replace(&mut socket, new);
                // Channels added from now on are subscribed on the new one.
                (session, silence) = (id, wait);
                while let Ok(json) = next(&mut old, Duration::from_millis(200)).await { send(&joined.by_id, &json, out).await; }
            }
            Some("revocation") => {
                let why = json["payload"]["subscription"]["status"].as_str().unwrap_or("no reason given").replace('_', " ");
                let failure = Failure { status: Some(403), message: format!("Twitch stopped sending chat: {why}."), unsure: false };
                let id = json.pointer("/payload/subscription/condition/broadcaster_user_id").and_then(Value::as_str).unwrap_or_default();
                if let Some(c) = joined.by_id.remove(id) { joined.subscriptions.remove(id); drop_out(&c, failure.clone(), gone, out).await; }
                if joined.by_id.is_empty() { return Err(failure); }
            }
            _ => {}
        }
    }
}

/// Passes a chat event on to the channel it belongs to. Events for no channel of ours are dropped.
async fn send(by_id: &HashMap<String, Arc<Twitch>>, json: &Value, out: &mut Sender<(String, Event)>) {
    let Some(c) = json.pointer("/payload/event/broadcaster_user_id").and_then(Value::as_str).and_then(|id| by_id.get(id)) else { return };
    if let Some(event) = event(json) { let _ = out.send((c.channel.clone(), event)).await; }
}

/// Which of the channels are streaming. Being connected to a chat says nothing about that.
async fn is_live(first: &Twitch, ids: impl Iterator<Item = &String>) -> Outcome<HashSet<String>> {
    let query: Vec<(&str, &str)> = ids.map(|id| ("user_id", id.as_str())).collect();
    let json = first.auth.call(Method::GET, &format!("{}/streams", first.helix), &query, None).await?;
    Ok(json["data"].as_array().into_iter().flatten().filter(|s| s["type"] == "live").filter_map(|s| s["user_id"].as_str().map(str::to_owned)).collect())
}

fn lost() -> Failure { Failure::new("Lost the connection to Twitch.") }

/// The next JSON message. Silence for longer than Twitch promised means the connection is dead.
async fn next(socket: &mut Socket, silence: Duration) -> Outcome<Value> {
    loop {
        match timeout(silence, socket.next()).await {
            Ok(Some(Ok(Frame::Text(text)))) => return Ok(serde_json::from_str(&text).unwrap_or(Value::Null)),
            Ok(Some(Ok(Frame::Close(_)) | Err(_)) | None) | Err(_) => return Err(lost()),
            Ok(Some(Ok(_))) => {}
        }
    }
}

/// Connects and waits for the welcome. Returns the session and how long silence may last.
async fn hello(url: &str) -> Outcome<(Socket, String, Duration)> {
    let (mut socket, _) = timeout(Duration::from_secs(15), connect_async(url)).await.map_err(|_| lost())?.map_err(|_| lost())?;
    let json = next(&mut socket, Duration::from_secs(15)).await?;
    let session = &json["payload"]["session"];
    let id = session["id"].as_str().ok_or_else(lost)?.to_owned();
    Ok((socket, id, Duration::from_secs(session["keepalive_timeout_seconds"].as_u64().unwrap_or(30) + 5)))
}

/// Reads "#1E90FF". Empty for people who never picked one.
fn color(hex: &str) -> Option<[u8; 3]> {
    let digits = hex.strip_prefix('#').filter(|d| d.len() == 6)?;
    let [_, r, g, b] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}

fn event(json: &Value) -> Option<Event> {
    let platform = Platform::Twitch;
    let event = &json["payload"]["event"];
    let text = |key: &str| event[key].as_str().map(str::to_owned);
    Some(match json["metadata"]["subscription_type"].as_str()? {
        "channel.chat.message" => {
            let mut roles: Vec<String> = Vec::new();
            for badge in event["badges"].as_array().into_iter().flatten() {
                let role = match badge["set_id"].as_str() {
                    Some("broadcaster") => "host", Some("moderator" | "lead_moderator") => "mod", Some("vip") => "vip",
                    Some("subscriber" | "founder") => "subscriber", _ => continue,
                };
                if !roles.iter().any(|r| r == role) { roles.push(role.into()); }
            }
            let message = &event["message"];
            let mut said = Said::new(platform);
            for part in message["fragments"].as_array().into_iter().flatten() {
                let words = part["text"].as_str().unwrap_or_default();
                match part["emote"]["id"].as_str() { Some(id) => said.emote(words, id), None => said.text(words) }
            }
            if said.text.is_empty() { said.text(message["text"].as_str()?); }
            let (words, emotes) = said.end();
            let at = chrono::DateTime::parse_from_rfc3339(json["metadata"]["message_timestamp"].as_str()?).ok()?;
            Event::Said(Chat {
                platform, id: text("message_id")?, user_id: text("chatter_user_id")?, user_name: clean(&text("chatter_user_name")?),
                color: event["color"].as_str().and_then(color),
                roles, text: words, emotes, ts: at.timestamp_millis(), deleted: false,
                // Null in the channel's own messages, set on copies from the other channels in a Shared Chat.
                from: text("source_broadcaster_user_login").filter(|s| !s.is_empty()).map(|s| clean(&s)),
            })
        }
        "channel.chat.message_delete" => Event::Deleted { platform, id: text("message_id")? },
        "channel.chat.clear_user_messages" => Event::UserCleared { platform, user_id: text("target_user_id")? },
        "channel.chat.clear" => Event::ChatCleared(platform),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    fn said(source: serde_json::Value) -> Option<crate::model::Chat> {
        let mut event = json!({ "message_id": "m", "chatter_user_id": "5", "chatter_user_name": "Ann", "message": { "text": "hi" } });
        event.as_object_mut().unwrap().extend(source.as_object().unwrap().clone());
        let json = json!({ "metadata": { "subscription_type": "channel.chat.message", "message_timestamp": "2026-12-23T10:00:00Z" }, "payload": { "event": event } });
        match super::event(&json) { Some(crate::model::Event::Said(c)) => Some(c), _ => None }
    }

    /// Fields as in Twitch's reference: null in the channel's own messages and outside a Shared Chat.
    #[test]
    fn a_shared_chat_copy_says_where_it_was_sent() {
        assert_eq!(said(json!({})).unwrap().from, None);
        assert_eq!(said(json!({ "source_broadcaster_user_login": null, "is_source_only": false })).unwrap().from, None);
        let copy = json!({ "source_broadcaster_user_id": "9", "source_broadcaster_user_login": "guest\u{202e}x", "source_broadcaster_user_name": "Guest", "source_message_id": "s" });
        assert_eq!(said(copy).unwrap().from.as_deref(), Some("guestx"));
    }

    /// Says hello to the real server, without a sign-in and without asking for anything.
    #[tokio::test]
    #[ignore = "uses the internet"]
    async fn real_twitch() {
        let (_socket, session, silence) = super::hello("wss://eventsub.wss.twitch.tv/ws?keepalive_timeout_seconds=30").await.unwrap();
        assert!(!session.is_empty());
        assert_eq!(silence.as_secs(), 35);
    }
}
