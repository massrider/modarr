//! Emotes. Twitch and YouTube say where their own ones are. The ones from 7TV, BTTV and FFZ reach a chat
//! as plain words, so each word is looked up in the lists of the channel. Names and pictures are made by strangers: nothing here trusts them.
use crate::model::{Chat, Outcome, Failure, Platform};
use iced::{futures::future::join_all, widget::image::Handle};
use image::{AnimationDecoder, ImageDecoder, RgbaImage, codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder}};
use reqwest::Client;
use serde_json::Value;
use std::{collections::{HashMap, HashSet}, io::Cursor, time::{Duration, Instant}};
use tokio::sync::Semaphore;

/// On screen. The services' smallest pictures are at most this tall, so most need no shrinking.
const TALLEST: f32 = 32.0;
const WIDEST: f32 = 128.0;
/// The largest lists seen were 2.4 MB, for a channel with 1000 emotes.
const LONGEST_LIST: usize = 16 << 20;
/// The largest global emote is 3 MB.
const LARGEST_FILE: usize = 5 << 20;
const LARGEST_SIDE: u32 = 512;
const MOST_FRAMES: usize = 1000;
/// Pictures change at most this often. With a screen full of moving emotes, 33 instead of 50 took half as much
/// processor time again.
pub const FRAME_MS: u32 = 50;
/// For all pictures together. Beyond this, new ones stand still. On a large channel, 89 moving emotes at one and a
/// half times the size took 92 MB.
const MOST_MEMORY: usize = 96 << 20;
/// How long a list counts as new. Streamers add emotes while they are live.
const FRESH: Duration = Duration::from_secs(30 * 60);
const ASK_AGAIN: Duration = Duration::from_secs(60);
/// These go on top of the emote before them. BTTV does not say so in its list, so Chatterino has this too.
const BTTV_OVER: [&str; 8] = ["SoSnowy", "IceCold", "SantaHat", "TopHat", "ReinDeer", "CandyCane", "cvMask", "cvHazmat"];
pub const SITES: [&str; 3] = ["https://7tv.io", "https://api.betterttv.net", "https://api.frankerfacez.com"];
pub const YOUTUBE_PICTURES: &str = "https://yt3.ggpht.com/";
const SERVICES: [&str; 3] = ["7TV", "BTTV", "FFZ"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion { Moving, Still, Off }
impl Motion {
    pub const ALL: [Self; 3] = [Self::Moving, Self::Still, Self::Off];
    pub fn name(self) -> &'static str { match self { Self::Moving => "Moving", Self::Still => "Still", Self::Off => "Off" } }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Emote {
    /// The picture for normal screens, and the one for sharper screens.
    files: [String; 2],
    /// Known before the picture is here, so that nothing moves when it arrives.
    pub width: f32,
    pub height: f32,
    /// Drawn on top of the emote before it.
    over: bool,
}
impl Emote {
    /// One of the platform's own. Their real size is not known yet, but they are made to fit in this one.
    pub fn own(platform: Platform, id: &str) -> Option<Self> {
        let files = match platform {
            Platform::Twitch if is_plain(id) => ["1.0", "2.0"].map(|size| format!("https://static-cdn.jtvnw.net/emoticons/v2/{id}/default/dark/{size}")),
            // YouTube gives no ID to ask with, only the place of the picture. The end asks for a size, and for a PNG.
            Platform::YouTube if id.len() <= 300 && id.split('/').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')) =>
                [28, 56].map(|size| format!("{YOUTUBE_PICTURES}{id}=w{size}-h{size}-c-k-nd-rp")),
            _ => return None,
        };
        Some(Self { files, width: 28.0, height: 28.0, over: false })
    }
}
type Set = HashMap<String, Emote>;

/// A list as it came from the services, and the ones that did not answer.
#[derive(Debug, Clone, Default)]
pub struct Loaded { set: Set, pub trouble: Vec<&'static str> }
#[cfg(test)]
impl Loaded { pub fn width(&self, name: &str) -> Option<f32> { self.set.get(name).map(|e| e.width) } }

// ---- reading the lists ----

fn is_plain(id: &str) -> bool { !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') }

/// The addresses are put together here, from an ID. One from the list could point anywhere.
fn emote(id: &str, files: [String; 2], width: &Value, height: &Value, over: bool) -> Option<Emote> {
    let side = |v: &Value| v.as_f64().map_or(28.0, |n| n as f32);
    let (width, height) = (side(width), side(height));
    if !is_plain(id) || width < 1.0 || height < 1.0 { return None; }
    let fit = (TALLEST / height).min(WIDEST / width).min(1.0);
    Some(Emote { files, width: (width * fit).round().max(1.0), height: (height * fit).round().max(1.0), over })
}

fn seven(json: &Value) -> Vec<(&str, Emote)> {
    let list = json["emotes"].as_array().or(json["emote_set"]["emotes"].as_array());
    list.into_iter().flatten().filter_map(|e| {
        let (id, data) = (e["id"].as_str()?, &e["data"]);
        let file = data["host"]["files"].as_array()?.iter().find(|f| f["name"] == "1x.webp")?;
        let over = e["flags"].as_u64().unwrap_or(0) & 1 != 0 || data["flags"].as_u64().unwrap_or(0) & 256 != 0;
        Some((e["name"].as_str()?, emote(id, [1, 2].map(|n| format!("https://cdn.7tv.app/emote/{id}/{n}x.webp")), &file["width"], &file["height"], over)?))
    }).collect()
}

fn better(json: &Value) -> Vec<(&str, Emote)> {
    let lists = [json, &json["channelEmotes"], &json["sharedEmotes"]];
    // "Modifiers" change the emote after them and have no picture of their own.
    lists.into_iter().filter_map(Value::as_array).flatten().filter(|e| e["modifier"] != true).filter_map(|e| {
        let (id, name) = (e["id"].as_str()?, e["code"].as_str()?);
        Some((name, emote(id, [1, 2].map(|n| format!("https://cdn.betterttv.net/emote/{id}/{n}x.webp")), &e["width"], &e["height"], BTTV_OVER.contains(&name))?))
    }).collect()
}

fn franker(json: &Value) -> Vec<(&str, Emote)> {
    let everyone = json["default_sets"].as_array();
    let sets = json["sets"].as_object().into_iter().flatten().filter(|(_, set)| everyone.is_none_or(|ids| ids.contains(&set["id"])));
    sets.filter_map(|(_, set)| set["emoticons"].as_array()).flatten().filter(|e| e["modifier"] != true).filter_map(|e| {
        let (id, moving) = (e["id"].as_u64()?.to_string(), if e["animated"].is_object() { "/animated" } else { "" });
        let files = [1, 2].map(|n| format!("https://cdn.frankerfacez.com/emote/{id}{moving}/{n}"));
        Some((e["name"].as_str()?, emote(&id, files, &e["width"], &e["height"], false)?))
    }).collect()
}

/// None when there is no such thing, which is how the services say that a channel has no emotes.
async fn get(http: &Client, url: &str, most: usize) -> Outcome<Option<Vec<u8>>> {
    let lost = |e: reqwest::Error| Failure::new(e.without_url().to_string());
    let mut response = http.get(url).header("User-Agent", "Modarr").timeout(Duration::from_secs(60)).send().await.map_err(lost)?;
    if response.status().as_u16() == 404 { return Ok(None); }
    if !response.status().is_success() { return Err(Failure::new(response.status().to_string())); }
    let mut body = Vec::new();
    while let Some(part) = response.chunk().await.map_err(lost)? {
        if body.len() + part.len() > most { return Err(Failure::new("too large")); }
        body.extend_from_slice(&part);
    }
    Ok(Some(body))
}

/// The emotes of one channel, or the ones that work everywhere.
pub async fn load(http: Client, sites: [String; 3], of: Option<(Platform, String)>) -> Loaded {
    let paths = match &of {
        None => ["/v3/emote-sets/global".into(), "/3/cached/emotes/global".into(), "/v1/set/global".into()],
        Some((_, id)) if !is_plain(id) => return Loaded::default(),
        // 7TV calls YouTube "google".
        Some((Platform::Twitch, id)) => [format!("/v3/users/twitch/{id}"), format!("/3/cached/users/twitch/{id}"), format!("/v1/room/id/{id}")],
        Some((Platform::YouTube, id)) => [format!("/v3/users/google/{id}"), format!("/3/cached/users/youtube/{id}"), format!("/v1/room/yt/{id}")],
    };
    let answers = join_all(sites.iter().zip(&paths).map(async |(site, path)| get(&http, &format!("{site}{path}"), LONGEST_LIST).await)).await;
    let mut all = Loaded::default();
    // When two have the same name, FFZ goes before BTTV and BTTV before 7TV, as in Chatterino.
    for ((answer, read), service) in answers.into_iter().zip([seven, better, franker]).zip(SERVICES) {
        match answer.map(|body| body.map(|b| serde_json::from_slice::<Value>(&b))) {
            Ok(None) => {}
            Ok(Some(Ok(json))) => all.set.extend(read(&json).into_iter().filter(|(name, _)| !name.is_empty()).map(|(name, e)| (name.to_owned(), e))),
            Ok(Some(Err(_))) | Err(_) => all.trouble.push(service),
        }
    }
    all
}

// ---- pictures ----

#[derive(Debug, Clone)]
pub struct Picture { /// Each with the moment it ends, in milliseconds from the start.
    frames: Vec<(Handle, u32)>, pub width: f32, pub height: f32, bytes: usize }

impl Picture {
    pub fn is_moving(&self) -> bool { self.frames.len() > 1 }
    fn length(&self) -> u32 { self.frames.last().map_or(0, |f| f.1) }
    pub fn first(&self) -> &Handle { &self.frames[0].0 }
    /// What to show at a moment, and how long until the next one.
    pub fn at(&self, ms: u64) -> (&Handle, u64) {
        let now = (ms % u64::from(self.length())) as u32;
        let (handle, end) = &self.frames[self.frames.partition_point(|f| f.1 <= now)];
        (handle, u64::from(end - now))
    }
}

/// Averages everything that lands on a pixel. See-through parts count for less, or their hidden colour
/// would show up as a dark edge.
fn shrink(from: &RgbaImage, width: u32, height: u32) -> Vec<u8> {
    if from.dimensions() == (width, height) { return from.as_raw().clone(); }
    let (across, down) = (from.width() as f32 / width as f32, from.height() as f32 / height as f32);
    // How much of source pixel `n` lies between two points.
    let share = |n: u32, start: f32, end: f32| (end.min(n as f32 + 1.0) - start.max(n as f32)).max(0.0);
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height { for x in 0..width {
        let (left, top) = (x as f32 * across, y as f32 * down);
        let (right, bottom) = (left + across, top + down);
        let (mut color, mut alpha, mut area) = ([0.0; 3], 0.0, 0.0);
        for sy in top as u32..(bottom.ceil() as u32).min(from.height()) { for sx in left as u32..(right.ceil() as u32).min(from.width()) {
            let [r, g, b, a] = from.get_pixel(sx, sy).0.map(f32::from);
            let part = share(sx, left, right) * share(sy, top, bottom);
            area += part;
            alpha += a * part;
            for (sum, c) in color.iter_mut().zip([r, g, b]) { *sum += c * a * part; }
        } }
        out.extend(color.map(|c| (c / alpha.max(f32::EPSILON)).round() as u8));
        out.push((alpha / area.max(f32::EPSILON)).round() as u8);
    } }
    out
}

/// Reads a WebP, GIF or PNG, at the size it is shown in.
fn decode(file: &[u8], width: f32, height: f32, scale: f32) -> Option<Picture> {
    let is_ok = |(w, h): (u32, u32)| (1..=LARGEST_SIDE).contains(&w) && (1..=LARGEST_SIDE).contains(&h);
    // The size is checked before anything makes room for the pixels.
    // Like browsers, which slow down frames that ask for no time at all.
    let timed = |f: image::Frame| { let (n, d) = f.delay().numer_denom_ms(); let ms = n / d.max(1); (f.into_buffer(), if ms <= 10 { 100 } else { ms }) };
    let frames: Box<dyn Iterator<Item = (RgbaImage, u32)>> = if file.starts_with(b"RIFF") {
        let webp = WebPDecoder::new(Cursor::new(file)).ok()?;
        if !is_ok(webp.dimensions()) { return None; }
        if webp.has_animation() {
            Box::new(webp.into_frames().map_while(Result::ok).map(timed))
        } else { Box::new(std::iter::once((image::DynamicImage::from_decoder(webp).ok()?.into_rgba8(), 0))) }
    } else if file.starts_with(b"GIF8") {
        let mut gif = GifDecoder::new(Cursor::new(file)).ok()?;
        if !is_ok(gif.dimensions()) { return None; }
        // Each frame has a size of its own, which can be a lie as well.
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(u64::from(LARGEST_SIDE * LARGEST_SIDE) * 16);
        gif.set_limits(limits).ok()?;
        Box::new(gif.into_frames().map_while(Result::ok).map(timed))
    } else {
        let png = PngDecoder::new(Cursor::new(file)).ok()?;
        if !is_ok(png.dimensions()) { return None; }
        Box::new(std::iter::once((image::DynamicImage::from_decoder(png).ok()?.into_rgba8(), 0)))
    };
    keep(frames, width, height, scale)
}

/// Shrinks the frames to the size they are shown in, and leaves out the ones that nobody would see.
fn keep(frames: impl Iterator<Item = (RgbaImage, u32)>, width: f32, height: f32, scale: f32) -> Option<Picture> {
    let mut picture = Picture { frames: Vec::new(), width, height, bytes: 0 };
    let mut clock = 0_u32;
    for (frame, ms) in frames.take(MOST_FRAMES) {
        clock = clock.saturating_add(ms.min(60_000));
        // Over before the last one that was kept has been on for long enough.
        let shown = picture.length();
        if !picture.frames.is_empty() && clock <= shown { continue; }
        let fit = (width * scale / frame.width() as f32).min(height * scale / frame.height() as f32).min(1.0);
        let [w, h] = [frame.width(), frame.height()].map(|n| ((n as f32 * fit).round() as u32).max(1));
        // Exactly as large as it was made, or it would be drawn blurred.
        (picture.width, picture.height) = (w as f32 / scale, h as f32 / scale);
        let pixels = shrink(&frame, w, h);
        picture.bytes += pixels.len();
        picture.frames.push((Handle::from_rgba(w, h, pixels), clock.max(shown + FRAME_MS)));
    }
    (!picture.frames.is_empty()).then_some(picture)
}

#[derive(Debug, Clone)]
pub struct Wanted { key: String, url: String, width: f32, height: f32, scale: f32 }

pub async fn fetch(http: Client, wanted: Wanted) -> Arrived {
    static AT_ONCE: Semaphore = Semaphore::const_new(12);
    let _turn = AT_ONCE.acquire().await;
    let picture = async {
        let file = get(&http, &wanted.url, LARGEST_FILE).await.ok()??;
        // Not on the thread that draws. A picture that breaks the decoder ends here as well.
        tokio::task::spawn_blocking(move || decode(&file, wanted.width, wanted.height, wanted.scale)).await.ok()?
    }.await;
    Arrived::Picture { key: wanted.key, scale: wanted.scale, picture }
}

// ---- what the chat uses ----

#[derive(Debug, Clone)]
pub enum Arrived { List { of: Option<(Platform, String)>, list: Loaded }, Picture { key: String, scale: f32, picture: Option<Picture> } }

enum Shown { Coming, Ready(Picture), Failed }

#[derive(Default)]
struct Slot { /// When to ask for the list. None is now.
    next: Option<Instant>, list: Loaded }

#[derive(Debug, PartialEq)]
pub enum Piece<'a> { Text(&'a str), /// The first one, and whatever goes on top of it.
    Emotes(Vec<&'a Emote>) }

pub struct Emotes {
    pub motion: Motion,
    /// Every channel in a tab, by platform and the platform's own ID for it. Kept while its tab is
    /// closed to view, so that changing tabs needs no new lists.
    channels: HashMap<(Platform, String), Slot>,
    /// The emotes that work everywhere.
    everywhere: Slot,
    /// The channels of the tab on screen, for each platform.
    open: [String; 2],
    pictures: HashMap<String, Shown>,
    scale: f32,
    /// What came while the chat held still. It would move the rows.
    late: Vec<Arrived>,
    /// The chat or the lists have changed, so there may be new pictures to get.
    pub stale: bool,
}

impl Emotes {
    pub fn new(motion: Motion) -> Self { Self { motion, channels: HashMap::new(), everywhere: Slot::default(), open: Default::default(), pictures: HashMap::new(), scale: 1.0, late: Vec::new(), stale: false } }

    /// A channel that is in a tab now. Its list is asked for with the next ones that are due.
    pub fn add(&mut self, p: Platform, id: &str) {
        if !id.is_empty() { self.channels.entry((p, id.to_owned())).or_default(); }
    }
    /// Forgets the channels that no tab has any more.
    pub fn keep_only(&mut self, wanted: &[(Platform, String)]) {
        self.channels.retain(|key, _| wanted.contains(key));
        for (n, open) in self.open.iter_mut().enumerate() { if !wanted.contains(&(Platform::ALL[n], open.clone())) { open.clear(); } }
    }
    /// The channels of the tab on screen. Empty for a platform it has none on.
    pub fn show(&mut self, ids: [String; 2]) { if self.open != ids { self.open = ids; self.stale = true; } }

    /// The lists to ask for now.
    pub fn due(&mut self) -> Vec<Option<(Platform, String)>> {
        if self.motion == Motion::Off || self.channels.is_empty() { return Vec::new(); }
        let mut due = Vec::new();
        let slots = self.channels.iter_mut().map(|((p, id), slot)| (Some((*p, id.clone())), slot)).chain([(None, &mut self.everywhere)]);
        for (of, slot) in slots {
            if slot.next.is_some_and(|at| Instant::now() < at) { continue; }
            slot.next = Some(Instant::now() + FRESH);
            due.push(of);
        }
        due
    }

    /// Takes in what the services sent. `hold` is for while the rows must not move.
    pub fn arrive(&mut self, arrived: Arrived, hold: bool) {
        // A picture fits in the room that was kept for it. A new list and a missing picture change the rows.
        if hold && !matches!(arrived, Arrived::Picture { picture: Some(_), .. }) { self.late.push(arrived); return; }
        match arrived {
            Arrived::List { of, list } => {
                // The channel may have left every tab meanwhile.
                let Some(slot) = (match of { Some(key) => self.channels.get_mut(&key), None => Some(&mut self.everywhere) }) else { return };
                // Keep what the silent one said before.
                if list.trouble.is_empty() { slot.list = list; } else { slot.next = Some(Instant::now() + ASK_AGAIN); slot.list.set.extend(list.set); slot.list.trouble = list.trouble; }
                self.pictures.retain(|_, p| !matches!(p, Shown::Failed));
                self.stale = true;
            }
            Arrived::Picture { key, scale, picture } => if scale == self.scale && self.pictures.contains_key(&key) {
                let picture = picture.map(|mut p| { if self.memory() + p.bytes > MOST_MEMORY { p.bytes /= p.frames.len(); p.frames.truncate(1); } p });
                self.pictures.insert(key, picture.map_or(Shown::Failed, Shown::Ready));
            },
        }
    }
    /// Takes in what had to wait.
    pub fn catch_up(&mut self) { for arrived in std::mem::take(&mut self.late) { self.arrive(arrived, false); } }

    pub fn rescale(&mut self, scale: f32) { if scale != self.scale { self.scale = scale; self.pictures.clear(); self.stale = true; } }
    fn memory(&self) -> usize { self.pictures.values().map(|p| if let Shown::Ready(p) = p { p.bytes } else { 0 }).sum() }

    /// The pictures that these messages need and nobody has asked for yet. The newest message goes first: it is on screen.
    pub fn wanted<'a>(&mut self, chat: impl DoubleEndedIterator<Item = &'a Chat>) -> Vec<Wanted> {
        self.stale = false;
        if self.motion == Motion::Off { return Vec::new(); }
        let mut used = HashSet::new();
        let new: Vec<_> = chat.rev().flat_map(|c| self.pieces(c)).flat_map(|piece| match piece { Piece::Emotes(pile) => pile, Piece::Text(_) => Vec::new() })
            .filter(|e| used.insert(e.files[0].clone()) && !self.pictures.contains_key(&e.files[0]))
            .map(|e| Wanted { key: e.files[0].clone(), url: e.files[usize::from(self.scale > 1.0)].clone(), width: e.width, height: e.height, scale: self.scale }).collect();
        if self.memory() > MOST_MEMORY / 2 { self.pictures.retain(|key, _| used.contains(key)); }
        self.pictures.extend(new.iter().map(|w| (w.key.clone(), Shown::Coming)));
        new
    }

    /// The emotes of the channel go before the ones that work everywhere.
    fn find(&self, p: Platform, word: &str) -> Option<&Emote> {
        let channel = self.channels.get(&(p, self.open[p as usize].clone())).and_then(|s| s.list.set.get(word));
        channel.or_else(|| self.everywhere.list.set.get(word)).filter(|e| self.is_usable(e))
    }
    fn is_usable(&self, e: &Emote) -> bool { !matches!(self.pictures.get(&e.files[0]), Some(Shown::Failed)) }
    pub fn picture(&self, e: &Emote) -> Option<&Picture> { match self.pictures.get(&e.files[0])? { Shown::Ready(p) => Some(p), _ => None } }

    /// The text of a message, with the emotes in their places.
    pub fn pieces<'a>(&'a self, c: &'a Chat) -> Vec<Piece<'a>> {
        if self.motion == Motion::Off { return vec![Piece::Text(&c.text)]; }
        let (mut pieces, mut done) = (Vec::new(), 0);
        for own in c.emotes.iter().filter(|own| self.is_usable(&own.emote)) {
            self.look_up(c.platform, &c.text[done..own.at.start], &mut pieces);
            pieces.push(Piece::Emotes(vec![&own.emote]));
            done = own.at.end;
        }
        self.look_up(c.platform, &c.text[done..], &mut pieces);
        pieces
    }

    /// Finds the emotes that are plain words.
    fn look_up<'a>(&'a self, p: Platform, text: &'a str, pieces: &mut Vec<Piece<'a>>) {
        let (mut done, mut at) = (0, 0);
        for word in text.split(' ') {
            let (start, end) = (at, at + word.len());
            at = end + 1;
            let Some(emote) = self.find(p, word) else { continue };
            let between = &text[done..start];
            if emote.over && between.trim().is_empty() && let Some(Piece::Emotes(pile)) = pieces.last_mut() { pile.push(emote); }
            else {
                if !between.is_empty() { pieces.push(Piece::Text(between)); }
                pieces.push(Piece::Emotes(vec![emote]));
            }
            done = end;
        }
        if done < text.len() { pieces.push(Piece::Text(&text[done..])); }
    }

    /// The services that did not answer.
    pub fn trouble(&self) -> Vec<&'static str> {
        let silent: HashSet<_> = self.channels.values().chain([&self.everywhere]).flat_map(|s| &s.list.trouble).copied().collect();
        SERVICES.into_iter().filter(|s| silent.contains(s)).collect()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::model::Said;
    use image::{ImageEncoder, Rgba, codecs::png::PngEncoder};
    use serde_json::json;

    fn solid(w: u32, h: u32, color: [u8; 4]) -> RgbaImage { RgbaImage::from_pixel(w, h, Rgba(color)) }
    fn png(image: &RgbaImage) -> Vec<u8> {
        let mut file = Vec::new();
        PngEncoder::new(&mut file).write_image(image, image.width(), image.height(), image::ExtendedColorType::Rgba8).unwrap();
        file
    }
    fn pixels(handle: &Handle) -> (u32, u32, &[u8]) { match handle { Handle::Rgba { width, height, pixels, .. } => (*width, *height, pixels), _ => panic!("not pixels") } }
    /// Stands for a picture that has arrived.
    pub fn moving(width: f32, height: f32) -> Picture {
        keep([[255, 0, 0, 255], [0, 0, 255, 255]].into_iter().map(|c| (solid(width as u32, height as u32, c), 100)), width, height, 1.0).unwrap()
    }
    pub fn seven_list(names: &[(&str, u32, bool)]) -> Value {
        json!({ "emotes": names.iter().map(|(name, width, over)| json!({ "id": format!("id{name}"), "name": name, "flags": u8::from(*over), "data": { "flags": 0, "host": { "url": "//evil.example/x",
            "files": [{ "name": "1x.webp", "width": width, "height": 32 }] } } })).collect::<Vec<_>>() })
    }
    pub fn listed(json: &Value) -> Loaded { Loaded { set: seven(json).into_iter().map(|(n, e)| (n.to_owned(), e)).collect(), trouble: vec![] } }
    /// Twitch channel "1" and what works everywhere.
    fn emotes(channel: &[(&str, u32, bool)], everywhere: &[(&str, u32, bool)]) -> Emotes {
        let mut e = Emotes::new(Motion::Moving);
        e.add(Platform::Twitch, "1");
        e.show(["1".into(), String::new()]);
        e.arrive(Arrived::List { of: Some((Platform::Twitch, "1".into())), list: listed(&seven_list(channel)) }, false);
        e.arrive(Arrived::List { of: None, list: listed(&seven_list(everywhere)) }, false);
        e
    }
    fn chat(platform: Platform, text: &str) -> Chat { Chat { platform, id: "1".into(), user_id: "1".into(), user_name: "a".into(), color: None, roles: vec![], text: text.into(), emotes: vec![], ts: 0, deleted: false, from: None } }
    fn seen(e: &Emotes, platform: Platform, text: &str) -> Vec<String> { show(&e.pieces(&chat(platform, text))) }
    fn show(pieces: &[Piece]) -> Vec<String> {
        pieces.iter().map(|p| match p { Piece::Text(t) => format!("{t:?}"), Piece::Emotes(pile) => pile.iter().map(|e| e.files[0].split('/').nth(4).unwrap()).collect::<Vec<_>>().join("+") }).collect()
    }

    #[test]
    fn words_become_emotes_and_nothing_else_changes() {
        let e = emotes(&[("Wide", 96, false), ("Snow", 32, true)], &[("Kappa", 32, false)]);
        for (text, expected) in [
            ("hi Wide there", vec!["\"hi \"", "idWide", "\" there\""]), ("Wide", vec!["idWide"]), ("Wide Kappa", vec!["idWide", "\" \"", "idKappa"]),
            ("wide Wide! xWide", vec!["\"wide Wide! xWide\""]), ("", vec![]), ("  Wide  ", vec!["\"  \"", "idWide", "\"  \""]),
            ("Wide Snow Snow ok", vec!["idWide+idSnow+idSnow", "\" ok\""]), ("Snow", vec!["idSnow"]), ("Wide, Snow", vec!["\"Wide, \"", "idSnow"]), ("Wide a Snow", vec!["idWide", "\" a \"", "idSnow"]),
            ("مرحبا Wide دبي", vec!["\"مرحبا \"", "idWide", "\" دبي\""]),
        ] { assert_eq!(seen(&e, Platform::Twitch, text), expected, "{text}"); }
        assert_eq!(seen(&e, Platform::YouTube, "Wide Kappa"), ["\"Wide \"", "idKappa"], "a channel's emotes are its own");
    }

    #[test]
    fn the_platforms_own_emotes_are_where_they_say() {
        let mut e = emotes(&[("Wide", 96, false), ("Snow", 32, true)], &[]);
        let mut said = Said::new(Platform::Twitch);
        for (words, id) in [("  hi ", ""), ("Kappa", "25"), (" Snow Wide ", ""), ("Odd", "../x"), (" ", ""), ("LUL", "emotesv2_a1"), ("  ", "")] { if id.is_empty() { said.text(words) } else { said.emote(words, id) } }
        let (text, own) = said.end();
        assert_eq!(text, "hi Kappa Snow Wide Odd LUL");
        let c = Chat { emotes: own, ..chat(Platform::Twitch, &text) };
        let part = |e: &Emotes| e.pieces(&c).iter().map(|p| match p { Piece::Text(t) => format!("{t:?}"), Piece::Emotes(pile) => pile.iter().map(|e| e.files[0].rsplit('/').nth(if e.files[0].contains("jtvnw") { 3 } else { 1 }).unwrap()).collect::<Vec<_>>().join("+") }).collect::<Vec<_>>();
        assert_eq!(part(&e), ["\"hi \"", "25+idSnow", "\" \"", "idWide", "\" Odd \"", "emotesv2_a1"]);
        assert_eq!(e.wanted([c.clone()].iter()).len(), 4);
        e.arrive(Arrived::Picture { key: c.emotes[0].emote.files[0].clone(), scale: 1.0, picture: None }, false);
        assert_eq!(part(&e)[..2], ["\"hi Kappa \"", "idSnow"].map(String::from), "without its picture it is a word again");
        e.motion = Motion::Off;
        assert_eq!(part(&e), ["\"hi Kappa Snow Wide Odd LUL\""]);
    }

    #[test]
    fn only_plain_ids_become_addresses() {
        let file = |p, id| Emote::own(p, id).map(|e| e.files[1].clone());
        assert_eq!(file(Platform::Twitch, "25").as_deref(), Some("https://static-cdn.jtvnw.net/emoticons/v2/25/default/dark/2.0"));
        assert_eq!(file(Platform::YouTube, "ytc/a-B_9").as_deref(), Some("https://yt3.ggpht.com/ytc/a-B_9=w56-h56-c-k-nd-rp"));
        for bad in ["", "a b", "../x", "a?b", "a#b", "a%2e", "é", "a/../b", "a//b", "/a", "a/", "a@evil.example", "a\\b"] { for p in [Platform::Twitch, Platform::YouTube] { assert_eq!(file(p, bad), None, "{bad}"); } }
        assert_eq!((file(Platform::Twitch, "a/b"), file(Platform::YouTube, &"a".repeat(301))), (None, None));
    }

    #[test]
    fn gifs_are_read_and_a_frame_that_is_too_large_is_refused() {
        let mut file = Vec::new();
        {
            let mut to = image::codecs::gif::GifEncoder::new(&mut file);
            to.encode_frames([[255, 0, 0, 255], [0, 0, 255, 255]].map(|c| image::Frame::from_parts(solid(24, 18, c), 0, 0, image::Delay::from_numer_denom_ms(120, 1)))).unwrap();
        }
        let p = decode(&file, 28.0, 28.0, 1.0).unwrap();
        assert_eq!((p.frames.len(), p.length(), p.width, p.height), (2, 240, 24.0, 18.0), "not stretched and not enlarged");
        assert_eq!((&pixels(p.at(0).0).2[..4], &pixels(p.at(120).0).2[..4]), (&[255, 0, 0, 255][..], &[0, 0, 255, 255][..]));
        assert!(decode(&file[..30], 28.0, 28.0, 1.0).is_none());
        // The size of the whole picture, and then of the first frame alone.
        let mut large = file.clone();
        large[6..10].copy_from_slice(&[0xff; 4]);
        assert!(decode(&large, 28.0, 28.0, 1.0).is_none());
        let start = file.windows(10).position(|w| w == [0x2c, 0, 0, 0, 0, 24, 0, 18, 0, w[9]]).unwrap();
        file[start + 5..start + 9].copy_from_slice(&[0xff; 4]);
        assert!(decode(&file, 28.0, 28.0, 1.0).is_none());
    }

    #[test]
    fn a_channel_goes_before_everywhere_and_each_tab_keeps_its_own() {
        let mut e = emotes(&[("Same", 64, false)], &[("Same", 32, false)]);
        let width = |e: &Emotes| e.find(Platform::Twitch, "Same").map(|e| e.width);
        assert_eq!(width(&e), Some(64.0));
        // Another tab, whose channel has no list yet.
        e.add(Platform::Twitch, "2");
        e.show(["2".into(), String::new()]);
        assert_eq!(width(&e), Some(32.0));
        // A list for a channel that no tab has is dropped.
        e.arrive(Arrived::List { of: Some((Platform::Twitch, "3".into())), list: listed(&seven_list(&[("Same", 96, false)])) }, false);
        e.show(["3".into(), String::new()]);
        assert_eq!(width(&e), Some(32.0));
        // Back in the first tab, its list is still there.
        e.show(["1".into(), String::new()]);
        assert_eq!(width(&e), Some(64.0));
        e.keep_only(&[(Platform::Twitch, "2".into())]);
        assert_eq!(width(&e), Some(32.0), "a closed tab's channel is forgotten");
    }

    #[test]
    fn the_lists_are_read_and_odd_entries_are_left_out() {
        let names = |found: Vec<(&str, Emote)>| found.into_iter().map(|(n, e)| (n.to_owned(), e.files[1].clone(), e.width, e.height, e.over)).collect::<Vec<_>>();
        let seven = names(seven(&json!({ "emote_set": { "emotes": [
            { "id": "01A", "name": "Tall", "flags": 0, "data": { "flags": 256, "host": { "url": "//evil.example", "files": [{ "name": "1x.webp", "width": 32, "height": 64 }] } } },
            { "id": "../../x", "name": "Bad", "data": { "host": { "files": [{ "name": "1x.webp", "width": 32, "height": 32 }] } } },
            { "id": "01B", "name": "NoFiles" }, { "id": "01C", "name": "Flat", "data": { "host": { "files": [{ "name": "1x.webp", "width": 32, "height": 0 }] } } }, null] } })));
        assert_eq!(seven, [("Tall".into(), "https://cdn.7tv.app/emote/01A/2x.webp".into(), 16.0, 32.0, true)]);
        let better = names(better(&json!({ "channelEmotes": [{ "id": "b1", "code": "Plain" }], "sharedEmotes": [{ "id": "b2", "code": "TopHat", "width": 400, "height": 28 }, { "id": "b3", "code": "w!", "modifier": true }] })));
        assert_eq!(better, [("Plain".into(), "https://cdn.betterttv.net/emote/b1/2x.webp".into(), 28.0, 28.0, false), ("TopHat".into(), "https://cdn.betterttv.net/emote/b2/2x.webp".into(), 128.0, 9.0, true)]);
        let franker = names(franker(&json!({ "default_sets": [3], "sets": { "3": { "id": 3, "emoticons": [{ "id": 9, "name": "Still", "width": 33, "height": 30, "animated": null }, { "id": 10, "name": "Moves", "width": 20, "height": 20, "animated": { "1": "x" } }, { "id": 11, "name": "ffzX", "modifier": true }] },
            "4": { "id": 4, "emoticons": [{ "id": 12, "name": "NotForAll", "width": 20, "height": 20 }] } } })));
        assert_eq!(franker, [("Still".into(), "https://cdn.frankerfacez.com/emote/9/2".into(), 33.0, 30.0, false), ("Moves".into(), "https://cdn.frankerfacez.com/emote/10/animated/2".into(), 20.0, 20.0, false)]);
    }

    #[test]
    fn frames_follow_the_clock() {
        let colors = [[10, 0, 0, 255], [20, 0, 0, 255], [30, 0, 0, 255], [40, 0, 0, 255]];
        // The second one is over before the first has been on for long enough, so it is left out.
        let p = keep(colors.into_iter().zip([20, 20, 100, 50]).map(|(c, ms)| (solid(4, 4, c), ms)), 4.0, 4.0, 1.0).unwrap();
        let red = |ms| { let (handle, left) = p.at(ms); (pixels(handle).2[0], left) };
        assert_eq!((red(0), red(49), red(50)), ((10, 50), (10, 1), (30, 90)));
        assert_eq!((red(139), red(140), red(189), red(190)), ((30, 1), (40, 50), (40, 1), (10, 50)), "and then from the start");
        assert_eq!(p.bytes, 3 * 4 * 4 * 4);
        assert!(p.is_moving() && !keep(std::iter::once((solid(4, 4, [0; 4]), 0)), 4.0, 4.0, 1.0).unwrap().is_moving());
    }

    #[test]
    fn shrinking_averages_and_leaves_no_dark_edges() {
        let mut image = solid(4, 2, [200, 100, 50, 255]);
        for y in 0..2 { image.put_pixel(1, y, Rgba([0, 0, 0, 0])); }
        assert_eq!(shrink(&image, 2, 1), [200, 100, 50, 128, 200, 100, 50, 255]);
        assert_eq!(shrink(&solid(64, 64, [9, 8, 7, 255]), 48, 48), solid(48, 48, [9, 8, 7, 255]).into_raw());
        assert_eq!(shrink(&solid(3, 3, [0; 4]), 2, 2), [0; 16]);
    }

    #[test]
    fn pictures_are_read_at_the_size_of_the_screen_and_bad_ones_are_refused() {
        let file = png(&solid(66, 60, [1, 2, 3, 255]));
        let p = decode(&file, 33.0, 30.0, 1.5).unwrap();
        assert_eq!((pixels(p.first()).0, pixels(p.first()).1, p.width, p.height), (50, 45, 50.0 / 1.5, 30.0));
        assert!(decode(&png(&solid(600, 10, [0; 4])), 32.0, 1.0, 1.0).is_none(), "larger than any emote");
        for bad in [&b""[..], b"RIFF", b"RIFF\x10\0\0\0WEBPVP8L\xff\xff\xff\xff\xff\xff\xff\xff", b"<html>", &file[..60]] { assert!(decode(bad, 32.0, 32.0, 1.0).is_none()); }
    }

    #[test]
    fn each_picture_is_asked_for_once_and_a_missing_one_goes_back_to_its_word() {
        let mut e = emotes(&[("Wide", 96, false)], &[]);
        let chat = [chat(Platform::Twitch, "Wide Wide")];
        let wanted = e.wanted(chat.iter());
        assert_eq!(wanted.iter().map(|w| (w.url.as_str(), w.width)).collect::<Vec<_>>(), [("https://cdn.7tv.app/emote/idWide/1x.webp", 96.0)]);
        assert!(e.wanted(chat.iter()).is_empty());
        let mut order = emotes(&[("Old", 32, false), ("New", 32, false)], &[]);
        let said = ["Old", "New Old"].map(|text| Chat { text: text.into(), ..chat[0].clone() });
        assert_eq!(order.wanted(said.iter()).iter().map(|w| &w.key[..33]).collect::<Vec<_>>(), ["https://cdn.7tv.app/emote/idNew/1x", "https://cdn.7tv.app/emote/idOld/1x"].map(|k| &k[..33]), "the newest message first");
        let key = wanted[0].key.clone();
        e.arrive(Arrived::Picture { key: key.clone(), scale: 1.0, picture: None }, true);
        assert_eq!(seen(&e, Platform::Twitch, "Wide"), ["idWide"], "not while the rows hold still");
        e.catch_up();
        assert_eq!(seen(&e, Platform::Twitch, "Wide"), ["\"Wide\""]);
        // A sharper screen needs other pictures, and one for the old screen comes too late.
        e.rescale(2.0);
        assert_eq!(e.wanted(chat.iter())[0].url, "https://cdn.7tv.app/emote/idWide/2x.webp");
        e.arrive(Arrived::Picture { key, scale: 1.0, picture: Some(moving(96.0, 32.0)) }, false);
        assert!(e.picture(e.find(Platform::Twitch, "Wide").unwrap()).is_none());
    }

    #[test]
    fn lists_are_asked_for_once_and_again_after_trouble() {
        let mut e = Emotes::new(Motion::Off);
        assert!(e.due().is_empty(), "no channel, nothing to ask");
        e.add(Platform::Twitch, "1");
        e.show(["1".into(), String::new()]);
        assert!(e.due().is_empty(), "nobody is contacted while emotes are off");
        e.motion = Motion::Still;
        let twitch = Some((Platform::Twitch, "1".to_owned()));
        assert_eq!(e.due(), [twitch.clone(), None]);
        assert!(e.due().is_empty());
        e.arrive(Arrived::List { of: twitch.clone(), list: listed(&seven_list(&[("Wide", 96, false)])) }, false);
        let soon = Instant::now() + ASK_AGAIN;
        assert!(e.channels[&(Platform::Twitch, "1".into())].next.unwrap() > soon);
        e.arrive(Arrived::List { of: twitch, list: Loaded { trouble: vec!["7TV"], ..Loaded::default() } }, false);
        assert!(e.channels[&(Platform::Twitch, "1".into())].next.unwrap() <= soon + Duration::from_secs(1) && e.due().is_empty());
        assert_eq!((e.trouble(), seen(&e, Platform::Twitch, "Wide")), (vec!["7TV"], vec!["idWide".into()]), "what was known stays");
    }

    #[test]
    fn memory_is_limited() {
        let names: Vec<String> = (0..4000).map(|n| format!("e{n}")).collect();
        let mut e = emotes(&names.iter().map(|n| (n.as_str(), 128, false)).collect::<Vec<_>>(), &[]);
        let chat = [chat(Platform::Twitch, &names.join(" "))];
        for w in e.wanted(chat.iter()) { e.arrive(Arrived::Picture { key: w.key, scale: 1.0, picture: Some(moving(128.0, 32.0)) }, false); }
        let still = e.pictures.values().filter(|p| matches!(p, Shown::Ready(p) if !p.is_moving())).count();
        assert!(still > 0 && e.memory() <= MOST_MEMORY + 4000 * 128 * 32 * 4, "{still} stand still, {} bytes", e.memory());
        assert!(e.wanted([].iter()).is_empty());
        assert_eq!(e.memory(), 0, "what is no longer on screen goes");
    }

    /// One of each kind: an old one, a smaller one, one that moves, and one of the faces that work in every YouTube chat.
    #[tokio::test]
    #[ignore = "uses the internet"]
    async fn real_own_emotes() {
        let http = crate::auth::client();
        let of = |p, id: &str| Emote::own(p, id).unwrap();
        for (e, moves) in [(of(Platform::Twitch, "25"), false), (of(Platform::Twitch, "1"), false), (of(Platform::Twitch, "emotesv2_dcd06b30a5c24f6eb871e8f5edbd44f7"), true),
            (of(Platform::YouTube, "zdcOC1SMmyXJOAddl9DYeEFN9YYcn5mHemJCdRFQMtDuS0V-IyE-5YjNUL1tduX1zs17tQ"), false)] {
            for (scale, url) in [1.0, 2.0].into_iter().zip(&e.files) {
                let wanted = Wanted { key: url.clone(), url: url.clone(), width: e.width, height: e.height, scale };
                let Arrived::Picture { picture: Some(p), .. } = fetch(http.clone(), wanted).await else { panic!("no picture at {url}") };
                println!("{}x{}, {} frames, {} bytes: {url}", p.width, p.height, p.frames.len(), p.bytes);
                assert!(p.is_moving() == moves && p.width <= 28.0 && p.height <= 28.0 && p.width.max(p.height) >= 24.0);
            }
        }
    }

    /// Reads the real lists and one picture of each kind.
    #[tokio::test]
    #[ignore = "uses the internet"]
    async fn real_emotes() {
        let http = crate::auth::client();
        let list = load(http.clone(), SITES.map(Into::into), None).await;
        assert_eq!(list.trouble, [""; 0]);
        for (site, least) in [("7tv", 20), ("betterttv", 40), ("frankerfacez", 8)] {
            let of: Vec<_> = list.set.values().filter(|e| e.files[0].contains(site)).collect();
            assert!(of.len() >= least, "{site} has {}", of.len());
        }
        let wanted = list.set.iter().map(|(name, e)| (name, Wanted { key: name.clone(), url: e.files[1].clone(), width: e.width, height: e.height, scale: 2.0 }));
        let (mut bytes, mut moving, mut missing) = (0, 0, Vec::new());
        for arrived in join_all(wanted.map(|(_, w)| fetch(http.clone(), w))).await {
            if let Arrived::Picture { key, picture, .. } = arrived { match picture { Some(p) => { bytes += p.bytes; moving += usize::from(p.is_moving()); assert!(p.width <= 128.0 && p.height <= 32.5); } None => missing.push(key) } }
        }
        println!("{} emotes, {moving} moving, {bytes} bytes, missing: {missing:?}", list.set.len());
        assert_eq!(missing, [""; 0]);
    }
}
