//! What the screens look like. Colours and layout follow the design canvas.
use crate::app::{App, Brightness, DAILY_UNITS, FULL, Field, HOLD, Look, Message, SMALL, Screen, Tab, Update, is_today, length};
use crate::emotes::{Motion, Piece};
use crate::line::{Line, Pile, Span, room};
use crate::minimal;
use crate::model::{Action, Chat, Platform, State};
use crate::store::Logged;
use crate::theme::{BUILT_IN, pal, wear};
use crate::update::VERSION;
use iced::widget::{Column, Row, button, column, container, image, mouse_area, progress_bar, rich_text, row, scrollable, space, span, stack, text, text_input, toggler};
use iced::{Border, Center, Color, Element, Fill, Font, Padding, Theme, font};

pub const REGULAR: Font = Font::with_name("Atkinson Hyperlegible Next");
pub const BOLD: Font = Font { weight: font::Weight::Bold, ..REGULAR };

pub type El<'a> = Element<'a, Message>;

pub fn short(p: Platform) -> &'static str { match p { Platform::Twitch => "TW", Platform::YouTube => "YT" } }
/// Keeps a name and what was said in that order when both are Arabic or Hebrew. Without it they swap places.
pub const LTR: char = '\u{200e}';
pub fn tint(platform: Platform) -> Color { match platform { Platform::Twitch => pal().twitch, Platform::YouTube => pal().youtube } }

pub fn view(app: &App) -> El<'_> {
    wear(app.skin.palette);
    let screen = match app.screen { Screen::Settings => settings(app), Screen::Chat if app.look == Look::Minimal => minimal::chat_screen(app), Screen::Chat => chat_screen(app) };
    container(screen).width(Fill).height(Fill).style(|_| container::background(pal().background).color(pal().text)).into()
}

// ---- chat ----

fn chat_screen(app: &App) -> El<'_> {
    // Warnings go above the chat, which hangs from the bottom: rows must not move under the pointer.
    let mut left = column![];
    // The small window's bar has no room for it.
    if app.is_small() && has_update(app) { left = left.push(container(update(app)).padding([6, 14])); }
    for p in Platform::ALL { left = left.push(trouble(app, p, tool)); }
    let left = left.push(failed(app, tool)).push(list(app, line)).push(status(app)).push(composer(app)).width(Fill).height(Fill);
    let body: El<'_> = if app.is_small() { left.into() } else { row![left, person(app, None)].into() };
    column![header(app)].push(container(body).height(Fill)).into()
}

/// The tabs: one button for each group of channels, and + for a new one. A dot marks one with new messages.
/// They go first on the top row: the Twitch and YouTube row under them is the open tab's.
/// Clicking the open tab, or right-clicking any, opens its channels. × closes it; the last one stays.
pub fn tabs(app: &App, size: u32, pad: [u16; 2]) -> El<'_> {
    let mut all = Row::new().spacing(2).align_y(Center);
    let closable = app.tabs.len() > 1;
    for (i, tab) in app.tabs.iter().enumerate() {
        let open = i == app.open;
        let mut label = row![].spacing(6).align_y(Center);
        if tab.unread { label = label.push(container(space().width(7).height(7)).style(|_| container::background(pal().accent).border(Border { radius: 3.5.into(), ..Border::default() }))); }
        label = label.push(text(tab.name()).size(size).font(if open { BOLD } else { REGULAR }));
        // Red as on the channel row: a stream in this tab is on.
        if tab.links.iter().any(|l| l.state == State::Live) { label = label.push(container(space().width(7).height(7)).style(|_| container::background(pal().live).border(Border { radius: 3.5.into(), ..Border::default() }))); }
        if closable { label = label.push(button(text("×").size(size).color(pal().muted)).padding([0, 2]).style(bare).on_press(Message::CloseTab(i))); }
        let pick = button(label).padding(pad).style(segment(open)).on_press(if open { Message::TabChannels(i) } else { Message::OpenTab(i) });
        all = all.push(mouse_area(pick).on_right_press(Message::TabChannels(i)));
    }
    all = all.push(button(text("+").font(BOLD).size(size)).padding(pad).style(bare).on_press(Message::AddTab));
    container(all.wrap()).width(Fill).into()
}

