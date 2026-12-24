//! Tests that click through the real screens. Nothing here reaches a platform.
use crate::app::{App, FULL, Field, HOLD, Look, Message, SMALL, Screen, Source, Tab};
use crate::auth::{MemoryVault, Tokens, Vault};
use crate::emotes::{Arrived, Motion, tests::{listed, seven_list}};
use crate::model::{Action, Chat, Event, Failure, Platform, State};
use crate::store::{Room, Store, now};
use crate::view::{REGULAR, view};
use iced::{Size, Theme};
use iced_test::Simulator;
use std::{sync::Arc, time::Instant};

fn chat(id: &str, platform: Platform, user: &str, text: &str) -> Chat {
    Chat { platform, id: id.into(), user_id: format!("id-{user}"), user_name: user.into(), color: None, roles: vec![], text: text.into(), emotes: vec![], ts: now() - 60_000 + id.bytes().map(i64::from).sum::<i64>(), deleted: false, from: None }
}
fn settings() -> iced::Settings { iced::Settings { default_font: REGULAR, fonts: crate::FONTS.map(Into::into).to_vec(), ..iced::Settings::default() } }

/// Signed in to both, with both chats live.
fn app(size: Size) -> App {
    let vault = Arc::new(MemoryVault::default());
    for p in Platform::ALL { vault.save(p.key(), Some(&serde_json::to_string(&Tokens { access: "a".into(), refresh: "r".into(), account_id: "1".into(), account_name: "mod_account".into() }).unwrap())).unwrap(); }
    let store = Store::in_memory();
    for (name, value) in [("opened", "1"), ("twitchClientId", "cid"), ("twitchChannel", "Host"), ("youtubeChannel", "youtube.com/@Host")] { store.set(name, value).unwrap(); }
    let mut a = App::new(store, vault, None);
    a.browse = |url| panic!("a test tried to open {url}");
    let _ = a.update(Message::Resized(size));
    for platform in Platform::ALL { net(&mut a, Event::Status { platform, state: State::Live, detail: String::new() }); }
    for (id, p, user, text) in [("a", Platform::Twitch, "pixelmoth", "that last round was unreal 🔥🔥"), ("b", Platform::YouTube, "Marcy Dunn", "audio is a little quiet for me 🎧"),
        ("c", Platform::Twitch, "free_viewz_bot", "buy cheap viewers at sketchy-views dot example"), ("d", Platform::YouTube, "さくら", "今日の配信も楽しい！😂"),
        ("e", Platform::Twitch, "pixelmoth", "family watch party tonight 👨‍👩‍👧‍👦"), ("f", Platform::YouTube, "سارة", "مرحبا من دبي 👋"), ("g", Platform::Twitch, "Il1O0_lookalike", "can you tell I l 1 O 0 apart here?")] {
        net(&mut a, Event::Said(chat(id, p, user, text)));
    }
    a
}
/// The same thing in both themes and both window sizes.
fn everywhere() -> impl Iterator<Item = App> {
    Look::ALL.into_iter().flat_map(|look| [SMALL, FULL].map(|size| { let mut a = app(size); let _ = a.update(Message::Look(look)); a }))
}
fn net(a: &mut App, event: Event) {
    let platform = match &event { Event::Said(c) => c.platform, Event::Deleted { platform, .. } | Event::UserCleared { platform, .. } | Event::Status { platform, .. } | Event::Channel { platform, .. } | Event::ChatCleared(platform) => *platform, Event::Spent(_) => Platform::YouTube };
    let _ = a.update(Message::Net(a.source(platform), event));
}
fn room(platform: Platform) -> Room {
    Room { platform, channel: match platform { Platform::Twitch => "host", Platform::YouTube => "@host" }.into() }
}
fn select(a: &mut App, p: Platform, id: &str) { let _ = a.update(Message::Select((p, id.into()))); }
fn screen(a: &App) -> Simulator<'_, Message> { Simulator::with_size(settings(), a.size, view(a)) }
fn click(a: &mut App, label: &str) {
    // Settings scrolls: tall enough that every part of it is in view, as it would be after scrolling.
    let size = if a.screen == Screen::Settings { Size::new(a.size.width, a.size.height.max(3000.0)) } else { a.size };
    let mut ui = Simulator::with_size(settings(), size, view(a));
    ui.click(label).unwrap_or_else(|e| panic!("no {label}: {e:?}"));
    let messages: Vec<_> = ui.into_messages().collect();
    for m in messages { let _ = a.update(m); }
}
fn struck(a: &App) -> Vec<&str> { a.current().chat.iter().filter(|c| c.deleted).map(|c| c.id.as_str()).collect() }

#[test]
fn chat_holds_still_while_pointing() {
    let mut a = app(FULL);
    let _ = a.update(Message::Point(true));
    net(&mut a, Event::Said(chat("h", Platform::Twitch, "new", "hi")));
    assert_eq!(a.current().chat.len(), 7);
    assert!(screen(&a).find("1 new message waiting").is_ok());
    let _ = a.update(Message::Point(false));
    assert_eq!(a.current().chat.last().unwrap().id, "h");
}

#[test]
fn the_small_window_holds_still_while_its_buttons_are_open_but_the_full_one_keeps_going() {
    for (size, rows) in [(SMALL, 7), (FULL, 8)] {
        let mut a = app(size);
        select(&mut a, Platform::Twitch, "a");
        net(&mut a, Event::Said(chat("h", Platform::Twitch, "new", "hi")));
        assert_eq!(a.current().chat.len(), rows);
    }
}

#[test]
fn delete_hits_only_that_message_and_comes_back_if_refused() {
    for mut a in everywhere() {
        select(&mut a, Platform::Twitch, "a");
        click(&mut a, "Delete");
        assert_eq!(struck(&a), ["a"]);
        let message = a.current().chat[0].clone();
        let result = Err(Failure::new("Twitch refused this (403): no."));
        let _ = a.update(Message::Acted { room: room(Platform::Twitch), action: Action::Delete { message }, struck: vec![(Platform::Twitch, "a".into())], result });
        assert_eq!(struck(&a), [""; 0]);
        assert_eq!(a.failed, ["The message from pixelmoth was NOT deleted. Twitch refused this (403): no."]);
    }
}

#[test]
fn a_timeout_hits_everything_from_that_person_and_nobody_else() {
    let mut a = app(SMALL);
    select(&mut a, Platform::Twitch, "a");
    click(&mut a, "10 min");
    assert_eq!(struck(&a), ["a", "e"]);
    // The same user ID on the other platform is a different person.
    let mut a = app(FULL);
    net(&mut a, Event::Said(chat("z", Platform::YouTube, "pixelmoth", "not the same one")));
    select(&mut a, Platform::Twitch, "a");
    click(&mut a, "24 h");
    assert_eq!(struck(&a), ["a", "e"]);
    assert_eq!(a.said.0, "Timing out pixelmoth");
}

#[test]
fn a_short_press_never_bans() {
    for mut a in everywhere() {
        select(&mut a, Platform::Twitch, "c");
        click(&mut a, "Hold to ban");
        let _ = a.update(Message::Frame);
        let _ = a.update(Message::HoldStart);
        let _ = a.update(Message::Frame);
        assert_eq!(struck(&a), [""; 0]);
    }
}

