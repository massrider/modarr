<div align="center">

<img src="images/icon.png" alt="Modarr" width="96">

# Modarr

**Moderate Twitch and YouTube live chat from one window.**

[![Latest release](https://img.shields.io/github/v/release/massrider/modarr?label=release&color=66b5ff)](https://github.com/massrider/modarr/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/massrider/modarr/Modarr.exe?label=downloads&color=66b5ff)](https://github.com/massrider/modarr/releases)
[![Windows 10 and 11](https://img.shields.io/badge/Windows-10%20%7C%2011-66b5ff)](#download)
[![License: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-66b5ff)](LICENSE)

[Download](#download) • [Features](#features) • [Setup](#setup) • [FAQ](#faq) • [Building](#building) • [Report a bug](https://github.com/massrider/modarr/issues)

<img src="images/full.png" alt="Modarr's main window: Twitch and YouTube chat in one list, with one person's messages and the mod tools beside it" width="95%">

</div>

Modarr is a free, open source desktop app for Windows that puts Twitch and YouTube chat in one list, with delete, timeout and ban one click away. It works with any channel you moderate.

Twitch and YouTube are the first two platforms. **More are planned.**

> [!NOTE]
> Modarr is new. Try a timeout on a test account before you rely on it during a stream, and please [report anything odd](https://github.com/massrider/modarr/issues).

## Download

**[Download Modarr.exe](https://github.com/massrider/modarr/releases/latest/download/Modarr.exe)** and open it. Then click **Install** to add it to the Start menu and Windows Search. You can delete the download afterwards.

It doesn't need administrator rights. It also works without installing.

Windows may show a "Windows protected your PC" message because the app isn't signed. Click **More info**, then **Run anyway**.

## Features

- Twitch and YouTube chat in one list
- Tabs for more channels: each tab is one Twitch and one YouTube channel, and tabs you aren't looking at keep reading and show a dot when something new arrives
- Delete messages, time people out for 1 minute to 24 hours, or ban them
- Bans need a short hold, so a stray click never bans anyone
- See someone's recent messages, your notes on them and what you did before
- Chat holds still while you point at it, so you always click the right message
- Send a message to one chat or both
- Find messages by name or text
- Emotes from Twitch, YouTube, 7TV, BTTV and FFZ, moving, still or off
- Two layouts: Minimal, which is just the chat, and Classic, with larger text and a panel beside it
- Light, dark, or the same as Windows
- Themes you can make and share: colours, and the font and size of the chat
- Small window that can stay on top of your game
- Starts with Windows if you like, and can keep running on the taskbar when you close the window
- A sound and a flashing taskbar button when a channel goes live
- One-click updates, installed only if they are signed by Modarr's maker

<div align="center">
<img src="images/small.png" alt="Modarr's small window with the mod buttons open under a message" width="320">
</div>

## Planned

- Support for more streaming platforms. There is no date yet. If you want a particular one, [open an issue](https://github.com/massrider/modarr/issues).

## Setup

Open **Settings** and enter the channel you moderate. What else you need depends on the platform:

| | Read chat | Moderate and send |
|---|---|---|
| **Twitch** | Client ID and sign-in | Same sign-in, as a moderator of the channel |
| **YouTube** | Nothing | Google client ID, secret and sign-in, as a moderator of the channel |

### Twitch

1. Open the [Twitch developer console](https://dev.twitch.tv/console/apps) and click **Register Your Application**. Twitch asks for two-factor authentication first.
2. Enter a name nobody else uses, set the redirect URL to `http://localhost`, pick any category and choose the client type **Public**.
3. Copy the client ID into Modarr and click **Sign in to Twitch**.

Already made an app of the type **Confidential**? Enter its client secret in Modarr as well. Without it, Twitch refuses to renew the sign-in every few hours.

### YouTube

1. In the [Google Cloud console](https://console.cloud.google.com/), create a project and enable **YouTube Data API v3**.
2. Set up the OAuth consent screen and add your own Google account as a test user.
3. Create an OAuth client of the type **Desktop app**.
4. Copy the client ID and secret into Modarr and click **Sign in to YouTube**.

## Themes

The built-in theme, Modarr, comes light or dark: **Settings → Light or dark** picks one, or **System** to follow Windows. Imported themes keep their own colours.

**Settings → Theme** has **Save as file**, which writes the theme in use to a small text file. Change it in any text editor, then **Import theme**. Share the file and anyone can import it. Modarr keeps a copy, so the file can be moved or deleted afterwards.

```json
{
  "modarr_theme": 1,
  "name": "Paper",
  "font": "Georgia",
  "text_size": 17,
  "colors": {
    "background": "#f4efe6",
    "text": "#22201c",
    "names": ["#1f5fa8", "#8a2f7a", "#2b6b3f"]
  }
}
```

Everything but `modarr_theme` and `name` can be left out, and anything left out stays as in the built-in theme. `font` is the name of a font installed on the PC and is used for the chat. `text_size` is the size of chat text, from 10 to 24. `names` are 1 to 12 colours for people who have not picked a colour of their own. Colours are written `#rrggbb`.

| Colour | Built-in | Used for |
|---|---|---|
| `background` | `#151517` | Behind everything |
| `panel` | `#1c1c1f` | Bars, the side panel and the line to type in |
| `raised` | `#28282c` | The message that is picked, and boxes |
| `hover` | `#202024` | A message under the pointer |
| `control` | `#2d2d32` | Buttons |
| `border` | `#38383d` | Thin lines, and the picked choice |
| `line` | `#4c4c53` | Edges of buttons and boxes |
| `text` | `#ececee` | Words |
| `muted` | `#ababb3` | Times and quieter words |
| `bright` | `#ffffff` | Names in Classic, and picked choices |
| `accent` | `#66b5ff` | Main buttons and the box being typed in |
| `accent_hover` | `#8cc7ff` | Main buttons under the pointer |
| `on_accent` | `#071a2c` | Words on main buttons |
| `chosen` | `#1d3247` | Where a message is sent to |
| `selection` | `#2f5f8f` | Selected text |
| `live` | `#ff3b45` | The dot for a stream that is on |
| `notice` | `#f0c063` | Trouble and warnings |
| `twitch` | `#bda4ff` | Twitch |
| `youtube` | `#ff9d97` | YouTube |
| `switch_on` | `#2f7fc4` | A switch that is on |
| `switch_off` | `#5a5a62` | A switch that is off |
| `ban_track` | `#2c1a17` | The ban button |
| `ban_fill` | `#b93425` | The ban button while it is held |
| `ban_border` | `#d9503f` | The edge of the ban button |
| `on_ban` | `#ffffff` | Words on the ban button |

A theme that is hard to read still loads, and Settings says which colours are the problem. Usernames are made lighter or darker by themselves until they can be read.

## FAQ

<details>
<summary><b>How do I know it isn't doing anything shady?</b></summary>
<br>

Read the code. These are the only places Modarr connects to:

| Where | Why | File |
|---|---|---|
| Twitch | Sign-in, chat, mod actions, pictures of its emotes | [`twitch.rs`](src/twitch.rs), [`signin.rs`](src/signin.rs), [`emotes.rs`](src/emotes.rs) |
| YouTube and Google | Sign-in, chat, mod actions, pictures of its emoji | [`youtube.rs`](src/youtube.rs), [`signin.rs`](src/signin.rs), [`emotes.rs`](src/emotes.rs) |
| 7TV, BTTV and FrankerFaceZ | Emotes. They see your IP address and the ID of the channel, but no names and no messages. Turn emotes **Off** in Settings and Modarr never contacts them. | [`emotes.rs`](src/emotes.rs) |
| GitHub | Looking for and downloading updates | [`update.rs`](src/update.rs) |

Updates are signed with a key that is not on GitHub, and Modarr refuses any that aren't. So even someone who broke into this GitHub account could not send a fake update to the copy you have.

There is no tracking, no ads and no Modarr server. Your passwords are typed in your browser, never in Modarr. If you would rather not trust the download, [build it yourself](#building).
</details>

<details>
<summary><b>Why do I need my own client IDs?</b></summary>
<br>

Twitch and Google use them to know which app is asking. With your own, you don't share limits with anyone else. Both are free.
</details>

<details>
<summary><b>How many YouTube actions do I get a day?</b></summary>
<br>

Google gives each project 10,000 units a day. A ban or timeout costs 200, and deleting or sending a message costs 20. That is about 50 bans, or 500 deleted messages. Reading chat costs nothing.
</details>

<details>
<summary><b>Why does YouTube ask me to sign in every week?</b></summary>
<br>

Google ends sign-ins after 7 days while your project is in "Testing". Chat keeps working; only mod actions and sending stop until you sign in again.
</details>

<details>
<summary><b>How does Modarr read YouTube chat?</b></summary>
<br>

From the public chat page, not through YouTube's API. YouTube's terms don't allow automated reading of its pages, and it can stop working when the page changes. Use it at your own risk.
</details>

<details>
<summary><b>Where is my data?</b></summary>
<br>

On your PC. Sign-ins are in Windows Credential Manager. Settings, notes and 90 days of chat are in `%APPDATA%\Modarr`. Modarr talks to Twitch, YouTube and Google, and asks GitHub once a day whether there is a new version.
</details>

<details>
<summary><b>Will an update delete my settings?</b></summary>
<br>

No. An update only replaces `Modarr.exe`.
</details>

<details>
<summary><b>What are Stable and Nightly?</b></summary>
<br>

Two update channels, chosen in **Settings > Updates**. **Stable** gets the bundled releases (0.9.0, 0.10.0). **Nightly** also gets the small fixes in between (0.9.1, 0.9.2) as soon as they are out; they are marked as pre-releases on GitHub and only the newest five are kept. Switching back to Stable never installs an older version: you stay where you are until the next stable release.
</details>

<details>
<summary><b>How do I remove it?</b></summary>
<br>

Like any other app: **Settings > Apps > Installed apps > Modarr > Uninstall**. It asks whether to delete your chat history, notes, settings and sign-ins too.
</details>

## Building

You need Docker on Linux:

```sh
git clone https://github.com/massrider/modarr
cd modarr
./check.sh test      # run the tests
./check.sh windows   # build target/win/x86_64-pc-windows-gnu/release/modarr-desktop.exe
```

The first run also builds the image with the compilers, so it takes a while. The tests use stand-ins for Twitch, YouTube and Google and never touch a real channel.

Found a problem? [Open an issue](https://github.com/massrider/modarr/issues).

## AI disclosure

Modarr was made with AI. Its code, tests, icon and this page were written by [Claude](https://claude.com/claude-code), directed by the maintainer, who decides what it does and what gets released.

It is tested automatically and has been reviewed for security by AI, but no human security expert has audited it. The code is public so you can judge it for yourself.

## License

Modarr is licensed under the [GNU Affero General Public License v3.0](LICENSE). That covers every version, including the ones released before the license file was added.

You can use, study, change and share it for free. If you share a changed version, or let people use one over a network, you have to give them its source code under the same license.

## Credits

Built with [Rust](https://www.rust-lang.org/) and [iced](https://github.com/iced-rs/iced). The font is [Atkinson Hyperlegible Next](https://www.brailleinstitute.org/freefont/). Licenses for everything inside are in `LICENSES.txt`, attached to each release.

Modarr is not affiliated with Twitch, YouTube or Google.
