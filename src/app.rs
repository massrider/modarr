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
/// Only an app of the Confidential type has one, and Twitch wants it for each renewal.
pub const TWITCH_SECRET: &str = "twitch-secret";
/// What Windows starts Modarr with at sign-in.
pub const MINIMIZED: &str = "--minimized";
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
/// Light or dark, for the built-in theme. Imported themes have their own colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Brightness { Light, Dark, System }
impl Brightness {
    pub const ALL: [Self; 3] = [Self::Light, Self::Dark, Self::System];
    pub fn name(self) -> &'static str { match self { Self::Light => "Light", Self::Dark => "Dark", Self::System => "System" } }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field { TwitchChannel, TwitchId, TwitchSecret, YouTubeChannel, GoogleId, GoogleSecret }

#[derive(Debug, Clone)]
pub enum Message {
    Net(Source, Event), Fonts, Dismiss, Frame, Escape, Resized(Size),
    Point(bool), Select(Key), HoldStart, HoldEnd,
    Act(Action), Acted { room: Room, action: Action, struck: Vec<Key>, result: Outcome<Option<String>> },
    TogglePin, ToggleShow(Platform), ToggleFind, Find(String), Resize(Size), Open(Screen), Look(Look),
    Motion(Motion), Emotes(Arrived), Opened(window::Id), Scale(f32),
    /// Ctrl+F: opens Find, or goes back to it.
    FindKey,
    ToggleTarget(Platform), Draft(String), Send, Sent { platform: Platform, text: String, result: Outcome<()> },
    Tab(Tab), NoteDraft(String), SaveNote, DeleteNote(i64),
    Edit(Field, String), Connect(Platform), SignIn(Platform), Code(Outcome<Code>), SignedIn(Platform, Outcome<String>), SignOut(Platform), SignedOut(Platform, Outcome<()>),
    /// True when someone asked. A check that runs by itself fails quietly.
    /// The answer says which channel it was for: the channel may have changed while it was on its way.
    LookForUpdate(bool), Newest(bool, update::Channel, Outcome<Option<Release>>), Update, Updated(Outcome<std::path::PathBuf>),
    /// Closing, by the window's own button or to start a new version. `Leave` comes once no sign-in is
    /// being renewed, and starts the new version (where it is, and which) if there is one.
    Close(window::Id), Leave(Option<(std::path::PathBuf, String)>),
    /// Quit Modarr, in Settings or on the tray icon.
    Quit,
    /// Brings the window back from the tray.
    Show,
    /// What the window's close button does: true keeps Modarr running, minimized on the taskbar.
    CloseKeeps(bool), StartWithWindows(bool),
    /// A sound and a flashing taskbar button when a channel goes from offline to live.
    LiveAlert(bool),
    /// Whether updates install by themselves. One that did is used from the next start, or after Restart.
    AutoUpdate(bool), Channel(update::Channel), AutoInstalled(Release, Outcome<std::path::PathBuf>), Restart,
    Install, Installed(Outcome<()>),
    /// A theme by its name.
    Brightness(Brightness),
    /// Windows' own light or dark, at the start and whenever it changes.
    SystemTheme(iced::theme::Mode),
    Skin(String), ImportSkin, Imported(Outcome<Option<Vec<u8>>>), RemoveSkin, SaveSkin, SavedSkin(Outcome<bool>),
    /// Chat tabs, by their place in the bar. TabChannels opens the settings for its channels.
    OpenTab(usize), AddTab, CloseTab(usize), TabChannels(usize),
}

/// Which connection an event came from. A replaced one can still have events on the way, and they must be dropped.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Source {
    /// All tabs share one Twitch connection: Twitch allows only 3 for each sign-in.
    Twitch { channel: String },
    YouTube { tab: u64, run: u64 },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Update { Unknown, Looking, Newest, Ready(Release), Installing(String),
    /// Put in place by itself, and used from the next start.
    Installed { version: String, exe: std::path::PathBuf } }

/// One platform in one tab, as the screens see it.
pub struct Link {
    pub state: State,
    pub detail: String,
    pub hidden: bool,
    pub target: bool,
    /// Goes up on every connect, so that the old connection is dropped.
    pub run: u64,
}

/// A sign-in. Every tab uses the same one.
#[derive(Default)]
pub struct Account {
    pub name: Option<String>,
    /// Set while the browser is open: what the person has to do there.
    pub signing: Option<String>,
}

/// A group of channels, one for each platform at most, with its own chat.
pub struct ChatTab {
    /// Stays the same while tabs before it close, unlike its place in the bar.
    id: u64,
    pub links: [Link; 2],
    /// The channels whose messages are in it.
    pub rooms: [Room; 2],
    /// What is in the channel boxes for it.
    pub typed: [String; 2],
    /// What was typed when each one last connected.
    connected: [String; 2],
    twitch: Option<Arc<Twitch>>,
    youtube: Option<Arc<YouTube>>,
    /// The platforms' own IDs for its channels, which the emote services know them by.
    ids: [String; 2],
    pub chat: Vec<Chat>,
    /// Messages that arrived while the pointer was on the chat. Rows must not move under it. Only the open tab has any.
    pub waiting: Vec<Chat>,
    /// Something was said since it was last open.
    pub unread: bool,
}
impl ChatTab {
    fn new(id: u64, typed: [String; 2]) -> Self {
        let link = || Link { state: State::Off, detail: String::new(), hidden: false, target: true, run: 0 };
        Self {
            id, links: [link(), link()], rooms: Platform::ALL.map(|platform| Room { platform, channel: String::new() }), typed, connected: Default::default(),
            twitch: None, youtube: None, ids: Default::default(), chat: Vec::new(), waiting: Vec::new(), unread: false,
        }
    }
    /// What the bar calls it.
    pub fn name(&self) -> String {
        // What was typed, while it is not a channel yet or was refused.
        let names: Vec<_> = self.rooms.iter().zip(&self.typed).map(|(r, typed)| if r.channel.is_empty() { crate::model::clean(typed.trim()) } else { r.channel.clone() }).filter(|n| !n.is_empty()).collect();
        if names.is_empty() { "New tab".into() } else { names.join(" · ") }
    }
    /// Keeps the newest. A tab in the background has nobody pointing at it, so nothing has to wait.
    fn take(&mut self, mut chat: Vec<Chat>) {
        self.chat.append(&mut chat);
        self.chat.sort_by_key(|c| c.ts);
        self.chat.drain(..self.chat.len().saturating_sub(MAX_ROWS));
    }
}

#[derive(Default)]
pub struct Person { pub messages: Vec<Chat>, pub notes: Vec<Note>, pub actions: Vec<Logged>, pub restriction: Option<Logged> }

pub struct Fields { pub twitch_id: String, pub twitch_secret: String, pub google_id: String, pub google_secret: String }

pub struct App {
    store: Store,
    vault: Arc<dyn Vault>,
    twitch_auth: Arc<Auth>,
    youtube_auth: Arc<Auth>,
    pub tabs: Vec<ChatTab>,
    /// The tab on screen, by its place in the bar.
    pub open: usize,
    next_tab: u64,
    /// The Twitch channels of every tab, for the one connection they share. It subscribes to what is
    /// added and drops what goes, without reconnecting the others.
    twitch_wanted: tokio::sync::watch::Sender<Vec<Arc<Twitch>>>,
    accounts: [Account; 2],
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
    pub brightness: Brightness,
    /// What Windows uses. Dark until it says.
    system_light: bool,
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
    /// Updates install by themselves, without restarting. Off unless the person turns it on.
    pub auto_update: bool,
    pub channel: update::Channel,
    /// Running from wherever it was downloaded to, and not yet an app that Windows knows.
    pub can_install: bool,
    pub icon: iced::widget::image::Handle,
    /// Opens a page in the browser. Tests swap it out.
    pub browse: fn(&str),
    pub close_keeps: bool,
    /// Read from Windows, which keeps the list of what starts with it.
    pub starts_with_windows: bool,
    pub live_alert: bool,
    /// Plays Windows' notification sound and shows the news as a Windows notification. Tests swap it out.
    pub notify: fn(&str),
    told_running: bool,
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

/// The one Twitch connection. There is only ever one, so all are the same.
struct TwitchWatch(twitch::Wanted);
impl Hash for TwitchWatch { fn hash<H: Hasher>(&self, h: &mut H) { "twitch".hash(h) } }
fn listen_twitch(w: &TwitchWatch) -> impl iced::futures::Stream<Item = (String, Event)> + use<> {
    let wanted = w.0.clone();
    stream::channel(200, async move |out| twitch::watch_all(wanted, out).await)
}
/// A tab's YouTube connection. YouTube has no limit on them.
struct YouTubeWatch { tab: u64, run: u64, youtube: Arc<YouTube> }
impl Hash for YouTubeWatch { fn hash<H: Hasher>(&self, h: &mut H) { ("youtube", self.tab, self.run).hash(h) } }
fn listen_youtube(w: &YouTubeWatch) -> impl iced::futures::Stream<Item = Event> + use<> {
    let youtube = w.youtube.clone();
    stream::channel(200, async move |out| youtube.watch(out).await)
}

impl App {
    pub fn new(store: Store, vault: Arc<dyn Vault>, problem: Option<String>) -> Self {
        let saved = |name: &str| store.get(name).unwrap_or_default();
        let fields = Fields { twitch_id: saved("twitchClientId"), twitch_secret: String::new(), google_id: saved("googleClientId"), google_secret: String::new() };
        let twitch_auth = Arc::new(twitch_app(&fields.twitch_id, &vault));
        let youtube_auth = Arc::new(google(&fields.google_id, &vault));
        let accounts = Platform::ALL.map(|p| Account { name: crate::auth::saved_name(&*vault, p), signing: None });
        // The first tab stays where 0.7.0 kept its channels, so that going back to it finds them.
        let rest: Vec<Value> = store.get("tabs").and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let typed = |t: &Value| [t["twitch"].as_str().unwrap_or_default().to_owned(), t["youtube"].as_str().unwrap_or_default().to_owned()];
        let tabs: Vec<ChatTab> = std::iter::once([saved("twitchChannel"), saved("youtubeChannel")]).chain(rest.iter().skip(1).map(typed))
            .enumerate().map(|(id, typed)| ChatTab::new(id as u64, typed)).collect();
        let open = store.get("tab").and_then(|t| t.parse().ok()).unwrap_or(0).min(tabs.len() - 1);
        let quota: Value = store.get("youtube.quota").and_then(|q| serde_json::from_str(&q).ok()).unwrap_or_default();
        let units = if quota["day"] == youtube::quota_day() { quota["used"].as_u64().unwrap_or(0) as u32 } else { 0 };
        let first = store.get("opened").is_none();
        let auto_update = store.get("autoUpdate").as_deref() == Some("1");
        let (close_keeps, live_alert) = (store.get("closeKeeps").as_deref() == Some("1"), store.get("liveAlert").as_deref() == Some("1"));
        let channel = update::Channel::ALL.into_iter().find(|c| store.get("updateChannel").as_deref() == Some(c.name())).unwrap_or(update::Channel::Stable);
        let look = Look::ALL.into_iter().find(|l| store.get("theme").as_deref() == Some(l.name())).unwrap_or(Look::Minimal);
        let motion = Motion::ALL.into_iter().find(|m| store.get("emotes").as_deref() == Some(m.name())).unwrap_or(Motion::Moving);
        // Each is kept as the file it came from, and checked again here like any file.
        let files: Vec<String> = store.get("themes").and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let skins: Vec<Skin> = files.iter().filter_map(|f| Skin::read(f.as_bytes()).ok()).collect();
        // Dark is what Modarr was before it had a choice.
        let brightness = Brightness::ALL.into_iter().find(|b| store.get("brightness").as_deref() == Some(b.name())).unwrap_or(Brightness::Dark);
        let skin = store.get("colors").and_then(|name| skins.iter().find(|s| s.name == name).cloned()).unwrap_or_else(|| Skin::built_in_for(brightness == Brightness::Light));
        let mut app = Self {
            next_tab: tabs.len() as u64, tabs, open, twitch_wanted: tokio::sync::watch::Sender::new(Vec::new()), accounts,
            store, vault, twitch_auth, youtube_auth, pointing: false, selected: None,
            person: Person::default(), tab: Tab::Messages, note: String::new(), hold: None, pinned: false, size: FULL,
            screen: if first { Screen::Settings } else { Screen::Chat }, look, skin_note: note(&skin), iced_theme: skin.iced(), skin, skins, brightness, system_light: false, emotes: Emotes::new(motion), find: None, draft: String::new(),
            said: Default::default(), failed: problem.into_iter().collect(), fields, units, update: Update::Unknown, auto_update, channel, can_install: can_install(),
            icon: iced::widget::image::Handle::from_rgba(64, 64, crate::ICON.to_vec()), browse: |url| { let _ = open::that_detached(url); },
            close_keeps, starts_with_windows: starts_with_windows(), live_alert, notify, told_running: false,
        };
        for i in 0..app.tabs.len() { for platform in Platform::ALL { app.connect(i, platform); } }
        app.emotes.show(app.tabs[open].ids.clone());
        // The connection starts with the tabs' channels, not with the first message after them.
        app.share_twitch();
        app
    }