fn header(app: &App) -> El<'_> {
    let small = app.is_small();
    let mut tools = row![].spacing(if small { 8 } else { 12 }).align_y(Center);
    if !small && has_update(app) { tools = tools.push(update(app)); }
    tools = tools.push(toggler(app.pinned).label(if small { "Top" } else { "Stay on top" }).text_size(15).size(22).spacing(8).on_toggle(|_| Message::TogglePin).style(switch));
    if small { tools = tools.push(tool("Full", Message::Resize(FULL))); }
    else { tools = tools.push(tool("Settings", Message::Open(Screen::Settings))).push(tool("Small window", Message::Resize(SMALL))); }
    // When the tabs take two lines, the buttons stay on the first.
    let mut top = row![].spacing(if small { 8 } else { 12 }).align_y(iced::Top);
    if !small { top = top.push(container(row![image(app.icon.clone()).width(24).height(24), text("Modarr").font(BOLD).size(18)].spacing(12).align_y(Center)).center_y(36)); }
    top = top.push(if small { tabs(app, 14, [4, 8]) } else { tabs(app, 15, [7, 12]) }).push(tools);
    let mut platforms = row![].spacing(if small { 10 } else { 12 }).align_y(Center);
    for p in Platform::ALL {
        let link = app.link(p);
        let mut label = row![text(p.name()).font(BOLD).size(15).color(if link.hidden { pal().muted } else { tint(p) }), dot(link.state)].spacing(7).align_y(Center);
        if link.hidden { label = label.push(text("hidden").size(14).color(pal().muted)); }
        platforms = platforms.push(button(label).padding(if small { [8, 4] } else { [8, 12] }).style(if small { bare } else { control }).on_press(Message::ToggleShow(p)));
    }
    platforms = platforms.push(space().width(Fill));
    if !small {
        if let Some(find) = &app.find { platforms = platforms.push(input("Name or text", find).id("find").on_input(Message::Find).width(220)); }
        platforms = platforms.push(tool(if app.find.is_some() { "Close" } else { "Find" }, Message::ToggleFind));
    }
    let pad = if small { [8, 10] } else { [10, 16] };
    column![container(top).padding(pad).width(Fill).style(|_| container::background(pal().panel))]
        .push(container(platforms).padding(Padding::from(pad).top(0)).width(Fill).style(|_| container::background(pal().panel))).into()
}

fn has_update(app: &App) -> bool { matches!(app.update, Update::Ready(_) | Update::Installing(_) | Update::Installed { .. }) }

/// The button when there is something to get, or what is going on.
fn update(app: &App) -> El<'_> {
    let quiet = |words: String| text(words).size(15).color(pal().muted).into();
    match &app.update {
        Update::Unknown => tool("Check for updates", Message::LookForUpdate(true)),
        Update::Looking => quiet("Checking.".into()),
        Update::Newest => quiet("This is the newest version.".into()),
        Update::Installing(_) => quiet("Updating.".into()),
        Update::Installed { version, .. } => tool_owned(format!("Restart for {version}"), Message::Restart),
        Update::Ready(new) => {
            button(text(format!("Update to {}", new.version)).font(BOLD).size(15)).padding([8, 12]).style(primary).on_press(Message::Update).into()
        }
    }
}

/// A red dot means live, amber means trouble, and a grey ring means nothing is running.
pub fn dot<'a>(state: State) -> El<'a> {
    let (fill, edge) = match state {
        State::Live => (pal().live, pal().live),
        State::Connecting | State::Problem => (pal().notice, pal().notice),
        State::Off | State::Waiting | State::Ended | State::Offline => (Color::TRANSPARENT, pal().muted),
    };
    container(space().width(9).height(9)).style(move |_| container::background(fill).border(Border { color: edge, width: 1.5, radius: 4.5.into() })).into()
}

/// A button in the style of the look it is for.
pub type Tool = for<'a> fn(&'a str, Message) -> El<'a>;

/// Shown above the chat when a platform needs attention.
pub fn trouble(app: &App, p: Platform, tool: Tool) -> Option<El<'_>> {
    let link = app.link(p);
    if link.hidden || matches!(link.state, State::Live | State::Offline | State::Waiting) || link.detail.is_empty() { return None; }
    let words = text(format!("{}: {}", p.name(), link.detail)).size(14).color(pal().notice).width(Fill);
    Some(container(row![words, tool("Settings", Message::Open(Screen::Settings))].spacing(10).align_y(Center)).padding([6, 14]).width(Fill).style(|_| container::background(pal().panel)).into())
}

