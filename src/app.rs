//! What the app knows, and what happens when something changes.
use crate::auth::{Auth, Vault};
use crate::emotes::{self, Arrived, Emotes, Motion};
use crate::model::{Action, Chat, Event, Failure, Outcome, Platform, State};
use crate::signin::{self, Code};
use crate::store::{Logged, Note, Room, Store, now};
use crate::theme::{BUILT_IN, Skin};
use crate::twitch::{self, Twitch};
use crate::update::{self, Release};
use crate::youtube::{self, YouTube};
use iced::{Size, Subscription, Task, keyboard, stream, time, window};
use serde_json::{Value, json};
use std::{hash::{Hash, Hasher}, sync::Arc, time::{Duration, Instant}};

/// The name it has in Windows Credential Manager.
pub const GOOGLE_SECRET: &str = "google-secret";
pub const HOLD: Duration = Duration::from_millis(700);
const MAX_ROWS: usize = 300;
const LOOK_FOR_UPDATE_EVERY: Duration = Duration::from_secs(24 * 3600);
pub const DAILY_UNITS: u32 = 10_000;
pub const FULL: Size = Size::new(1240.0, 780.0);
pub const SMALL: Size = Size::new(400.0, 780.0);
/// Below this there is no room for the side panel.
const SIDE_PANEL_FROM: f32 = 860.0;

