//! History, notes and settings in one SQLite file. The tables are the server version's, plus the channel.
use crate::emotes::Emote;
use crate::model::{Action, Chat, Own, Platform, clean};
use rusqlite::{Connection, OptionalExtension, Row, params};
use std::path::Path;

/// Chat text is personal data, so it does not stay forever. Notes and actions do.
const KEEP_DAYS: i64 = 90;
const DAY: i64 = 86_400_000;

pub struct Store(Connection);

/// One channel's chat. The same person can be banned in one and welcome in another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Room { pub platform: Platform, pub channel: String }

#[derive(Debug, Clone, PartialEq)]
pub struct Logged {
    pub id: i64,
    pub platform: Platform,
    pub action: String,
    pub user_id: String,
    pub user_name: String,
    pub text: Option<String>,
    pub seconds: Option<u32>,
    pub external_id: Option<String>,
    pub error: Option<String>,
    pub ts: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Note { pub id: i64, pub text: String, pub ts: i64 }

pub fn now() -> i64 { chrono::Utc::now().timestamp_millis() }

impl Store {
    pub fn open(path: &Path) -> rusqlite::Result<Self> { Self::prepare(Connection::open(path)?) }
    pub fn in_memory() -> Self { Self::prepare(Connection::open_in_memory().expect("memory")).expect("the tables are valid") }