pub fn list<'a>(app: &'a App, line: fn(&'a App, &'a Chat) -> El<'a>) -> El<'a> {
    let rows = Column::with_children(app.rows().map(|c| line(app, c))).width(Fill).padding([6, 0]);
    let empty = app.rows().next().is_none();
    let inner: El<'_> = if empty {
        let waiting = Platform::ALL.into_iter().any(|p| app.link(p).state == State::Waiting);
        let words = if app.find.as_ref().is_some_and(|f| !f.trim().is_empty()) { "Nothing matches." } else if waiting { "Waiting for the stream to start." } else { "No messages yet." };
        container(text(words).color(pal().muted)).center(Fill).into()
    } else { scrollable(rows).anchor_bottom().width(Fill).height(Fill).into() };
    container(mouse_area(inner).on_enter(Message::Point(true)).on_exit(Message::Point(false))).id("chat").height(Fill).into()
}

/// The small window has no room for a time column, so there the time goes on the same line.
fn words<'a>(app: &'a App, c: &'a Chat, name: Color, with_time: bool) -> El<'a> {
    let (size, bold) = (app.chat_size(CLASSIC_SIZE), app.skin.fonts().1);
    let time = if with_time { format!("{LTR}{}  ", clock(c.ts)) } else { LTR.to_string() };
    said(app, c, vec![span(time).size(size - 2.0).color(pal().muted), span(shared(c)).size(size - 2.0).color(pal().muted), span(&*c.user_name).font(bold).color(name), span(format!("  {LTR}"))], size)
}

/// Of the chat text in Classic, unless the theme says otherwise.
const CLASSIC_SIZE: f32 = 16.0;

/// The other channel a Twitch Shared Chat message was sent in, before the name. Empty for the rest.
pub fn shared(c: &Chat) -> String { c.from.as_ref().map(|from| format!("{LTR}#{from} ")).unwrap_or_default() }

/// What someone said, with its emotes, after `spans`.
pub fn said<'a>(app: &'a App, c: &'a Chat, mut spans: Vec<Span<'a>>, size: f32) -> El<'a> {
    let font = app.skin.fonts().0;
    let mut piles = Vec::new();
    for piece in app.emotes.pieces(c) {
        let words = match piece {
            Piece::Text(text) => span(text).strikethrough(c.deleted),
            Piece::Emotes(pile) => {
                piles.push(Pile { span: spans.len(), pictures: pile.iter().filter_map(|e| app.emotes.picture(e)).collect() });
                let (width, height) = pile.iter().fold((0.0_f32, 0.0_f32), |(w, h), e| (w.max(e.width), h.max(e.height)));
                span(room(width, size, font)).size(size).line_height(iced::Pixels(height.max(size * 1.3)))
            }
        };
        spans.push(words.color(if c.deleted { pal().muted } else { pal().text }));
    }
    Line { spans, piles, size, font, moving: app.emotes.motion == Motion::Moving, faded: c.deleted }.into()
}

fn line<'a>(app: &'a App, c: &'a Chat) -> El<'a> {
    let small = app.is_small();
    let open = app.selected.as_ref().is_some_and(|s| (s.platform, &s.id) == (c.platform, &c.id));
    let content: El<'_> = if small { words(app, c, tint(c.platform), true) } else {
        // The columns grow with the text, so that a larger time does not wrap.
        let (small, (font, bold)) = (app.chat_size(CLASSIC_SIZE) - 2.0, app.skin.fonts());
        let wide = |points: f32| points * small / 14.0;
        row![text(clock(c.ts)).font(font).size(small).color(pal().muted).width(wide(44.0)), text(short(c.platform)).font(bold).size(small).color(tint(c.platform)).width(wide(28.0)), words(app, c, pal().bright, false)].spacing(8).align_y(Center).into()
    };
    let line = button(content).width(Fill).padding(if small { [6, 14] } else { [6, 16] }).style(message(open)).on_press(Message::Select((c.platform, c.id.clone())));
    if !(open && small) { return line.into(); }
    let tools = row![delete(c), action("10 min", timeout(c, 600)), container(ban(app)).width(Fill)].spacing(8);
    container(column![line, container(tools).padding(Padding { top: 4.0, right: 14.0, bottom: 12.0, left: 14.0 })]).style(|_| container::background(pal().raised)).into()
}

pub fn message(open: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| button::Style {
        background: match status { _ if open => Some(pal().raised.into()), button::Status::Hovered => Some(pal().hover.into()), _ => None },
        text_color: pal().text, ..button::Style::default()
    }
}