    /// The tab on screen.
    pub fn current(&self) -> &ChatTab { &self.tabs[self.open] }
    pub fn current_mut(&mut self) -> &mut ChatTab { &mut self.tabs[self.open] }
    pub fn link(&self, p: Platform) -> &Link { &self.current().links[p as usize] }
    fn link_mut(&mut self, p: Platform) -> &mut Link { &mut self.current_mut().links[p as usize] }
    pub fn account(&self, p: Platform) -> &Account { &self.accounts[p as usize] }
    fn signing(&mut self, p: Platform, note: impl Into<String>) { self.accounts[p as usize].signing = Some(note.into()); }
    /// What is in the open tab's channel box.
    pub fn typed(&self, p: Platform) -> &str { &self.current().typed[p as usize] }
    #[cfg(test)]
    /// Where an event for the open tab would come from now.
    pub fn source(&self, p: Platform) -> Source {
        match p { Platform::Twitch => Source::Twitch { channel: self.current().rooms[0].channel.clone() }, Platform::YouTube => Source::YouTube { tab: self.current().id, run: self.link(p).run } }
    }
    /// The theme's size for chat text, or the layout's own.
    pub fn chat_size(&self, layout: f32) -> f32 { self.skin.size.unwrap_or(layout) }
    pub fn is_small(&self) -> bool { self.size.width < SIDE_PANEL_FROM }
    pub fn is_first_open(&self) -> bool { self.store.get("opened").is_none() }
    pub fn has_google_secret(&self) -> bool { self.youtube_auth.client_secret.is_some() }
    pub fn has_twitch_secret(&self) -> bool { self.twitch_auth.client_secret.is_some() }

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
    /// The tabs and their channels, saved as they are typed. The first tab's are also where 0.7.0 looks.
    fn keep_tabs(&mut self) {
        let all: Vec<Value> = self.tabs.iter().map(|t| json!({ "twitch": t.typed[0].trim(), "youtube": t.typed[1].trim() })).collect();
        let first = self.tabs[0].typed.clone();
        let saved = self.store.set("tabs", &json!(all).to_string()).and_then(|()| self.store.set("tab", &self.open.to_string()))
            .and_then(|()| self.store.set("twitchChannel", first[0].trim())).and_then(|()| self.store.set("youtubeChannel", first[1].trim()));
        self.kept(saved);
    }
    /// The built-in theme as light or dark as asked.
    fn built_in(&self) -> Skin {
        Skin::built_in_for(match self.brightness { Brightness::Light => true, Brightness::Dark => false, Brightness::System => self.system_light })
    }
    /// Puts the right brightness on, when the built-in theme is in use.
    fn rebright(&mut self) { if self.skin.name == BUILT_IN { let skin = self.built_in(); if skin != self.skin { self.wear(skin); } } }
    fn keep_skins(&mut self) {
        let files: Vec<String> = self.skins.iter().map(Skin::write).collect();
        let saved = self.store.set("themes", &json!(files).to_string());
        self.kept(saved);
    }

