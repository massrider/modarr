//! Themes: colours, plus the font and size of the chat. Called a theme on screen; `Skin` here,
//! because iced has a `Theme` of its own. A theme is a small JSON file that people share.
use crate::model::clean;
use iced::{Color, Font, color, font};
use serde_json::{Map, Value, json};
use std::{cell::Cell, collections::HashMap, sync::{LazyLock, Mutex}};

pub const BUILT_IN: &str = "Modarr";
/// The file says which format it is in, so that a later one can be told apart.
const FORMAT: u64 = 1;
/// A theme is a few hundred bytes. Anything this big is something else.
pub const LARGEST_FILE: usize = 64 * 1024;
const LONGEST_NAME: usize = 64;
pub const SIZES: std::ops::RangeInclusive<f32> = 10.0..=24.0;
/// What WCAG asks of normal text.
const READABLE: f32 = 4.5;
const NAMES: usize = 12;

macro_rules! palette {
    ($($field:ident = $hex:literal, $about:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq)]
        pub struct Palette { $(pub $field: Color,)* pub names: [Color; NAMES], pub name_count: usize }
        impl Palette {
            /// What each colour is for. The README says the same.
            #[cfg(test)]
            const KEYS: &[(&str, &str)] = &[$((stringify!($field), $about),)*];
            fn slots(&mut self) -> Vec<(&'static str, &mut Color)> { vec![$((stringify!($field), &mut self.$field),)*] }
        }
        pub const MODARR: Palette = Palette { $($field: color!($hex),)* names: NAME_COLORS, name_count: 6 };
    };
}
palette! {
    background = 0x151517, "behind everything";
    panel = 0x1c1c1f, "bars, the side panel and the line to type in";
    raised = 0x28282c, "the message that is picked, and boxes";
    hover = 0x202024, "a message under the pointer";
    control = 0x2d2d32, "buttons";
    border = 0x38383d, "thin lines, and the picked choice";
    line = 0x4c4c53, "edges of buttons and boxes";
    text = 0xececee, "words";
    muted = 0xababb3, "times and quieter words";
    bright = 0xffffff, "names in Classic, and picked choices";
    accent = 0x66b5ff, "main buttons and the box being typed in";
    accent_hover = 0x8cc7ff, "main buttons under the pointer";
    on_accent = 0x071a2c, "words on main buttons";
    chosen = 0x1d3247, "where a message is sent to";
    selection = 0x2f5f8f, "selected text";
    live = 0xff3b45, "the dot for a stream that is on";
    notice = 0xf0c063, "trouble and warnings";
    twitch = 0xbda4ff, "Twitch";
    youtube = 0xff9d97, "YouTube";
    switch_on = 0x2f7fc4, "a switch that is on";
    switch_off = 0x5a5a62, "a switch that is off";
    ban_track = 0x2c1a17, "the ban button";
    ban_fill = 0xb93425, "the ban button while it is held";
    ban_border = 0xd9503f, "the edge of the ban button";
    on_ban = 0xffffff, "words on the ban button";
}
/// For people without a colour of their own.
const NAME_COLORS: [Color; NAMES] = {
    let mut all = [Color::BLACK; NAMES];
    let six = [color!(0x8ab4ff), color!(0x9fb7d4), color!(0xd7a6f0), color!(0xf29ac8), color!(0xf0a868), color!(0xe8c766)];
    let mut i = 0;
    while i < 6 { all[i] = six[i]; i += 1; }
    all
};