pub fn timeout(c: &Chat, seconds: u32) -> Message { Message::Act(Action::Timeout { user_id: c.user_id.clone(), user_name: c.user_name.clone(), seconds }) }
pub fn action<'a>(label: &'a str, message: Message) -> El<'a> { button(text(label).width(Fill).center()).width(Fill).padding(11).style(control).on_press(message).into() }
pub fn delete<'a>(c: &Chat) -> El<'a> {
    let label = if c.deleted { "Deleted" } else { "Delete" };
    button(text(label).width(Fill).center()).width(Fill).padding(11).style(control).on_press_maybe((!c.deleted).then(|| Message::Act(Action::Delete { message: c.clone() }))).into()
}

/// Fills while it is held, and bans only when it is full.
pub fn ban(app: &App) -> El<'_> {
    let held = app.hold.map_or(0.0, |at| at.elapsed().as_secs_f32() / HOLD.as_secs_f32());
    let label = if app.hold.is_some() { "Keep holding" } else { "Hold to ban" };
    mouse_area(stack![
        progress_bar(0.0..=1.0, held).girth(44).style(|_| progress_bar::Style {
            background: pal().ban_track.into(), bar: pal().ban_fill.into(), border: Border { color: pal().ban_border, width: 1.0, radius: 6.into() },
        }),
        container(text(label).font(BOLD).color(pal().on_ban)).center_x(Fill).center_y(44),
    ]).on_press(Message::HoldStart).on_release(Message::HoldEnd).on_exit(Message::HoldEnd).into()
}

/// What just happened, and whether it needs attention.
pub fn news(app: &App) -> (String, Color) {
    match (app.current().waiting.len(), &app.said) {
        (_, (said, true)) => (said.clone(), pal().notice),
        (0, (said, false)) => (said.clone(), pal().muted),
        (1, _) => ("1 new message waiting".into(), pal().muted),
        (n, _) => (format!("{n} new messages waiting"), pal().muted),
    }
}

fn status(app: &App) -> El<'_> {
    let (words, tone) = news(app);
    container(text(words).size(14).color(tone)).padding([6, 16]).width(Fill).style(|_| container::background(pal().background)).into()
}

pub fn failed(app: &App, tool: Tool) -> Option<El<'_>> {
    if app.failed.is_empty() { return None; }
    let all = Column::with_children(app.failed.iter().rev().take(4).map(|f| text(f).color(pal().notice).into())).spacing(4).width(Fill);
    Some(container(row![all, tool("Dismiss", Message::Dismiss)].spacing(10).align_y(Center)).padding([6, 16]).width(Fill).into())
}

fn composer(app: &App) -> El<'_> {
    let ready = Platform::ALL.into_iter().any(|p| app.can_send(p));
    let hint = if ready { "Send a message" } else { "Sign in to send messages" };
    let mut bar = row![].spacing(8).align_y(Center);
    for p in Platform::ALL.into_iter().filter(|p| app.can_send(*p)) {
        let on = app.link(p).target;
        let name = if app.is_small() { short(p) } else { p.name() };
        bar = bar.push(button(text(name).font(BOLD).size(14)).padding([11, 12]).style(chosen(on)).on_press(Message::ToggleTarget(p)));
    }
    let mut field = input(hint, &app.draft);
    if ready { field = field.on_input(Message::Draft).on_submit(Message::Send); }
    let send = button(text("Send").font(BOLD)).padding([10, 18]).style(primary).on_press_maybe((ready && !app.draft.trim().is_empty()).then_some(Message::Send));
    container(bar.push(field).push(send)).padding([10, 14]).width(Fill).style(|_| container::background(pal().panel)).into()
}

// ---- one person ----

/// `close` is for where it lies on top of the chat.
pub fn person(app: &App, close: Option<Tool>) -> El<'_> {
    let inner: El<'_> = match &app.selected {
        None => container(text("Pick a message to see who wrote it.").color(pal().muted)).center(Fill).into(),
        Some(c) => {
            let mut about = row![text(c.platform.name()).font(BOLD).color(tint(c.platform))].spacing(8);
            for role in &c.roles { about = about.push(text(role).color(pal().muted)); }
            let close = close.map(|tool| tool("Close", Message::Select((c.platform, c.id.clone()))));
            let mut top = column![row![text(&*c.user_name).font(BOLD).size(26).width(Fill)].push(close), about].spacing(2);
            if let Some(r) = &app.person.restriction { top = top.push(text(restricted(r)).font(BOLD).color(pal().notice)); }
            let quote = container(text(&*c.text).color(if c.deleted { pal().muted } else { pal().text })).padding([10, 12]).width(Fill).style(|_| container::background(pal().raised).border(Border { radius: 6.into(), ..Border::default() }));
            let times = row([(60, "1 min"), (600, "10 min"), (3600, "1 hour"), (86_400, "24 h")].map(|(s, label)| action(label, timeout(c, s)))).spacing(8);
            let tabs = row([(Tab::Messages, "Messages"), (Tab::Notes, "Notes"), (Tab::Actions, "Actions")].map(|(tab, label)|
                button(text(label).font(BOLD).size(15).width(Fill).center()).width(Fill).padding(9).style(segment(app.tab == tab)).on_press(Message::Tab(tab)).into()));
            let tabs = container(tabs).padding(4).style(|_| container::background(pal().background).border(Border { radius: 8.into(), ..Border::default() }));
            let list = match app.tab { Tab::Messages => messages(app), Tab::Notes => notes(app), Tab::Actions => actions(app) };
            column![top, quote, delete(c), column![text("Time out for").size(14).color(pal().muted), times].spacing(6), ban(app), tabs, scrollable(container(list).padding(Padding::ZERO.right(16))).width(Fill).height(Fill)].spacing(14).into()
        }
    };
    container(inner).padding(18).width(372).height(Fill).style(|_| container::background(pal().panel)).into()
}

