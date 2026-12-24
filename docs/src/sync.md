title: Sync your devices
order: 12.5
summary: The same settings, shortcuts, notes, connections and API collections on every device, through a private repository of yours.

# Sync your devices

**Settings › Sync.** Your settings, shortcuts, notes, database connections and API collections are the same on every device, macOS, Windows or Linux. They're kept in a private Git repository of your own: no account with us, nothing in between.

## Connect

**With GitHub:** click **Connect to GitHub**. It uses the [GitHub CLI](https://cli.github.com)'s sign-in, as pull requests do; if you aren't signed in, it offers to. The first device creates `oskl-sync`, a private repository in your account, after asking you. On the next devices the same button finds it, and everything in it comes by itself.

**With any other Git server:** make an empty private repository and give its address under **Another Git repository**. Git's own sign-in is used: its saved password or your SSH key.

A repository everybody can read is refused.

When a device connects and the repository already has settings, they replace the device's own. The old ones are kept in `~/.config/oskl/sync/replaced`. Its notes, connections and collections are added to the others.

## When it syncs

- **Auto sync** on: a little after the app opens, then every 5, 15 or 30 minutes, every hour or once a day.
- **Sync Now** (or `:syncnow`) syncs right away, with auto sync on or off.
- Offline, or signed out: you go on working, and what you changed goes at the next sync that gets through.

## What is synced

| | |
|---|---|
| Theme and layout, zoom, editor | Everything in Settings |
| Shortcuts | The ones you changed |
| Database connections | Without their passwords |
| API | The collections and environments kept in the app, without secret values. (Those in your project's folder are in its own repository) |
| Notes | The ones for everywhere and your projects', with pictures and diagrams |
| Saved replies | For pull requests |

Untick any of them under **Synced on this device** to keep that device's own: zoom, for example, when one screen is bigger. A project can be left out too. Open files, windows and recent folders always stay on their device.

### Projects

A project's notes, connections and environments are matched by its repository's address, so its folder can be anywhere. When a device doesn't have the project yet, its things wait until you open it. A project without a repository asks you once which folder it is.

## Passwords

Passwords and secret variables stay in each device's own password store (the Keychain on macOS) and are never sent. If something that looks like a password or a key is typed into a note, a request or an ordinary variable, that one thing isn't sent, and Settings › Sync asks you about it.

## Changed on two devices

- In different places: both changes are kept, also within one note.
- In the same place: each device keeps its own, and the status bar shows **Sync: 1 to answer**. You choose which one stays; with a note you can keep both.
- Deleted on one and changed on the other: it stays.
- Many things gone at once, as when a folder is lost: it asks before deleting them on your other devices.

Older versions of everything are in the repository's history.

## Stop

**Disconnect…** at the bottom. Everything stays on the device and in the repository, and your other devices go on syncing. To remove it for good, delete the repository on GitHub.