/// The built-in theme on a light background: the same greys and blue, darker where words have to stay readable.
pub const MODARR_LIGHT: Palette = Palette {
    background: color!(0xf6f6f7), panel: color!(0xebebee), raised: color!(0xdcdde2), hover: color!(0xe4e4e8), control: color!(0xe0e0e5),
    border: color!(0xc9c9d0), line: color!(0xa9a9b2), text: color!(0x1b1b1f), muted: color!(0x55555e), bright: color!(0x000000),
    accent: color!(0x1f66b3), accent_hover: color!(0x17599e), on_accent: color!(0xffffff), chosen: color!(0xd3e3f5), selection: color!(0xb5d0ef),
    live: color!(0xd92b35), notice: color!(0x7f5200), twitch: color!(0x6236c9), youtube: color!(0xb3261e), switch_on: color!(0x1f66b3), switch_off: color!(0x9d9da6),
    ban_track: color!(0xa3322a), ban_fill: color!(0x6b170f), ban_border: color!(0x7f1d14), on_ban: color!(0xffffff),
    names: LIGHT_NAMES, name_count: 6,
};
const LIGHT_NAMES: [Color; NAMES] = {
    let mut all = [Color::BLACK; NAMES];
    let six = [color!(0x1f5fbf), color!(0x3d5c80), color!(0x8338a8), color!(0xa82c66), color!(0x9a4f0c), color!(0x7a6200)];
    let mut i = 0;
    while i < 6 { all[i] = six[i]; i += 1; }
    all
};

impl Palette {
    pub fn names(&self) -> &[Color] { &self.names[..self.name_count] }
    /// Pairs of words and what is behind them that are hard to read.
    pub fn hard_to_read(&self) -> Vec<String> {
        let pairs = [
            ("text", self.text, "background", self.background), ("text", self.text, "panel", self.panel), ("text", self.text, "raised", self.raised), ("text", self.text, "control", self.control),
            ("muted", self.muted, "background", self.background), ("muted", self.muted, "panel", self.panel),
            ("bright", self.bright, "border", self.border), ("on_accent", self.on_accent, "accent", self.accent), ("notice", self.notice, "panel", self.panel), ("on_ban", self.on_ban, "ban_track", self.ban_track), ("on_ban", self.on_ban, "ban_fill", self.ban_fill),
            ("twitch", self.twitch, "background", self.background), ("youtube", self.youtube, "background", self.background),
        ];
        pairs.into_iter().filter(|(_, a, _, b)| a.relative_contrast(*b) < READABLE).map(|(a, _, b, _)| format!("{a} on {b}")).collect()
    }
}

thread_local! {
    /// The palette being drawn with. Set at the start of every view, on the thread that draws, so
    /// style functions need not carry it, and tests on other threads keep their own.
    static WORN: Cell<Palette> = const { Cell::new(MODARR) };
}
pub fn pal() -> Palette { WORN.with(Cell::get) }
pub fn wear(palette: Palette) { WORN.with(|w| w.set(palette)) }

#[derive(Debug, Clone, PartialEq)]
pub struct Skin {
    pub name: String,
    /// Installed on the PC. Only the chat uses it: iced picks the font of everything else at the start.
    pub font: Option<String>,
    /// Of the chat text. Each layout has its own when this is not set.
    pub size: Option<f32>,
    pub palette: Palette,
    /// Keys in the file that mean nothing here.
    pub ignored: Vec<String>,
}

impl Skin {
    pub fn built_in() -> Self { Self { name: BUILT_IN.into(), font: None, size: None, palette: MODARR, ignored: Vec::new() } }
    /// The built-in theme, light or dark.
    pub fn built_in_for(light: bool) -> Self { Self { palette: if light { MODARR_LIGHT } else { MODARR }, ..Self::built_in() } }