    /// Losing history quietly would be worse than a message.
    fn kept<T>(&mut self, result: rusqlite::Result<T>) -> Option<T> {
        match result { Ok(value) => Some(value), Err(e) => { self.warn(format!("Could not use the history on this PC: {e}")); None } }
    }

    /// Shows another channel in a tab. Messages from the old one must go: a ban on one of them would land in the new channel.
    fn enter(&mut self, i: usize, room: Room) {
        let platform = room.platform;
        if self.tabs[i].rooms[platform as usize] == room { return; }
        let saved = self.store.recent(&room, 200);
        let saved = self.kept(saved).unwrap_or_default();
        let tab = &mut self.tabs[i];
        tab.chat.retain(|c| c.platform != platform);
        tab.waiting.retain(|c| c.platform != platform);
        tab.take(saved);
        tab.ids[platform as usize].clear();
        tab.rooms[platform as usize] = room;
        if i == self.open {
            if self.selected.as_ref().is_some_and(|c| c.platform == platform) { self.selected = None; self.hold = None; self.refresh_person(); }
            self.emotes.show(self.tabs[i].ids.clone());
        }
    }

    fn connect(&mut self, i: usize, platform: Platform) {
        let typed = self.tabs[i].typed[platform as usize].trim().to_owned();
        let channel = match platform {
            Platform::Twitch => twitch::channel_name(&typed),
            Platform::YouTube => youtube::source(&typed).map(|s| s.name()).unwrap_or_default(),
        };
        // Both tabs would keep the same history, and only the first would show each message.
        let taken = !channel.is_empty() && self.tabs.iter().enumerate().any(|(j, t)| j != i && t.rooms[platform as usize].channel == channel);
        self.enter(i, Room { platform, channel: if taken { String::new() } else { channel } });
        self.tabs[i].connected[platform as usize] = typed.clone();
        let (state, detail) = match platform {
            _ if taken => {
                match platform { Platform::Twitch => self.tabs[i].twitch = None, Platform::YouTube => self.tabs[i].youtube = None }
                (State::Problem, "Already open in another tab.")
            }
            Platform::Twitch => {
                // A sign-in belongs to the app it was made with, and is lost if another one asks with it.
                let has_id = !self.twitch_auth.client_id.is_empty();
                self.tabs[i].twitch = (has_id && self.account(platform).name.is_some() && !typed.is_empty())
                    .then(|| Arc::new(Twitch::new(&typed, self.twitch_auth.clone())));
                if self.tabs[i].twitch.is_some() { (State::Connecting, "Connecting.") } else if typed.is_empty() { (State::Off, "") }
                else if !has_id { (State::Off, "Enter the client ID of your Twitch app.") } else { (State::Off, "Sign in to read Twitch chat.") }
            }
            Platform::YouTube => {
                self.tabs[i].youtube = youtube::source(&typed).map(|source| Arc::new(YouTube::new(source, self.youtube_auth.clone())));
                if self.tabs[i].youtube.is_some() { (State::Connecting, "Connecting.") } else if typed.is_empty() { (State::Off, "") } else { (State::Problem, "Use the channel link, such as youtube.com/@name.") }
            }
        };
        let link = &mut self.tabs[i].links[platform as usize];
        (link.state, link.detail) = (state, detail.into());
        link.run += 1;
    }