    fn prepare(db: Connection) -> rusqlite::Result<Self> {
        db.execute_batch("
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            CREATE TABLE IF NOT EXISTS kv (key TEXT PRIMARY KEY, value TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS messages (
                platform TEXT NOT NULL, id TEXT NOT NULL, userId TEXT NOT NULL, userName TEXT NOT NULL,
                roles TEXT NOT NULL, text TEXT NOT NULL, ts INTEGER NOT NULL, deleted INTEGER NOT NULL DEFAULT 0, channel TEXT NOT NULL,
                PRIMARY KEY (platform, id));
            CREATE INDEX IF NOT EXISTS messages_user ON messages (platform, userId, ts);
            CREATE INDEX IF NOT EXISTS messages_ts ON messages (ts);
            CREATE TABLE IF NOT EXISTS actions (
                id INTEGER PRIMARY KEY, platform TEXT NOT NULL, action TEXT NOT NULL, userId TEXT, userName TEXT,
                messageId TEXT, messageText TEXT, seconds INTEGER, reason TEXT, actor TEXT NOT NULL,
                source TEXT NOT NULL, externalId TEXT, error TEXT, ts INTEGER NOT NULL, channel TEXT NOT NULL);
            CREATE INDEX IF NOT EXISTS actions_user ON actions (platform, userId, ts);
            CREATE TABLE IF NOT EXISTS notes (
                id INTEGER PRIMARY KEY, platform TEXT NOT NULL, userId TEXT NOT NULL,
                text TEXT NOT NULL, actor TEXT NOT NULL, ts INTEGER NOT NULL);
            CREATE INDEX IF NOT EXISTS notes_user ON notes (platform, userId);")?;
        // New in 0.5.0. Older versions read and write the table with or without it.
        if db.prepare("SELECT color FROM messages").is_err() { db.execute_batch("ALTER TABLE messages ADD COLUMN color INTEGER")?; }
        // New in 0.7.0, in the same way.
        if db.prepare("SELECT emotes FROM messages").is_err() { db.execute_batch("ALTER TABLE messages ADD COLUMN emotes TEXT")?; }
        // New in 0.8.0, in the same way.
        if db.prepare("SELECT source FROM messages").is_err() { db.execute_batch("ALTER TABLE messages ADD COLUMN source TEXT")?; }
        db.execute("DELETE FROM messages WHERE ts < ?", [now() - KEEP_DAYS * DAY])?;
        Ok(Self(db))
    }

    pub fn get(&self, key: &str) -> Option<String> {
        self.0.query_row("SELECT value FROM kv WHERE key = ?", [key], |r| r.get(0)).optional().ok().flatten()
    }
    pub fn set(&self, key: &str, value: &str) -> rusqlite::Result<()> {
        self.0.execute("INSERT INTO kv VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value", [key, value]).map(drop)
    }

    /// False when it was already there.
    pub fn add(&self, m: &Chat, channel: &str) -> rusqlite::Result<bool> {
        self.0.prepare_cached("INSERT OR IGNORE INTO messages (platform, id, userId, userName, roles, text, ts, deleted, channel, color, emotes, source) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)")?
            .execute(params![m.platform.key(), m.id, m.user_id, m.user_name, serde_json::json!(m.roles).to_string(), m.text, m.ts, m.deleted, channel, m.color.map(|[r, g, b]| u32::from_be_bytes([0, r, g, b])), saved(&m.emotes), m.from]).map(|n| n > 0)
    }
    pub fn recent(&self, room: &Room, limit: u32) -> rusqlite::Result<Vec<Chat>> {
        let mut found = self.chats("SELECT * FROM messages WHERE platform = ? AND channel = ? ORDER BY ts DESC LIMIT ?", params![room.platform.key(), room.channel, limit])?;
        found.reverse();
        Ok(found)
    }
    pub fn from_user(&self, room: &Room, user_id: &str) -> rusqlite::Result<Vec<Chat>> {
        self.chats("SELECT * FROM messages WHERE platform = ? AND userId = ? AND channel = ? ORDER BY ts DESC LIMIT 100", params![room.platform.key(), user_id, room.channel])
    }
    fn chats(&self, sql: &str, with: impl rusqlite::Params) -> rusqlite::Result<Vec<Chat>> {
        let mut query = self.0.prepare_cached(sql)?;
        let rows = query.query_map(with, chat)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.into_iter().flatten().collect())
    }

    pub fn is_deleted(&self, platform: Platform, id: &str) -> bool {
        self.0.query_row("SELECT deleted FROM messages WHERE platform = ? AND id = ?", [platform.key(), id], |r| r.get(0)).unwrap_or(false)
    }

    pub fn set_deleted(&self, platform: Platform, id: &str, deleted: bool) -> rusqlite::Result<()> {
        self.0.execute("UPDATE messages SET deleted = ? WHERE platform = ? AND id = ?", params![deleted, platform.key(), id]).map(drop)
    }
    pub fn clear_user(&self, room: &Room, user_id: &str) -> rusqlite::Result<()> {
        self.0.execute("UPDATE messages SET deleted = 1 WHERE platform = ? AND userId = ? AND channel = ?", [room.platform.key(), user_id, &room.channel]).map(drop)
    }
    pub fn clear_all(&self, room: &Room) -> rusqlite::Result<()> {
        self.0.execute("UPDATE messages SET deleted = 1 WHERE platform = ? AND channel = ?", [room.platform.key(), &room.channel]).map(drop)
    }

    /// Failures are logged too, so nobody assumes that a ban went through.
    pub fn log(&self, room: &Room, action: &Action, external_id: Option<&str>, error: Option<&str>) -> rusqlite::Result<()> {
        let (user_id, user_name) = action.user();
        let message = if let Action::Delete { message } = action { Some(message) } else { None };
        let seconds = if let Action::Timeout { seconds, .. } = action { Some(seconds) } else { None };
        self.0.execute("INSERT INTO actions (platform, action, userId, userName, messageId, messageText, seconds, actor, source, externalId, error, ts, channel)
            VALUES (?, ?, ?, ?, ?, ?, ?, 'You', 'app', ?, ?, ?, ?)",
            params![room.platform.key(), action.key(), user_id, user_name, message.map(|m| &m.id), message.map(|m| &m.text), seconds, external_id, error, now(), room.channel]).map(drop)
    }
    pub fn actions(&self, room: &Room, user_id: &str) -> rusqlite::Result<Vec<Logged>> {
        self.logged(room, user_id, "1", 100)
    }
    /// `only` is SQL from this file, never from outside.
    fn logged(&self, room: &Room, user_id: &str, only: &'static str, limit: u32) -> rusqlite::Result<Vec<Logged>> {
        let mut query = self.0.prepare_cached(&format!("SELECT id, action, userId, userName, messageText, seconds, externalId, error, ts
            FROM actions WHERE platform = ? AND userId = ? AND channel = ? AND {only} ORDER BY id DESC LIMIT ?"))?;
        query.query_map(params![room.platform.key(), user_id, room.channel, limit], |r| Ok(Logged {
            id: r.get(0)?, platform: room.platform, action: r.get(1)?, user_id: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
            user_name: r.get::<_, Option<String>>(3)?.unwrap_or_default(), text: r.get(4)?, seconds: r.get(5)?, external_id: r.get(6)?, error: r.get(7)?, ts: r.get(8)?,
        }))?.collect()
    }
    /// The timeout or ban that still holds, if there is one.
    pub fn restriction(&self, room: &Room, user_id: &str) -> rusqlite::Result<Option<Logged>> {
        let last = self.logged(room, user_id, "error IS NULL AND action != 'delete'", 1)?.pop();
        Ok(last.filter(|a| a.action == "ban" || (a.action == "timeout" && a.ts + i64::from(a.seconds.unwrap_or(0)) * 1000 > now())))
    }

    pub fn add_note(&self, platform: Platform, user_id: &str, text: &str) -> rusqlite::Result<()> {
        self.0.execute("INSERT INTO notes (platform, userId, text, actor, ts) VALUES (?, ?, ?, 'You', ?)", params![platform.key(), user_id, text, now()]).map(drop)
    }
    pub fn delete_note(&self, id: i64) -> rusqlite::Result<()> { self.0.execute("DELETE FROM notes WHERE id = ?", [id]).map(drop) }
    pub fn notes(&self, platform: Platform, user_id: &str) -> rusqlite::Result<Vec<Note>> {
        let mut query = self.0.prepare_cached("SELECT id, text, ts FROM notes WHERE platform = ? AND userId = ? ORDER BY id DESC")?;
        query.query_map([platform.key(), user_id], |r| Ok(Note { id: r.get(0)?, text: r.get(1)?, ts: r.get(2)? }))?.collect()
    }
}

/// Where each emote starts and ends, and its ID. Nothing for the many messages that have none.
fn saved(emotes: &[Own]) -> Option<String> {
    (!emotes.is_empty()).then(|| serde_json::json!(emotes.iter().map(|e| (e.at.start, e.at.end, &e.id)).collect::<Vec<_>>()).to_string())
}
fn own_emotes(platform: Platform, text: &str, saved: Option<String>) -> Vec<Own> {
    let all: Vec<(usize, usize, String)> = saved.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let mut done = 0;
    all.into_iter().filter_map(|(start, end, id)| {
        // The file could have been changed by something else, and a wrong place would crash the chat.
        if start < done || end <= start || text.get(start..end).is_none() { return None; }
        done = end;
        Some(Own { at: start..end, emote: Emote::own(platform, &id)?, id })
    }).collect()
}

fn chat(r: &Row<'_>) -> rusqlite::Result<Option<Chat>> {
    let Some(platform) = Platform::from_key(&r.get::<_, String>("platform")?) else { return Ok(None) };
    let text = clean(&r.get::<_, String>("text")?);
    Ok(Some(Chat {
        platform, id: r.get("id")?, user_id: r.get("userId")?,
        // Versions before 0.3.2 saved these as they came.
        user_name: clean(&r.get::<_, String>("userName")?),
        color: r.get::<_, Option<u32>>("color")?.map(|c| { let [_, r, g, b] = c.to_be_bytes(); [r, g, b] }),
        roles: serde_json::from_str(&r.get::<_, String>("roles")?).unwrap_or_default(),
        emotes: own_emotes(platform, &text, r.get("emotes")?), text, ts: r.get("ts")?, deleted: r.get("deleted")?,
        from: r.get::<_, Option<String>>("source")?.map(|s| clean(&s)),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    const TW: Platform = Platform::Twitch;
    fn room() -> Room { Room { platform: TW, channel: "host".into() } }
    fn said(id: &str, ts: i64) -> Chat {
        Chat { platform: TW, id: id.into(), user_id: "5".into(), user_name: "Ann".into(), color: Some([255, 105, 180]), roles: vec!["mod".into()], text: "hi 🔥".into(), emotes: vec![], ts, deleted: false, from: None }
    }
    fn timeout(seconds: u32) -> Action { Action::Timeout { user_id: "5".into(), user_name: "Ann".into(), seconds } }

    #[test]
    fn history_survives_a_restart_and_old_messages_go() {
        let path = std::env::temp_dir().join(format!("modarr-test-{}.db", std::process::id()));
        {
            let s = Store::open(&path).unwrap();
            assert!(s.add(&said("new", now() - 89 * DAY), "host").unwrap());
            assert!(s.add(&said("old", now() - 91 * DAY), "host").unwrap());
            assert!(!s.add(&said("new", now()), "host").unwrap(), "the same message twice");
            s.add_note(TW, "5", "keep").unwrap();
            // The server version also saved Kick, which this app does not know.
            s.0.execute("INSERT INTO messages VALUES ('kick', 'k', '5', 'Ann', '[]', 'hi', ?, 0, 'host', NULL, NULL, NULL)", [now()]).unwrap();
        }
        let s = Store::open(&path).unwrap();
        let ids: Vec<_> = s.recent(&room(), 200).unwrap().into_iter().map(|c| c.id).collect();
        assert_eq!((ids, s.notes(TW, "5").unwrap().len()), (vec!["new".to_owned()], 1));
        assert_eq!(s.from_user(&room(), "5").unwrap()[0].roles, ["mod"]);
        assert!(s.from_user(&Room { channel: "other".into(), ..room() }, "5").unwrap().is_empty());
        drop(s);
        for end in ["", "-wal", "-shm"] { let _ = std::fs::remove_file(format!("{}{end}", path.display())); }
    }

    /// A database from 0.4.1 has no colours, emotes or source channels. Nothing in it may get lost, and 0.4.1 must still be able to use it.
    #[test]
    fn an_older_history_opens_with_everything_in_it() {
        let path = std::env::temp_dir().join(format!("modarr-old-{}.db", std::process::id()));
        let add = "INSERT INTO messages (platform, id, userId, userName, roles, text, ts, deleted, channel) VALUES ('twitch', ?, '5', 'Ann', '[]', 'hi', ?, 0, 'host')";
        {
            let s = Store::open(&path).unwrap();
            s.0.execute_batch("ALTER TABLE messages DROP COLUMN color; ALTER TABLE messages DROP COLUMN emotes; ALTER TABLE messages DROP COLUMN source").unwrap();
            s.0.execute(add, params!["old", now() - 2]).unwrap();
            s.set("twitchChannel", "host").unwrap();
            s.add_note(TW, "5", "keep").unwrap();
        }
        for _ in 0..2 {
            let s = Store::open(&path).unwrap();
            assert_eq!((s.get("twitchChannel").as_deref(), s.notes(TW, "5").unwrap().len()), (Some("host"), 1));
            s.add(&said("new", now() - 1), "host").unwrap();
            let colors: Vec<_> = s.recent(&room(), 9).unwrap().into_iter().map(|c| (c.id, c.color)).collect();
            assert_eq!(colors[..2], [("old".into(), None), ("new".into(), Some([255, 105, 180]))]);
            s.0.execute("INSERT OR IGNORE INTO messages (platform, id, userId, userName, roles, text, ts, deleted, channel) VALUES ('twitch', 'by-0.4.1', '5', 'Ann', '[]', 'hi', ?, 0, 'host')", [now()]).unwrap();
        }
        for end in ["", "-wal", "-shm"] { let _ = std::fs::remove_file(format!("{}{end}", path.display())); }
    }

    #[test]
    fn the_channel_of_a_shared_chat_message_is_kept() {
        let s = Store::in_memory();
        let m = Chat { from: Some("guest".into()), ..said("m", now()) };
        s.add(&m, "host").unwrap();
        s.add(&said("n", now() + 1), "host").unwrap();
        assert_eq!(s.recent(&room(), 9).unwrap().into_iter().map(|c| c.from).collect::<Vec<_>>(), [Some("guest".into()), None]);
        s.0.execute("UPDATE messages SET source = 'a\u{202e}b' WHERE id = 'm'", []).unwrap();
        assert_eq!(s.recent(&room(), 9).unwrap()[0].from.as_deref(), Some("ab"), "made safe on the way in");
    }

    #[test]
    fn emotes_are_saved_and_a_damaged_place_is_left_out() {
        let s = Store::in_memory();
        let own = |start, end| Own { at: start..end, id: "25".into(), emote: Emote::own(TW, "25").unwrap() };
        let m = Chat { text: "🔥 Kappa Kappa".into(), emotes: vec![own(5, 10), own(11, 16)], ..said("m", now()) };
        s.add(&m, "host").unwrap();
        assert_eq!(s.recent(&room(), 9).unwrap(), [m]);
        for bad in ["[[1,10,\"25\"]]", "[[5,99,\"25\"]]", "[[10,5,\"25\"]]", "[[5,10,\"../x\"]]", "[[-1,3,\"25\"]]", "what"] {
            s.0.execute("UPDATE messages SET emotes = ?", [bad]).unwrap();
            assert_eq!(s.recent(&room(), 9).unwrap()[0].emotes, [], "{bad}");
        }
        s.0.execute("UPDATE messages SET emotes = '[[5,10,\"25\"],[8,16,\"25\"]]'", []).unwrap();
        assert_eq!(s.recent(&room(), 9).unwrap()[0].emotes, [own(5, 10)], "two in the same place");
    }

    #[test]
    fn a_restriction_ends_when_it_runs_out_is_lifted_or_never_worked() {
        let s = Store::in_memory();
        let holds = || s.restriction(&room(), "5").unwrap().map(|r| r.action);
        s.log(&room(), &timeout(600), None, Some("refused")).unwrap();
        assert_eq!(holds(), None);
        s.log(&room(), &timeout(600), None, None).unwrap();
        assert_eq!(holds().as_deref(), Some("timeout"));
        s.0.execute("UPDATE actions SET ts = ts - 601000", []).unwrap();
        assert_eq!(holds(), None);
        s.log(&room(), &Action::Ban { user_id: "5".into(), user_name: "Ann".into() }, None, None).unwrap();
        s.log(&room(), &Action::Delete { message: said("m", now()) }, None, None).unwrap();
        assert_eq!(holds().as_deref(), Some("ban"));
        assert!(s.restriction(&Room { channel: "other".into(), ..room() }, "5").unwrap().is_none(), "a ban counts only where it was made");
        s.log(&room(), &Action::Lift { user_id: "5".into(), user_name: "Ann".into(), external_id: None }, None, None).unwrap();
        assert_eq!(holds(), None);
    }
}