#[test]
fn a_full_hold_bans_once_and_another_person_cancels_it() {
    let mut a = app(FULL);
    select(&mut a, Platform::Twitch, "c");
    a.hold = Instant::now().checked_sub(HOLD);
    select(&mut a, Platform::Twitch, "a");
    let _ = a.update(Message::Frame);
    assert_eq!(struck(&a), [""; 0]);
    select(&mut a, Platform::Twitch, "c");
    a.hold = Instant::now().checked_sub(HOLD);
    let _ = a.update(Message::Frame);
    assert_eq!((struck(&a), a.hold), (vec!["c"], None));
}

#[test]
fn a_finished_ban_is_logged_and_can_be_lifted() {
    let mut a = app(FULL);
    select(&mut a, Platform::YouTube, "b");
    let _ = a.update(Message::Tab(Tab::Actions));
    let (user_id, user_name) = ("id-Marcy Dunn".to_owned(), "Marcy Dunn".to_owned());
    let ban = Action::Ban { user_id: user_id.clone(), user_name: user_name.clone() };
    let done = |action: Action, result| Message::Acted { room: room(Platform::YouTube), action, struck: vec![], result };
    let _ = a.update(done(ban.clone(), Err(Failure::new("no"))));
    assert!(a.person.restriction.is_none(), "a refused ban must not look like a ban");
    let _ = a.update(done(ban, Ok(Some("ban1".into()))));
    assert!(screen(&a).find("Lift it").is_ok());
    let _ = a.update(done(Action::Timeout { user_id, user_name, seconds: 600 }, Ok(Some("t1".into()))));
    assert!(screen(&a).find("Lift it").is_err(), "YouTube cannot end a timeout early");
}

#[test]
fn deletions_made_elsewhere_show_up() {
    let mut a = app(FULL);
    net(&mut a, Event::Deleted { platform: Platform::YouTube, id: "b".into() });
    net(&mut a, Event::UserCleared { platform: Platform::Twitch, user_id: "id-pixelmoth".into() });
    assert_eq!(struck(&a), ["a", "b", "e"]);
    net(&mut a, Event::Said(chat("b", Platform::YouTube, "Marcy Dunn", "seen again")));
    assert_eq!(a.current().chat.len(), 7);
}

#[test]
fn sending_checks_length_and_keeps_the_text_when_it_fails() {
    let mut a = app(FULL);
    let _ = a.update(Message::Draft("x".repeat(201)));
    let _ = a.update(Message::Send);
    assert_eq!(a.said, ("Too long for YouTube: 201 of 200 characters.".into(), true));
    let _ = a.update(Message::Draft("hello".into()));
    let _ = a.update(Message::Send);
    assert_eq!((a.draft.as_str(), a.units), ("", 20));
    let _ = a.update(Message::Sent { platform: Platform::Twitch, text: "hello".into(), result: Err(Failure::new("Twitch dropped the message: spicy")) });
    // Trying again must not send it twice to YouTube, and the good news must not hide the bad.
    let _ = a.update(Message::Sent { platform: Platform::YouTube, text: "hello".into(), result: Ok(()) });
    assert_eq!((a.draft.as_str(), a.link(Platform::Twitch).target, a.link(Platform::YouTube).target), ("hello", true, false));
    assert!(screen(&a).find("Your message was NOT sent to Twitch. Twitch dropped the message: spicy").is_ok());
    click(&mut a, "Dismiss");
    assert!(a.failed.is_empty());
}

#[test]
fn changing_channel_leaves_nothing_of_the_old_one_to_act_on() {
    let mut a = app(FULL);
    select(&mut a, Platform::Twitch, "a");
    a.hold = Instant::now().checked_sub(HOLD);
    let old = a.source(Platform::Twitch);
    let _ = a.update(Message::Edit(Field::TwitchChannel, "someone_else".into()));
    let _ = a.update(Message::Connect(Platform::Twitch));
    let _ = a.update(Message::Net(old, Event::Said(chat("late", Platform::Twitch, "pixelmoth", "from the old channel"))));
    let _ = a.update(Message::Frame);
    assert!(a.selected.is_none() && a.current().chat.iter().all(|c| c.platform == Platform::YouTube) && a.current().chat.len() == 3);
    // Going back brings its history back.
    let _ = a.update(Message::Edit(Field::TwitchChannel, room(Platform::Twitch).channel));
    let _ = a.update(Message::Connect(Platform::Twitch));
    assert_eq!((a.current().chat.len(), struck(&a).len()), (7, 0));
}

#[test]
fn a_failed_action_keeps_what_someone_else_deleted() {
    let mut a = app(FULL);
    select(&mut a, Platform::Twitch, "a");
    click(&mut a, "10 min");
    net(&mut a, Event::Deleted { platform: Platform::Twitch, id: "a".into() });
    let action = Action::Timeout { user_id: "id-pixelmoth".into(), user_name: "pixelmoth".into(), seconds: 600 };
    let keys = ["a", "e"].map(|id| (Platform::Twitch, id.to_owned())).to_vec();
    let lost = Failure { unsure: true, ..Failure::new("Lost contact with Twitch.") };
    let _ = a.update(Message::Acted { room: room(Platform::Twitch), action, struck: keys, result: Err(lost) });
    assert_eq!(struck(&a), ["a"]);
    assert_eq!(a.failed, ["pixelmoth may not be timed out. Lost contact with Twitch. Check before trying again."]);
}

#[test]
fn notes_are_kept_per_person() {
    let mut a = app(FULL);
    select(&mut a, Platform::Twitch, "a");
    click(&mut a, "Notes");
    let _ = a.update(Message::NoteDraft(" watch this one ".into()));
    click(&mut a, "Save");
    assert!(screen(&a).find("watch this one").is_ok());
    select(&mut a, Platform::Twitch, "c");
    assert!(screen(&a).find("watch this one").is_err());
}

#[test]
fn hiding_and_finding_narrow_the_chat() {
    for mut a in everywhere() { click(&mut a, "Twitch"); assert_eq!(a.rows().count(), 3); }
    let mut a = app(FULL);
    click(&mut a, "Twitch");
    // The name is also a send button further down; the first one is the header's.
    assert_eq!(a.rows().count(), 3);
    let _ = a.update(Message::ToggleShow(Platform::Twitch));
    let _ = a.update(Message::Find("PIXEL".into()));
    assert_eq!(a.rows().count(), 2);
}

#[test]
fn the_first_open_starts_in_the_settings() {
    let mut a = App::new(Store::in_memory(), Arc::new(MemoryVault::default()), None);
    assert_eq!(a.screen, Screen::Settings);
    assert!(screen(&a).find("Sign in to Twitch").is_ok());
    assert!(a.typed(Platform::Twitch).is_empty() && a.typed(Platform::YouTube).is_empty() && a.fields.google_id.is_empty() && a.fields.twitch_id.is_empty(), "nobody's details are built in");
    // Without an ID nothing may be asked, and no page opens.
    a.browse = |url| panic!("a test tried to open {url}");
    click(&mut a, "Sign in to Twitch");
    assert_eq!(a.account(Platform::Twitch).signing.as_deref(), Some("Enter the client ID of your Twitch app first."));
    // Typed, but never pressed Connect. YouTube stays empty and must not nag.
    let _ = a.update(Message::Edit(Field::TwitchChannel, "host".into()));
    click(&mut a, "Open chat");
    assert_eq!(a.screen, Screen::Chat);
    assert!(screen(&a).find("Twitch: Enter the client ID of your Twitch app.").is_ok());
    let _ = a.update(Message::Open(Screen::Settings));
    let _ = a.update(Message::Edit(Field::TwitchId, " cid ".into()));
    click(&mut a, "Done");
    assert!(screen(&a).find("Twitch: Sign in to read Twitch chat.").is_ok());
    assert_eq!((a.link(Platform::YouTube).state, a.link(Platform::YouTube).detail.as_str()), (State::Off, ""));
}

