# Screen Nap

A small macOS menu bar app that turns the screen off after N minutes without keyboard or mouse input, even while RustDesk is holding the screen on.
The Mac itself stays awake, so remote sessions keep running.

## Why

RustDesk holds a display-sleep assertion during incoming sessions, so macOS never idles the screen off.
Screen Nap watches the time since the last real keyboard or mouse input, local or remote, and acts once the threshold passes.
It acts only when every app holding a display-sleep assertion is in the ignore list (default `["RustDesk"]`).
A video, a call or any other app keeping the screen on is respected.

- No app holds the screen: it runs `pmset displaysleepnow`.
- Only ignored apps hold the screen (a remote session is active): it dims the built-in backlight to 0 instead.
  A real display sleep during a remote session stops remote input and locks the Mac, while a dimmed screen keeps screen capture and input working.
- The saved brightness is restored on the next input of any kind, local or remote, and on Quit.
  It is also saved in the config file, so a crash or kill while dimmed is undone at the next start.
  While dimmed, the brightness is set to 0 again if macOS raises it.

It changes the screen-lock setting only through the opt-in Require password item (see Screen lock).
The only time it changes `pmset` settings or uses `sudo` is the opt-in lid toggle, which runs `sudo pmset -a disablesleep` through a one-time rule (see Lid).

## Download

Apple Silicon (arm64) Macs can download `screen-nap-v0.1.0-macos-arm64.zip` from the Releases page at `https://github.com/chihuy105/screen-nap/releases`, while Intel Macs build from source (see Build from source).

```sh
unzip screen-nap-v0.1.0-macos-arm64.zip
xattr -d com.apple.quarantine screen-nap
mkdir -p ~/.cargo/bin
mv screen-nap ~/.cargo/bin/
~/.cargo/bin/screen-nap
```

The binary is unsigned, so `xattr -d com.apple.quarantine` clears the macOS download flag that otherwise blocks the first launch.
`~/.cargo/bin/screen-nap` is the path Open at login expects, which is why the binary is moved there.

## Build from source

```sh
brew install rust
cargo install --path .
screen-nap
```

Or tick Open at login in the menu so it starts at each login.
Open at login needs the installed binary at `~/.cargo/bin/screen-nap`, not a build from `target/`.

## Menu

- Status line: `Screen off after <n> min idle`, `Paused`, `Kept on by <apps>`, `Screen dimmed during remote session`, `Stays awake with lid closed`, `Battery below 20%, lid sleep left on`, `Lid sleep restored: battery below 20%` or `Error: <message>`.
- Enabled: pause or resume the watcher.
- Turn screen off after: 1, 2, 5, 10, 15 or 30 minutes (default 5).
- Turn screen off now: dims the backlight when an ignored app holds the screen, otherwise sleeps the display.
- Stay awake with lid closed: see Lid.
- Require password after screen turns off: see Screen lock.
- Open at login: writes or removes `~/Library/LaunchAgents/com.chiphan.screen-nap.plist`.
- Quit Screen Nap.

## Lid

The Stay awake with lid closed item keeps the Mac running with the lid shut by setting `pmset -a disablesleep 1`.
The checkbox always reflects what `pmset -g` reports.

One-time setup:

- The first time you tick it, macOS asks for your password once.
- That prompt installs `/etc/sudoers.d/screen-nap`, checked with `visudo` before it is moved into place, with exactly this line (your user name in place of `<user>`):

```
<user> ALL=(root) NOPASSWD: /usr/bin/pmset -a disablesleep 0, /usr/bin/pmset -a disablesleep 1
```

- After that, toggling needs no password.
- Cancelling the prompt changes nothing.
- Remove the rule with `sudo rm /etc/sudoers.d/screen-nap`.

Safety:

- It is turned off automatically when Screen Nap ends, whether through Quit or any other ending the app gets to handle.
- It is turned off automatically when the Mac runs on battery below 20%, and turning it on is refused in that state.
- Starting Screen Nap changes nothing.
  If it is already on, the item shows checked and the status says so.
- A crash, kill or forced restart leaves it on until the app runs again and you turn it off, or you run `sudo pmset -a disablesleep 0`, which needs no password once the rule exists.
- While it is on, the Apple menu Sleep and the power-button sleep are ignored.
- A Mac running inside a closed bag can overheat, so do not carry it that way while this is on.

## Screen lock

The Require password after screen turns off item switches the macOS screen lock between immediate and off.
The checkbox always reflects what `sysadminctl -screenLock status` reports.

- Each time you click it, a dialog asks for your Mac login password.
- The password is passed to `/usr/sbin/sysadminctl -screenLock immediate|off -password -` through stdin, never on the command line, because the command line is visible to every process through `ps`.
- It is not logged, stored or written into any script.
- Clearing it from memory is best effort: the buffers Screen Nap owns are zeroed before they are dropped, but copies made by macOS or by the child processes are out of its control.
- Cancelling the dialog changes nothing.
- If macOS does not accept the password, the status shows `Error: password not accepted`.
- Turning it back on always sets `immediate`.

Security note: with the lock off, anyone at the Mac can use it once the screen comes back.
A remote RustDesk session is unaffected either way, because dimming never locks the Mac.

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
`dimmed_from` appears only while the backlight is dimmed and holds the brightness to restore.
Edit the file while the app is not running, then start it again.

## Caveats

- Dimming uses the private macOS DisplayServices API, which Apple can change without notice.
  The panel is dark but not powered off.
- If the display cannot change brightness, nothing is done during a remote session and the status shows `Error: cannot dim this display`.
- The system `displaysleep` setting still applies when nothing holds the screen, so a lower system value wins.
- When nothing holds the screen and the display really sleeps, a Mac set to lock on display sleep shows the lock screen.
- `disablesleep` is undocumented and Apple can change it without notice, like the DisplayServices API above.
- Open at login takes effect at the next login.