    /// Every tab, as with a new sign-in.
    fn connect_all(&mut self, platform: Platform) { for i in 0..self.tabs.len() { self.connect(i, platform); } }

    /// Saved as it is typed, so that closing or updating at any moment loses nothing.
    fn edit(&mut self, field: Field, text: String) {
        let (name, box_) = match field {
            Field::TwitchChannel | Field::YouTubeChannel => {
                let p = if field == Field::TwitchChannel { Platform::Twitch } else { Platform::YouTube };
                self.current_mut().typed[p as usize] = text;
                self.keep_tabs();
                return;
            }
            Field::TwitchId => ("twitchClientId", &mut self.fields.twitch_id), Field::GoogleId => ("googleClientId", &mut self.fields.google_id),
            // Saved when it is whole, by `use_typed`: half a secret must not replace a good one.
            Field::GoogleSecret => { self.fields.google_secret = text; return; }
            Field::TwitchSecret => { self.fields.twitch_secret = text; return; }
        };
        *box_ = text;
        let saved = self.store.set(name, box_.trim());
        self.kept(saved);
    }

    /// Starts using the IDs and the secrets that were typed.
    fn use_typed(&mut self) -> Outcome<()> {
        let (twitch, google_id, secret) = (self.fields.twitch_id.trim(), self.fields.google_id.trim(), self.fields.google_secret.trim().to_owned());
        let twitch_secret = self.fields.twitch_secret.trim().to_owned();
        if !twitch_secret.is_empty() { self.vault.save(TWITCH_SECRET, Some(&twitch_secret))?; }
        if !twitch_secret.is_empty() || twitch != self.twitch_auth.client_id {
            self.twitch_auth = Arc::new(twitch_app(twitch, &self.vault));
            for t in &mut self.tabs { t.connected[0].clear(); }
        }
        self.fields.twitch_secret.clear();
        let saved = match (twitch_secret.is_empty(), secret.is_empty()) { (false, false) => "Saved both client secrets.", (false, true) => "Saved the Twitch client secret.", (true, false) => "Saved the Google client secret.", _ => "" };
        if !secret.is_empty() { self.vault.save(GOOGLE_SECRET, Some(&secret))?; }
        if !secret.is_empty() || google_id != self.youtube_auth.client_id {
            self.youtube_auth = Arc::new(google(google_id, &self.vault));
            // The running connection still holds the old ones.
            for t in &mut self.tabs { t.connected[1].clear(); }
        }
        self.fields.google_secret.clear();
        if !saved.is_empty() { self.say(saved); }
        Ok(())
    }

    /// Goes to the chat, with whatever was typed.
    fn leave_connections(&mut self) {
        if let Err(e) = self.use_typed() { self.warn(e.message); return; }
        self.screen = Screen::Chat;
        let saved = self.store.set("opened", "1");
        self.kept(saved);
        for i in 0..self.tabs.len() {
            for p in Platform::ALL { if self.tabs[i].connected[p as usize] != self.tabs[i].typed[p as usize].trim() { self.connect(i, p); } }
        }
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
        if self.current().waiting.is_empty() { return; }
        self.emotes.stale = true;
        let tab = self.current_mut();
        let waiting = std::mem::take(&mut tab.waiting);
        tab.take(waiting);
    }

    /// Puts another tab on screen. What was picked belongs to the old one.
    fn switch(&mut self, i: usize) {
        if i == self.open || i >= self.tabs.len() { return; }
        let tab = self.current_mut();
        let waiting = std::mem::take(&mut tab.waiting);
        tab.take(waiting);
        self.open = i;
        self.tabs[i].unread = false;
        (self.selected, self.hold) = (None, None);
        self.refresh_person();
        self.emotes.show(self.tabs[i].ids.clone());
        self.emotes.stale = true;
        let saved = self.store.set("tab", &i.to_string());
        self.kept(saved);
    }

    fn close(&mut self, i: usize) {
        if self.tabs.len() < 2 || i >= self.tabs.len() { return; }
        let closed = self.tabs.remove(i);
        let was_open = i == self.open;
        if i < self.open || self.open == self.tabs.len() { self.open -= 1; }
        if was_open {
            (self.selected, self.hold) = (None, None);
            self.refresh_person();
            self.tabs[self.open].unread = false;
            self.emotes.show(self.tabs[self.open].ids.clone());
        }
        let wanted: Vec<_> = self.tabs.iter().flat_map(|t| Platform::ALL.map(|p| (p, t.ids[p as usize].clone()))).collect();
        self.emotes.keep_only(&wanted);
        // Its history stays: opening the same channels again brings it back.
        self.keep_tabs();
        self.say(format!("Closed the tab \"{}\".", closed.name()));
    }