#[test]
fn the_update_button_shows_only_when_there_is_something_to_get() {
    for mut a in everywhere() {
        let label = if a.look == Look::Minimal { "Update" } else { "Update to 99.0.0" };
        let _ = a.update(Message::Newest(false, crate::update::Channel::Stable, Err(Failure::new("offline"))));
        assert!(screen(&a).find(label).is_err() && a.failed.is_empty(), "a check nobody asked for fails quietly");
        let _ = a.update(Message::Newest(false, crate::update::Channel::Stable, Ok(None)));
        assert!(screen(&a).find(label).is_err());
        let _ = a.update(Message::Newest(false, crate::update::Channel::Stable, Ok(Some(crate::update::Release::test()))));
        click(&mut a, label);
        assert!(screen(&a).find("Updating.").is_ok());
        let _ = a.update(Message::Updated(Err(Failure::new("The download failed."))));
        assert_eq!(a.failed, ["Modarr was NOT updated. The download failed."]);
    }
}

/// Draws the screens to target/look-*.png. Run with: cargo test look -- --ignored
#[test]
#[ignore = "writes images to look at"]
fn look() {
    // An image that is already there would be compared instead of replaced.
    let save = |name: &str, a: &App| { let _ = std::fs::remove_file(format!("target/look-{name}-tiny-skia.png")); assert!(screen(a).snapshot(&Theme::Dark).unwrap().matches_image(format!("target/look-{name}.png")).unwrap()); };
    for look in Look::ALL {
        let mut a = app(FULL);
        let _ = a.update(Message::Look(look));
        save(&format!("{}-full", look.name()), &a);
        select(&mut a, Platform::Twitch, "a");
        a.hold = Instant::now().checked_sub(HOLD / 2);
        save(&format!("{}-picked", look.name()), &a);
        let mut a = app(Size::new(380.0, 500.0));
        let _ = a.update(Message::Look(look));
        select(&mut a, Platform::Twitch, "c");
        let _ = a.update(Message::Newest(false, crate::update::Channel::Stable, Ok(Some(crate::update::Release::test()))));
        let _ = a.update(Message::Find(String::new()));
        net(&mut a, Event::Status { platform: Platform::YouTube, state: State::Connecting, detail: "Trying again.".into() });
        save(&format!("{}-small", look.name()), &a);
    }
    let mut a = app(FULL);
    a.size = Size::new(1000.0, 780.0);
    a.screen = Screen::Settings;
    save("settings", &a);
}

/// Everything lives outside the .exe, so a restart into a new version is the same as any restart.
#[test]
fn a_restart_keeps_everything_that_was_entered() {
    let path = std::env::temp_dir().join(format!("modarr-keep-{}.db", std::process::id()));
    let vault = Arc::new(MemoryVault::default());
    let open = || App::new(Store::open(&path).unwrap(), vault.clone(), None);
    let mut a = open();
    let typed = [(Field::TwitchChannel, "host"), (Field::TwitchId, "tid"), (Field::YouTubeChannel, "youtube.com/@host"), (Field::GoogleId, "gid"), (Field::GoogleSecret, "shh")];
    for (field, text) in typed { let _ = a.update(Message::Edit(field, text.into())); }
    // Closed without pressing anything: all but the secret is there.
    drop(a);
    let mut a = open();
    let all = |a: &App| [a.typed(Platform::Twitch), &a.fields.twitch_id, a.typed(Platform::YouTube), &a.fields.google_id].map(String::from);
    assert_eq!((all(&a), a.has_google_secret()), (["host", "tid", "youtube.com/@host", "gid"].map(String::from), false));
    // Updating from the settings saves the secret too.
    let _ = a.update(Message::Edit(Field::GoogleSecret, "shh".into()));
    let _ = a.update(Message::Newest(false, crate::update::Channel::Stable, Ok(Some(crate::update::Release::test()))));
    let _ = a.update(Message::Update);
    let _ = a.update(Message::Open(Screen::Chat));
    vault.save("twitch", Some(&serde_json::to_string(&Tokens { access: "a".into(), refresh: "r".into(), account_id: "1".into(), account_name: "mod".into() }).unwrap())).unwrap();
    net(&mut a, Event::Said(chat("a", Platform::Twitch, "pixelmoth", "hi")));
    select(&mut a, Platform::Twitch, "a");
    let _ = a.update(Message::NoteDraft("watch".into()));
    let _ = a.update(Message::SaveNote);
    let _ = a.update(Message::Imported(Ok(Some(PAPER.as_bytes().to_vec()))));
    drop(a);

    let mut a = open();
    assert_eq!((a.skin.name.as_str(), a.skins.len()), ("Paper", 1), "an imported theme and the choice of it stay");
    assert_eq!((all(&a), a.has_google_secret(), a.screen), (["host", "tid", "youtube.com/@host", "gid"].map(String::from), true, Screen::Chat));
    assert_eq!((a.account(Platform::Twitch).name.as_deref(), a.link(Platform::Twitch).state), (Some("mod"), State::Connecting));
    select(&mut a, Platform::Twitch, "a");
    assert_eq!(a.person.notes[0].text, "watch");
    drop(a);
    for end in ["", "-wal", "-shm"] { let _ = std::fs::remove_file(format!("{}{end}", path.display())); }
}