pub type Key = (Platform, String);
fn key(c: &Chat) -> Key { (c.platform, c.id.clone()) }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen { Chat, Settings }
/// How the chat is laid out. Called the layout on screen; it was called a theme until 0.8.0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look { Minimal, Classic }
impl Look {
    pub const ALL: [Self; 2] = [Self::Minimal, Self::Classic];
    pub fn name(self) -> &'static str { match self { Self::Minimal => "Minimal", Self::Classic => "Classic" } }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab { Messages, Notes, Actions }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field { TwitchChannel, TwitchId, YouTubeChannel, GoogleId, GoogleSecret }

#[derive(Debug, Clone)]
pub enum Message {
    /// From the connection with this run number.
    Net((Platform, u64), Event), Fonts, Dismiss, Frame, Escape, Resized(Size),
    Point(bool), Select(Key), HoldStart, HoldEnd,
    Act(Action), Acted { room: Room, action: Action, struck: Vec<Key>, result: Outcome<Option<String>> },
    TogglePin, ToggleShow(Platform), ToggleFind, Find(String), Resize(Size), Open(Screen), Look(Look),
    Motion(Motion), Emotes(Arrived), Opened(window::Id), Scale(f32),
    ToggleTarget(Platform), Draft(String), Send, Sent { platform: Platform, text: String, result: Outcome<()> },
    Tab(Tab), NoteDraft(String), SaveNote, DeleteNote(i64),
    Edit(Field, String), Connect(Platform), SignIn(Platform), Code(Outcome<Code>), SignedIn(Platform, Outcome<String>), SignOut(Platform), SignedOut(Platform, Outcome<()>),
    /// True when someone asked. A check that runs by itself fails quietly.
    LookForUpdate(bool), Newest(bool, Outcome<Option<Release>>), Update, Updated(Outcome<()>),
    Install, Installed(Outcome<()>),
    /// A theme by its name.
    Skin(String), ImportSkin, Imported(Outcome<Option<Vec<u8>>>), RemoveSkin, SaveSkin, SavedSkin(Outcome<bool>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Update { Unknown, Looking, Newest, Ready(Release), Installing(String) }

/// One platform, as the screens see it.
pub struct Link {
    pub state: State,
    pub detail: String,
    pub account: Option<String>,
    pub hidden: bool,
    pub target: bool,
    /// Set while the browser is open: what the person has to do there.
    pub signing: Option<String>,
    /// Goes up on every connect, so that the old connection is dropped.
    pub run: u64,
}

#[derive(Default)]
pub struct Person { pub messages: Vec<Chat>, pub notes: Vec<Note>, pub actions: Vec<Logged>, pub restriction: Option<Logged> }

pub struct Fields { pub twitch: String, pub twitch_id: String, pub youtube: String, pub google_id: String, pub google_secret: String }

pub struct App {
    store: Store,
    vault: Arc<dyn Vault>,
    twitch_auth: Arc<Auth>,
    youtube_auth: Arc<Auth>,
    twitch: Option<Arc<Twitch>>,
    youtube: Option<Arc<YouTube>>,
    links: [Link; 2],
    /// The channels whose messages are on screen.
    rooms: [Room; 2],
    /// What was typed when each one last connected.
    connected: [String; 2],
    pub chat: Vec<Chat>,
    /// Messages that arrived while the pointer was on the chat. Rows must not move under it.
    pub waiting: Vec<Chat>,
    pointing: bool,
    pub selected: Option<Chat>,
    pub person: Person,
    pub tab: Tab,
    pub note: String,
    pub hold: Option<Instant>,
    pub pinned: bool,
    pub size: Size,
    pub screen: Screen,
    pub look: Look,
    pub skin: Skin,
    /// Imported themes. The built-in one is not in here.
    pub skins: Vec<Skin>,
    /// What is wrong with the theme in use, if anything: hard to read, a font that is missing.
    pub skin_note: Option<String>,
    /// iced's own theme, for what Modarr does not draw itself, like scroll bars.
    pub iced_theme: iced::Theme,
    pub emotes: Emotes,
    pub find: Option<String>,
    pub draft: String,
    /// The last thing that happened, and whether it needs attention.
    pub said: (String, bool),
    /// Things that failed. They stay until dismissed, so that the next success cannot hide one.
    pub failed: Vec<String>,
    pub fields: Fields,
    pub units: u32,
    pub update: Update,
    /// Running from wherever it was downloaded to, and not yet an app that Windows knows.
    pub can_install: bool,
    pub icon: iced::widget::image::Handle,
    /// Opens a page in the browser. Tests swap it out.
    pub browse: fn(&str),
}

/// What the person should know about a theme: the theme loads as it was made, even when it is hard to read.
fn note(skin: &Skin) -> Option<String> {
    let mut all = Vec::new();
    let hard = skin.palette.hard_to_read();
    if !hard.is_empty() { all.push(format!("Hard to read: {}.", hard.join(", "))); }
    if let Some(font) = &skin.font && !crate::theme::is_installed(font) { all.push(format!("The font \"{font}\" is not installed on this PC, so the chat uses another one.")); }
    if !skin.ignored.is_empty() { all.push(format!("Not used, because Modarr does not know them: {}.", skin.ignored.join(", "))); }
    (!all.is_empty()).then(|| all.join(" "))
}

/// A running connection. Two are the same one when platform and run match.
struct Watch { platform: Platform, run: u64, twitch: Option<Arc<Twitch>>, youtube: Option<Arc<YouTube>> }
impl Hash for Watch { fn hash<H: Hasher>(&self, h: &mut H) { (self.platform, self.run).hash(h) } }
fn listen(w: &Watch) -> impl iced::futures::Stream<Item = Event> + use<> {
    let (twitch, youtube) = (w.twitch.clone(), w.youtube.clone());
    stream::channel(200, async move |out| {
        if let Some(t) = twitch { t.watch(out).await } else if let Some(y) = youtube { y.watch(out).await }
    })
}

impl App {
    pub fn new(store: Store, vault: Arc<dyn Vault>, problem: Option<String>) -> Self {
        let saved = |name: &str| store.get(name).unwrap_or_default();
        let fields = Fields { twitch: saved("twitchChannel"), twitch_id: saved("twitchClientId"), youtube: saved("youtubeChannel"), google_id: saved("googleClientId"), google_secret: String::new() };
        let twitch_auth = Arc::new(twitch_app(&fields.twitch_id, &vault));
        let youtube_auth = Arc::new(google(&fields.google_id, &vault));
        let link = |platform: Platform| Link {
            state: State::Off, detail: String::new(), account: crate::auth::saved_name(&*vault, platform),
            hidden: false, target: true, signing: None, run: 0,
        };
        let quota: Value = store.get("youtube.quota").and_then(|q| serde_json::from_str(&q).ok()).unwrap_or_default();
        let units = if quota["day"] == youtube::quota_day() { quota["used"].as_u64().unwrap_or(0) as u32 } else { 0 };
        let first = store.get("opened").is_none();
        let look = Look::ALL.into_iter().find(|l| store.get("theme").as_deref() == Some(l.name())).unwrap_or(Look::Minimal);
        let motion = Motion::ALL.into_iter().find(|m| store.get("emotes").as_deref() == Some(m.name())).unwrap_or(Motion::Moving);
        // Each is kept as the file it came from, and checked again here like any file.
        let files: Vec<String> = store.get("themes").and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let skins: Vec<Skin> = files.iter().filter_map(|f| Skin::read(f.as_bytes()).ok()).collect();
        let skin = store.get("colors").and_then(|name| skins.iter().find(|s| s.name == name).cloned()).unwrap_or_else(Skin::built_in);
        let mut app = Self {
            links: [link(Platform::Twitch), link(Platform::YouTube)], chat: Vec::new(),
            rooms: Platform::ALL.map(|platform| Room { platform, channel: String::new() }),
            connected: Default::default(),
            store, vault, twitch_auth, youtube_auth, twitch: None, youtube: None, waiting: Vec::new(), pointing: false, selected: None,
            person: Person::default(), tab: Tab::Messages, note: String::new(), hold: None, pinned: false, size: FULL,
            screen: if first { Screen::Settings } else { Screen::Chat }, look, skin_note: note(&skin), iced_theme: skin.iced(), skin, skins, emotes: Emotes::new(motion), find: None, draft: String::new(),
            said: Default::default(), failed: problem.into_iter().collect(), fields, units, update: Update::Unknown, can_install: can_install(),
            icon: iced::widget::image::Handle::from_rgba(64, 64, crate::ICON.to_vec()), browse: |url| { let _ = open::that_detached(url); },
        };
        for platform in Platform::ALL { app.connect(platform); }
        app
    }

    pub fn link(&self, p: Platform) -> &Link { &self.links[p as usize] }
    fn link_mut(&mut self, p: Platform) -> &mut Link { &mut self.links[p as usize] }
    /// The theme's size for chat text, or the layout's own.
    pub fn chat_size(&self, layout: f32) -> f32 { self.skin.size.unwrap_or(layout) }
    pub fn is_small(&self) -> bool { self.size.width < SIDE_PANEL_FROM }
    pub fn is_first_open(&self) -> bool { self.store.get("opened").is_none() }
    pub fn has_google_secret(&self) -> bool { self.youtube_auth.client_secret.is_some() }

    /// Rows must not move while someone is about to click. The small window opens its buttons inside the chat.
    fn holding_still(&self) -> bool { self.pointing || (self.is_small() && self.selected.is_some()) }

    fn say(&mut self, text: impl Into<String>) { self.said = (text.into(), false); }
    /// For what was typed. Nothing has been tried yet.
    fn hint(&mut self, text: impl Into<String>) { self.said = (text.into(), true); }
    fn warn(&mut self, text: impl Into<String>) {
        let text = text.into();
        // Only the newest ones show, so one that happens again has to move to the end.
        self.failed.retain(|f| *f != text);
        self.failed.push(text);
    }
    fn wear(&mut self, skin: Skin) {
        self.skin_note = note(&skin);
        self.iced_theme = skin.iced();
        let saved = self.store.set("colors", &skin.name);
        self.kept(saved);
        self.skin = skin;
    }
    fn keep_skins(&mut self) {
        let files: Vec<String> = self.skins.iter().map(Skin::write).collect();
        let saved = self.store.set("themes", &json!(files).to_string());
        self.kept(saved);
    }

    /// Losing history quietly would be worse than a message.
    fn kept<T>(&mut self, result: rusqlite::Result<T>) -> Option<T> {
        match result { Ok(value) => Some(value), Err(e) => { self.warn(format!("Could not use the history on this PC: {e}")); None } }
    }

    /// Shows another channel. Messages from the old one must go: a ban on one of them would land in the new channel.
    fn enter(&mut self, room: Room) {
        let platform = room.platform;
        if self.rooms[platform as usize] == room { return; }
        self.chat.retain(|c| c.platform != platform);
        self.waiting.retain(|c| c.platform != platform);
        if self.selected.as_ref().is_some_and(|c| c.platform == platform) { self.selected = None; self.hold = None; self.refresh_person(); }
        let saved = self.store.recent(&room, 200);
        let saved = self.kept(saved).unwrap_or_default();
        self.chat.extend(saved);
        self.chat.sort_by_key(|c| c.ts);
        self.emotes.leave(platform);
        self.rooms[platform as usize] = room;
    }

    fn connect(&mut self, platform: Platform) {
        let channel = match platform {
            Platform::Twitch => twitch::channel_name(&self.fields.twitch),
            Platform::YouTube => youtube::source(&self.fields.youtube).map(|s| s.name()).unwrap_or_default(),
        };
        self.enter(Room { platform, channel });
        self.connected[platform as usize] = self.typed(platform);
        let (state, detail) = match platform {
            Platform::Twitch => {
                // A sign-in belongs to the app it was made with, and is lost if another one asks with it.
                let has_id = !self.twitch_auth.client_id.is_empty();
                self.twitch = (has_id && self.link(platform).account.is_some() && !self.fields.twitch.trim().is_empty())
                    .then(|| Arc::new(Twitch::new(&self.fields.twitch, self.twitch_auth.clone())));
                if self.twitch.is_some() { (State::Connecting, "Connecting.") } else if self.fields.twitch.trim().is_empty() { (State::Off, "") }
                else if !has_id { (State::Off, "Enter the client ID of your Twitch app.") } else { (State::Off, "Sign in to read Twitch chat.") }
            }
            Platform::YouTube => {
                self.youtube = youtube::source(&self.fields.youtube).map(|source| Arc::new(YouTube::new(source, self.youtube_auth.clone())));
                if self.youtube.is_some() { (State::Connecting, "Connecting.") } else if self.fields.youtube.trim().is_empty() { (State::Off, "") } else { (State::Problem, "Use the channel link, such as youtube.com/@name.") }
            }
        };
        let link = self.link_mut(platform);
        (link.state, link.detail) = (state, detail.into());
        link.run += 1;
    }

    fn typed(&self, p: Platform) -> String { match p { Platform::Twitch => &self.fields.twitch, Platform::YouTube => &self.fields.youtube }.trim().to_owned() }

    /// Saved as it is typed, so that closing or updating at any moment loses nothing.
    fn edit(&mut self, field: Field, text: String) {
        let (name, box_) = match field {
            Field::TwitchChannel => ("twitchChannel", &mut self.fields.twitch), Field::TwitchId => ("twitchClientId", &mut self.fields.twitch_id),
            Field::YouTubeChannel => ("youtubeChannel", &mut self.fields.youtube), Field::GoogleId => ("googleClientId", &mut self.fields.google_id),
            // Saved when it is whole, by `use_typed`: half a secret must not replace a good one.
            Field::GoogleSecret => { self.fields.google_secret = text; return; }
        };
        *box_ = text;
        let saved = self.store.set(name, box_.trim());
        self.kept(saved);
    }

    /// Starts using the IDs and the secret that were typed.
    fn use_typed(&mut self) -> Outcome<()> {
        let (twitch, google_id, secret) = (self.fields.twitch_id.trim(), self.fields.google_id.trim(), self.fields.google_secret.trim().to_owned());
        if twitch != self.twitch_auth.client_id { self.twitch_auth = Arc::new(twitch_app(twitch, &self.vault)); self.connected[Platform::Twitch as usize].clear(); }
        if !secret.is_empty() { self.vault.save(GOOGLE_SECRET, Some(&secret))?; }
        if !secret.is_empty() || google_id != self.youtube_auth.client_id {
            self.youtube_auth = Arc::new(google(google_id, &self.vault));
            // The running connection still holds the old ones.
            self.connected[Platform::YouTube as usize].clear();
        }
        self.fields.google_secret.clear();
        Ok(())
    }

    /// Goes to the chat, with whatever was typed.
    fn leave_connections(&mut self) {
        if let Err(e) = self.use_typed() { self.warn(e.message); return; }
        self.screen = Screen::Chat;
        let saved = self.store.set("opened", "1");
        self.kept(saved);
        for p in Platform::ALL { if self.connected[p as usize] != self.typed(p) { self.connect(p); } }
    }

    fn spend(&mut self, units: u32) {
        let day = youtube::quota_day();
        let saved: Value = self.store.get("youtube.quota").and_then(|q| serde_json::from_str(&q).ok()).unwrap_or_default();
        self.units = units + if saved["day"] == day { saved["used"].as_u64().unwrap_or(0) as u32 } else { 0 };
        let result = self.store.set("youtube.quota", &json!({ "day": day, "used": self.units }).to_string());
        self.kept(result);
    }

    /// Lets waiting messages in once nobody is about to click.
    fn release(&mut self) {
        if self.holding_still() { return; }
        self.emotes.catch_up();
        if self.waiting.is_empty() { return; }
        self.emotes.stale = true;
        self.chat.append(&mut self.waiting);
        self.chat.sort_by_key(|c| c.ts);
        self.chat.drain(..self.chat.len().saturating_sub(MAX_ROWS));
    }

    fn refresh_person(&mut self) {
        let Some((platform, id)) = self.selected.as_ref().map(|c| (c.platform, c.user_id.clone())) else { self.person = Person::default(); return };
        let room = &self.rooms[platform as usize];
        self.person = Person {
            messages: self.store.from_user(room, &id).unwrap_or_default(), notes: self.store.notes(platform, &id).unwrap_or_default(),
            actions: self.store.actions(room, &id).unwrap_or_default(), restriction: self.store.restriction(room, &id).unwrap_or_default(),
        };
    }

    /// Crosses out matching messages and returns which ones changed.
    fn strike(&mut self, hit: impl Fn(&Chat) -> bool) -> Vec<Key> {
        self.chat.iter_mut().chain(&mut self.waiting).chain(&mut self.selected).filter(|c| !c.deleted && hit(c)).map(|c| { c.deleted = true; key(c) }).collect()
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::Said(chat) => {
                let result = self.store.add(&chat, &self.rooms[chat.platform as usize].channel);
                if self.kept(result) == Some(false) { return; }
                let is_theirs = self.selected.as_ref().is_some_and(|s| (s.platform, &s.user_id) == (chat.platform, &chat.user_id));
                self.waiting.push(chat);
                self.release();
                if is_theirs { self.refresh_person(); }
            }
            Event::Deleted { platform, id } => {
                let result = self.store.set_deleted(platform, &id, true);
                self.kept(result);
                self.strike(|c| c.platform == platform && c.id == id);
                self.refresh_person();
            }
            Event::UserCleared { platform, user_id } => {
                let result = self.store.clear_user(&self.rooms[platform as usize], &user_id);
                self.kept(result);
                self.strike(|c| c.platform == platform && c.user_id == user_id);
                self.refresh_person();
            }
            Event::ChatCleared(platform) => {
                let result = self.store.clear_all(&self.rooms[platform as usize]);
                self.kept(result);
                self.strike(|c| c.platform == platform);
                self.refresh_person();
            }
            Event::Status { platform, state, detail } => {
                let link = self.link_mut(platform);
                (link.state, link.detail) = (state, detail);
                self.recheck(platform);
            }
            Event::Channel { platform, id } => self.emotes.enter(platform, id),
            Event::Spent(units) => self.spend(units),
        }
    }

    /// A sign-in can run out at any time, and is then gone from the vault.
    fn recheck(&mut self, platform: Platform) {
        if self.link(platform).account.is_some() { self.link_mut(platform).account = crate::auth::saved_name(&*self.vault, platform); }
    }

    /// Crosses messages out at once. `Acted` puts them back if the platform refuses, and says what really happened.
    fn act(&mut self, action: Action) -> Task<Message> {
        let Some(platform) = self.selected.as_ref().map(|c| c.platform) else { return Task::none() };
        self.hold = None;
        let name = action.user().1.to_owned();
        let struck = match &action {
            Action::Delete { message } => { let id = message.id.clone(); self.strike(|c| c.platform == platform && c.id == id) }
            Action::Timeout { user_id, .. } | Action::Ban { user_id, .. } => { let id = user_id.clone(); self.strike(|c| c.platform == platform && c.user_id == id) }
            Action::Lift { .. } => Vec::new(),
        };
        self.say(match &action {
            Action::Delete { .. } => format!("Deleting a message from {name}"),
            Action::Timeout { .. } => format!("Timing out {name}"),
            Action::Ban { .. } => format!("Banning {name}"),
            Action::Lift { .. } => format!("Lifting the restriction on {name}"),
        });
        if self.is_small() { self.selected = None; self.release(); }
        let (twitch, youtube) = (self.twitch.clone(), self.youtube.clone());
        if platform == Platform::YouTube && self.link(platform).account.is_some() { self.spend(action.units()); }
        let (ask, room) = (action.clone(), self.rooms[platform as usize].clone());
        Task::perform(async move {
            match (platform, twitch, youtube) {
                (Platform::Twitch, Some(t), _) => t.act(&ask).await,
                (Platform::YouTube, _, Some(y)) => y.act(&ask).await,
                _ => Err(Failure::new(format!("{} is not connected.", platform.name()))),
            }
        }, move |result| Message::Acted { room: room.clone(), action: action.clone(), struck: struck.clone(), result })
    }

    fn acted(&mut self, room: &Room, action: &Action, struck: &[Key], result: Outcome<Option<String>>) {
        let platform = room.platform;
        let error = result.as_ref().err().map(|e| e.message.clone());
        let logged = self.store.log(room, action, result.as_ref().ok().and_then(Option::as_deref), error.as_deref());
        self.kept(logged);
        match &result {
            Ok(_) => {
                let saved = match action {
                    Action::Delete { message } => self.store.set_deleted(platform, &message.id, true),
                    Action::Timeout { user_id, .. } | Action::Ban { user_id, .. } => self.store.clear_user(room, user_id),
                    Action::Lift { .. } => Ok(()),
                };
                self.kept(saved);
                let name = action.user().1;
                self.say(match action {
                    Action::Delete { .. } => format!("Deleted a message from {name}"),
                    Action::Timeout { seconds, .. } => format!("Timed out {name} for {}", length(*seconds)),
                    Action::Ban { .. } => format!("Banned {name}"),
                    Action::Lift { .. } => format!("Lifted the restriction on {name}"),
                });
            }
            Err(e) => {
                self.say("");
                self.recheck(platform);
                let name = action.user().1;
                let (did, undone) = match action {
                    Action::Delete { .. } => (format!("The message from {name}"), "deleted"),
                    Action::Timeout { .. } => (name.to_owned(), "timed out"),
                    Action::Ban { .. } => (name.to_owned(), "banned"),
                    Action::Lift { .. } => (format!("The restriction on {name}"), "lifted"),
                };
                self.warn(if e.unsure { format!("{did} may not be {undone}. {e} Check before trying again.") }
                    else { format!("{did} was NOT {undone}. {e}") });
            }
        }
        // The history knows what really happened, including what someone else deleted in the meantime.
        for chat in self.chat.iter_mut().chain(&mut self.waiting).chain(&mut self.selected) {
            if struck.contains(&key(chat)) { chat.deleted = self.store.is_deleted(chat.platform, &chat.id); }
        }
        self.refresh_person();
    }

    fn send(&mut self) -> Task<Message> {
        let text = self.draft.trim().to_owned();
        let targets: Vec<_> = Platform::ALL.into_iter().filter(|p| self.can_send(*p) && self.link(*p).target).collect();
        if text.is_empty() { return Task::none(); }
        if targets.is_empty() { self.hint("Pick a chat to send to. You have to be signed in and it has to be live."); return Task::none(); }
        if let Some(p) = targets.iter().find(|p| text.chars().count() > p.max_length()) {
            self.hint(format!("Too long for {}: {} of {} characters.", p.name(), text.chars().count(), p.max_length()));
            return Task::none();
        }
        self.draft.clear();
        if targets.contains(&Platform::YouTube) { self.spend(20); }
        // Sent separately: one failing must not hide the other.
        Task::batch(targets.into_iter().map(|platform| {
            let (twitch, youtube, body, text) = (self.twitch.clone(), self.youtube.clone(), text.clone(), text.clone());
            Task::perform(async move {
                match (platform, twitch, youtube) {
                    (Platform::Twitch, Some(t), _) => t.send(&body).await,
                    (Platform::YouTube, _, Some(y)) => y.send(&body).await,
                    _ => Err(Failure::new("Not connected.")),
                }
            }, move |result| Message::Sent { platform, text: text.clone(), result })
        }))
    }
    /// With only one chat, nothing has to say where a message is from.
    pub fn has_both(&self) -> bool { self.rooms.iter().all(|r| !r.channel.is_empty()) }
    pub fn can_send(&self, p: Platform) -> bool { matches!(self.link(p).state, State::Live | State::Offline) && self.link(p).account.is_some() }

    fn sign_in(&mut self, platform: Platform) -> Task<Message> {
        let browse = self.browse;
        if let Err(e) = self.use_typed() { self.link_mut(platform).signing = Some(e.message); return Task::none(); }
        match platform {
            Platform::Twitch => {
                let auth = self.twitch_auth.clone();
                if auth.client_id.is_empty() { self.link_mut(platform).signing = Some("Enter the client ID of your Twitch app first.".into()); return Task::none(); }
                self.link_mut(platform).signing = Some("Asking Twitch for a code.".into());
                Task::perform(async move { signin::twitch_code(&auth, "https://id.twitch.tv/oauth2/device").await }, Message::Code)
            }
            Platform::YouTube => {
                if self.youtube_auth.client_id.is_empty() || !self.has_google_secret() { self.link_mut(platform).signing = Some("Enter the client ID and secret of your Google app first.".into()); return Task::none(); }
                self.link_mut(platform).signing = Some("Finish signing in in your browser.".into());
                let auth = self.youtube_auth.clone();
                Task::perform(async move {
                    let wait = signin::google_start(&auth, "https://accounts.google.com/o/oauth2/v2/auth").await?;
                    browse(&wait.url);
                    signin::google_wait(&auth, wait, "https://www.googleapis.com/youtube/v3/channels").await
                }, move |result| Message::SignedIn(platform, result))
            }
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        // Without new messages there are no new emotes to know, so this needs no timer.
        let lists_may_be_due = matches!(message, Message::Net(..) | Message::Motion(_));
        let task = self.handle(message);
        let http = &self.twitch_auth.http;
        let lists = if lists_may_be_due { self.emotes.due() } else { Vec::new() };
        let lists = lists.into_iter().map(|of| Task::perform(emotes::load(http.clone(), emotes::SITES.map(Into::into), of.clone()), move |list| Message::Emotes(Arrived::List { of: of.clone(), list })));
        let pictures = if self.emotes.stale { self.emotes.wanted(self.chat.iter()) } else { Vec::new() };
        let pictures = pictures.into_iter().map(|w| Task::perform(emotes::fetch(http.clone(), w), Message::Emotes));
        Task::batch(std::iter::once(task).chain(lists).chain(pictures))
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Fonts => {}
            // A connection that was replaced can still have a message on the way.
            Message::Net((platform, run), event) => if self.link(platform).run == run { self.on_event(event); },
            Message::Dismiss => self.failed.clear(),
            Message::Resized(size) => { self.size = size; self.release(); }
            Message::Point(on) => { self.pointing = on; self.release(); }
            Message::Escape => {
                self.hold = None;
                if self.screen == Screen::Settings && !self.is_first_open() { self.leave_connections(); }
                else if self.find.is_some() { self.find = None; }
                else { self.selected = None; self.refresh_person(); self.release(); }
            }
            Message::Select(which) => {
                self.hold = None;
                self.note.clear();
                let again = self.selected.as_ref().map(key).as_ref() == Some(&which);
                self.selected = if again && (self.is_small() || self.look == Look::Minimal) { None } else { self.chat.iter().find(|c| key(c) == which).cloned() };
                self.refresh_person();
                self.release();
            }
            Message::HoldStart => self.hold = self.selected.is_some().then(Instant::now),
            Message::HoldEnd => self.hold = None,
            Message::Frame => if self.hold.is_some_and(|at| at.elapsed() >= HOLD) && let Some(c) = &self.selected {
                let (user_id, user_name) = (c.user_id.clone(), c.user_name.clone());
                return self.act(Action::Ban { user_id, user_name });
            },
            Message::Act(action) => return self.act(action),
            Message::Acted { room, action, struck, result } => self.acted(&room, &action, &struck, result),
            Message::TogglePin => {
                self.pinned = !self.pinned;
                let level = if self.pinned { window::Level::AlwaysOnTop } else { window::Level::Normal };
                return window::latest().and_then(move |id| window::set_level(id, level));
            }
            Message::Resize(size) => return window::latest().and_then(move |id| window::resize(id, size)),
            Message::ToggleShow(p) => { let link = self.link_mut(p); link.hidden = !link.hidden; }
            Message::ToggleTarget(p) => { let link = self.link_mut(p); link.target = !link.target; }
            Message::ToggleFind => {
                self.find = if self.find.is_some() { None } else { Some(String::new()) };
                if self.find.is_some() { return iced::widget::operation::focus("find"); }
            }
            Message::Find(text) => self.find = Some(text),
            Message::Open(Screen::Chat) => self.leave_connections(),
            Message::Open(screen) => self.screen = screen,
            Message::Look(look) => { self.look = look; let saved = self.store.set("theme", look.name()); self.kept(saved); }
            Message::Skin(name) => {
                let Some(skin) = self.skins.iter().find(|s| s.name == name).cloned().or_else(|| (name == BUILT_IN).then(Skin::built_in)) else { return Task::none() };
                self.wear(skin);
            }
            Message::ImportSkin => return window::latest().and_then(|id| window::run(id, crate::files::owner)).then(|owner| Task::perform(crate::files::open(owner), Message::Imported)),
            Message::Imported(Ok(None)) => {}
            Message::Imported(Ok(Some(bytes))) => match Skin::read(&bytes) {
                Err(why) => self.warn(why),
                Ok(mut skin) => {
                    if skin.name == BUILT_IN { skin.name = format!("{BUILT_IN} (imported)"); }
                    // A theme with the same name is an older copy of it.
                    let had = self.skins.iter().any(|s| s.name == skin.name);
                    self.skins.retain(|s| s.name != skin.name);
                    self.skins.push(skin.clone());
                    self.keep_skins();
                    self.say(format!("{} \"{}\".", if had { "Replaced the theme" } else { "Imported the theme" }, skin.name));
                    self.wear(skin);
                }
            },
            Message::Imported(Err(e)) => self.warn(e.message),
            Message::RemoveSkin => {
                let name = self.skin.name.clone();
                self.skins.retain(|s| s.name != name);
                self.keep_skins();
                self.wear(Skin::built_in());
                self.say(format!("Removed the theme \"{name}\"."));
            }
            Message::SaveSkin => {
                let (name, file) = (self.skin.name.clone(), self.skin.write());
                return window::latest().and_then(|id| window::run(id, crate::files::owner)).then(move |owner| Task::perform(crate::files::save(owner, name.clone(), file.clone()), Message::SavedSkin));
            }
            Message::SavedSkin(Ok(saved)) => if saved { self.say("Saved the theme. Change it in any text editor, then import it."); },
            Message::SavedSkin(Err(e)) => self.warn(e.message),
            Message::Motion(motion) => { self.emotes.motion = motion; self.emotes.stale = true; let saved = self.store.set("emotes", motion.name()); self.kept(saved); }
            Message::Emotes(arrived) => { let hold = self.holding_still(); self.emotes.arrive(arrived, hold); }
            Message::Opened(id) => return window::scale_factor(id).map(Message::Scale),
            Message::Scale(scale) => self.emotes.rescale(scale),
            Message::Draft(text) => self.draft = text,
            Message::Send => return self.send(),
            Message::Sent { platform, text, result } => match result {
                Ok(()) => self.say(format!("Sent to {}", platform.name())),
                Err(e) => {
                    self.recheck(platform);
                    // Sending again must not repeat it where it already arrived.
                    if self.draft.is_empty() { self.draft = text.clone(); for p in Platform::ALL { self.link_mut(p).target = false; } }
                    if self.draft == text { self.link_mut(platform).target = true; }
                    let name = platform.name();
                    self.warn(if e.unsure { format!("Your message may not have reached {name}. {e} Check the chat before sending it again.") }
                        else { format!("Your message was NOT sent to {name}. {e}") });
                }
            },
            Message::Tab(tab) => self.tab = tab,
            Message::NoteDraft(text) => self.note = text,
            Message::SaveNote => if let Some(c) = self.selected.as_ref().filter(|_| !self.note.trim().is_empty()) {
                let saved = self.store.add_note(c.platform, &c.user_id, self.note.trim());
                if self.kept(saved).is_some() { self.note.clear(); }
                self.refresh_person();
            },
            Message::DeleteNote(id) => { let done = self.store.delete_note(id); self.kept(done); self.refresh_person(); }
            Message::Edit(field, text) => self.edit(field, text),
            Message::Connect(p) => match self.use_typed() { Ok(()) => self.connect(p), Err(e) => self.warn(e.message) },
            Message::SignIn(p) => return self.sign_in(p),
            Message::Code(Ok(code)) => {
                (self.browse)(&code.url);
                self.link_mut(Platform::Twitch).signing = Some(format!("Check that the page in your browser shows {}, then allow it.", code.code));
                let auth = self.twitch_auth.clone();
                return Task::perform(async move { signin::twitch_wait(&auth, &code, "https://api.twitch.tv/helix/users").await }, |r| Message::SignedIn(Platform::Twitch, r));
            }
            Message::Code(Err(e)) => self.link_mut(Platform::Twitch).signing = Some(e.message),
            Message::SignedIn(p, Ok(name)) => { let link = self.link_mut(p); link.account = Some(name); link.signing = None; self.connect(p); }
            Message::SignedIn(p, Err(e)) => { self.recheck(p); self.link_mut(p).signing = Some(e.message); }
            Message::SignOut(p) => {
                let auth = match p { Platform::Twitch => self.twitch_auth.clone(), Platform::YouTube => self.youtube_auth.clone() };
                return Task::perform(async move { auth.sign_out().await }, move |r| Message::SignedOut(p, r));
            }
            Message::SignedOut(p, result) => {
                self.link_mut(p).signing = result.err().map(|e| e.message);
                self.link_mut(p).account = None;
                self.connect(p);
            }
            Message::LookForUpdate(asked) => {
                if matches!(self.update, Update::Looking | Update::Ready(_) | Update::Installing(_)) { return Task::none(); }
                self.update = Update::Looking;
                return Task::perform(update::check_github(self.twitch_auth.http.clone()), move |r| Message::Newest(asked, r));
            }
            Message::Newest(_, Ok(found)) => self.update = found.map_or(Update::Newest, Update::Ready),
            Message::Newest(asked, Err(e)) => { self.update = Update::Unknown; if asked { self.warn(e.message); } }
            Message::Update => if let Update::Ready(release) = &self.update {
                let release = release.clone();
                if let Err(e) = self.use_typed() { self.warn(e.message); return Task::none(); }
                self.update = Update::Installing(release.version.clone());
                return Task::perform(update::install_here(self.twitch_auth.http.clone(), release), Message::Updated);
            },
            Message::Install => {
                if let Err(e) = self.use_typed() { self.warn(e.message); return Task::none(); }
                self.can_install = false;
                return Task::perform(async { tokio::task::spawn_blocking(install).await.unwrap_or_else(|e| Err(Failure::new(e.to_string()))) }, Message::Installed);
            }
            Message::Installed(Err(e)) => { self.can_install = true; self.warn(format!("Modarr was NOT installed. {e}")); }
            // The new copy is waiting for this one to close.
            Message::Updated(Ok(())) | Message::Installed(Ok(())) => return iced::exit(),
            Message::Updated(Err(e)) => { self.update = Update::Unknown; self.warn(format!("Modarr was NOT updated. {e}")); }
        }
        Task::none()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let watch = |platform: Platform, twitch: Option<Arc<Twitch>>, youtube: Option<Arc<YouTube>>| if twitch.is_some() || youtube.is_some() {
            Subscription::run_with(Watch { platform, run: self.link(platform).run, twitch, youtube }, listen).with((platform, self.link(platform).run)).map(|(from, event)| Message::Net(from, event))
        } else { Subscription::none() };
        let keys = keyboard::listen().filter_map(|e| matches!(e, keyboard::Event::KeyPressed { key: keyboard::Key::Named(keyboard::key::Named::Escape), .. }).then_some(Message::Escape));
        let hold = if self.hold.is_some() { time::every(Duration::from_millis(16)).map(|_| Message::Frame) } else { Subscription::none() };
        Subscription::batch([
            watch(Platform::Twitch, self.twitch.clone(), None), watch(Platform::YouTube, None, self.youtube.clone()),
            time::every(LOOK_FOR_UPDATE_EVERY).map(|_| Message::LookForUpdate(false)),
            window::resize_events().map(|(_, size)| Message::Resized(size)), keys, hold,
            // Emotes are drawn at the exact size of the screen's pixels.
            window::events().filter_map(|(id, event)| match event { window::Event::Opened { .. } | window::Event::Rescaled(_) => Some(Message::Opened(id)), _ => None }),
        ])
    }

    /// What the chat shows right now.
    pub fn rows(&self) -> impl Iterator<Item = &Chat> {
        let find = self.find.as_deref().unwrap_or_default().trim().to_lowercase();
        self.chat.iter().filter(move |c| !self.link(c.platform).hidden
            && (find.is_empty() || c.user_name.to_lowercase().contains(&find) || c.text.to_lowercase().contains(&find)))
    }
    pub fn can_lift(&self, a: &Logged) -> bool {
        let holds = self.person.restriction.as_ref().is_some_and(|r| r.id == a.id);
        // YouTube cannot end a timeout early, and lifts a ban only by the ID it gave when Modarr made it.
        holds && (a.platform == Platform::Twitch || (a.action == "ban" && a.external_id.is_some()))
    }
}

#[cfg(windows)]
fn can_install() -> bool { !crate::install::is_installed() }
#[cfg(windows)]
fn install() -> Outcome<()> { crate::install::install_and_start() }
#[cfg(not(windows))]
fn can_install() -> bool { false }
#[cfg(not(windows))]
fn install() -> Outcome<()> { Err(Failure::new("Only Windows has this.")) }

fn twitch_app(id: &str, vault: &Arc<dyn Vault>) -> Auth { Auth::new(Platform::Twitch, "https://id.twitch.tv/oauth2/token", id.trim(), None, vault.clone()) }
fn google(id: &str, vault: &Arc<dyn Vault>) -> Auth {
    Auth::new(Platform::YouTube, "https://oauth2.googleapis.com/token", id, vault.load(GOOGLE_SECRET), vault.clone())
}

pub fn length(seconds: u32) -> String {
    let (n, unit) = match seconds { 0..3600 => (seconds / 60, "minute"), 3600..86_400 => (seconds / 3600, "hour"), _ => (24, "hour") };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}
pub fn is_today(ts: i64) -> bool { now() - ts < 86_400_000 }