fn restricted(r: &Logged) -> String {
    if r.action == "ban" { return "Banned".into(); }
    let until = r.ts + i64::from(r.seconds.unwrap_or(0)) * 1000;
    format!("Timed out until {}", clock(until))
}

fn messages(app: &App) -> El<'_> {
    Column::with_children(app.person.messages.iter().map(|m| row![
        text(when(m.ts)).size(14).color(pal().muted).width(if is_today(m.ts) { 44 } else { 96 }),
        rich_text::<(), Message, Theme, iced::Renderer>([span(&*m.text).color(if m.deleted { pal().muted } else { pal().text }).strikethrough(m.deleted)]).width(Fill),
    ].spacing(8).padding([6, 0]).into())).into()
}

fn notes(app: &App) -> El<'_> {
    let save = button(text("Save").font(BOLD)).padding([10, 16]).style(control).on_press_maybe((!app.note.trim().is_empty()).then_some(Message::SaveNote));
    let mut all = column![row![input("Note about this person", &app.note).on_input(Message::NoteDraft).on_submit(Message::SaveNote), save].spacing(8)].spacing(10);
    for n in &app.person.notes {
        all = all.push(row![column![text(&*n.text), text(when(n.ts)).size(14).color(pal().muted)].width(Fill), tool("Remove", Message::DeleteNote(n.id))].spacing(8).align_y(Center));
    }
    all.into()
}

fn actions(app: &App) -> El<'_> {
    if app.person.actions.is_empty() { return text("Deletes, timeouts and bans show up here.").color(pal().muted).into(); }
    Column::with_children(app.person.actions.iter().map(|a| {
        let what = match a.action.as_str() {
            "delete" => format!("Deleted: {}", a.text.as_deref().unwrap_or_default()),
            "timeout" => format!("Timed out for {}", length(a.seconds.unwrap_or(0))),
            "ban" => "Banned".into(),
            _ => "Restriction lifted".to_owned(),
        };
        let (what, tone) = match &a.error { Some(e) => (format!("Failed: {what}. {e}"), pal().notice), None => (what, pal().text) };
        let mut line = row![column![text(what).color(tone), text(when(a.ts)).size(14).color(pal().muted)].width(Fill)].spacing(8).align_y(Center);
        if app.can_lift(a) {
            line = line.push(tool("Lift it", Message::Act(Action::Lift { user_id: a.user_id.clone(), user_name: a.user_name.clone(), external_id: a.external_id.clone() })));
        }
        line.into()
    })).spacing(12).into()
}

// ---- settings ----