    /// Checks a file. Only colours, a name, a font name and a number are taken from it.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > LARGEST_FILE { return Err("That file is too big to be a theme.".into()); }
        let json: Value = serde_json::from_slice(bytes).map_err(|_| "That file is not a theme: it is not JSON.".to_owned())?;
        let Value::Object(all) = json else { return Err("That file is not a theme.".into()) };
        match all.get("modarr_theme").and_then(Value::as_u64) {
            Some(FORMAT) => {}
            Some(_) => return Err("That theme is for a newer Modarr. Update Modarr first.".into()),
            None => return Err("That file is not a theme: \"modarr_theme\": 1 is missing.".into()),
        }
        let mut skin = Self::built_in();
        let mut ignored = Vec::new();
        let words = |key: &str| all.get(key).and_then(Value::as_str).map(|s| clean(s).trim().chars().take(LONGEST_NAME).collect::<String>()).filter(|s| !s.is_empty());
        skin.name = words("name").ok_or("The theme has no \"name\".")?;
        skin.font = words("font");
        skin.size = match all.get("text_size") {
            None | Some(Value::Null) => None,
            Some(size) => Some(size.as_f64().ok_or("\"text_size\" has to be a number.")?.clamp(*SIZES.start() as f64, *SIZES.end() as f64) as f32),
        };
        for key in all.keys().filter(|k| !["modarr_theme", "name", "font", "text_size", "colors"].contains(&k.as_str())) { ignored.push(clean(key)); }
        let empty = Map::new();
        let colors = match all.get("colors") { None => &empty, Some(Value::Object(c)) => c, Some(_) => return Err("\"colors\" has to be a list of names and colours.".into()) };
        for (key, value) in colors {
            if key == "names" {
                let list = value.as_array().filter(|l| (1..=NAMES).contains(&l.len())).ok_or(format!("\"names\" has to be a list of 1 to {NAMES} colours."))?;
                for (n, one) in list.iter().enumerate() { skin.palette.names[n] = hex(one).ok_or(format!("\"names\" has something that is not a colour like \"#1e90ff\"."))?; }
                skin.palette.name_count = list.len();
                continue;
            }
            match skin.palette.slots().into_iter().find(|(k, _)| k == key) {
                Some((_, slot)) => *slot = hex(value).ok_or(format!("\"{}\" is not a colour like \"#1e90ff\".", clean(key)))?,
                None => ignored.push(clean(key)),
            }
        }
        ignored.truncate(20);
        skin.ignored = ignored;
        Ok(skin)
    }

    /// The whole theme, every colour included, so that the file shows what can be changed.
    pub fn write(&self) -> String {
        let mut palette = self.palette;
        let mut colors = Map::new();
        for (key, slot) in palette.slots() { colors.insert(key.into(), json!(to_hex(*slot))); }
        colors.insert("names".into(), json!(self.palette.names().iter().map(|c| to_hex(*c)).collect::<Vec<_>>()));
        let all = json!({ "modarr_theme": FORMAT, "name": self.name, "font": self.font, "text_size": self.size, "colors": colors });
        serde_json::to_string_pretty(&all).unwrap_or_default()
    }

    /// iced's own theme for what it draws by itself. The built-in one is exactly iced's dark theme, as before themes.
    pub fn iced(&self) -> iced::Theme {
        if self.palette == MODARR { return iced::Theme::Dark; }
        if self.palette == MODARR_LIGHT { return iced::Theme::Light; }
        let p = self.palette;
        iced::Theme::custom(self.name.clone(), iced::theme::Palette { background: p.background, text: p.text, primary: p.accent, success: p.switch_on, warning: p.notice, danger: p.ban_fill })
    }

    /// The chat font, and its bold. The one built in when the theme names none.
    pub fn fonts(&self) -> (Font, Font) {
        let regular = self.font.as_deref().map_or(crate::view::REGULAR, |name| Font::with_name(lasting(name)));
        (regular, Font { weight: font::Weight::Bold, ..regular })
    }
}

/// Whether a font of this name is installed. iced falls back to another one when it is not.
pub fn is_installed(family: &str) -> bool {
    let mut fonts = iced::advanced::graphics::text::font_system().write().unwrap_or_else(|e| e.into_inner());
    fonts.raw().db().faces().any(|face| face.families.iter().any(|(name, _)| name.eq_ignore_ascii_case(family)))
}

