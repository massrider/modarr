//! Tests for everything that talks to YouTube and Twitch, against a fake server on this machine.
use crate::auth::{Auth, MemoryVault, Tokens, Vault};
use crate::emotes::Emote;
use crate::model::{Action, Chat, Event, Own, Platform, State};
use crate::signin;
use crate::twitch::Twitch;
use crate::update;
use crate::youtube::{Source, YouTube, api_id, source};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use iced::futures::{SinkExt, StreamExt, channel::mpsc};
use serde_json::{Value, json};
use std::{sync::{Arc, Mutex}, time::Duration};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::{TcpListener, TcpStream}, time::timeout};
use tokio_tungstenite::{accept_async, tungstenite::Message as Frame};

#[derive(Debug, Clone)]
struct Asked { method: String, path: String, query: Vec<(String, String)>, headers: String, body: String }
impl Asked {
    fn get(&self, key: &str) -> Option<&str> { self.query.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()) }
    fn json(&self) -> Value { serde_json::from_str(&self.body).unwrap() }
    fn is(&self, what: &str) -> bool { format!("{} {}", self.method, self.path) == what }
}
struct Fake { url: String, asked: Arc<Mutex<Vec<Asked>>> }
impl Fake {
    async fn start(answer: impl Fn(&Asked) -> (u16, String) + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (asked, answer) = (Arc::new(Mutex::new(Vec::new())), Arc::new(answer));
        let log = asked.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await { tokio::spawn(serve(stream, answer.clone(), log.clone())); }
        });
        Self { url, asked }
    }
    fn all(&self, what: &str) -> Vec<Asked> { self.asked.lock().unwrap().iter().filter(|a| a.is(what)).cloned().collect() }
}
async fn serve(mut stream: TcpStream, answer: Arc<impl Fn(&Asked) -> (u16, String)>, log: Arc<Mutex<Vec<Asked>>>) {
    let mut seen = Vec::new();
    let mut part = [0; 4096];
    let split = loop {
        let n = stream.read(&mut part).await.unwrap_or(0);
        if n == 0 { return; }
        seen.extend_from_slice(&part[..n]);
        if let Some(i) = seen.windows(4).position(|w| w == b"\r\n\r\n") { break i; }
    };
    let head = String::from_utf8_lossy(&seen[..split]).into_owned();
    let length = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length: ").and_then(|n| n.parse::<usize>().ok())).unwrap_or(0);
    while seen.len() < split + 4 + length { let n = stream.read(&mut part).await.unwrap_or(0); if n == 0 { return; } seen.extend_from_slice(&part[..n]); }
    let mut first = head.lines().next().unwrap().split(' ');
    let (method, target) = (first.next().unwrap().to_owned(), first.next().unwrap());
    let url = reqwest::Url::parse("http://x").unwrap().join(target).unwrap();
    let asked = Asked { method, path: url.path().into(), query: url.query_pairs().into_owned().collect(), headers: head.clone(), body: String::from_utf8_lossy(&seen[split + 4..]).into_owned() };
    let (status, body) = answer(&asked);
    log.lock().unwrap().push(asked);
    let _ = stream.write_all(format!("HTTP/1.1 {status} x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
}

fn signed_in(platform: Platform, token_url: &str) -> Arc<Auth> {
    let vault = Arc::new(MemoryVault::default());
    let tokens = Tokens { access: "old".into(), refresh: "r1".into(), account_id: "99".into(), account_name: "mod".into() };
    vault.save(platform.key(), Some(&serde_json::to_string(&tokens).unwrap())).unwrap();
    Arc::new(Auth::new(platform, token_url, "cid", None, vault))
}
async fn any(events: &mut mpsc::Receiver<Event>) -> Event { timeout(Duration::from_secs(8), events.next()).await.expect("an event in time").expect("still running") }
/// Leaves out the channel's ID, which has tests of its own.
async fn next(events: &mut mpsc::Receiver<Event>) -> Event { loop { let event = any(events).await; if !matches!(event, Event::Channel { .. }) { return event; } } }
fn own(p: Platform, at: std::ops::Range<usize>, id: &str) -> Own { Own { at, id: id.into(), emote: Emote::own(p, id).unwrap() } }
fn person() -> (String, String) { ("UC1".into(), "Ann".into()) }

// ---- YouTube ----

/// The same message as the page and as the API name it.
fn ids() -> (String, String) {
    let make = |first: u8| { let mut b = vec![first]; b.extend_from_slice(b"\x1c\x0a\x1aCPabcdefghijklmnopqrstuvwx"); URL_SAFE_NO_PAD.encode(b) };
    (make(0x0a), format!("LCC.{}", make(0x12)))
}
fn said(id: &str) -> Value {
    json!({ "addChatItemAction": { "item": { "liveChatTextMessageRenderer": {
        "id": id, "timestampUsec": "1798000000500999", "authorExternalChannelId": "UC1", "authorName": { "simpleText": "@ann" },
        "authorBadges": [{ "liveChatAuthorBadgeRenderer": { "icon": { "iconType": "MODERATOR" } } }, { "liveChatAuthorBadgeRenderer": { "customThumbnail": {} } }],
        "message": { "runs": [{ "text": "hello " }, { "emoji": { "emojiId": "🔥" } }, { "emoji": { "emojiId": "UC/x", "isCustomEmoji": true, "shortcuts": [":wave:"], "image": { "thumbnails": [{ "url": "https://yt3.ggpht.com/wave_1=w24-h24-c-k-nd" }] } } },
            { "emoji": { "emojiId": "UC/y", "isCustomEmoji": true, "shortcuts": [":odd:"], "image": { "thumbnails": [{ "url": "https://evil.example/x=w24" }] } } }, { "text": " " }] } } } } })
}
fn chat_page(views: &[&str]) -> String {
    let items: Vec<_> = views.iter().map(|v| json!({ "continuation": { "reloadContinuationData": { "continuation": v } } })).collect();
    let data = json!({ "contents": { "liveChatRenderer": { "header": { "liveChatHeaderRenderer": { "viewSelector": { "sortFilterSubMenuRenderer": { "subMenuItems": items } } } } } } });
    format!(r#"<script>ytcfg.set({{"INNERTUBE_CLIENT_VERSION":"2.1"}});</script><script>window["ytInitialData"] = {data};</script>"#)
}
fn look(actions: Vec<Value>, more: bool) -> String {
    let next = if more { json!([{ "invalidationContinuationData": { "continuation": "more", "timeoutMs": 10000 } }]) } else { json!([]) };
    json!({ "continuationContents": { "liveChatContinuation": { "actions": actions, "continuations": next } } }).to_string()
}
const LOOK: &str = "POST /youtubei/v1/live_chat/get_live_chat";

/// A YouTube whose chat gives these looks in turn, then nothing new.
async fn youtube(looks: Vec<(u16, String)>, page: String, live: &'static str) -> (Fake, Arc<YouTube>) {
    let looks = Mutex::new(looks.into_iter());
    let fake = Fake::start(move |a| match format!("{} {}", a.method, a.path).as_str() {
        "GET /@host/live" => (200, format!(r#"<link rel="canonical" href="https://www.youtube.com/watch?v=abcdefghijk">{live}"#)),
        "GET /live_chat" => (200, page.clone()),
        LOOK => looks.lock().unwrap().next().unwrap_or((200, look(vec![], true))),
        "GET /api/videos" => (200, json!({ "items": [{ "snippet": { "title": "Stream" }, "liveStreamingDetails": { "activeLiveChatId": "chat1" } }] }).to_string()),
        "POST /api/liveChat/bans" => (200, json!({ "id": "ban1" }).to_string()),
        _ if a.path.starts_with("/api/liveChat/") => (204, String::new()),
        other => panic!("unexpected request: {other}"),
    }).await;
    let mut yt = YouTube::new(Source::Channel("@host".into()), signed_in(Platform::YouTube, ""));
    (yt.site, yt.api) = (fake.url.clone(), format!("{}/api", fake.url));
    (fake, Arc::new(yt))
}

#[tokio::test]
async fn youtube_reads_every_message_and_spends_units_only_on_actions() {
    let (page_id, id) = ids();
    let (fake, yt) = youtube(vec![(200, look(vec![said(&page_id)], true))], chat_page(&["top", "all"]), r#""isLiveNow":true"#).await;
    let (tx, mut events) = mpsc::channel(20);
    let job = tokio::spawn(yt.clone().watch(tx));
    assert_eq!(next(&mut events).await, Event::Spent(1));
    let message = Chat { platform: Platform::YouTube, id: id.clone(), user_id: "UC1".into(), user_name: "@ann".into(), color: None, roles: vec!["mod".into(), "member".into()],
        text: "hello 🔥:wave::odd:".into(), emotes: vec![own(Platform::YouTube, 10..16, "wave_1")], ts: 1_798_000_000_500, deleted: false, from: None };
    assert_eq!(next(&mut events).await, Event::Said(message.clone()));
    assert_eq!(next(&mut events).await, Event::Status { platform: Platform::YouTube, state: State::Live, detail: "Stream".into() });
    // "Top chat" hides messages, so the full view must be the one that is read, and without the sign-in.
    let first = &fake.all(LOOK)[0];
    assert_eq!(first.json()["continuation"], "all");
    assert!(!first.headers.to_lowercase().contains("authorization"));
    tokio::time::sleep(Duration::from_millis(3300)).await;
    assert_eq!(fake.all(LOOK)[1].json()["continuation"], "more");
    assert_eq!(fake.asked.lock().unwrap().iter().filter(|a| a.path.starts_with("/api")).count(), 1);

    let (user_id, user_name) = person();
    yt.act(&Action::Delete { message }).await.unwrap();
    assert_eq!(fake.all("DELETE /api/liveChat/messages")[0].get("id"), Some(&*id));
    yt.act(&Action::Timeout { user_id: user_id.clone(), user_name: user_name.clone(), seconds: 600 }).await.unwrap();
    let ban = yt.act(&Action::Ban { user_id: user_id.clone(), user_name: user_name.clone() }).await.unwrap();
    assert_eq!(ban.as_deref(), Some("ban1"));
    let sent = fake.all("POST /api/liveChat/bans");
    assert_eq!(sent[0].json()["snippet"], json!({ "liveChatId": "chat1", "type": "temporary", "banDurationSeconds": 600, "bannedUserDetails": { "channelId": "UC1" } }));
    assert_eq!(sent[1].json()["snippet"], json!({ "liveChatId": "chat1", "type": "permanent", "bannedUserDetails": { "channelId": "UC1" } }));
    yt.act(&Action::Lift { user_id: user_id.clone(), user_name: user_name.clone(), external_id: ban }).await.unwrap();
    assert_eq!(fake.all("DELETE /api/liveChat/bans")[0].get("id"), Some("ban1"));
    assert!(yt.act(&Action::Lift { user_id, user_name, external_id: None }).await.is_err());
    job.abort();
}

#[tokio::test]
async fn youtube_shows_deletions_made_elsewhere() {
    let (page_id, id) = ids();
    let gone = vec![json!({ "removeChatItemAction": { "targetItemId": page_id } }), json!({ "removeChatItemByAuthorAction": { "externalChannelId": "UC1" } })];
    let (_fake, yt) = youtube(vec![(200, look(gone, true))], chat_page(&["top", "all"]), r#""isLiveNow":true"#).await;
    let (tx, mut events) = mpsc::channel(20);
    let job = tokio::spawn(yt.watch(tx));
    next(&mut events).await;
    assert_eq!(next(&mut events).await, Event::Deleted { platform: Platform::YouTube, id });
    assert_eq!(next(&mut events).await, Event::UserCleared { platform: Platform::YouTube, user_id: "UC1".into() });
    job.abort();
}

#[tokio::test]
async fn youtube_a_reading_problem_retries_and_never_blocks_a_ban() {
    let (fake, yt) = youtube(vec![(200, look(vec![], true)), (500, String::new())], chat_page(&["top", "all"]), r#""isLiveNow":true"#).await;
    let (tx, mut events) = mpsc::channel(20);
    let job = tokio::spawn(yt.clone().watch(tx));
    next(&mut events).await;
    assert!(matches!(next(&mut events).await, Event::Status { state: State::Live, .. }));
    assert!(matches!(next(&mut events).await, Event::Status { state: State::Connecting, .. }));
    let (user_id, user_name) = person();
    yt.act(&Action::Ban { user_id, user_name }).await.unwrap();
    assert!(matches!(next(&mut events).await, Event::Status { state: State::Live, .. }));
    assert_eq!(fake.all("GET /live_chat").len(), 2);
    job.abort();
}

#[tokio::test]
async fn youtube_says_so_when_the_page_changes() {
    for page in [chat_page(&["top"]), "<html>something new</html>".into()] {
        let (_fake, yt) = youtube(vec![], page, r#""isLiveNow":true"#).await;
        let (tx, mut events) = mpsc::channel(20);
        let job = tokio::spawn(yt.watch(tx));
        let Event::Status { state: State::Connecting, detail, .. } = next(&mut events).await else { panic!("expected a problem") };
        assert!(detail.contains("cannot read all of it"), "{detail}");
        job.abort();
    }
}

#[tokio::test]
async fn youtube_waits_while_the_channel_is_offline() {
    let (_fake, yt) = youtube(vec![], chat_page(&["top", "all"]), "").await;
    let (tx, mut events) = mpsc::channel(20);
    let job = tokio::spawn(yt.clone().watch(tx));
    assert!(matches!(next(&mut events).await, Event::Status { state: State::Waiting, .. }));
    let (user_id, user_name) = person();
    assert_eq!(yt.act(&Action::Ban { user_id, user_name }).await.unwrap_err().message, "YouTube is not live.");
    job.abort();
}

#[test]
fn youtube_understands_links() {
    let video = Some(Source::Video("abcdefghijk".into()));
    for link in ["abcdefghijk", "https://youtu.be/abcdefghijk?t=1", "youtube.com/live/abcdefghijk", "https://www.youtube.com/watch?v=abcdefghijk", "https://studio.youtube.com/video/abcdefghijk/livestreaming"] {
        assert_eq!(source(link), video, "{link}");
    }
    for link in ["@host", "youtube.com/@host", " https://www.youtube.com/@host/live "] { assert_eq!(source(link), Some(Source::Channel("@host".into())), "{link}"); }
    let id = format!("UC{}", "a".repeat(22));
    assert_eq!(source(&format!("https://m.youtube.com/channel/{id}")), Some(Source::Channel(format!("channel/{id}"))));
    for link in ["", "host", "@", "https://evil.example/@host", "https://evil.example/watch?v=abcdefghijk", "@host/../x"] { assert_eq!(source(link), None, "{link}"); }
    let (page, api) = ids();
    assert_eq!((api_id(&page), api_id(&format!("{page}%3D")), api_id("odd")), (api.clone(), api, "odd".into()));
}

// ---- Twitch ----

async fn twitch(status: u16) -> (Fake, TcpListener, Arc<Twitch>) {
    let fake = Fake::start(move |a| match format!("{} {}", a.method, a.path).as_str() {
        "GET /users" => (200, json!({ "data": [{ "id": "1", "display_name": "Host" }] }).to_string()),
        "GET /streams" => (200, json!({ "data": [{ "user_id": "1", "type": "live" }] }).to_string()),
        "POST /moderation/bans" => (status, json!({ "message": "not a moderator" }).to_string()),
        "POST /chat/messages" => (200, json!({ "data": [{ "is_sent": false, "drop_reason": { "message": "too spicy" } }] }).to_string()),
        _ => (204, String::new()),
    }).await;
    let sockets = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut tw = Twitch::new("https://twitch.tv/Host", signed_in(Platform::Twitch, ""));
    (tw.helix, tw.validate, tw.socket) = (fake.url.clone(), format!("{}/validate", fake.url), format!("ws://{}", sockets.local_addr().unwrap()));
    (fake, sockets, Arc::new(tw))
}
type Server = tokio_tungstenite::WebSocketStream<TcpStream>;
async fn welcome(sockets: &TcpListener, id: &str) -> Server {
    let (stream, _) = timeout(Duration::from_secs(5), sockets.accept()).await.expect("a connection").unwrap();
    let mut socket = accept_async(stream).await.unwrap();
    tell(&mut socket, "session_welcome", json!({ "session": { "id": id, "keepalive_timeout_seconds": 30 } }), "").await;
    socket
}
async fn tell(socket: &mut Server, kind: &str, payload: Value, about: &str) {
    let text = json!({ "metadata": { "message_type": kind, "subscription_type": about, "message_timestamp": "2026-12-22T10:00:00.123456789Z" }, "payload": payload }).to_string();
    socket.send(Frame::Text(text.into())).await.unwrap();
}
async fn chat(socket: &mut Server, id: &str) {
    tell(socket, "notification", json!({ "event": { "broadcaster_user_id": "1", "message_id": id, "chatter_user_id": "5", "chatter_user_name": "Viewer", "color": "#1E90FF", "message": { "text": "hi Kappa ok", "fragments": [{ "type": "text", "text": "hi ", "emote": null }, { "type": "emote", "text": "Kappa", "emote": { "id": "25", "format": ["static"] } }, { "type": "text", "text": " ok", "emote": null }] },
        "badges": [{ "set_id": "moderator" }, { "set_id": "lead_moderator" }] } }), "channel.chat.message").await;
}
fn id_of(event: Event) -> String { match event { Event::Said(c) => c.id, other => panic!("expected a message, got {other:?}") } }

#[tokio::test]
async fn twitch_reads_chat_and_sends_correct_requests() {
    let (fake, sockets, tw) = twitch(200).await;
    let (tx, mut events) = mpsc::channel(20);
    let job = tokio::spawn(tw.clone().watch(tx));
    let mut socket = welcome(&sockets, "s1").await;
    assert_eq!(next(&mut events).await, Event::Status { platform: Platform::Twitch, state: State::Live, detail: "#host".into() });
    let subscriptions = fake.all("POST /eventsub/subscriptions");
    assert_eq!(subscriptions.len(), 4);
    assert_eq!(subscriptions[0].json()["condition"], json!({ "broadcaster_user_id": "1", "user_id": "99" }));
    chat(&mut socket, "m1").await;
    let Event::Said(message) = next(&mut events).await else { panic!() };
    assert_eq!((&*message.id, message.color, message.roles.clone(), message.ts), ("m1", Some([0x1e, 0x90, 0xff]), vec!["mod".to_owned()], 1_797_933_600_123));

    assert_eq!((&*message.text, &message.emotes[..]), ("hi Kappa ok", &[own(Platform::Twitch, 3..8, "25")][..]));

    tw.act(&Action::Delete { message }).await.unwrap();
    let delete = &fake.all("DELETE /moderation/chat")[0];
    assert_eq!((delete.get("broadcaster_id"), delete.get("moderator_id"), delete.get("message_id")), (Some("1"), Some("99"), Some("m1")));
    let (user_id, user_name) = ("5".to_owned(), "Viewer".to_owned());
    tw.act(&Action::Timeout { user_id: user_id.clone(), user_name: user_name.clone(), seconds: 600 }).await.unwrap();
    tw.act(&Action::Ban { user_id: user_id.clone(), user_name: user_name.clone() }).await.unwrap();
    let bans = fake.all("POST /moderation/bans");
    assert_eq!((bans[0].json(), bans[1].json()), (json!({ "data": { "user_id": "5", "duration": 600 } }), json!({ "data": { "user_id": "5" } })));
    tw.act(&Action::Lift { user_id, user_name, external_id: None }).await.unwrap();
    assert_eq!(fake.all("DELETE /moderation/bans")[0].get("user_id"), Some("5"));
    assert!(tw.send("hey").await.unwrap_err().message.contains("too spicy"));
    job.abort();
}

/// Twitch chat stays open around the clock, so a working chat must not look like a running stream.
#[tokio::test]
async fn twitch_is_live_only_while_the_stream_is_on() {
    let answers = Mutex::new(vec![(200, true), (500, false), (200, false), (200, false)]);
    let fake = Fake::start(move |a| match a.path.as_str() {
        "/users" => (200, json!({ "data": [{ "id": "1" }] }).to_string()),
        "/streams" => {
            let mut all = answers.lock().unwrap();
            let (status, on) = if all.len() > 1 { all.pop().unwrap() } else { all[0] };
            (status, if on { json!({ "data": [{ "user_id": "1", "type": "live" }] }) } else { json!({ "data": [] }) }.to_string())
        }
        _ => (204, String::new()),
    }).await;
    let sockets = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut tw = Twitch::new("host", signed_in(Platform::Twitch, ""));
    (tw.helix, tw.socket, tw.look_every) = (fake.url.clone(), format!("ws://{}", sockets.local_addr().unwrap()), Duration::from_millis(100));
    let (tx, mut events) = mpsc::channel(20);
    let job = tokio::spawn(Arc::new(tw).watch(tx));
    let mut socket = welcome(&sockets, "s1").await;
    let status = |state| Event::Status { platform: Platform::Twitch, state, detail: "#host".into() };
    assert_eq!(next(&mut events).await, status(State::Offline));
    // Neither saying the same again nor a failed look is news.
    assert_eq!(next(&mut events).await, status(State::Live));
    assert_eq!(fake.all("GET /streams")[0].get("user_id"), Some("1"));
    chat(&mut socket, "m1").await;
    assert_eq!(id_of(next(&mut events).await), "m1");
    job.abort();
}

#[tokio::test]
async fn twitch_moves_to_a_new_connection_without_losing_or_subscribing_twice() {
    let (fake, sockets, tw) = twitch(200).await;
    let (tx, mut events) = mpsc::channel(20);
    let job = tokio::spawn(tw.clone().watch(tx));
    let mut old = welcome(&sockets, "s1").await;
    next(&mut events).await;
    tell(&mut old, "session_reconnect", json!({ "session": { "reconnect_url": tw.socket } }), "").await;
    chat(&mut old, "late").await;
    let mut new = welcome(&sockets, "s1").await;
    chat(&mut new, "after").await;
    assert_eq!((id_of(next(&mut events).await), id_of(next(&mut events).await)), ("late".into(), "after".into()));
    assert_eq!(fake.all("POST /eventsub/subscriptions").len(), 4);
    job.abort();
}

/// Three channels on one connection: Twitch allows only 3 connections per sign-in, so tabs share one.
#[tokio::test]
async fn twitch_reads_several_channels_on_one_connection() {
    let fake = Fake::start(|a| match a.path.as_str() {
        "/users" => match a.get("login") {
            Some("first") => (200, json!({ "data": [{ "id": "1" }] }).to_string()),
            Some("second") => (200, json!({ "data": [{ "id": "2" }] }).to_string()),
            _ => (200, json!({ "data": [] }).to_string()),
        },
        "/streams" => (200, json!({ "data": [{ "user_id": "2", "type": "live" }] }).to_string()),
        _ => (204, String::new()),
    }).await;
    let sockets = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let auth = signed_in(Platform::Twitch, "");
    let channels = ["first", "second", "nobody"].map(|name| {
        let mut tw = Twitch::new(name, auth.clone());
        (tw.helix, tw.socket) = (fake.url.clone(), format!("ws://{}", sockets.local_addr().unwrap()));
        Arc::new(tw)
    });
    let (tx, mut events) = mpsc::channel(50);
    let (_wanted, list) = tokio::sync::watch::channel(channels.to_vec());
    let job = tokio::spawn(crate::twitch::watch_all(list, tx));
    let mut socket = welcome(&sockets, "s1").await;
    let mut seen = Vec::new();
    while seen.len() < 3 { if let (channel, Event::Status { state, .. }) = timeout(Duration::from_secs(8), events.next()).await.unwrap().unwrap() { seen.push((channel, state)); } }
    seen.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(seen, [("first".into(), State::Offline), ("nobody".into(), State::Problem), ("second".into(), State::Live)]);
    let subscriptions = fake.all("POST /eventsub/subscriptions");
    assert_eq!(subscriptions.len(), 8, "four for each channel that exists");
    assert!(subscriptions.iter().all(|s| s.json()["transport"]["session_id"] == "s1"));
    let streams = &fake.all("GET /streams")[0];
    let mut asked: Vec<_> = streams.query.iter().map(|(_, v)| v.as_str()).collect();
    asked.sort();
    assert_eq!(asked, ["1", "2"], "one look for all channels");
    // Each message goes to its own channel. One for a channel that isn't ours goes nowhere.
    let say = |to: &str, id: &str| json!({ "event": { "broadcaster_user_id": to, "message_id": id, "chatter_user_id": "5", "chatter_user_name": "Viewer", "message": { "text": "hi" } } });
    for (to, id) in [("2", "for-second"), ("7", "for-nobody"), ("1", "for-first")] { tell(&mut socket, "notification", say(to, id), "channel.chat.message").await; }
    let mut said = Vec::new();
    while said.len() < 2 { if let (channel, Event::Said(c)) = timeout(Duration::from_secs(8), events.next()).await.unwrap().unwrap() { said.push((channel, c.id)); } }
    assert_eq!(said, [("second".into(), "for-second".into()), ("first".into(), "for-first".into())]);
    // Twitch can stop one channel. The others go on, on the same connection.
    tell(&mut socket, "revocation", json!({ "subscription": { "status": "authorization_revoked", "condition": { "broadcaster_user_id": "2" } } }), "").await;
    loop { if let (channel, Event::Status { state: State::Problem, detail, .. }) = timeout(Duration::from_secs(8), events.next()).await.unwrap().unwrap() { assert_eq!((channel.as_str(), detail.as_str()), ("second", "Twitch stopped sending chat: authorization revoked.")); break; } }
    tell(&mut socket, "notification", say("1", "still-first"), "channel.chat.message").await;
    loop { if let (channel, Event::Said(c)) = timeout(Duration::from_secs(8), events.next()).await.unwrap().unwrap() { assert_eq!((channel.as_str(), c.id.as_str()), ("first", "still-first")); break; } }
    job.abort();
}

/// Opening, changing or closing a tab changes what the one connection is subscribed to. The other channels
/// stay connected and miss nothing. Only a new sign-in, which brings new channels, needs a new connection.
#[tokio::test]
async fn twitch_adds_and_drops_channels_without_a_new_connection() {
    let fake = Fake::start(|a| match a.path.as_str() {
        "/users" => match a.get("login") {
            Some("first") => (200, json!({ "data": [{ "id": "1" }] }).to_string()),
            Some("second") => (200, json!({ "data": [{ "id": "2" }] }).to_string()),
            _ => (200, json!({ "data": [] }).to_string()),
        },
        "/streams" => (200, json!({ "data": [] }).to_string()),
        // Each subscription gets an ID that says what it is for.
        "/eventsub/subscriptions" if a.method == "POST" => { let b = a.json(); (202, json!({ "data": [{ "id": format!("{}:{}", b["condition"]["broadcaster_user_id"].as_str().unwrap(), b["type"].as_str().unwrap()) }] }).to_string()) }
        _ => (204, String::new()),
    }).await;
    let sockets = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let auth = signed_in(Platform::Twitch, "");
    let make = |name: &str| { let mut tw = Twitch::new(name, auth.clone()); (tw.helix, tw.socket) = (fake.url.clone(), format!("ws://{}", sockets.local_addr().unwrap())); Arc::new(tw) };
    let (first, second) = (make("first"), make("second"));
    let (wanted, list) = tokio::sync::watch::channel(vec![first.clone()]);
    let (tx, mut events) = mpsc::channel(50);
    let job = tokio::spawn(crate::twitch::watch_all(list, tx));
    let mut socket = welcome(&sockets, "s1").await;
    let state_of = async |events: &mut mpsc::Receiver<(String, Event)>, name: &str| loop {
        if let (channel, Event::Status { state, .. }) = timeout(Duration::from_secs(8), events.next()).await.unwrap().unwrap() && channel == name { return state; }
    };
    assert_eq!(state_of(&mut events, "first").await, State::Offline);

    wanted.send_replace(vec![first.clone(), second.clone()]);
    assert_eq!(state_of(&mut events, "second").await, State::Offline);
    let posted = fake.all("POST /eventsub/subscriptions");
    assert_eq!(posted.len(), 8);
    assert!(posted.iter().all(|s| s.json()["transport"]["session_id"] == "s1"), "on the connection that was open");
    assert!(timeout(Duration::from_millis(500), sockets.accept()).await.is_err(), "no second connection");

    wanted.send_replace(vec![second.clone()]);
    let say = |to: &str, id: &str| json!({ "event": { "broadcaster_user_id": to, "message_id": id, "chatter_user_id": "5", "chatter_user_name": "Viewer", "message": { "text": "hi" } } });
    // Once the first is dropped, its messages go nowhere and the second's still arrive.
    tokio::time::sleep(Duration::from_millis(300)).await;
    for (to, id) in [("1", "for-first"), ("2", "for-second")] { tell(&mut socket, "notification", say(to, id), "channel.chat.message").await; }
    loop { if let (channel, Event::Said(c)) = timeout(Duration::from_secs(8), events.next()).await.unwrap().unwrap() { assert_eq!((channel.as_str(), c.id.as_str()), ("second", "for-second")); break; } }
    let mut deleted: Vec<_> = fake.all("DELETE /eventsub/subscriptions").iter().map(|a| a.get("id").unwrap().to_owned()).collect();
    deleted.sort();
    assert_eq!(deleted, ["1:channel.chat.clear", "1:channel.chat.clear_user_messages", "1:channel.chat.message", "1:channel.chat.message_delete"]);

    // A new sign-in comes with new channels, and they need a connection of their own.
    wanted.send_replace(vec![make("second")]);
    let _new = welcome(&sockets, "s2").await;
    assert_eq!(state_of(&mut events, "second").await, State::Offline);
    job.abort();
}

#[tokio::test]
async fn twitch_a_dropped_connection_comes_back() {
    let (fake, sockets, tw) = twitch(200).await;
    let (tx, mut events) = mpsc::channel(20);
    let job = tokio::spawn(tw.watch(tx));
    drop(welcome(&sockets, "s1").await);
    let mut states = Vec::new();
    while states.last() != Some(&State::Connecting) { if let Event::Status { state, .. } = next(&mut events).await { states.push(state); } }
    let _socket = welcome(&sockets, "s2").await;
    assert!(matches!(next(&mut events).await, Event::Status { state: State::Live, .. }));
    assert_eq!(fake.all("POST /eventsub/subscriptions").last().unwrap().json()["transport"]["session_id"], "s2");
    job.abort();
}

#[tokio::test]
async fn a_refused_ban_is_reported_with_the_reason() {
    let (_fake, _sockets, tw) = twitch(403).await;
    let (user_id, user_name) = person();
    let failure = tw.act(&Action::Ban { user_id, user_name }).await.unwrap_err();
    assert_eq!((failure.status, failure.message.as_str()), (Some(403), "Twitch refused this (403): not a moderator"));
}

// ---- signing in ----

#[tokio::test]
async fn requests_that_expire_together_share_one_renewal() {
    let fake = Fake::start(|a| match a.path.as_str() {
        "/token" => (200, json!({ "access_token": "new", "refresh_token": "r2" }).to_string()),
        _ if a.headers.contains("Bearer new") => (200, "{}".into()),
        _ => (401, "{}".into()),
    }).await;
    let auth = signed_in(Platform::Twitch, &format!("{}/token", fake.url));
    let url = format!("{}/users", fake.url);
    let ask = || auth.call(reqwest::Method::GET, &url, &[], None);
    let (a, b, c) = tokio::join!(ask(), ask(), ask());
    assert!(a.is_ok() && b.is_ok() && c.is_ok());
    assert_eq!(fake.all("POST /token").len(), 1);
    let tokens = auth.tokens().await.unwrap();
    assert_eq!((&*tokens.refresh, &*tokens.account_name), ("r2", "mod"));
    assert!(!format!("{tokens:?}").contains("r2"), "a token must never be printed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn a_renewal_finishes_even_when_the_request_is_dropped() {
    let fake = Fake::start(|a| if a.path == "/token" {
        std::thread::sleep(Duration::from_millis(300));
        (200, json!({ "access_token": "new", "refresh_token": "r2" }).to_string())
    } else { (401, "{}".into()) }).await;
    let auth = signed_in(Platform::Twitch, &format!("{}/token", fake.url));
    assert!(timeout(Duration::from_millis(150), auth.call(reqwest::Method::GET, &fake.url, &[], None)).await.is_err());
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(auth.tokens().await.unwrap().refresh, "r2");
}

/// Closing waits for a renewal under way: the old code stops working the moment the platform answers,
/// so closing halfway would lose the new one and log the person out at the next start.
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn closing_waits_for_a_renewal_under_way() {
    let fake = Fake::start(|a| if a.path == "/token" {
        std::thread::sleep(Duration::from_millis(300));
        (200, json!({ "access_token": "new", "refresh_token": "r2" }).to_string())
    } else if a.headers.contains("Bearer new") { (200, "{}".into()) } else { (401, "{}".into()) }).await;
    let auth = signed_in(Platform::Twitch, &format!("{}/token", fake.url));
    let (asker, url) = (auth.clone(), fake.url.clone());
    let _job = tokio::spawn(async move { asker.call(reqwest::Method::GET, &url, &[], None).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(timeout(Duration::from_millis(50), auth.settled()).await.is_err(), "still renewing, so not settled");
    auth.settled().await;
    assert_eq!(auth.tokens().await.unwrap().refresh, "r2");
}

#[tokio::test]
async fn a_failed_new_sign_in_keeps_the_old_one() {
    let fake = Fake::start(|a| match a.path.as_str() {
        "/device" => (200, json!({ "verification_uri": "https://www.twitch.tv/activate", "user_code": "AB", "device_code": "d", "interval": 1, "expires_in": 60 }).to_string()),
        "/token" => (200, json!({ "access_token": "a", "refresh_token": "r" }).to_string()),
        _ => (500, "{}".into()),
    }).await;
    let auth = signed_in(Platform::Twitch, &format!("{}/token", fake.url));
    let code = signin::twitch_code(&auth, &format!("{}/device", fake.url)).await.unwrap();
    assert!(signin::twitch_wait(&auth, &code, &format!("{}/users", fake.url)).await.is_err());
    assert_eq!(auth.tokens().await.unwrap().refresh, "r1");
}

#[tokio::test]
async fn a_lost_answer_is_not_called_a_refusal() {
    // Takes the request and hangs up without a word.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { while let Ok((mut s, _)) = listener.accept().await { let _ = s.read(&mut [0; 1024]).await; } });
    let auth = signed_in(Platform::Twitch, "");
    let failed = |e: Result<Value, crate::model::Failure>| e.unwrap_err().unsure;
    assert!(failed(auth.call(reqwest::Method::POST, &url, &[], None).await));
    assert!(!failed(auth.call(reqwest::Method::GET, &url, &[], None).await));
    assert!(!failed(auth.call(reqwest::Method::POST, "http://127.0.0.1:1", &[], None).await), "never connected, so never sent");
}

/// Only a renewal code that is no good any more throws the sign-in away. Each answer is the platform's own:
/// a Twitch app of the Confidential type is refused for want of a secret, and that sign-in is fine.
#[tokio::test]
async fn only_a_dead_renewal_code_throws_the_sign_in_away() {
    for (platform, status, body, is_dead) in [
        (Platform::Twitch, 400, json!({ "error": "Bad Request", "status": 400, "message": "Invalid refresh token" }), true),
        (Platform::Twitch, 400, json!({ "error": "Bad Request", "status": 400, "message": "missing client secret" }), false),
        (Platform::Twitch, 401, json!({ "error": "Unauthorized", "status": 401, "message": "invalid client" }), false),
        (Platform::YouTube, 400, json!({ "error": "invalid_grant", "error_description": "Token has been expired or revoked." }), true),
        (Platform::YouTube, 400, json!({ "error": "invalid_request" }), false),
    ] {
        let answer = body.to_string();
        let fake = Fake::start(move |a| if a.path == "/token" { (status, answer.clone()) } else { (401, "{}".into()) }).await;
        let auth = signed_in(platform, &format!("{}/token", fake.url));
        let failure = auth.call(reqwest::Method::GET, &fake.url, &[], None).await.unwrap_err();
        assert_eq!(auth.tokens().await.is_none(), is_dead, "{body}");
        if is_dead { assert!(failure.message.contains("Sign in again"), "{}", failure.message); continue; }
        let why = body["message"].as_str().or(body["error"].as_str()).unwrap();
        assert!(failure.message.contains(why), "{}", failure.message);
        assert_eq!(platform == Platform::Twitch, failure.message.contains("client secret in Settings"), "{}", failure.message);
    }
}

#[tokio::test]
async fn google_sign_in_accepts_only_its_own_answer() {
    let fake = Fake::start(|a| match a.path.as_str() {
        "/token" => (200, json!({ "access_token": "a", "refresh_token": "r" }).to_string()),
        _ => (200, json!({ "items": [{ "id": "UCme", "snippet": { "title": "Me" } }] }).to_string()),
    }).await;
    // The dots keep it from turning up by chance in the random parts of the link.
    let auth = Arc::new(Auth::new(Platform::YouTube, &format!("{}/token", fake.url), "cid", Some("s.h.h".into()), Arc::new(MemoryVault::default())));
    let wait = signin::google_start(&auth, "https://accounts.google.com/o/oauth2/v2/auth").await.unwrap();
    let url = reqwest::Url::parse(&wait.url).unwrap();
    let part = |key: &str| url.query_pairs().find(|(k, _)| k == key).unwrap().1.into_owned();
    let (back, state) = (part("redirect_uri"), part("state"));
    assert!(back.starts_with("http://127.0.0.1:") && !wait.url.contains("s.h.h"), "{}", wait.url);
    let (job_auth, channels) = (auth.clone(), format!("{}/channels", fake.url));
    let job = tokio::spawn(async move { signin::google_wait(&job_auth, wait, &channels).await });
    let http = reqwest::Client::new();
    assert_eq!(http.get(format!("{back}/?state=wrong&code=evil")).send().await.unwrap().status(), 404);
    assert_eq!(http.get(format!("{back}/?state={state}&code=good")).send().await.unwrap().status(), 200);
    assert_eq!(job.await.unwrap().unwrap(), "Me");
    let sent = &fake.all("POST /token")[0].body;
    assert!(sent.contains("code=good") && sent.contains("code_verifier=") && sent.contains("client_secret=s.h.h") && !sent.contains("evil"));
    assert_eq!(auth.tokens().await.unwrap().account_id, "UCme");
}

#[tokio::test]
async fn twitch_sign_in_waits_for_the_browser() {
    let turns = Mutex::new(0);
    let fake = Fake::start(move |a| match a.path.as_str() {
        "/device" => (200, json!({ "verification_uri": "https://www.twitch.tv/activate?device-code=AB", "user_code": "AB", "device_code": "d", "interval": 1, "expires_in": 60 }).to_string()),
        "/token" => { let mut n = turns.lock().unwrap(); *n += 1; if *n < 2 { (400, json!({ "message": "authorization_pending" }).to_string()) } else { (200, json!({ "access_token": "a", "refresh_token": "r" }).to_string()) } }
        _ => (200, json!({ "data": [{ "id": "7", "display_name": "Me" }] }).to_string()),
    }).await;
    let auth = Auth::new(Platform::Twitch, &format!("{}/token", fake.url), "cid", None, Arc::new(MemoryVault::default()));
    let code = signin::twitch_code(&auth, &format!("{}/device", fake.url)).await.unwrap();
    assert_eq!(code.code, "AB");
    assert_eq!(signin::twitch_wait(&auth, &code, &format!("{}/users", fake.url)).await.unwrap(), "Me");
    assert_eq!(auth.tokens().await.unwrap().account_id, "7");
}

/// "slow_down" asks for more time between questions, as the device sign-in standard (RFC 8628) has it. It is not a no.
#[tokio::test]
async fn twitch_sign_in_slows_down_when_asked() {
    let turns = Mutex::new(0);
    let fake = Fake::start(move |a| match a.path.as_str() {
        "/device" => (200, json!({ "verification_uri": "https://www.twitch.tv/activate", "user_code": "AB", "device_code": "d", "interval": 1, "expires_in": 60 }).to_string()),
        "/token" => { let mut n = turns.lock().unwrap(); *n += 1; if *n < 2 { (400, json!({ "status": 400, "message": "slow_down" }).to_string()) } else { (200, json!({ "access_token": "a", "refresh_token": "r" }).to_string()) } }
        _ => (200, json!({ "data": [{ "id": "7", "display_name": "Me" }] }).to_string()),
    }).await;
    let auth = Auth::new(Platform::Twitch, &format!("{}/token", fake.url), "cid", None, Arc::new(MemoryVault::default()));
    let code = signin::twitch_code(&auth, &format!("{}/device", fake.url)).await.unwrap();
    let started = std::time::Instant::now();
    assert_eq!(signin::twitch_wait(&auth, &code, &format!("{}/users", fake.url)).await.unwrap(), "Me");
    assert!(started.elapsed() >= Duration::from_secs(6), "waited 5 seconds longer after it was asked to");
}

#[tokio::test]
async fn a_wrong_google_secret_does_not_throw_the_sign_in_away() {
    let fake = Fake::start(|a| if a.path == "/token" { (401, json!({ "error": "invalid_client" }).to_string()) } else { (401, "{}".into()) }).await;
    let auth = signed_in(Platform::YouTube, &format!("{}/token", fake.url));
    let failure = auth.call(reqwest::Method::GET, &fake.url, &[], None).await.unwrap_err();
    assert!(failure.message.contains("client ID"), "{}", failure.message);
    assert_eq!(auth.tokens().await.unwrap().refresh, "r1");
}

#[tokio::test]
async fn signing_out_also_cancels_the_sign_in_at_the_platform() {
    for (platform, token) in [(Platform::Twitch, "token=old"), (Platform::YouTube, "token=r1")] {
        let fake = Fake::start(|_| (200, String::new())).await;
        let auth = signed_in(platform, &format!("{}/token", fake.url));
        auth.sign_out().await.unwrap();
        assert!(fake.all("POST /revoke")[0].body.contains(token));
        assert!(auth.tokens().await.is_none());
    }
    // Offline: gone from this PC all the same, and it says what is left to do.
    let auth = signed_in(Platform::Twitch, "http://127.0.0.1:1/token");
    assert!(auth.sign_out().await.unwrap_err().message.contains("Signed out on this PC"));
    assert!(auth.tokens().await.is_none());
}

#[test]
fn hidden_characters_cannot_fake_another_message() {
    use crate::model::clean;
    assert_eq!(clean("hello\n20:42 TW victim  bad\r\n\u{2028}x"), "hello 20:42 TW victim  bad x");
    assert_eq!(clean("a\u{202e}b\u{2066}c\u{200b}d\u{feff}\u{7}"), "abcd");
    for fine in ["今日の配信も楽しい！", "مرحبا من دبي 👋", "👨‍👩‍👧‍👦 🏴󠁧󠁢󠁥󠁮󠁧󠁿 ❤️", "می‌خواهم", "a  b"] { assert_eq!(clean(fine), fine); }
    assert_eq!(clean(&"x".repeat(90_000)).chars().count(), 2000);
}

#[test]
fn a_twitch_link_gives_the_channel_and_nothing_else() {
    for link in ["host", "#Host", "@host", "twitch.tv/host", "https://www.twitch.tv/Host/", "https://www.twitch.tv/popout/host/chat?popout=", "https://www.twitch.tv/moderator/host",
        "https://dashboard.twitch.tv/u/host/stream-manager", "https://www.twitch.tv/host/videos", "https://www.twitch.tv/embed/host/chat?parent=x", "https://www.twitch.tv/host?referrer=raid"] {
        assert_eq!(crate::twitch::channel_name(link), "host", "{link}");
    }
}

fn release(url: &str, version: &str, file: &str, signature: &str) -> String {
    json!({ "tag_name": format!("v{version}"), "assets": [{ "name": "LICENSES.txt" }, { "name": "Modarr.exe", "browser_download_url": format!("{url}/{file}") },
        { "name": "Modarr.exe.sig", "browser_download_url": format!("{url}/{signature}") }] }).to_string()
}

#[tokio::test]
async fn an_update_is_installed_only_when_it_is_genuine() {
    use base64::engine::general_purpose::STANDARD;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use sha2::{Digest, Sha256};
    let (ours, theirs) = (Ed25519KeyPair::from_seed_unchecked(&[1; 32]).unwrap(), Ed25519KeyPair::from_seed_unchecked(&[2; 32]).unwrap());
    let key = STANDARD.encode(ours.public_key());
    let sign = |by: &Ed25519KeyPair, version: &str, file: &str| {
        let sha256: String = Sha256::digest(file).iter().map(|b| format!("{b:02x}")).collect();
        STANDARD.encode(by.sign(format!("Modarr {version} {sha256}").as_bytes())) + "\n"
    };
    let (good, old, forged) = (sign(&ours, "99.0.0", "new app"), sign(&ours, "0.0.9", "new app"), sign(&theirs, "99.0.0", "evil app"));
    let base = Arc::new(Mutex::new(String::new()));
    let b = base.clone();
    let fake = Fake::start(move |a| { let url = b.lock().unwrap().clone(); match a.path.as_str() {
        "/newer" => (200, release(&url, "99.0.0", "app", "good")),
        "/swapped" => (200, release(&url, "99.0.0", "evil", "good")),
        "/forged" => (200, release(&url, "99.0.0", "evil", "forged.sig")),
        "/renamed" => (200, release(&url, "99.0.0", "app", "old")),
        "/garbled" => (200, release(&url, "99.0.0", "app", "evil")),
        "/oversized" => (200, release(&url, "99.0.0", "app", "huge.sig")),
        // Far more than any signature. A download is not kept in memory past what it can be.
        "/huge.sig" => (200, "A".repeat(100_000)),
        "/unsigned" => (200, release(&url, "99.0.0", "app", "good").replace("Modarr.exe.sig", "notes.txt")),
        "/same" => (200, release(&url, update::VERSION, "app", "good")),
        "/older" => (200, release(&url, "0.0.9", "app", "old")),
        "/elsewhere" => (200, release("https://evil.example", "99.0.0", "app", "good")),
        "/list" => (200, format!("[{}]", [("9.0.0", true), ("1.0.2", false), ("1.1.0", false), ("weird", false), ("1.0.5", false)]
            .map(|(v, draft)| { let mut r: serde_json::Value = serde_json::from_str(&release(&url, v, "app", "good")).unwrap(); r["draft"] = json!(draft); r.to_string() }).join(","))),
        "/app" => (200, "new app".into()),
        "/evil" => (200, "evil app".into()),
        "/good" => (200, good.clone()),
        "/old" => (200, old.clone()),
        "/forged.sig" => (200, forged.clone()),
        _ => (404, "{}".into()),
    } }).await;
    *base.lock().unwrap() = fake.url.clone();
    let http = crate::auth::client();
    let ask = async |path: &str| update::check(&http, &format!("{}/{path}", fake.url), &fake.url, update::VERSION).await;
    assert_eq!((ask("same").await, ask("older").await), (Ok(None), Ok(None)));
    assert!(ask("elsewhere").await.is_err() && ask("missing").await.is_err());
    assert!(ask("unsigned").await.unwrap_err().message.contains("not signed"));
    // Nightly takes the highest version of all, but never a draft and never one it cannot read.
    let nightly = async |own: &str| update::check_nightly(&http, &format!("{}/list", fake.url), &fake.url, own).await.unwrap().map(|r| r.version);
    assert_eq!((nightly("1.0.0").await.as_deref(), nightly("1.1.0").await), (Some("1.1.0"), None));

    let folder = std::env::temp_dir().join(format!("modarr-update-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let exe = folder.join("Modarr.exe");
    std::fs::write(&exe, "old app").unwrap();
    for bad in ["swapped", "forged", "renamed", "garbled"] {
        let release = ask(bad).await.unwrap().unwrap();
        assert!(update::install(&http, &release, &exe, &key).await.unwrap_err().message.contains("did not come from"), "{bad}");
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "old app", "{bad}");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1, "{bad} left something behind");
    }
    let oversized = ask("oversized").await.unwrap().unwrap();
    assert!(update::install(&http, &oversized, &exe, &key).await.unwrap_err().message.contains("too big"));
    let newer = ask("newer").await.unwrap().unwrap();
    update::install(&http, &newer, &exe, &key).await.unwrap();
    assert_eq!((std::fs::read_to_string(&exe).unwrap().as_str(), std::fs::read_to_string(folder.join("Modarr.old")).unwrap().as_str()), ("new app", "old app"));
    // The next start clears away the old copy, and half a download that a crash left behind.
    std::fs::write(folder.join("Modarr.new"), "half").unwrap();
    update::tidy_at(&exe);
    assert_eq!(std::fs::read_dir(&folder).unwrap().flatten().map(|f| f.file_name()).collect::<Vec<_>>(), ["Modarr.exe"]);
    std::fs::remove_dir_all(folder).unwrap();
}

/// Reads the real channel for a few seconds, without a sign-in. Run with: cargo test real_youtube -- --ignored --nocapture
#[tokio::test]
#[ignore = "uses the internet"]
async fn real_youtube() {
    // Kept out of the code, which is for any channel.
    let channel = std::fs::read_to_string(".test-channel").expect("put a channel link in .test-channel");
    let auth = Arc::new(Auth::new(Platform::YouTube, "", "", None, Arc::new(MemoryVault::default())));
    let yt = Arc::new(YouTube::new(source(&channel).unwrap(), auth));
    let (tx, mut events) = mpsc::channel(500);
    let job = tokio::spawn(yt.watch(tx));
    let (mut said, mut odd, mut emotes) = (0, 0, 0);
    let _ = timeout(Duration::from_secs(12), async { while let Some(event) = events.next().await { match event {
        Event::Said(c) => { said += 1; odd += usize::from(!(c.id.starts_with("LCC.") && c.id.len() == 44)); emotes += c.emotes.len(); }
        Event::Status { state, detail, .. } => println!("{state:?} {detail}"),
        _ => {}
    } } }).await;
    println!("{said} messages with {emotes} custom emoji, {odd} with an unexpected ID");
    job.abort();
}

// ---- emotes ----

#[tokio::test]
async fn both_platforms_say_which_channel_it_is() {
    let (_fake, sockets, tw) = twitch(200).await;
    let (tx, mut events) = mpsc::channel(20);
    let job = tokio::spawn(tw.watch(tx));
    let _socket = welcome(&sockets, "s1").await;
    assert_eq!(any(&mut events).await, Event::Channel { platform: Platform::Twitch, id: "1".into() });
    job.abort();
    let (_fake, yt) = youtube(vec![], chat_page(&["top", "all"]), r#""isLiveNow":true,"externalChannelId":"UChost""#).await;
    let (tx, mut events) = mpsc::channel(20);
    let job = tokio::spawn(yt.watch(tx));
    assert_eq!(any(&mut events).await, Event::Channel { platform: Platform::YouTube, id: "UChost".into() });
    job.abort();
}

#[tokio::test]
async fn emote_lists_come_from_all_three_and_one_that_is_down_is_named() {
    let fake = Fake::start(|a| match a.path.as_str() {
        "/7/v3/users/google/UC_1-x" => (200, json!({ "emote_set": { "emotes": [{ "id": "a", "name": "Same", "data": { "host": { "files": [{ "name": "1x.webp", "width": 64, "height": 32 }] } } },
            { "id": "b", "name": "Seven", "data": { "host": { "files": [{ "name": "1x.webp", "width": 32, "height": 32 }] } } }] } }).to_string()),
        "/b/3/cached/users/youtube/UC_1-x" => (503, String::new()),
        "/f/v1/room/yt/UC_1-x" => (200, json!({ "sets": { "5": { "id": 5, "emoticons": [{ "id": 7, "name": "Same", "width": 20, "height": 20 }] } } }).to_string()),
        "/7/v3/users/twitch/9" | "/b/3/cached/users/twitch/9" | "/f/v1/room/id/9" => (404, json!({ "message": "user not found" }).to_string()),
        other => panic!("unexpected request: {other}"),
    }).await;
    let sites = ["7", "b", "f"].map(|s| format!("{}/{s}", fake.url));
    let load = async |p, id: &str| crate::emotes::load(crate::auth::client(), sites.clone(), Some((p, id.into()))).await;
    let list = load(Platform::YouTube, "UC_1-x").await;
    assert_eq!(list.trouble, ["BTTV"]);
    assert_eq!((list.width("Same"), list.width("Seven")), (Some(20.0), Some(32.0)), "FFZ goes before 7TV");
    assert_eq!(load(Platform::Twitch, "9").await.trouble, [""; 0], "a channel without emotes is not a problem");
    let before = fake.asked.lock().unwrap().len();
    load(Platform::Twitch, "../../admin").await;
    assert_eq!(fake.asked.lock().unwrap().len(), before, "an odd ID is not put in an address");
}