fn settings(app: &App) -> El<'_> {
    let first = app.is_first_open();
    let title = row![image(app.icon.clone()).width(34).height(34), text(if first { "Modarr" } else { "Settings" }).font(BOLD).size(28)].spacing(12).align_y(Center);
    let install = app.can_install.then(|| container(row![
        column![text("Install Modarr on this PC").font(BOLD), text("Gives it a folder of its own and adds it to Windows Search and the Start menu.").size(14).color(pal().muted)].spacing(4).width(Fill),
        button(text("Install").font(BOLD)).padding([11, 18]).style(control).on_press(Message::Install),
    ].spacing(12).align_y(Center)).padding(16).style(|_| container::background(pal().panel).border(Border { color: pal().line, width: 1.0, radius: 8.into() })));
    let what = match app.look { Look::Minimal => "Just the chat, close together. Pick a message to see who wrote it.", Look::Classic => "More room, larger text, and a panel beside the chat." };
    let layout = choice("Layout", what.into(), pal().muted, Look::ALL.map(|l| (l.name(), app.look == l, Message::Look(l))));
    let theme = themes(app);
    let what = if app.skin.name == BUILT_IN { "For the Modarr theme. System follows Windows.".to_owned() } else { format!("For the Modarr theme. \"{}\" has its own colours.", app.skin.name) };
    let light = choice("Light or dark", what, pal().muted, Brightness::ALL.map(|b| (b.name(), app.brightness == b, Message::Brightness(b))));
    let silent = app.emotes.trouble();
    let (what, tone) = if app.emotes.motion == Motion::Off { ("They show as plain words.".into(), pal().muted) }
        else if silent.is_empty() { ("From Twitch, YouTube, 7TV, BTTV and FFZ. The last three are asked for the emotes of your channel.".into(), pal().muted) }
        else { (format!("No answer from {}. Those emotes show as plain words. Modarr will ask again soon.", silent.join(" and ")), pal().notice) };
    let emotes = choice("Emotes", what, tone, Motion::ALL.map(|m| (m.name(), app.emotes.motion == m, Message::Motion(m))));
    let done = button(text(if first { "Open chat" } else { "Done" }).font(BOLD)).padding([12, 24]).style(primary).on_press(Message::Open(Screen::Chat));
    let left = DAILY_UNITS.saturating_sub(app.units) / 200;
    let youtube = section(app, Platform::YouTube, "youtube.com/@name", Field::YouTubeChannel, app.typed(Platform::YouTube),
        if app.account(Platform::YouTube).name.is_some() { format!("Enough left today for about {left} bans or timeouts. This counts only what this app used.") }
        else { "Chat works without signing in. Sign in to delete, time out and ban.".into() });
    // A Public app, the type the guide says to make, has none.
    let twitch_secret = if app.has_twitch_secret() { "Saved. Enter a new one to replace it." } else { "Only for a Confidential app" };
    let secret = if app.has_google_secret() { "Saved. Enter a new one to replace it." } else { "Needed once, to sign in" };
    let twitch_app = column![
        text("Your Twitch app").font(BOLD),
        text("Twitch wants to know which app is asking. How to make one: github.com/massrider/modarr").size(14).color(pal().muted),
        row![
            labelled("Client ID", input("Client ID", &app.fields.twitch_id).on_input(|t| Message::Edit(Field::TwitchId, t)).on_submit(Message::Connect(Platform::Twitch)).into()),
            labelled("Client secret", input(twitch_secret, &app.fields.twitch_secret).secure(true).on_input(|t| Message::Edit(Field::TwitchSecret, t)).into()),
        ].spacing(12),
    ].spacing(8);
    let google = column![
        text("Your Google app").font(BOLD),
        text("Google wants each person to have their own for this. How to make one: github.com/massrider/modarr").size(14).color(pal().muted),
        row![
            labelled("Client ID", input("Client ID", &app.fields.google_id).on_input(|t| Message::Edit(Field::GoogleId, t)).into()),
            labelled("Client secret", input(secret, &app.fields.google_secret).secure(true).on_input(|t| Message::Edit(Field::GoogleSecret, t)).into()),
        ].spacing(12),
    ].spacing(8);
    let twitch = section(app, Platform::Twitch, "Channel name", Field::TwitchChannel, app.typed(Platform::Twitch), if app.account(Platform::Twitch).name.is_some() { String::new() } else { "Sign in to read and moderate Twitch chat.".into() });
    let rule = || container(space().width(Fill).height(1)).style(|_| container::background(pal().border));
    let updates = choice("Updates", "Automatic ones install while Modarr runs and start the next time it opens, so a stream is never cut off. Every update is checked for Modarr's signature first.".into(), pal().muted,
        [("Ask first", !app.auto_update, Message::AutoUpdate(false)), ("Automatic", app.auto_update, Message::AutoUpdate(true))]);
    let channel = choice("Update channel", "Stable bundles changes into bigger releases. Nightly gets each small change as soon as it is out. Going back to Stable waits for the next stable release.".into(), pal().muted,
        crate::update::Channel::ALL.map(|c| (c.name(), app.channel == c, Message::Channel(c))));
    let closing = choice("Closing the window", "With Keep running, the window's × puts Modarr in the tray by the clock, where chat keeps being read. Click its icon there to open it, right-click it to quit.".into(), pal().muted,
        [("Quit", !app.close_keeps, Message::CloseKeeps(false)), ("Keep running", app.close_keeps, Message::CloseKeeps(true))]);
    let startup = choice("Start with Windows", "Starts in the tray when you sign in to Windows.".into(), pal().muted,
        [("Off", !app.starts_with_windows, Message::StartWithWindows(false)), ("On", app.starts_with_windows, Message::StartWithWindows(true))]);
    let alert = choice("Go-live alert", "A Windows notification with a sound when a channel goes live, even while Modarr is in the tray.".into(), pal().muted,
        [("Off", !app.live_alert, Message::LiveAlert(false)), ("Notify me", app.live_alert, Message::LiveAlert(true))]);
    let quit = button(text("Quit Modarr").font(BOLD)).padding([9, 18]).style(control).on_press(Message::Quit);
    let about = row![text(format!("Modarr {VERSION}")).color(pal().muted), space().width(Fill), update(app), quit].spacing(12).align_y(Center);
    // The channel boxes are the open tab's.
    let which = (app.tabs.len() > 1).then(|| text(format!("Channels of tab {} of {}: {}", app.open + 1, app.tabs.len(), app.current().name())).font(BOLD));
    let heading = |words| text(words).font(BOLD).size(22);
    // What people come back for first; what they set once further down.
    let page = column![row![title, space().width(Fill), done].align_y(Center)].push(failed(app, tool)).push(install)
        .push(which).push(twitch).push(twitch_app).push(rule()).push(youtube).push(google).push(rule())
        .push(heading("Running in the background")).push(closing).push(startup).push(alert).push(rule())
        .push(heading("Appearance")).push(layout).push(theme).push(light).push(emotes).push(rule())
        .push(updates).push(channel).push(about).spacing(22).max_width(760);
    scrollable(container(page).padding(28).center_x(Fill)).width(Fill).height(Fill).into()
}

