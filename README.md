# Edition XS

A small Windows tray app (one exe, written in Rust) that drives [Equalizer APO](https://sourceforge.net/projects/equalizerapo/). Made for the HiFiMAN Edition XS, works with any headphone or IEM.

- **App rules.** "When this app opens, switch to this EQ", plus the Dolby Access profile if you want. It switches back when the app closes. Rules can also react to the song or video that is playing.
- **Any headphone.** Drop an EQ file on the window (Equalizer APO, AutoEq, squig.link export, GraphicEQ), or search the [AutoEq](https://github.com/jaakkopasanen/AutoEq) database. The modes (Impressive, Club Punch, Basshead, Valorant) then work on top of it. If each headphone has its own output, the app follows the Windows output.
- **You can see that it works.** The Home page shows a live level meter, the EQ curve that is really on disk, a check of every link in the chain with a button to fix it, and a list of what it did. "Hear it without EQ" compares at the same loudness. The tray icon takes the colour of the mode and gets an orange dot when something is wrong.
- **Hearing test.** Finds the treble peaks that come from your own ears and evens them out, separately for each headphone.
- **Quiet listening.** Optional bass and treble lift when Windows volume is low.
- **Updates itself** from this repo's releases.

## Install

1. Install Equalizer APO and tick your headphone's output in its device list.
2. Download `edition-xs.exe` from [Releases](https://github.com/aw4no/edition-xs/releases/latest) and run it. It adds itself to start-up and opens its window.
3. If the Home page shows a red or orange dot, press the button next to it. "Connect" makes Equalizer APO load this app's file for your output (your old `config.txt` is backed up; other outputs are not touched).

Clicking the tray icon opens the window. Right-click for quick switching.

## Good to know

- The Edition XS presets are tuned for the CustomCans SG41 supergrille mod with stock pads. The stock-grille versions ship too (same file names without "CustomCans").
- A mode you pick by hand stays until an app with its own rule opens or closes, or until you choose Automatic.
- If several rules apply, the app in front wins, then the one higher in the list.
- Dolby Access has to be open (minimised is fine) for its profile to be switched. The app opens it minimised at start-up; you can turn that off.

## Files

| Where | What |
|---|---|
| `%APPDATA%\edition-xs\config.toml` | all settings (reloaded when saved) |
| `%APPDATA%\edition-xs\log.txt` | what it did and why |
| `<APO config>\XS\active.txt` | written by the app; the one file Equalizer APO loads |
| `<APO config>\XS\presets\` | EQ files, one folder per added headphone |

## Build

`cargo build --release` on Windows. CI builds every push, and publishes a release when the version in `Cargo.toml` is new. On other systems `cargo run` opens the window with stand-in data, which is handy for working on the interface.
