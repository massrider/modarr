//! The Minimal look, laid out like Chatterino: one thin bar, the chat, and a line to type in.
use crate::app::{App, FULL, Message, SMALL, Screen, Update};
use crate::model::{Chat, Platform};
use crate::theme::pal;
use crate::view::{BOLD, El, LTR, action, ban, bare, clock, delete, dot, failed, list, message, news, person, primary, said, segment, shared, short, timeout, tint, trouble};
use iced::widget::{button, column, container, row, space, span, stack, text, text_input};
use iced::{Border, Center, Color, Fill, Padding};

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
        let card = container(person(app, Some(flat))).padding(1).style(|_| container::background(pal().border));
        // The whole card takes the pointer, not just its buttons: on a blank part of it the chat would still hold still.
        let card = iced::widget::mouse_area(card).interaction(iced::mouse::Interaction::Idle);
        chat = chat.push(row![space().width(Fill), card]);
    }
    let (words, tone) = news(app);
    let news = container(text(words).size(SMALLER).color(tone)).padding([2, 8]).width(Fill);
    all.push(failed(app, flat)).push(container(chat).height(Fill)).push(news).push(composer(app)).into()
}

fn flat(label: &str, message: Message) -> El<'_> { button(text(label).size(SIZE)).padding([5, 8]).style(bare).on_press(message).into() }

/// The tabs with the window's own buttons, then the open tab's Twitch and YouTube with Find.
fn bar(app: &App) -> El<'_> {
    // The narrowest window has to fit everything, with an update waiting too.
    let small = app.is_small();
    let pad = if small { [5, 5] } else { [5, 8] };
    let flat = |label, message| button(text(label).size(SIZE)).padding(pad).style(bare).on_press(message);
    // When the tabs take two lines, the buttons stay on the first.
    let mut top = row![crate::view::tabs(app, SIZE, [4, 8])].align_y(iced::Top);
    match &app.update {
        Update::Ready(_) => top = top.push(button(text("Update").font(BOLD).size(SIZE)).padding(pad).style(primary).on_press(Message::Update)),
        Update::Installing(_) => top = top.push(text("Updating.").size(SIZE).color(pal().muted)),
        Update::Installed { .. } => top = top.push(flat("Restart", Message::Restart)),
        _ => {}
    }
    let (size, resize) = if small { ("Full", FULL) } else { ("Small", SMALL) };
    let on_top = button(text(if small { "Top" } else { "On top" }).size(SIZE)).padding(pad).style(move |t, s| iced::widget::button::Style { text_color: bare(t, s).text_color, ..segment(app.pinned)(t, s) }).on_press(Message::TogglePin);
    top = top.push(on_top).push(flat(size, Message::Resize(resize))).push(flat("Settings", Message::Open(Screen::Settings)));
    let mut platforms = row![].align_y(Center);
    for p in Platform::ALL {
        let link = app.link(p);
        let mut label = row![text(p.name()).font(BOLD).size(SIZE).color(if link.hidden { pal().muted } else { tint(p) })].spacing(6).align_y(Center);
        label = label.push(if link.hidden { text("hidden").size(SMALLER).color(pal().muted).into() } else { dot(link.state) });
        platforms = platforms.push(button(label).padding(pad).style(bare).on_press(Message::ToggleShow(p)));
    }
    platforms = platforms.push(space().width(Fill)).push(flat("Find", Message::ToggleFind));
    column![container(top).padding([2, 4]).width(Fill).style(|_| container::background(pal().panel))]
        .push(container(platforms).width(Fill).style(|_| container::background(pal().panel))).into()
}

fn line<'a>(app: &'a App, c: &'a Chat) -> El<'a> {
    let open = app.selected.as_ref().is_some_and(|s| (s.platform, &s.id) == (c.platform, &c.id));
    let from = match c.platform { _ if !app.has_both() => "", p => short(p) };
    let (size, bold) = (app.chat_size(SIZE as f32), app.skin.fonts().1);
    let small = size - 2.0;
    let words = said(app, c, vec![
        span(format!("{LTR}{} ", clock(c.ts))).size(small).color(pal().muted),
        span(from).size(small).font(bold).color(tint(c.platform)), span(if from.is_empty() { "" } else { " " }),
        span(shared(c)).size(small).color(pal().muted),
        span(&*c.user_name).font(bold).color(name_color(c)), span(format!(": {LTR}")),
    ], size);
    let line = button(words).width(Fill).padding([3, 8]).style(message(open)).on_press(Message::Select((c.platform, c.id.clone())));
    if !(open && app.is_small()) { return line.into(); }
    let tools = row![delete(c), action("10 min", timeout(c, 600)), container(ban(app)).width(Fill)].spacing(6);
    container(column![line, container(tools).padding(Padding { top: 2.0, right: 8.0, bottom: 8.0, left: 8.0 })]).style(|_| container::background(pal().raised)).into()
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
    container(bar).width(Fill).style(|_| container::background(pal().panel)).into()
}

fn input<'a>(hint: &str, value: &str) -> text_input::TextInput<'a, Message> {
    text_input(hint, value).size(SIZE).padding([8, 8]).style(|_, status| text_input::Style {
        background: pal().panel.into(), icon: pal().muted, placeholder: pal().muted, value: pal().text, selection: pal().selection,
        border: Border { color: if matches!(status, text_input::Status::Focused { .. }) { pal().accent } else { pal().border }, width: 1.0, radius: 0.into() },
    })
}

// ---- name colours ----

/// People without a colour of their own get one of the theme's. Always the same one for the same person.
fn name_color(c: &Chat) -> Color {
    let palette = pal();
    let names = palette.names();
    match c.color {
        Some([r, g, b]) => readable(Color::from_rgb8(r, g, b), pal().raised),
        None => names[c.user_id.bytes().fold(0_usize, |sum, b| sum.wrapping_mul(31).wrapping_add(b.into())) % names.len()],
    }
}

/// People pick dark blue for white backgrounds. This moves a colour towards white, or towards black
/// on a light theme, until it can be read on `behind`. A colour that can be read stays as picked.
fn readable(picked: Color, behind: Color) -> Color {
    let toward = |end: f32| {
        let mut color = picked;
        for _ in 0..60 {
            if color.relative_contrast(behind) >= 4.5 { break; }
            let step = |part: f32| part + (end - part) * 0.1;
            color = Color::from_rgb(step(color.r), step(color.g), step(color.b));
        }
        color
    };
    let (lighter, darker) = (toward(1.0), toward(0.0));
    if lighter.relative_contrast(behind) >= darker.relative_contrast(behind).min(4.5) { lighter } else { darker }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::MODARR;

    #[test]
    fn every_name_can_be_read() {
        // Light and middling backgrounds too: a theme can have any.
        for behind in [MODARR.raised, Color::WHITE, Color::from_rgb8(0xf2, 0xe8, 0xd5), Color::from_rgb8(0x77, 0x77, 0x77)] {
            for r in (0..=255).step_by(15) { for g in (0..=255).step_by(15) { for b in (0..=255).step_by(15) {
                let color = readable(Color::from_rgb8(r, g, b), behind);
                assert!(color.relative_contrast(behind) >= 4.5, "{r} {g} {b} on {behind:?}");
                if behind == MODARR.raised { assert!(color.relative_contrast(MODARR.background) >= 4.5, "{r} {g} {b}"); }
            } } }
        }
        for color in MODARR.names() { assert_eq!(readable(*color, MODARR.raised), *color); }
        let kept = Color::from_rgb8(255, 105, 180);
        assert_eq!(readable(kept, MODARR.raised), kept, "a colour that can be read stays as picked");
    }
}