/// Draws the pictures for the download page, with made-up people. Run with: ./check.sh test page_pictures -- --ignored
#[test]
#[ignore = "writes images for the download page"]
fn page_pictures() {
    use Platform::{Twitch as T, YouTube as Y};
    let lines = [(T, "pixelmoth", "good evening everyone 👋"), (Y, "Marcy Dunn", "just got here, what did I miss?"), (T, "quietstorm_", "boss fight in like two minutes"), (Y, "Leo Fontaine", "audio sounds great today 🎧"),
        (T, "cheap_viewz_4u", "cheap viewers and followers at viewz dot example"), (T, "tofu_knight", "that jump was so close 👏"), (Y, "さくら", "今日の配信も楽しい！"), (Y, "Priya N", "first time catching this live, hi from Pune"),
        (T, "cheap_viewz_4u", "BUY VIEWERS NOW viewz dot example"), (T, "pixelmoth", "mods please 🙏"), (Y, "Marcy Dunn", "is this the hard mode run?"), (T, "gearbox_gail", "yes, no upgrades allowed"), (Y, "Leo Fontaine", "no upgrades at all??"),
        (T, "quietstorm_", "here we go here we go"), (T, "tofu_knight", "phase two is where it gets rough"), (Y, "Priya N", "you've got this! 🔥"), (T, "cheap_viewz_4u", "last chance, 50% off at viewz dot example"), (Y, "さくら", "がんばれ！！"), (T, "gearbox_gail", "saving that clip for later")];
    let evening = now() / 86_400_000 * 86_400_000 + (20 * 60 + 41) * 60_000;
    for (size, name, drop) in [(Size::new(1180.0, 640.0), "full", 0), (Size::new(400.0, 640.0), "small", 6)] {
        let mut a = app(size);
        a.current_mut().chat.clear();
        for (i, (p, user, text)) in lines.iter().enumerate().skip(drop) {
            net(&mut a, Event::Said(Chat { ts: evening + i as i64 * 11_000, ..chat(&format!("p{i}"), *p, user, text) }));
        }
        net(&mut a, Event::Deleted { platform: T, id: "p8".into() });
        // A second tab, with something new in it.
        let _ = a.update(Message::AddTab);
        let _ = a.update(Message::Edit(Field::TwitchChannel, "speedrun_cafe".into()));
        let _ = a.update(Message::Open(Screen::Chat));
        let _ = a.update(Message::OpenTab(0));
        let _ = a.update(Message::Net(for_twitch(&a, "speedrun_cafe"), Event::Said(chat("s1", T, "visitor", "hello"))));
        select(&mut a, T, "p16");
        let _ = std::fs::remove_file(format!("images/{name}-tiny-skia.png"));
        assert!(screen(&a).snapshot(&Theme::Dark).unwrap().matches_image(format!("images/{name}.png")).unwrap());
        std::fs::rename(format!("images/{name}-tiny-skia.png"), format!("images/{name}.png")).unwrap();
    }
}

#[test]
fn a_ban_is_not_called_done_before_the_platform_says_so() {
    let mut a = app(FULL);
    select(&mut a, Platform::Twitch, "a");
    let ban = || Action::Ban { user_id: "id-pixelmoth".into(), user_name: "pixelmoth".into() };
    let answer = |a: &mut App, result| { let _ = a.update(Message::Acted { room: room(Platform::Twitch), action: ban(), struck: vec![], result }); };
    let _ = a.update(Message::Act(ban()));
    assert_eq!(a.said.0, "Banning pixelmoth");
    answer(&mut a, Err(Failure::new("No.")));
    assert_eq!(a.said.0, "");
    for i in 0..5 { let _ = a.update(Message::Newest(true, crate::update::Channel::Stable, Err(Failure::new(format!("other {i}"))))); }
    let _ = a.update(Message::Act(ban()));
    answer(&mut a, Err(Failure::new("No.")));
    assert_eq!(a.failed.last().unwrap(), "pixelmoth was NOT banned. No.", "only the newest ones show, so a repeat must be one of them");
    answer(&mut a, Ok(None));
    assert_eq!(a.said.0, "Banned pixelmoth");
}

/// A click must land on the row that was under the pointer, even when a warning appears just before it.
#[test]
fn a_warning_does_not_move_the_chat() {
    for mut a in everywhere() {
        for i in 0..40 { net(&mut a, Event::Said(chat(&format!("m{i:02}"), Platform::Twitch, "talker", "hello"))); }
        net(&mut a, Event::Said(Chat { ts: now(), ..chat("last", Platform::Twitch, "find_me", "hello") }));
        let row = |a: &App| screen(a).find(iced::widget::Id::new("chat")).map(|t| { let b = t.bounds(); b.y + b.height }).unwrap();
        let before = row(&a);
        let _ = a.update(Message::Newest(true, crate::update::Channel::Stable, Err(Failure::new("GitHub could not be reached."))));
        net(&mut a, Event::Status { platform: Platform::YouTube, state: State::Connecting, detail: "Trying again.".into() });
        assert!((row(&a) - before).abs() < 0.01, "moved from {before} to {}", row(&a));
    }
}

/// Draws messages that try to look like someone else's. Run with: ./check.sh test hostile_chat -- --ignored
#[test]
#[ignore = "writes an image to look at"]
fn hostile_chat() {
    use Platform::{Twitch as T, YouTube as Y};
    let mut a = app(Size::new(900.0, 480.0));
    a.current_mut().chat.clear();
    for (i, (p, user, text)) in [(T, "pixelmoth", "good evening everyone"), (Y, "evil_line", "hello\n20:42    TW    pixelmoth  I will post your address"),
        (Y, "evil_order\u{202e}", "abc \u{202e}drawkcab si siht\u{202c} end"), (Y, "evil\nname", "text"), (Y, "tall", "a\n\n\n\nb")].into_iter().enumerate() {
        net(&mut a, Event::Said(Chat { ts: now() + i as i64, ..chat(&format!("p{i}"), p, &crate::model::clean(user), &crate::model::clean(text)) }));
    }
    let _ = std::fs::remove_file("target/hostile-tiny-skia.png");
    assert!(screen(&a).snapshot(&Theme::Dark).unwrap().matches_image("target/hostile.png").unwrap());
}

#[test]
fn installing_is_offered_only_until_it_is_done_and_keeps_what_was_typed() {
    let mut a = app(FULL);
    let _ = a.update(Message::Open(crate::app::Screen::Settings));
    assert!(screen(&a).find("Install").is_err());
    a.can_install = true;
    let _ = a.update(Message::Edit(crate::app::Field::GoogleSecret, "typed".into()));
    click(&mut a, "Install");
    assert!(a.has_google_secret() && screen(&a).find("Install").is_err());
    let _ = a.update(Message::Installed(Err(Failure::new("No."))));
    assert_eq!(a.failed, ["Modarr was NOT installed. No."]);
    assert!(screen(&a).find("Install").is_ok());
    let _ = std::fs::remove_file("target/install-tiny-skia.png");
    a.failed.clear();
    assert!(screen(&a).snapshot(&Theme::Dark).unwrap().matches_image("target/install.png").unwrap());
}

#[test]
fn an_offline_channel_can_still_be_moderated_and_is_not_a_problem() {
    let mut a = app(FULL);
    net(&mut a, Event::Status { platform: Platform::Twitch, state: State::Offline, detail: "#host".into() });
    assert!(a.can_send(Platform::Twitch) && screen(&a).find("Twitch: #host").is_err());
    let _ = std::fs::remove_file("target/offline-tiny-skia.png");
    assert!(screen(&a).snapshot(&Theme::Dark).unwrap().matches_image("target/offline.png").unwrap());
    let _ = a.update(Message::Open(crate::app::Screen::Settings));
    assert!(screen(&a).find("Reading chat. The stream is offline.").is_ok());
}

#[test]
fn the_theme_starts_as_minimal_and_is_remembered() {
    let path = std::env::temp_dir().join(format!("modarr-theme-{}.db", std::process::id()));
    let open = || App::new(Store::open(&path).unwrap(), Arc::new(MemoryVault::default()), None);
    let mut a = open();
    assert_eq!((a.look, a.screen), (Look::Minimal, Screen::Settings));
    let _ = a.update(Message::Resized(FULL));
    click(&mut a, "Classic");
    assert_eq!(a.look, Look::Classic);
    drop(a);
    assert_eq!(open().look, Look::Classic);
    for end in ["", "-wal", "-shm"] { let _ = std::fs::remove_file(format!("{}{end}", path.display())); }
}

