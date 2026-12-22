# Modarr

One window for Twitch and YouTube live chat, with the tools to moderate both. For Windows.

**[Download Modarr.exe](https://github.com/massrider/modarr/releases/latest/download/Modarr.exe)**

There is nothing to install. Windows may warn you because the app isn't signed: click **More info**, then **Run anyway**.

## Start

1. Enter the channel you moderate, for Twitch, YouTube or both.
2. **Twitch:** needs a client ID once, see below. Then sign in to read and moderate chat. You need to be a moderator there.
3. **YouTube:** chat shows up right away. To delete, time out and ban, see below.

Click a message to act on it. A ban needs you to hold the button down.

## Twitch client ID

1. In the [Twitch developer console](https://dev.twitch.tv/console/apps), click **Register Your Application**. Your Twitch account needs two-factor authentication.
2. Pick a name nobody else uses and any category, use `http://localhost` as the redirect URL, and choose the client type **Public**.
3. Copy the client ID into Modarr under **Connections**, then sign in. There is no secret to enter.

## YouTube mod actions

Google wants each person to have their own (free) Google app for this:

1. In the [Google Cloud console](https://console.cloud.google.com/), create a project and turn on **YouTube Data API v3**.
2. Set up the OAuth consent screen and add your own Google account as a test user.
3. Create an OAuth client of the type **Desktop app**.
4. Put its client ID and secret in Modarr under **Connections**, then sign in.

Google gives you 10,000 units a day. A ban or timeout uses 200; deleting or sending uses 20. While your project is in "Testing", you sign in again every 7 days.

## Good to know

- YouTube chat is read from the public chat page, not through YouTube's API. YouTube's terms don't allow automated reading of its pages, and it can stop working when the page changes. Use it at your own risk.
- Your sign-ins stay on your PC, in Windows Credential Manager. Chat history (90 days) and notes are in `%APPDATA%\Modarr`.
- Modarr asks GitHub once a day whether there is a newer version. It updates only when you click **Update**.
- Not connected to Twitch, YouTube or Google.

The font is Atkinson Hyperlegible Next. Licenses for it and for the libraries inside are in `LICENSES.txt` with each release.
