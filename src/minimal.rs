//! The Minimal look, laid out like Chatterino: one thin bar, the chat, and a line to type in.
use crate::app::{App, FULL, Message, SMALL, Screen, Update};
use crate::model::{Chat, Platform};
use crate::view::{ACCENT, BOLD, EDGE, El, LTR, MUTED, PANEL, RAISED, TEXT, action, ban, bare, clock, delete, dot, failed, list, message, news, person, primary, segment, short, timeout, tint, trouble};
use iced::widget::{button, column, container, rich_text, row, space, span, stack, text, text_input};
use iced::{Border, Center, Color, Fill, Padding, Theme, color};

const SIZE: u32 = 14;
const SMALLER: u32 = 12;

pub fn chat_screen(app: &App) -> El<'_> {
    // Everything that comes and goes sits above the chat, which hangs from the bottom.
    let mut all = column![bar(app)];
    if let Some(find) = &app.find { all = all.push(input("Name or text", find).id("find").on_input(Message::Find)); }
    for p in Platform::ALL { all = all.push(trouble(app, p, flat)); }
    let mut chat = stack![list(app, line)];
    // On top of the chat, not beside it: rows that wrap differently would move under the pointer.
    if app.selected.is_some() && !app.is_small() {
        let card = container(person(app, Some(flat))).padding(1).style(|_| container::background(EDGE));
        chat = chat.push(row![space().width(Fill), card]);
    }
    let (words, tone) = news(app);
    let news = container(text(words).size(SMALLER).color(tone)).padding([2, 8]).width(Fill);
    all.push(failed(app, flat)).push(container(chat).height(Fill)).push(news).push(composer(app)).into()
}

fn flat(label: &str, message: Message) -> El<'_> { button(text(label).size(SIZE)).padding([5, 8]).style(bare).on_press(message).into() }

fn bar(app: &App) -> El<'_> {
    // The narrowest window has to fit everything, with an update waiting too.
    let small = app.is_small();
    let pad = if small { [5, 5] } else { [5, 8] };
    let flat = |label, message| button(text(label).size(SIZE)).padding(pad).style(bare).on_press(message);
    let mut bar = row![].align_y(Center);
    for p in Platform::ALL {
        let link = app.link(p);
        let mut label = row![text(p.name()).font(BOLD).size(SIZE).color(if link.hidden { MUTED } else { tint(p) })].spacing(6).align_y(Center);
        label = label.push(if link.hidden { text("hidden").size(SMALLER).color(MUTED).into() } else { dot(link.state) });
        bar = bar.push(button(label).padding(pad).style(bare).on_press(Message::ToggleShow(p)));
    }
    bar = bar.push(space().width(Fill));
    match &app.update {
        Update::Ready(_) => bar = bar.push(button(text("Update").font(BOLD).size(SIZE)).padding(pad).style(primary).on_press(Message::Update)),
        Update::Installing(_) => bar = bar.push(text("Updating.").size(SIZE).color(MUTED)),
        _ => {}
    }
    let (size, resize) = if small { ("Full", FULL) } else { ("Small", SMALL) };
    let on_top = button(text(if small { "Top" } else { "On top" }).size(SIZE)).padding(pad).style(segment(app.pinned)).on_press(Message::TogglePin);
    bar = bar.push(flat("Find", Message::ToggleFind)).push(on_top).push(flat(size, Message::Resize(resize))).push(flat("Settings", Message::Open(Screen::Settings)));
    container(bar).width(Fill).style(|_| container::background(PANEL)).into()
}