fn hex(value: &Value) -> Option<Color> {
    let digits = value.as_str()?.trim().strip_prefix('#').filter(|d| d.len() == 6 && d.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let [_, r, g, b] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
    Some(Color::from_rgb8(r, g, b))
}
fn to_hex(c: Color) -> String { let [r, g, b, _] = c.into_rgba8(); format!("#{r:02x}{g:02x}{b:02x}") }

/// iced wants font names that last as long as the app. Each name is kept once, however often it is picked.
fn lasting(name: &str) -> &'static str {
    static KEPT: LazyLock<Mutex<HashMap<String, &'static str>>> = LazyLock::new(Default::default);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    kept.entry(name.to_owned()).or_insert_with(|| Box::leak(name.to_owned().into_boxed_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_theme_is_readable_and_survives_a_file() {
        assert_eq!(MODARR.hard_to_read(), Vec::<String>::new());
        assert_eq!(MODARR_LIGHT.hard_to_read(), Vec::<String>::new());
        // People's own colours are made readable when they are drawn, but the ones Modarr picks start readable.
        for c in MODARR_LIGHT.names() { assert!(c.relative_contrast(MODARR_LIGHT.background) >= READABLE, "{c:?}"); }
        let built_in = Skin::built_in();
        assert_eq!(Skin::read(built_in.write().as_bytes()).unwrap(), built_in);
    }

    #[test]
    fn a_theme_changes_only_what_it_names() {
        let skin = Skin::read(br##"{"modarr_theme": 1, "name": "Night", "font": "Inter", "text_size": 18, "colors": {"background": "#000000", "names": ["#ff0000", "#00FF00"], "glow": "#ffffff"}, "extra": 1}"##).unwrap();
        assert_eq!((skin.name.as_str(), skin.font.as_deref(), skin.size), ("Night", Some("Inter"), Some(18.0)));
        assert_eq!((skin.palette.background, skin.palette.text), (Color::BLACK, MODARR.text));
        assert_eq!(skin.palette.names(), [Color::from_rgb8(255, 0, 0), Color::from_rgb8(0, 255, 0)]);
        assert_eq!(skin.ignored, ["extra", "glow"]);
    }

    #[test]
    fn a_bad_file_is_refused_with_a_reason() {
        let big = vec![b' '; LARGEST_FILE + 1];
        for (bad, why) in [(&b"{"[..], "not JSON"), (br#"[1]"#, "not a theme"), (br#"{"name": "x"}"#, "missing"), (br#"{"modarr_theme": 2, "name": "x"}"#, "newer"),
            (br#"{"modarr_theme": 1}"#, "no \"name\""), (br#"{"modarr_theme": 1, "name": "x", "colors": {"text": "red"}}"#, "\"text\""), (br##"{"modarr_theme": 1, "name": "x", "colors": {"text": "#12345g"}}"##, "\"text\""),
            (br#"{"modarr_theme": 1, "name": "x", "colors": {"names": []}}"#, "1 to 12"), (br#"{"modarr_theme": 1, "name": "x", "text_size": "big"}"#, "number"), (&big[..], "too big")] {
            let error = Skin::read(bad).unwrap_err();
            assert!(error.contains(why), "{error}");
        }
    }

    #[test]
    fn names_are_made_safe_and_sizes_kept_in_range() {
        let skin = Skin::read("{\"modarr_theme\": 1, \"name\": \"Ev\\u202eil\\nline\", \"font\": \"   \", \"text_size\": 400}".as_bytes()).unwrap();
        assert_eq!((skin.name.as_str(), skin.font, skin.size), ("Evil line", None, Some(24.0)));
        let long = format!("{{\"modarr_theme\": 1, \"name\": \"{}\"}}", "a".repeat(500));
        assert_eq!(Skin::read(long.as_bytes()).unwrap().name.len(), LONGEST_NAME);
    }

    #[test]
    fn hard_to_read_pairs_are_named() {
        let skin = Skin::read(br##"{"modarr_theme": 1, "name": "x", "colors": {"text": "#202020", "notice": "#1c1c1f"}}"##).unwrap();
        let hard = skin.palette.hard_to_read();
        assert!(hard.contains(&"text on background".to_owned()) && hard.contains(&"notice on panel".to_owned()), "{hard:?}");
    }

    /// The README lists every colour a theme can have, with its value in the built-in theme.
    #[test]
    fn the_readme_lists_every_colour() {
        let readme = include_str!("../README.md");
        let mut built_in = MODARR;
        for (key, slot) in built_in.slots() { assert!(readme.contains(&format!("| `{key}` | `{}` |", to_hex(*slot))), "{key}"); }
        for (key, about) in Palette::KEYS { assert!(readme.contains(&format!("| `{key}` |")) && !about.is_empty()); }
    }

    #[test]
    fn a_font_name_is_kept_once() { assert!(std::ptr::eq(lasting("Inter"), lasting("Inter"))); }
}