    fn refresh_person(&mut self) {
        let Some((platform, id)) = self.selected.as_ref().map(|c| (c.platform, c.user_id.clone())) else { self.person = Person::default(); return };
        let room = &self.current().rooms[platform as usize];
        self.person = Person {
            messages: self.store.from_user(room, &id).unwrap_or_default(), notes: self.store.notes(platform, &id).unwrap_or_default(),
            actions: self.store.actions(room, &id).unwrap_or_default(), restriction: self.store.restriction(room, &id).unwrap_or_default(),
        };
    }

    /// Crosses out matching messages in a tab and returns which ones changed.
    fn strike(&mut self, i: usize, hit: impl Fn(&Chat) -> bool) -> Vec<Key> {
        let selected = (i == self.open).then_some(&mut self.selected).into_iter().flatten();
        let tab = &mut self.tabs[i];
        tab.chat.iter_mut().chain(&mut tab.waiting).chain(selected).filter(|c| !c.deleted && hit(c)).map(|c| { c.deleted = true; key(c) }).collect()
    }

    fn on_event(&mut self, i: usize, event: Event) {
        let is_open = i == self.open;
        match event {
            Event::Said(chat) => {
                let result = self.store.add(&chat, &self.tabs[i].rooms[chat.platform as usize].channel);
                if self.kept(result) == Some(false) { return; }
                if !is_open { self.tabs[i].take(vec![chat]); self.tabs[i].unread = true; return; }
                let is_theirs = self.selected.as_ref().is_some_and(|s| (s.platform, &s.user_id) == (chat.platform, &chat.user_id));
                self.current_mut().waiting.push(chat);
                self.release();
                if is_theirs { self.refresh_person(); }
            }
            Event::Deleted { platform, id } => {
                let result = self.store.set_deleted(platform, &id, true);
                self.kept(result);
                self.strike(i, |c| c.platform == platform && c.id == id);
                if is_open { self.refresh_person(); }
            }
            Event::UserCleared { platform, user_id } => {
                let result = self.store.clear_user(&self.tabs[i].rooms[platform as usize], &user_id);
                self.kept(result);
                self.strike(i, |c| c.platform == platform && c.user_id == user_id);
                if is_open { self.refresh_person(); }
            }
            Event::ChatCleared(platform) => {
                let result = self.store.clear_all(&self.tabs[i].rooms[platform as usize]);
                self.kept(result);
                self.strike(i, |c| c.platform == platform);
                if is_open { self.refresh_person(); }
            }
            Event::Status { platform, state, detail } => {
                let link = &mut self.tabs[i].links[platform as usize];
                (link.state, link.detail) = (state, detail);
                self.recheck(platform);
            }
            Event::Channel { platform, id } => {
                self.emotes.add(platform, &id);
                self.tabs[i].ids[platform as usize] = id;
                if is_open { self.emotes.show(self.tabs[i].ids.clone()); }
            }
            Event::Spent(units) => self.spend(units),
        }
    }

    /// The tab an event is for, if its connection is still the one in use.
    fn tab_of(&self, source: &Source) -> Option<usize> {
        match source {
            Source::Twitch { channel } => self.tabs.iter().position(|t| t.rooms[0].channel == *channel),
            Source::YouTube { tab, run } => self.tabs.iter().position(|t| t.id == *tab && t.links[1].run == *run),
        }
    }

    /// A sign-in can run out at any time, and is then gone from the vault.
    fn recheck(&mut self, platform: Platform) {
        if self.account(platform).name.is_some() { self.accounts[platform as usize].name = crate::auth::saved_name(&*self.vault, platform); }
    }