fn line<'a>(app: &'a App, c: &'a Chat) -> El<'a> {
    let open = app.selected.as_ref().is_some_and(|s| (s.platform, &s.id) == (c.platform, &c.id));
    let from = match c.platform { _ if !app.has_both() => "", p => short(p) };
    let words = rich_text::<(), Message, Theme, iced::Renderer>([
        span(format!("{LTR}{} ", clock(c.ts))).size(SMALLER).color(MUTED),
        span(from).size(SMALLER).font(BOLD).color(tint(c.platform)), span(if from.is_empty() { "" } else { " " }),
        span(&*c.user_name).font(BOLD).color(name_color(c)), span(format!(": {LTR}")),
        span(&*c.text).color(if c.deleted { MUTED } else { TEXT }).strikethrough(c.deleted),
    ]).size(SIZE).width(Fill);
    let line = button(words).width(Fill).padding([3, 8]).style(message(open)).on_press(Message::Select((c.platform, c.id.clone())));
    if !(open && app.is_small()) { return line.into(); }
    let tools = row![delete(c), action("10 min", timeout(c, 600)), container(ban(app)).width(Fill)].spacing(6);
    container(column![line, container(tools).padding(Padding { top: 2.0, right: 8.0, bottom: 8.0, left: 8.0 })]).style(|_| container::background(RAISED)).into()
}

fn composer(app: &App) -> El<'_> {
    let ready: Vec<_> = Platform::ALL.into_iter().filter(|p| app.can_send(*p)).collect();
    let mut field = input(if ready.is_empty() { "Sign in to send messages" } else { "Send a message" }, &app.draft);
    if !ready.is_empty() { field = field.on_input(Message::Draft).on_submit(Message::Send); }
    let mut bar = row![field].align_y(Center);
    // With one chat to send to, there is nothing to pick.
    if ready.len() > 1 || ready.iter().any(|p| !app.link(*p).target) {
        bar = bar.spacing(4).padding(Padding::ZERO.right(4));
        for p in ready { bar = bar.push(button(text(if app.is_small() { short(p) } else { p.name() }).size(SIZE)).padding([4, 8]).style(segment(app.link(p).target)).on_press(Message::ToggleTarget(p))); }
    }
    container(bar).width(Fill).style(|_| container::background(PANEL)).into()
}

fn input<'a>(hint: &str, value: &str) -> text_input::TextInput<'a, Message> {
    text_input(hint, value).size(SIZE).padding([8, 8]).style(|_, status| text_input::Style {
        background: PANEL.into(), icon: MUTED, placeholder: MUTED, value: TEXT, selection: color!(0x2f5f8f),
        border: Border { color: if matches!(status, text_input::Status::Focused { .. }) { ACCENT } else { EDGE }, width: 1.0, radius: 0.into() },
    })
}

// ---- name colours ----

/// For people without a colour of their own. Always the same one for the same person.
const COLORS: [Color; 6] = [color!(0x8ab4ff), color!(0x9fb7d4), color!(0xd7a6f0), color!(0xf29ac8), color!(0xf0a868), color!(0xe8c766)];

fn name_color(c: &Chat) -> Color {
    match c.color {
        Some([r, g, b]) => readable(Color::from_rgb8(r, g, b)),
        None => COLORS[c.user_id.bytes().fold(0_usize, |sum, b| sum.wrapping_mul(31).wrapping_add(b.into())) % COLORS.len()],
    }
}

/// People pick dark blue for white backgrounds. This lightens a colour until it can be read here.
fn readable(mut color: Color) -> Color {
    while color.relative_contrast(RAISED) < 4.5 {
        let lighter = |part: f32| part + (1.0 - part) * 0.1;
        color = Color::from_rgb(lighter(color.r), lighter(color.g), lighter(color.b));
    }
    color
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::GROUND;

    #[test]
    fn every_name_can_be_read() {
        for r in (0..=255).step_by(15) { for g in (0..=255).step_by(15) { for b in (0..=255).step_by(15) {
            let color = readable(Color::from_rgb8(r, g, b));
            assert!(color.relative_contrast(RAISED) >= 4.5 && color.relative_contrast(GROUND) >= 4.5, "{r} {g} {b}");
        } } }
        for color in COLORS { assert_eq!(readable(color), color); }
        let kept = Color::from_rgb8(255, 105, 180);
        assert_eq!(readable(kept), kept, "a colour that can be read stays as picked");
    }
}
