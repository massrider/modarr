//! What the platforms and the screens have in common.
use crate::emotes::Emote;
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Platform { Twitch, YouTube }

impl Platform {
    pub const ALL: [Self; 2] = [Self::Twitch, Self::YouTube];
    pub fn name(self) -> &'static str { match self { Self::Twitch => "Twitch", Self::YouTube => "YouTube" } }
    /// The name used in the database. The server version used the same ones.
    pub fn key(self) -> &'static str { match self { Self::Twitch => "twitch", Self::YouTube => "youtube" } }
    pub fn from_key(key: &str) -> Option<Self> { Self::ALL.into_iter().find(|p| p.key() == key) }
    pub fn max_length(self) -> usize { match self { Self::Twitch => 500, Self::YouTube => 200 } }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Chat {
    pub platform: Platform,
    pub id: String,
    pub user_id: String,
    pub user_name: String,
    /// Red, green and blue, as picked on Twitch. YouTube has none.
    pub color: Option<[u8; 3]>,
    pub roles: Vec<String>,
    pub text: String,
    /// The platform's own emotes, in order.
    pub emotes: Vec<Own>,
    /// Milliseconds since 1970.
    pub ts: i64,
    pub deleted: bool,
    /// In a Twitch Shared Chat, the channel it was sent in when that is another one.
    pub from: Option<String>,
}

/// An emote of Twitch or YouTube itself, and which part of the text it stands for.
#[derive(Debug, Clone, PartialEq)]
pub struct Own { pub at: Range<usize>, pub id: String, pub emote: Emote }

/// A message that is put together from the pieces a platform sends.
pub struct Said { platform: Platform, pub text: String, pub emotes: Vec<Own> }
impl Said {
    pub fn new(platform: Platform) -> Self { Self { platform, text: String::new(), emotes: Vec::new() } }
    pub fn text(&mut self, words: &str) {
        let words = clean(words);
        let words = if self.text.is_empty() { words.trim_start() } else { &words };
        let left = LONGEST_TEXT.saturating_sub(self.text.chars().count());
        self.text.extend(words.chars().take(left));
    }
    /// An emote with an odd ID is only its name.
    pub fn emote(&mut self, name: &str, id: &str) {
        let start = self.text.len();
        self.text(name);
        let at = start..self.text.len();
        if !at.is_empty() && let Some(emote) = Emote::own(self.platform, id) { self.emotes.push(Own { at, id: id.into(), emote }); }
    }
    pub fn end(mut self) -> (String, Vec<Own>) { self.text.truncate(self.text.trim_end().len()); (self.text, self.emotes) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Off, Connecting, Waiting, Live, Ended, Problem,
    /// The chat is connected, but the stream is not on. Twitch chat never closes.
    Offline,
}

/// What a platform reports while it runs.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Said(Chat),
    Deleted { platform: Platform, id: String },
    UserCleared { platform: Platform, user_id: String },
    ChatCleared(Platform),
    Status { platform: Platform, state: State, detail: String },
    /// The platform's own ID for the channel, which the emote services know it by.
    Channel { platform: Platform, id: String },
    /// YouTube units used outside a mod action.
    Spent(u32),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Delete { message: Chat },
    Timeout { user_id: String, user_name: String, seconds: u32 },
    Ban { user_id: String, user_name: String },
    /// `external_id` is YouTube's own ID for the ban, which it needs to lift it.
    Lift { user_id: String, user_name: String, external_id: Option<String> },
}

impl Action {
    pub fn key(&self) -> &'static str {
        match self { Self::Delete { .. } => "delete", Self::Timeout { .. } => "timeout", Self::Ban { .. } => "ban", Self::Lift { .. } => "unban" }
    }
    pub fn user(&self) -> (&str, &str) {
        match self {
            Self::Delete { message } => (&message.user_id, &message.user_name),
            Self::Timeout { user_id, user_name, .. } | Self::Ban { user_id, user_name } | Self::Lift { user_id, user_name, .. } => (user_id, user_name),
        }
    }
    /// What it costs on YouTube, out of 10,000 units a day.
    pub fn units(&self) -> u32 { if matches!(self, Self::Delete { .. }) { 20 } else { 200 } }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub status: Option<u16>,
    pub message: String,
    /// True when the answer got lost: it may have worked after all.
    pub unsure: bool,
}

impl Failure {
    pub fn new(message: impl Into<String>) -> Self { Self { status: None, message: message.into(), unsure: false } }
    /// Asking again would get the same answer.
    pub fn is_final(&self) -> bool { self.status.is_some_and(|s| (400..500).contains(&s) && s != 429) }
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.message) }
}
pub type Outcome<T> = Result<T, Failure>;

/// Longer than any message that Twitch or YouTube allows.
const LONGEST_TEXT: usize = 2000;

/// Makes names and messages safe to show. Line breaks could fake a row from someone else, and
/// hidden direction or zero-width characters could make a name read as another one.
pub fn clean(text: &str) -> String {
    let mut safe = String::new();
    for c in text.chars().take(LONGEST_TEXT) {
        match c {
            '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}' => if !safe.ends_with(' ') { safe.push(' '); },
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}' | '\u{2060}' | '\u{feff}' => {}
            c if c.is_control() => {}
            c => safe.push(c),
        }
    }
    safe
}