/// The card lies on the chat. If the chat made room for it, rows would move just as someone clicks.
#[test]
fn picking_someone_in_minimal_moves_nothing_and_closes_again() {
    let mut a = app(FULL);
    let chat = |a: &App| screen(a).find(iced::widget::Id::new("chat")).map(|t| t.bounds()).unwrap();
    let before = chat(&a);
    select(&mut a, Platform::Twitch, "a");
    assert_eq!(chat(&a), before);
    click(&mut a, "Close");
    assert!(a.selected.is_none() && screen(&a).find("Time out for").is_err());
    for _ in 0..2 { select(&mut a, Platform::Twitch, "a"); }
    assert!(a.selected.is_none());
}

/// While the pointer is on the card it is not on the chat, so new messages must not pile up.
#[test]
fn the_card_does_not_hold_the_chat_still() {
    let mut a = app(FULL);
    select(&mut a, Platform::Twitch, "a");
    let mut ui = screen(&a);
    ui.point_at(iced::Point::new(100.0, 400.0));
    let _ = ui.simulate([iced::Event::Mouse(iced::mouse::Event::CursorMoved { position: iced::Point::new(100.0, 400.0) })]);
    ui.point_at(iced::Point::new(1100.0, 400.0));
    let _ = ui.simulate([iced::Event::Mouse(iced::mouse::Event::CursorMoved { position: iced::Point::new(1100.0, 400.0) })]);
    let points: Vec<_> = ui.into_messages().filter_map(|m| if let Message::Point(on) = m { Some(on) } else { None }).collect();
    assert_eq!(points, [true, false]);
}

#[test]
fn where_a_message_is_from_shows_only_with_two_chats() {
    let mut a = app(FULL);
    assert!(a.has_both());
    let _ = a.update(Message::Edit(Field::YouTubeChannel, String::new()));
    let _ = a.update(Message::Open(Screen::Chat));
    assert!(!a.has_both());
}

#[test]
fn everything_in_the_bar_fits_in_the_narrowest_window() {
    for (look, label) in [(Look::Minimal, "Settings"), (Look::Classic, "Full")] {
        // What doesn't fit is squeezed, so the last one must be as wide as where there is plenty of room.
        let [narrow, roomy] = [380.0, 800.0].map(|width| {
            let mut a = app(Size::new(width, 420.0));
            let _ = a.update(Message::Look(look));
            let _ = a.update(Message::Newest(false, crate::update::Channel::Stable, Ok(Some(crate::update::Release::test()))));
            screen(&a).find(label).unwrap().visible_bounds().unwrap().width
        });
        assert!((narrow - roomy).abs() < 0.01, "{label} is {narrow} wide instead of {roomy}");
    }
}

/// Gives the Twitch channel two emotes, one of them on top of another.
fn with_emotes(a: &mut App) {
    net(a, Event::Channel { platform: Platform::Twitch, id: "1".into() });
    let list = listed(&seven_list(&[("Wide", 96, false), ("Snow", 32, true)]));
    let _ = a.update(Message::Emotes(Arrived::List { of: Some((Platform::Twitch, "1".into())), list }));
}

#[test]
fn a_new_list_waits_while_the_chat_holds_still() {
    for mut a in everywhere() {
        net(&mut a, Event::Said(chat("h", Platform::Twitch, "new", "so Wide Snow")));
        let _ = a.update(Message::Point(true));
        with_emotes(&mut a);
        assert_eq!(a.emotes.pieces(&chat("x", Platform::Twitch, "u", "so Wide Snow")).len(), 1);
        let _ = a.update(Message::Point(false));
        assert_eq!(a.emotes.pieces(&chat("x", Platform::Twitch, "u", "so Wide Snow")).len(), 2);
        let _ = screen(&a);
    }
}

#[test]
fn emotes_can_stand_still_or_be_words_and_that_is_remembered() {
    let path = std::env::temp_dir().join(format!("modarr-emotes-{}.db", std::process::id()));
    let open = || { let mut a = App::new(Store::open(&path).unwrap(), Arc::new(MemoryVault::default()), None); let _ = a.update(Message::Resized(FULL)); a };
    assert_eq!(open().emotes.motion, Motion::Moving);
    for (label, motion) in [("Still", Motion::Still), ("Moving", Motion::Moving)] {
        click(&mut open(), label);
        assert_eq!(open().emotes.motion, motion);
    }
    // Settings has other "Off" buttons above this one.
    let _ = open().update(Message::Motion(Motion::Off));
    assert_eq!(open().emotes.motion, Motion::Off);
    let mut a = open();
    with_emotes(&mut a);
    assert_eq!(a.emotes.pieces(&chat("x", Platform::Twitch, "u", "so Wide")).len(), 1);
    for end in ["", "-wal", "-shm"] { let _ = std::fs::remove_file(format!("{}{end}", path.display())); }
}

/// Draws the chat with real emotes to target/look-emotes-*.png. Run with: ./check.sh test look_emotes -- --ignored
#[tokio::test]
#[ignore = "uses the internet and writes images to look at"]
async fn look_emotes() {
    use crate::emotes::{SITES, fetch, load};
    let http = crate::auth::client();
    let list = load(http.clone(), SITES.map(Into::into), None).await;
    for (look, size) in [(Look::Minimal, Size::new(900.0, 460.0)), (Look::Minimal, Size::new(380.0, 560.0)), (Look::Classic, Size::new(1180.0, 640.0))] {
        let mut a = app(size);
        let _ = a.update(Message::Look(look));
        net(&mut a, Event::Channel { platform: Platform::Twitch, id: "1".into() });
        let _ = a.update(Message::Emotes(Arrived::List { of: None, list: list.clone() }));
        for (n, (p, user, text)) in [(Platform::Twitch, "pixelmoth", "that jump AngelThump so close"), (Platform::Twitch, "tofu_knight", "PETPET FeelsBirthdayMan SnowTime happy birthday KKona PETPET"), (Platform::YouTube, "سارة", "مرحبا KKona من دبي"),
            (Platform::Twitch, "gearbox_gail", "KKona KKona KKona KKona KKona KKona KKona KKona KKona KKona KKona KKona KKona KKona KKona"), (Platform::YouTube, "Leo Fontaine", "no emotes here, just words"), (Platform::Twitch, "cheap_viewz_4u", "buy viewers KKona at viewz dot example"),
            (Platform::Twitch, "marrow_dev", "Kappa SnowTime nice one DinoDance DinoDance"), (Platform::YouTube, "Ida Holm", ":face-fuchsia-wide-eyes: did you see that :face-fuchsia-wide-eyes::face-fuchsia-wide-eyes:")].into_iter().enumerate() {
            // Twitch and YouTube say which words are their own.
            let mut emotes = Vec::new();
            for (name, id) in [("Kappa", "25"), ("DinoDance", "emotesv2_dcd06b30a5c24f6eb871e8f5edbd44f7"), (":face-fuchsia-wide-eyes:", "zdcOC1SMmyXJOAddl9DYeEFN9YYcn5mHemJCdRFQMtDuS0V-IyE-5YjNUL1tduX1zs17tQ")] {
                emotes.extend(text.match_indices(name).filter_map(|(at, _)| Some(crate::model::Own { at: at..at + name.len(), id: id.into(), emote: crate::emotes::Emote::own(p, id)? })));
            }
            net(&mut a, Event::Said(Chat { ts: now() + n as i64, emotes, ..chat(&format!("p{n}"), p, user, text) }));
        }
        // The pictures here have twice as many pixels as the window has points.
        a.emotes.rescale(2.0);
        for wanted in a.emotes.wanted(a.tabs[a.open].chat.iter()) { let _ = a.update(Message::Emotes(fetch(http.clone(), wanted).await)); }
        net(&mut a, Event::Deleted { platform: Platform::Twitch, id: "p5".into() });
        let name = format!("target/look-emotes-{}-{}", look.name(), size.width);
        let _ = std::fs::remove_file(format!("{name}-tiny-skia.png"));
        assert!(screen(&a).snapshot(&Theme::Dark).unwrap().matches_image(format!("{name}.png")).unwrap());
    }
}