fn section<'a>(app: &'a App, p: Platform, hint: &'a str, field: Field, value: &'a str, why: String) -> El<'a> {
    let link = app.link(p);
    let state = match (link.state, link.detail.is_empty()) { (State::Live, _) => "Live. Reading chat.".to_owned(), (State::Offline, _) => "Reading chat. The stream is offline.".into(), (_, false) => link.detail.clone(), _ => "Not connected.".into() };
    let channel = row![
        labelled("Channel", input(hint, value).on_input(move |t| Message::Edit(field, t)).on_submit(Message::Connect(p)).into()),
        button(text(if matches!(link.state, State::Off | State::Ended | State::Problem) { "Connect" } else { "Reconnect" })).padding([12, 18]).style(control).on_press(Message::Connect(p)),
    ].spacing(10).align_y(iced::Bottom);
    let account = app.account(p);
    let who = match &account.name { Some(name) => format!("Signed in as {name}."), None => "Not signed in.".into() };
    let mut sign = row![text(who).width(Fill)].spacing(10).align_y(Center);
    sign = match account.name {
        Some(_) => sign.push(tool("Sign out", Message::SignOut(p))).push(tool("Sign in again", Message::SignIn(p))),
        None => sign.push(button(text(format!("Sign in to {}", p.name())).font(BOLD)).padding([11, 18]).style(primary).on_press(Message::SignIn(p))),
    };
    let mut all = column![text(p.name()).font(BOLD).size(20).color(tint(p)), row![dot(link.state), text(state).color(pal().muted)].spacing(8).align_y(Center), channel, sign].spacing(10);
    if let Some(note) = &account.signing { all = all.push(text(note).color(pal().notice)); }
    if !why.is_empty() { all = all.push(text(why).size(14).color(pal().muted)); }
    all.into()
}

/// The built-in theme and the imported ones, and what can be done with them.
fn themes(app: &App) -> El<'_> {
    let names = std::iter::once(BUILT_IN).chain(app.skins.iter().map(|s| s.name.as_str()));
    let answers = Row::with_children(names.map(|name| button(text(name).font(BOLD).size(15)).padding([9, 18]).style(segment(app.skin.name == name)).on_press(Message::Skin(name.into())).into())).wrap();
    let answers = container(answers).padding(4).style(|_| container::background(pal().panel).border(Border { radius: 8.into(), ..Border::default() }));
    let mut tools = row![tool("Import theme", Message::ImportSkin), tool("Save as file", Message::SaveSkin)].spacing(8);
    if app.skin.name != BUILT_IN { tools = tools.push(tool("Remove", Message::RemoveSkin)); }
    let what = "Colours, and the font and size of the chat. A theme is a file: save this one, change it in any text editor, and import it or share it.";
    let mut all = column![row![column![text("Theme").font(BOLD), text(what).size(14).color(pal().muted)].spacing(4).width(Fill), tools].spacing(12).align_y(Center)].spacing(10);
    // With only the built-in theme there is nothing to choose between.
    if !app.skins.is_empty() { all = all.push(answers); }
    if let Some(note) = &app.skin_note { all = all.push(text(note).size(14).color(pal().notice)); }
    all.into()
}

