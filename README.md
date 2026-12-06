# Screen Nap

A small macOS menu bar app that turns the display off after N minutes without keyboard or mouse input, even while RustDesk is holding the screen on.
The Mac itself stays awake, so remote sessions keep running.

## Why

RustDesk holds a display-sleep assertion during incoming sessions, so macOS never idles the screen off.
Screen Nap watches the time since the last real keyboard or mouse input and runs `pmset displaysleepnow` once the threshold passes.
It fires only when every app holding a display-sleep assertion is in the ignore list (default `["RustDesk"]`).
A video, a call or any other app keeping the screen on is respected.
It never changes `pmset` settings or the screen-lock setting and never uses `sudo`.

## Install

```sh
brew install rust
cargo install --path .
screen-nap
```

Or tick Open at login in the menu so it starts at each login.
Open at login needs the installed binary at `~/.cargo/bin/screen-nap`, not a build from `target/`.

## Menu

- Status line: `Screen off after <n> min idle`, `Paused`, `Kept on by <apps>` or `Error: <message>`.
- Enabled: pause or resume the watcher.
- Turn screen off after: 1, 2, 5, 10, 15 or 30 minutes (default 5).
- Turn screen off now: sleeps the display immediately, regardless of other apps.
- Open at login: writes or removes `~/Library/LaunchAgents/com.chiphan.screen-nap.plist`.
- Quit Screen Nap.

## Config

`~/Library/Application Support/screen-nap/config.json`

```json
{
  "enabled": true,
  "minutes": 5,
  "ignore": ["RustDesk"]
}
```

Missing or invalid fields fall back to these defaults.
`ignore` lists the process names, as shown by `pmset -g assertions`, whose display-sleep assertions Screen Nap overrides.
Edit the file while the app is not running, then start it again.

## Caveats

- The system `displaysleep` setting still applies when nothing holds the screen, so a lower system value wins.
- If the Mac locks when the display sleeps, a remote RustDesk user lands on the lock screen after Screen Nap fires.
- The remote view goes dark until the next remote input wakes the display.
- Open at login takes effect at the next login.