    /// Crosses messages out at once. `Acted` puts them back if the platform refuses, and says what really happened.
    fn act(&mut self, action: Action) -> Task<Message> {
        let Some(platform) = self.selected.as_ref().map(|c| c.platform) else { return Task::none() };
        self.hold = None;
        let name = action.user().1.to_owned();
        let struck = match &action {
            Action::Delete { message } => { let id = message.id.clone(); self.strike(self.open, |c| c.platform == platform && c.id == id) }
            Action::Timeout { user_id, .. } | Action::Ban { user_id, .. } => { let id = user_id.clone(); self.strike(self.open, |c| c.platform == platform && c.user_id == id) }
            Action::Lift { .. } => Vec::new(),
        };
        self.say(match &action {
            Action::Delete { .. } => format!("Deleting a message from {name}"),
            Action::Timeout { .. } => format!("Timing out {name}"),
            Action::Ban { .. } => format!("Banning {name}"),
            Action::Lift { .. } => format!("Lifting the restriction on {name}"),
        });
        if self.is_small() { self.selected = None; self.release(); }
        let (twitch, youtube) = (self.current().twitch.clone(), self.current().youtube.clone());
        if platform == Platform::YouTube && self.account(platform).name.is_some() { self.spend(action.units()); }
        let (ask, room) = (action.clone(), self.current().rooms[platform as usize].clone());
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
        // In whichever tab they are now.
        for chat in self.tabs.iter_mut().flat_map(|t| t.chat.iter_mut().chain(&mut t.waiting)).chain(&mut self.selected) {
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
            let (twitch, youtube, body, text) = (self.current().twitch.clone(), self.current().youtube.clone(), text.clone(), text.clone());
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
    pub fn has_both(&self) -> bool { self.current().rooms.iter().all(|r| !r.channel.is_empty()) }
    pub fn can_send(&self, p: Platform) -> bool { matches!(self.link(p).state, State::Live | State::Offline) && self.account(p).name.is_some() }

    fn sign_in(&mut self, platform: Platform) -> Task<Message> {
        let browse = self.browse;
        if let Err(e) = self.use_typed() { self.signing(platform, e.message); return Task::none(); }
        match platform {
            Platform::Twitch => {
                let auth = self.twitch_auth.clone();
                if auth.client_id.is_empty() { self.signing(platform, "Enter the client ID of your Twitch app first."); return Task::none(); }
                self.signing(platform, "Asking Twitch for a code.");
                Task::perform(async move { signin::twitch_code(&auth, "https://id.twitch.tv/oauth2/device").await }, Message::Code)
            }
            Platform::YouTube => {
                if self.youtube_auth.client_id.is_empty() || !self.has_google_secret() { self.signing(platform, "Enter the client ID and secret of your Google app first."); return Task::none(); }
                self.signing(platform, "Finish signing in in your browser.");
                let auth = self.youtube_auth.clone();
                Task::perform(async move {
                    let wait = signin::google_start(&auth, "https://accounts.google.com/o/oauth2/v2/auth").await?;
                    browse(&wait.url);
                    signin::google_wait(&auth, wait, "https://www.googleapis.com/youtube/v3/channels").await
                }, move |result| Message::SignedIn(platform, result))
            }
        }
    }

    /// Closes once no sign-in is being renewed. The platform takes the old renewal code back the moment it
    /// answers, so closing halfway would lose the new one and log the person out at the next start.
    fn leave(&self, start: Option<(std::path::PathBuf, String)>) -> Task<Message> {
        let auths = [self.twitch_auth.clone(), self.youtube_auth.clone()];
        Task::perform(async move { for auth in auths { auth.settled().await; } }, move |()| Message::Leave(start.clone()))
    }

    /// Puts a release in place without restarting. It is used from the next start.
    fn install_quietly(&mut self, release: Release) -> Task<Message> {
        self.update = Update::Installing(release.version.clone());
        Task::perform(update::install_quietly(self.twitch_auth.http.clone(), release.clone()), move |r| Message::AutoInstalled(release.clone(), r))
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        // Without new messages there are no new emotes to know, so this needs no timer.
        let lists_may_be_due = matches!(message, Message::Net(..) | Message::Motion(_));
        let task = self.handle(message);
        self.share_twitch();
        let http = &self.twitch_auth.http;
        let lists = if lists_may_be_due { self.emotes.due() } else { Vec::new() };
        let lists = lists.into_iter().map(|of| Task::perform(emotes::load(http.clone(), emotes::SITES.map(Into::into), of.clone()), move |list| Message::Emotes(Arrived::List { of: of.clone(), list })));
        let pictures = if self.emotes.stale { self.emotes.wanted(self.tabs[self.open].chat.iter()) } else { Vec::new() };
        let pictures = pictures.into_iter().map(|w| Task::perform(emotes::fetch(http.clone(), w), Message::Emotes));
        Task::batch(std::iter::once(task).chain(lists).chain(pictures))
    }

    /// Tells the Twitch connection about channels that came or went. Only a real change wakes it.
    fn share_twitch(&self) {
        let now: Vec<_> = self.tabs.iter().filter_map(|t| t.twitch.clone()).collect();
        self.twitch_wanted.send_if_modified(|had| {
            let same = had.len() == now.len() && had.iter().zip(&now).all(|(a, b)| Arc::ptr_eq(a, b));
            if !same { *had = now; }
            !same
        });
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Fonts => {}
            // A connection that was replaced can still have a message on the way.
            Message::Net(source, event) => if let Some(i) = self.tab_of(&source) {
                let went_live = self.went_live(i, &event);
                self.on_event(i, event);
                if let Some(news) = went_live { return self.alert(news); }
            },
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
                self.selected = if again && (self.is_small() || self.look == Look::Minimal) { None } else { self.current().chat.iter().find(|c| key(c) == which).cloned() };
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
            Message::FindKey => {
                if self.screen != Screen::Chat { return Task::none(); }
                self.find.get_or_insert_default();
                return iced::widget::operation::focus("find");
            }
            Message::Find(text) => self.find = Some(text),
            Message::Open(Screen::Chat) => self.leave_connections(),
            Message::Open(screen) => self.screen = screen,
            Message::OpenTab(i) => self.switch(i),
            Message::TabChannels(i) => { self.switch(i); self.screen = Screen::Settings; }
            Message::CloseTab(i) => self.close(i),
            // Empty, with the settings open to give it channels.
            Message::AddTab => {
                self.tabs.push(ChatTab::new(self.next_tab, Default::default()));
                self.next_tab += 1;
                self.switch(self.tabs.len() - 1);
                self.keep_tabs();
                self.screen = Screen::Settings;
            }
            Message::Look(look) => { self.look = look; let saved = self.store.set("theme", look.name()); self.kept(saved); }
            Message::Skin(name) => {
                let Some(skin) = self.skins.iter().find(|s| s.name == name).cloned().or_else(|| (name == BUILT_IN).then(|| self.built_in())) else { return Task::none() };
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
                self.wear(self.built_in());
                self.say(format!("Removed the theme \"{name}\"."));
            }
            Message::SaveSkin => {
                let (name, file) = (self.skin.name.clone(), self.skin.write());
                return window::latest().and_then(|id| window::run(id, crate::files::owner)).then(move |owner| Task::perform(crate::files::save(owner, name.clone(), file.clone()), Message::SavedSkin));
            }
            Message::SavedSkin(Ok(saved)) => if saved { self.say("Saved the theme. Change it in any text editor, then import it."); },
            Message::SavedSkin(Err(e)) => self.warn(e.message),
            Message::Brightness(b) => {
                self.brightness = b;
                let saved = self.store.set("brightness", b.name());
                self.kept(saved);
                self.rebright();
            }
            Message::SystemTheme(mode) => { self.system_light = mode == iced::theme::Mode::Light; self.rebright(); }
            Message::Motion(motion) => { self.emotes.motion = motion; self.emotes.stale = true; let saved = self.store.set("emotes", motion.name()); self.kept(saved); }
            Message::Emotes(arrived) => { let hold = self.holding_still(); self.emotes.arrive(arrived, hold); }
            Message::Opened(id) => return window::scale_factor(id).map(Message::Scale),
            // From the tray icon, its notification, or a second copy that was started.
            Message::Show => return window::latest().and_then(|id| Task::batch([
                window::set_mode(id, window::Mode::Windowed), window::minimize(id, false), window::gain_focus(id),
            ])),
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
            Message::Connect(p) => match self.use_typed() { Ok(()) => self.connect(self.open, p), Err(e) => self.warn(e.message) },
            Message::SignIn(p) => return self.sign_in(p),
            Message::Code(Ok(code)) => {
                (self.browse)(&code.url);
                self.signing(Platform::Twitch, format!("Check that the page in your browser shows {}, then allow it.", code.code));
                let auth = self.twitch_auth.clone();
                return Task::perform(async move { signin::twitch_wait(&auth, &code, "https://api.twitch.tv/helix/users").await }, |r| Message::SignedIn(Platform::Twitch, r));
            }
            Message::Code(Err(e)) => self.signing(Platform::Twitch, e.message),
            Message::SignedIn(p, Ok(name)) => { self.accounts[p as usize] = Account { name: Some(name), signing: None }; self.connect_all(p); }
            Message::SignedIn(p, Err(e)) => { self.recheck(p); self.signing(p, e.message); }
            Message::SignOut(p) => {
                let auth = match p { Platform::Twitch => self.twitch_auth.clone(), Platform::YouTube => self.youtube_auth.clone() };
                return Task::perform(async move { auth.sign_out().await }, move |r| Message::SignedOut(p, r));
            }
            Message::SignedOut(p, result) => {
                self.accounts[p as usize] = Account { name: None, signing: result.err().map(|e| e.message) };
                self.connect_all(p);
            }
            Message::LookForUpdate(asked) => {
                if matches!(self.update, Update::Looking | Update::Ready(_) | Update::Installing(_) | Update::Installed { .. }) { return Task::none(); }
                self.update = Update::Looking;
                let channel = self.channel;
                return Task::perform(update::check_github(self.twitch_auth.http.clone(), channel), move |r| Message::Newest(asked, channel, r));
            }
            // A nightly that turns up after the switch to Stable must never be installed.
            Message::Newest(asked, channel, _) if channel != self.channel => { self.update = Update::Unknown; return self.handle(Message::LookForUpdate(asked)); }
            Message::Newest(_, _, Ok(Some(release))) if self.auto_update => return self.install_quietly(release),
            Message::Newest(_, _, Ok(found)) => self.update = found.map_or(Update::Newest, Update::Ready),
            Message::AutoInstalled(release, Ok(exe)) => {
                self.say(format!("Version {} is installed. It starts the next time Modarr opens.", release.version));
                self.update = Update::Installed { version: release.version, exe };
            }
            // Said once. The button to try it by hand comes back.
            Message::AutoInstalled(release, Err(e)) => { self.warn(format!("Version {} did NOT install by itself. {e}", release.version)); self.update = Update::Ready(release); }
            Message::AutoUpdate(on) => {
                self.auto_update = on;
                let saved = self.store.set("autoUpdate", if on { "1" } else { "0" });
                self.kept(saved);
                if on && let Update::Ready(release) = self.update.clone() { return self.install_quietly(release); }
            }
            // What was found belongs to the other channel. Going back to Stable never goes back a version.
            Message::Channel(channel) => {
                self.channel = channel;
                let saved = self.store.set("updateChannel", channel.name());
                self.kept(saved);
                if matches!(self.update, Update::Unknown | Update::Newest | Update::Ready(_)) { self.update = Update::Unknown; return self.handle(Message::LookForUpdate(false)); }
            }
            Message::Restart => if let Update::Installed { version, exe } = self.update.clone() {
                if let Err(e) = self.use_typed() { self.warn(e.message); return Task::none(); }
                return self.leave(Some((exe, version)));
            },
            Message::Close(id) if self.close_keeps => {
                // Once is enough: it is there when the window comes back.
                if !std::mem::replace(&mut self.told_running, true) { self.hint("Modarr kept running in the tray by the clock. To close it, right-click its icon there and pick Quit Modarr."); }
                return window::set_mode(id, window::Mode::Hidden);
            }
            Message::Close(_) | Message::Quit => return self.leave(None),
            Message::CloseKeeps(on) => {
                self.close_keeps = on;
                let saved = self.store.set("closeKeeps", if on { "1" } else { "0" });
                self.kept(saved);
            }
            Message::LiveAlert(on) => {
                self.live_alert = on;
                let saved = self.store.set("liveAlert", if on { "1" } else { "0" });
                self.kept(saved);
            }
            Message::StartWithWindows(on) => match start_with_windows(on) {
                Ok(()) => self.starts_with_windows = on,
                Err(e) => self.warn(format!("Could not change whether Modarr starts with Windows. {}", e.message)),
            },
            Message::Leave(None) => { untray(); return iced::exit(); }
            Message::Leave(Some((exe, version))) => match update::start(&exe, &version) {
                Ok(()) => { untray(); return iced::exit(); }
                // It is in place all the same, so Restart can try again.
                Err(e) => { self.warn(e.message); self.update = Update::Installed { version, exe }; }
            },
            Message::Newest(asked, _, Err(e)) => { self.update = Update::Unknown; if asked { self.warn(e.message); } }
            Message::Update => if let Update::Ready(release) = &self.update {
                let release = release.clone();
                if let Err(e) = self.use_typed() { self.warn(e.message); return Task::none(); }
                self.update = Update::Installing(release.version.clone());
                return Task::perform(update::install_quietly(self.twitch_auth.http.clone(), release), Message::Updated);
            },
            Message::Install => {
                if let Err(e) = self.use_typed() { self.warn(e.message); return Task::none(); }
                self.can_install = false;
                return Task::perform(async { tokio::task::spawn_blocking(install).await.unwrap_or_else(|e| Err(Failure::new(e.to_string()))) }, Message::Installed);
            }
            Message::Installed(Err(e)) => { self.can_install = true; self.warn(format!("Modarr was NOT installed. {e}")); }
            Message::Updated(Ok(exe)) => if let Update::Installing(version) = self.update.clone() { return self.leave(Some((exe, version))) },
            // The new copy is waiting for this one to close.
            Message::Installed(Ok(())) => return self.leave(None),
            Message::Updated(Err(e)) => { self.update = Update::Unknown; self.warn(format!("Modarr was NOT updated. {e}")); }
        }
        Task::none()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        // Runs as long as Modarr does, and waits while there is no Twitch channel.
        let twitch = Subscription::run_with(TwitchWatch(self.twitch_wanted.subscribe()), listen_twitch).map(|(channel, event)| Message::Net(Source::Twitch { channel }, event));
        let youtube = self.tabs.iter().filter_map(|t| t.youtube.clone().map(|youtube| {
            let (tab, run) = (t.id, t.links[1].run);
            Subscription::run_with(YouTubeWatch { tab, run, youtube }, listen_youtube).with((tab, run)).map(|((tab, run), event)| Message::Net(Source::YouTube { tab, run }, event))
        }));
        let keys = keyboard::listen().filter_map(|e| match e {
            keyboard::Event::KeyPressed { key: keyboard::Key::Named(keyboard::key::Named::Escape), .. } => Some(Message::Escape),
            keyboard::Event::KeyPressed { key: keyboard::Key::Character(c), modifiers, .. } if modifiers.command() && c.eq_ignore_ascii_case("f") => Some(Message::FindKey),
            _ => None,
        });
        let hold = if self.hold.is_some() { time::every(Duration::from_millis(16)).map(|_| Message::Frame) } else { Subscription::none() };
        Subscription::batch(youtube.chain([
            twitch,
            time::every(LOOK_FOR_UPDATE_EVERY).map(|_| Message::LookForUpdate(false)),
            iced::system::theme_changes().map(Message::SystemTheme),
            window::close_requests().map(Message::Close),
            tray(),
            window::resize_events().map(|(_, size)| Message::Resized(size)), keys, hold,
            // Emotes are drawn at the exact size of the screen's pixels.
            window::events().filter_map(|(id, event)| match event { window::Event::Opened { .. } | window::Event::Rescaled(_) => Some(Message::Opened(id)), _ => None }),
        ]))
    }

    /// What the chat shows right now.
    pub fn rows(&self) -> impl Iterator<Item = &Chat> {
        let find = self.find.as_deref().unwrap_or_default().trim().to_lowercase();
        self.current().chat.iter().filter(move |c| !self.link(c.platform).hidden
            && (find.is_empty() || c.user_name.to_lowercase().contains(&find) || c.text.to_lowercase().contains(&find)))
    }
    /// What to say when this event is a channel going live: from offline, not from just connecting,
    /// so that opening Modarr while a stream is on stays quiet.
    fn went_live(&self, i: usize, event: &Event) -> Option<String> {
        let Event::Status { platform, state: State::Live, .. } = event else { return None };
        let tab = &self.tabs[i];
        matches!(tab.links[*platform as usize].state, State::Offline | State::Waiting)
            .then(|| format!("{} is live on {}.", tab.rooms[*platform as usize].channel, platform.name()))
    }
    fn alert(&mut self, news: String) -> Task<Message> {
        if !self.live_alert { return Task::none(); }
        (self.notify)(&news);
        self.hint(news);
        // Flashes the taskbar button until Modarr is looked at. Nothing happens if it already is.
        window::latest().and_then(|id| window::request_user_attention(id, Some(window::UserAttention::Informational)))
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
#[cfg(windows)]
fn starts_with_windows() -> bool { crate::install::starts_with_windows() }
#[cfg(windows)]
fn start_with_windows(on: bool) -> Outcome<()> { crate::install::start_with_windows(on) }
#[cfg(windows)]
fn notify(news: &str) { crate::install::chime(); crate::tray::notify("Modarr", news); }
#[cfg(windows)]
fn untray() { crate::tray::remove() }
#[cfg(windows)]
fn tray() -> Subscription<Message> {
    fn clicks() -> impl iced::futures::Stream<Item = Message> {
        stream::channel(10, async |mut out| {
            use iced::futures::{SinkExt, StreamExt};
            let (to_us, mut clicks) = iced::futures::channel::mpsc::unbounded();
            crate::tray::start(to_us);
            while let Some(click) = clicks.next().await {
                let message = match click { crate::tray::Click::Open => Message::Show, crate::tray::Click::Quit => Message::Quit };
                if out.send(message).await.is_err() { return; }
            }
        })
    }
    Subscription::run(clicks)
}
#[cfg(not(windows))]
fn starts_with_windows() -> bool { false }
#[cfg(not(windows))]
fn start_with_windows(_: bool) -> Outcome<()> { Err(Failure::new("Only Windows has this.")) }
#[cfg(not(windows))]
fn notify(_: &str) {}
#[cfg(not(windows))]
fn untray() {}
#[cfg(not(windows))]
fn tray() -> Subscription<Message> { Subscription::none() }
#[cfg(not(windows))]
fn can_install() -> bool { false }
#[cfg(not(windows))]
fn install() -> Outcome<()> { Err(Failure::new("Only Windows has this.")) }

pub fn twitch_app(id: &str, vault: &Arc<dyn Vault>) -> Auth {
    Auth::new(Platform::Twitch, "https://id.twitch.tv/oauth2/token", id.trim(), vault.load(TWITCH_SECRET), vault.clone())
}
pub fn google(id: &str, vault: &Arc<dyn Vault>) -> Auth {
    Auth::new(Platform::YouTube, "https://oauth2.googleapis.com/token", id, vault.load(GOOGLE_SECRET), vault.clone())
}

pub fn length(seconds: u32) -> String {
    let (n, unit) = match seconds { 0..3600 => (seconds / 60, "minute"), 3600..86_400 => (seconds / 3600, "hour"), _ => (24, "hour") };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}
pub fn is_today(ts: i64) -> bool { now() - ts < 86_400_000 }