/// A setting with a few answers, all in view.
fn choice<'a, const N: usize>(name: &'a str, what: String, tone: Color, answers: [(&'a str, bool, Message); N]) -> El<'a> {
    let answers = row(answers.map(|(label, on, message)| button(text(label).font(BOLD).size(15)).padding([9, 18]).style(segment(on)).on_press(message).into()));
    let answers = container(answers).padding(4).style(|_| container::background(pal().panel).border(Border { radius: 8.into(), ..Border::default() }));
    row![column![text(name).font(BOLD), text(what).size(14).color(tone)].spacing(4).width(Fill), answers].spacing(12).align_y(Center).into()
}

fn labelled<'a>(label: &'a str, field: El<'a>) -> El<'a> { column![text(label).size(14).color(pal().muted), field].spacing(6).width(Fill).into() }

// ---- small pieces ----

fn local(ts: i64) -> chrono::DateTime<chrono::Local> { chrono::DateTime::from_timestamp_millis(ts).unwrap_or_default().into() }
pub fn clock(ts: i64) -> String { local(ts).format("%H:%M").to_string() }
fn when(ts: i64) -> String { if is_today(ts) { clock(ts) } else { local(ts).format("%b %-d %H:%M").to_string() } }

fn input<'a>(hint: &str, value: &str) -> text_input::TextInput<'a, Message> {
    text_input(hint, value).padding([11, 12]).style(|_, status| text_input::Style {
        background: pal().background.into(), icon: pal().muted, placeholder: pal().muted, value: pal().text, selection: pal().selection,
        border: Border { color: if matches!(status, text_input::Status::Focused { .. }) { pal().accent } else { pal().line }, width: 1.0, radius: 6.into() },
    })
}
fn tool_owned<'a>(label: String, message: Message) -> El<'a> { button(text(label).size(15)).padding([8, 12]).style(control).on_press(message).into() }
fn tool<'a>(label: &'a str, message: Message) -> El<'a> { button(text(label).size(15)).padding([8, 12]).style(control).on_press(message).into() }

fn control(_: &Theme, status: button::Status) -> button::Style {
    let (edge, words) = match status { button::Status::Hovered => (pal().muted, pal().text), button::Status::Disabled => (pal().border, pal().muted), _ => (pal().line, pal().text) };
    button::Style { background: Some(pal().control.into()), text_color: words, border: Border { color: edge, width: 1.0, radius: 6.into() }, ..button::Style::default() }
}
pub fn bare(_: &Theme, status: button::Status) -> button::Style {
    button::Style { background: (status == button::Status::Hovered).then(|| pal().raised.into()), text_color: pal().text, border: Border { radius: 6.into(), ..Border::default() }, ..button::Style::default() }
}
pub fn primary(_: &Theme, status: button::Status) -> button::Style {
    let (fill, words) = match status { button::Status::Hovered => (pal().accent_hover, pal().on_accent), button::Status::Disabled => (pal().control, pal().muted), _ => (pal().accent, pal().on_accent) };
    button::Style { background: Some(fill.into()), text_color: words, border: Border { radius: 6.into(), ..Border::default() }, ..button::Style::default() }
}
fn chosen(on: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| if on { button::Style { background: Some(pal().chosen.into()), text_color: pal().bright, border: Border { color: pal().accent, width: 1.0, radius: 6.into() }, ..button::Style::default() } } else { button::Style { text_color: pal().muted, ..control(theme, status) } }
}
pub fn segment(on: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| button::Style { background: on.then(|| pal().border.into()), text_color: if on { pal().bright } else { pal().muted }, ..bare(theme, status) }
}
fn switch(theme: &Theme, status: toggler::Status) -> toggler::Style {
    let (toggler::Status::Active { is_toggled } | toggler::Status::Hovered { is_toggled } | toggler::Status::Disabled { is_toggled }) = status;
    toggler::Style { background: if is_toggled { pal().switch_on } else { pal().switch_off }.into(), foreground: Color::WHITE.into(), text_color: Some(pal().text), background_border_width: 0.0, foreground_border_width: 0.0, ..toggler::default(theme, status) }
}