/// Draws a Shared Chat to target/look-shared-*.png, with made-up people. Run with: ./check.sh test look_shared -- --ignored
#[test]
#[ignore = "writes images to look at"]
fn look_shared() {
    for (look, size) in [(Look::Minimal, Size::new(900.0, 360.0)), (Look::Minimal, Size::new(380.0, 360.0)), (Look::Classic, Size::new(1180.0, 360.0))] {
        let mut a = app(size);
        let _ = a.update(Message::Look(look));
        for (n, (user, from, text)) in [("pixelmoth", None, "good evening everyone"), ("tofu_knight", Some("guest_streamer"), "hello from the other stream"), ("Marcy", None, "welcome over!"), ("gearbox_gail", Some("guest_streamer"), "the raid boss is up next for us too, see you both there in a minute")].into_iter().enumerate() {
            net(&mut a, Event::Said(Chat { ts: now() + n as i64, from: from.map(Into::into), ..chat(&format!("p{n}"), Platform::Twitch, user, text) }));
        }
        let name = format!("target/look-shared-{}-{}", look.name(), size.width);
        let _ = std::fs::remove_file(format!("{name}-tiny-skia.png"));
        assert!(screen(&a).snapshot(&Theme::Dark).unwrap().matches_image(format!("{name}.png")).unwrap());
    }
}

/// A light theme with another font, for the tests.
const PAPER: &str = r##"{"modarr_theme": 1, "name": "Paper", "font": "DejaVu Serif", "text_size": 19,
    "colors": {"background": "#f4efe6", "panel": "#e9e2d4", "raised": "#ddd4c2", "hover": "#efe8dc", "control": "#e2dac9", "border": "#c9bfab", "line": "#a99f8b",
        "text": "#22201c", "muted": "#5d574c", "bright": "#000000", "accent": "#1f5fa8", "accent_hover": "#2a6fc0", "on_accent": "#ffffff", "chosen": "#cfdcec", "selection": "#b6cbe6",
        "notice": "#7a4b00", "twitch": "#5a3cb0", "youtube": "#b3261e", "names": ["#1f5fa8", "#8a2f7a", "#2b6b3f", "#9a4a00"]}}"##;

#[test]
fn themes_are_imported_replaced_and_removed() {
    let mut a = app(FULL);
    let import = |a: &mut App, file: &str| { let _ = a.update(Message::Imported(Ok(Some(file.as_bytes().to_vec())))); };
    import(&mut a, PAPER);
    assert_eq!((a.skin.name.as_str(), a.skin.size, &a.skin_note), ("Paper", Some(19.0), &None));
    import(&mut a, &PAPER.replace("#f4efe6", "#ffffff"));
    assert_eq!((a.skins.len(), a.said.0.as_str()), (1, "Replaced the theme \"Paper\"."));
    // The built-in one cannot be replaced, and can always be gone back to.
    import(&mut a, r##"{"modarr_theme": 1, "name": "Modarr", "colors": {"text": "#333333"}}"##);
    assert_eq!(a.skin.name, "Modarr (imported)");
    assert!(a.skin_note.as_deref().is_some_and(|n| n.starts_with("Hard to read: text on background")), "{:?}", a.skin_note);
    let _ = a.update(Message::Skin("Modarr".into()));
    assert_eq!(a.skin, crate::theme::Skin::built_in());
    let _ = a.update(Message::Skin("Paper".into()));
    a.screen = Screen::Settings;
    click(&mut a, "Remove");
    assert_eq!((a.skin.name.as_str(), a.skins.len()), ("Modarr", 1));
    // A bad file changes nothing and says why.
    import(&mut a, "not a theme");
    assert_eq!((a.skin.name.as_str(), a.failed.last().map(String::as_str)), ("Modarr", Some("That file is not a theme: it is not JSON.")));
    import(&mut a, r#"{"modarr_theme": 1, "name": "Gone", "font": "No Such Font Anywhere"}"#);
    assert!(a.skin_note.as_deref().is_some_and(|n| n.contains("\"No Such Font Anywhere\" is not installed")), "{:?}", a.skin_note);
}

/// Draws a light theme with another font and larger text to target/look-paper-*.png. Run with: ./check.sh test look_paper -- --ignored
#[test]
#[ignore = "writes images to look at"]
fn look_paper() {
    for (look, size) in [(Look::Minimal, FULL), (Look::Minimal, Size::new(380.0, 600.0)), (Look::Classic, FULL)] {
        let mut a = app(size);
        let _ = a.update(Message::Look(look));
        let _ = a.update(Message::Imported(Ok(Some(PAPER.as_bytes().to_vec()))));
        net(&mut a, Event::Said(Chat { color: Some([0xf0, 0xf0, 0x40]), from: Some("guest_streamer".into()), ..chat("y", Platform::Twitch, "yellow_name", "a pale yellow name on a light theme") }));
        select(&mut a, Platform::Twitch, "y");
        let name = format!("target/look-paper-{}-{}", look.name(), size.width);
        let _ = std::fs::remove_file(format!("{name}-tiny-skia.png"));
        assert!(screen(&a).snapshot(&a.iced_theme).unwrap().matches_image(format!("{name}.png")).unwrap());
    }
    let mut a = app(Size::new(1000.0, 900.0));
    let _ = a.update(Message::Imported(Ok(Some(PAPER.as_bytes().to_vec()))));
    a.screen = Screen::Settings;
    let _ = std::fs::remove_file("target/look-paper-settings-tiny-skia.png");
    assert!(screen(&a).snapshot(&a.iced_theme).unwrap().matches_image("target/look-paper-settings.png").unwrap());
}

/// A second tab, for the Twitch channel "other" and no YouTube.
fn second_tab(a: &mut App) {
    click(a, "+");
    assert_eq!((a.screen, a.open, a.tabs.len()), (Screen::Settings, 1, 2));
    let _ = a.update(Message::Edit(Field::TwitchChannel, "Other".into()));
    let _ = a.update(Message::Open(Screen::Chat));
}
fn for_twitch(a: &App, channel: &str) -> Source {
    let _ = a;
    Source::Twitch { channel: channel.into() }
}

#[test]
fn a_tab_in_the_background_keeps_reading_and_shows_it_has_news() {
    for look in Look::ALL {
        let mut a = app(FULL);
        let _ = a.update(Message::Look(look));
        second_tab(&mut a);
        assert!(a.current().chat.is_empty() && a.link(Platform::Twitch).state == State::Connecting);
        assert!(screen(&a).find("Channels of tab 2 of 2: other").is_err(), "the chat screen does not say it");
        click(&mut a, "host · @host");
        assert_eq!(a.open, 0);
        let _ = a.update(Message::Net(for_twitch(&a, "other"), Event::Said(chat("o1", Platform::Twitch, "visitor", "hello other"))));
        assert!(a.tabs[1].unread && a.current().chat.iter().all(|c| c.id != "o1"), "it went to its own tab");
        assert!(a.rows().all(|c| c.text != "hello other"));
        // Moderation in one tab touches only that tab.
        let _ = a.update(Message::Net(for_twitch(&a, "other"), Event::UserCleared { platform: Platform::Twitch, user_id: "id-pixelmoth".into() }));
        assert!(struck(&a).is_empty());
        select(&mut a, Platform::Twitch, "a");
        click(&mut a, "other");
        assert!(a.selected.is_none() && !a.tabs[1].unread && a.current().chat.len() == 1);
        assert!(a.rows().any(|c| c.text == "hello other"));
    }
}

#[test]
fn a_channel_opens_in_one_tab_only() {
    let mut a = app(FULL);
    click(&mut a, "+");
    let _ = a.update(Message::Edit(Field::TwitchChannel, "twitch.tv/HOST".into()));
    let _ = a.update(Message::Open(Screen::Chat));
    assert_eq!((a.link(Platform::Twitch).state, a.link(Platform::Twitch).detail.as_str()), (State::Problem, "Already open in another tab."));
    assert!(a.current().chat.is_empty(), "nothing of the first tab's history shows twice");
    assert_eq!(a.current().name(), "twitch.tv/HOST", "the tab says what was typed");
    // Its events still go to the first tab.
    let _ = a.update(Message::Net(for_twitch(&a, "host"), Event::Said(chat("h1", Platform::Twitch, "pixelmoth", "still here"))));
    assert!(a.current().chat.is_empty() && a.tabs[0].chat.iter().any(|c| c.id == "h1"));
}

#[test]
fn closing_a_tab_stops_its_chat_and_keeps_the_others() {
    let mut a = app(FULL);
    second_tab(&mut a);
    let old = for_twitch(&a, "host");
    // The first × is the first tab's, which is not the open one: the press must not open it as well.
    click(&mut a, "×");
    assert_eq!((a.tabs.len(), a.open, a.current().name().as_str(), a.screen), (1, 0, "other", Screen::Chat));
    let _ = a.update(Message::Net(old, Event::Said(chat("late", Platform::Twitch, "visitor", "too late"))));
    assert!(a.current().chat.iter().all(|c| c.id != "late"));
    assert!(screen(&a).find("×").is_err(), "the last tab stays");
    // Clicking the open tab opens its channels.
    click(&mut a, "other");
    assert_eq!(a.screen, Screen::Settings);
}

/// 0.7.0 kept one pair of channels. It must still find them after going back to it.
#[test]
fn tabs_come_back_after_a_restart_and_the_first_stays_where_0_7_0_looks() {
    let path = std::env::temp_dir().join(format!("modarr-tabs-{}.db", std::process::id()));
    let open = || App::new(Store::open(&path).unwrap(), Arc::new(MemoryVault::default()), None);
    let mut a = open();
    let _ = a.update(Message::Edit(Field::TwitchChannel, "host".into()));
    let _ = a.update(Message::AddTab);
    let _ = a.update(Message::Edit(Field::YouTubeChannel, "youtube.com/@second".into()));
    drop(a);
    let a = open();
    assert_eq!((a.tabs.len(), a.open), (2, 1));
    assert_eq!([a.tabs[0].typed.clone(), a.tabs[1].typed.clone()], [["host".into(), String::new()], [String::new(), "youtube.com/@second".into()]]);
    let store = Store::open(&path).unwrap();
    assert_eq!((store.get("twitchChannel").as_deref(), store.get("youtubeChannel").as_deref()), (Some("host"), Some("")));
    // Changed by 0.7.0 meanwhile: the first tab follows.
    store.set("twitchChannel", "renamed").unwrap();
    drop((a, store));
    assert_eq!(open().tabs[0].typed[0], "renamed");
    let _ = std::fs::remove_file(&path);
}

/// Writes pictures of the tab bar to look at: news in a tab behind, then that tab open.
#[test]
#[ignore = "makes pictures to look at"]
fn look_tabs() {
    for (look, size) in [(Look::Minimal, Size::new(900.0, 300.0)), (Look::Minimal, Size::new(380.0, 300.0)), (Look::Classic, Size::new(1180.0, 300.0)), (Look::Classic, Size::new(400.0, 300.0))] {
        let mut a = app(size);
        let _ = a.update(Message::Look(look));
        second_tab(&mut a);
        let _ = a.update(Message::AddTab);
        let _ = a.update(Message::Edit(Field::YouTubeChannel, "youtube.com/@third_channel".into()));
        let _ = a.update(Message::Open(Screen::Chat));
        let _ = a.update(Message::OpenTab(0));
        let _ = a.update(Message::Net(for_twitch(&a, "other"), Event::Said(chat("o1", Platform::Twitch, "visitor", "hello other"))));
        for switched in [false, true] {
            if switched { let _ = a.update(Message::OpenTab(1)); }
            let name = format!("target/look-tabs-{}-{}-{switched}", look.name(), size.width);
            let _ = std::fs::remove_file(format!("{name}-tiny-skia.png"));
            assert!(screen(&a).snapshot(&Theme::Dark).unwrap().matches_image(format!("{name}.png")).unwrap());
        }
    }
}

/// Off unless turned on. On, an update goes in place quietly and is used from the next start: a stream is never cut off.
#[test]
fn updates_install_by_themselves_only_when_asked_and_never_restart_alone() {
    let path = std::env::temp_dir().join(format!("modarr-auto-{}.db", std::process::id()));
    let open = || { let mut a = App::new(Store::open(&path).unwrap(), Arc::new(MemoryVault::default()), None); a.screen = Screen::Settings; a.size = Size::new(1240.0, 2400.0); a };
    let release = crate::update::Release::test();
    let mut a = open();
    assert!(!a.auto_update);
    let _ = a.update(Message::Newest(false, crate::update::Channel::Stable, Ok(Some(release.clone()))));
    assert_eq!(a.update, crate::app::Update::Ready(release.clone()), "off: it only offers");
    click(&mut a, "Automatic");
    assert_eq!(a.update, crate::app::Update::Installing("99.0.0".into()), "turning it on installs what was waiting");
    let exe = std::path::PathBuf::from("C:/Modarr/Modarr.exe");
    let _ = a.update(Message::AutoInstalled(release.clone(), Ok(exe.clone())));
    assert_eq!(a.update, crate::app::Update::Installed { version: "99.0.0".into(), exe });
    assert!(screen(&a).find("Restart for 99.0.0").is_ok());
    let _ = a.update(Message::LookForUpdate(false));
    assert!(matches!(a.update, crate::app::Update::Installed { .. }), "nothing to look for until the restart");
    drop(a);
    let mut a = open();
    assert!(a.auto_update, "kept");
    let _ = a.update(Message::Newest(false, crate::update::Channel::Stable, Ok(Some(release.clone()))));
    let _ = a.update(Message::AutoInstalled(release.clone(), Err(Failure::new("The download failed."))));
    assert_eq!((a.update.clone(), a.failed.clone()), (crate::app::Update::Ready(release), vec!["Version 99.0.0 did NOT install by itself. The download failed.".to_owned()]));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn light_dark_and_system_change_the_built_in_theme_only() {
    use crate::app::Brightness;
    use crate::theme::{MODARR, MODARR_LIGHT};
    use iced::theme::Mode;
    let path = std::env::temp_dir().join(format!("modarr-light-{}.db", std::process::id()));
    let open = || App::new(Store::open(&path).unwrap(), Arc::new(MemoryVault::default()), None);
    let mut a = open();
    assert_eq!((a.brightness, a.skin.palette), (Brightness::Dark, MODARR), "as before there was a choice");
    let _ = a.update(Message::Brightness(Brightness::Light));
    assert_eq!((a.skin.palette, a.iced_theme.clone()), (MODARR_LIGHT, Theme::Light));
    let _ = a.update(Message::Brightness(Brightness::System));
    assert_eq!(a.skin.palette, MODARR, "Windows has not said, so dark");
    let _ = a.update(Message::SystemTheme(Mode::Light));
    assert_eq!(a.skin.palette, MODARR_LIGHT);
    // An imported theme keeps its colours whatever Windows does.
    let _ = a.update(Message::Imported(Ok(Some(PAPER.as_bytes().to_vec()))));
    let paper = a.skin.palette;
    let _ = a.update(Message::SystemTheme(Mode::Dark));
    assert_eq!(a.skin.palette, paper);
    let _ = a.update(Message::Skin("Modarr".into()));
    assert_eq!(a.skin.palette, MODARR, "back to the built-in one, as dark as Windows");
    drop(a);
    let a = open();
    assert_eq!(a.brightness, Brightness::System, "kept");
    let _ = std::fs::remove_file(&path);
}

/// Writes pictures of the light built-in theme to look at.
#[test]
#[ignore = "makes pictures to look at"]
fn look_light() {
    for (look, size) in [(Look::Minimal, FULL), (Look::Classic, FULL), (Look::Minimal, SMALL)] {
        let mut a = app(size);
        let _ = a.update(Message::Look(look));
        let _ = a.update(Message::Brightness(crate::app::Brightness::Light));
        net(&mut a, Event::Said(Chat { from: Some("guest_streamer".into()), color: Some([0xf0, 0xf0, 0x40]), ..chat("y", Platform::Twitch, "yellow_name", "a pale yellow name") }));
        select(&mut a, Platform::Twitch, "c");
        let name = format!("target/look-light-{}-{}", look.name(), size.width);
        let _ = std::fs::remove_file(format!("{name}-tiny-skia.png"));
        assert!(screen(&a).snapshot(&a.iced_theme).unwrap().matches_image(format!("{name}.png")).unwrap());
    }
    let mut a = app(FULL);
    let _ = a.update(Message::Brightness(crate::app::Brightness::Light));
    a.screen = Screen::Settings;
    let _ = std::fs::remove_file("target/look-light-settings-tiny-skia.png");
    assert!(screen(&a).snapshot(&a.iced_theme).unwrap().matches_image("target/look-light-settings.png").unwrap());
}

/// Switching channel while a check is on its way: the answer for the old channel is dropped, never installed.
#[test]
fn a_check_for_the_old_update_channel_is_dropped_after_a_switch() {
    use crate::{app::Update, update::{Channel, Release}};
    let mut a = app(FULL);
    let _ = a.update(Message::AutoUpdate(true));
    let _ = a.update(Message::Channel(Channel::Nightly));
    assert_eq!(a.update, Update::Looking);
    let _ = a.update(Message::Channel(Channel::Stable));
    let _ = a.update(Message::Newest(false, Channel::Nightly, Ok(Some(Release::test()))));
    assert_eq!((a.update.clone(), a.channel), (Update::Looking, Channel::Stable), "not installed: it looks again, for Stable");
    let _ = a.update(Message::Newest(false, Channel::Stable, Ok(None)));
    assert_eq!(a.update, Update::Newest);
}

/// The alert is for a channel going live, not for Modarr connecting to one that already is.
#[test]
fn a_channel_going_live_rings_once_and_only_when_asked() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static RANG: AtomicUsize = AtomicUsize::new(0);
    let rang = || RANG.load(Ordering::SeqCst);
    // Tall enough for the whole Settings page.
    let mut a = app(Size::new(FULL.width, 3000.0));
    a.chime = || { RANG.fetch_add(1, Ordering::SeqCst); };
    let status = |platform, state| Event::Status { platform, state, detail: String::new() };
    net(&mut a, status(Platform::Twitch, State::Offline));
    net(&mut a, status(Platform::Twitch, State::Live));
    assert_eq!(rang(), 0, "off until turned on");
    click(&mut a, "Settings");
    click(&mut a, "Sound and flash");
    assert!(a.live_alert);
    net(&mut a, status(Platform::Twitch, State::Offline));
    net(&mut a, status(Platform::Twitch, State::Live));
    assert_eq!((rang(), a.said.0.as_str(), a.said.1), (1, "host is live on Twitch.", true));
    net(&mut a, status(Platform::Twitch, State::Live));
    assert_eq!(rang(), 1, "still live is not news");
    net(&mut a, status(Platform::YouTube, State::Connecting));
    net(&mut a, status(Platform::YouTube, State::Live));
    assert_eq!(rang(), 1, "connecting to a stream that is already on stays quiet");
    net(&mut a, status(Platform::YouTube, State::Waiting));
    net(&mut a, status(Platform::YouTube, State::Live));
    assert_eq!(rang(), 2);
}

#[test]
fn closing_the_window_can_keep_modarr_running() {
    let mut a = app(Size::new(FULL.width, 3000.0));
    let id = iced::window::Id::unique();
    let _ = a.update(Message::Open(Screen::Settings));
    click(&mut a, "Keep running");
    assert!(a.close_keeps);
    let _ = a.update(Message::Close(id));
    assert_eq!((a.said.0.contains("kept running"), a.said.1), (true, true), "stands out when the window comes back: {}", a.said.0);
    let _ = a.update(Message::Dismiss);
    a.said = ("something else".into(), false);
    let _ = a.update(Message::Close(id));
    assert_eq!(a.said.0, "something else", "said once, not at every close");
    // The way out is on the same page.
    screen(&a).click("Quit Modarr").unwrap();
}

/// A Confidential Twitch app needs its secret for every renewal. It is kept like Google's.
#[test]
fn a_twitch_client_secret_is_kept_in_the_vault() {
    let mut a = app(FULL);
    assert!(!a.has_twitch_secret());
    let _ = a.update(Message::Open(Screen::Settings));
    let _ = a.update(Message::Edit(Field::TwitchSecret, "  s3cret ".into()));
    let _ = a.update(Message::Open(Screen::Chat));
    assert!(a.has_twitch_secret());
    assert!(a.fields.twitch_secret.is_empty(), "not left in the box");
}

#[test]
fn ctrl_f_opens_find_and_keeps_what_was_typed() {
    let mut a = app(FULL);
    let _ = a.update(Message::FindKey);
    assert_eq!(a.find.as_deref(), Some(""));
    let _ = a.update(Message::Find("moth".into()));
    let _ = a.update(Message::FindKey);
    assert_eq!(a.find.as_deref(), Some("moth"), "a second Ctrl+F goes back to it, it does not close it");
}
