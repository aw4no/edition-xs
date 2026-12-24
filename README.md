# Edition XS

A small tray app (one ~3 MB exe, written in Rust) for the HiFiMAN Edition XS that drives Equalizer APO:

1. **Auto EQ switching.** Picks a profile from the app in front or the game running. Valorant → Valorant tuning; everything else → Impressive v2; music titles → Club Punch or Harman. Rules live in `config.toml`. The default profiles are tuned for the CustomCans SG41 supergrille mod with stock pads; the stock-headphone versions ship too (same file names without "CustomCans") if you want to point a profile at them.
2. **Loudness EQ.** Adds a little bass and treble as you turn Windows volume down, so quiet listening doesn't sound thin.
3. **Personal hearing EQ.** A treble-matching test (1 kHz reference against 2–16 kHz bands) finds the peaks and dips that come from your own ears and fit, then writes a small EQ that runs on top of every profile.
4. **Dolby Access automation.** Switches Dolby Access to *Game* for Atmos games and *Movie* for video players and streaming sites.

It updates itself from this repo's GitHub Releases.

## Install

1. Download `edition-xs.exe` from [Releases](https://github.com/aw4no/edition-xs/releases/latest), put it anywhere (e.g. `C:\XS EQ Switcher`) and run it. On first run it adds itself to startup and opens its window.
2. In the **Equalizer APO Configuration Editor**, under your DX1 II / Edition XS device, add one row:
   `Include: C:\Program Files\EqualizerAPO\config\XS\active.txt`
   and remove the other EQ rows for that device (presets and HeSuVi are included through `active.txt`).
3. If the window says it can't write files, click **Fix permissions** and accept the admin prompt (once).

In HeSuVi, keep the "Beforehand" box empty, otherwise the EQ gets applied twice.

## Files

| Where | What |
|---|---|
| `%APPDATA%\edition-xs\config.toml` | profiles, rules, loudness, options (reloaded on save) |
| `%APPDATA%\edition-xs\log.txt` | what it switched and why |
| `<APO config>\XS\active.txt` | written by the app; the one file APO includes |
| `<APO config>\XS\presets\` | the EQ presets |
| `<APO config>\XS\personal.txt` | your hearing-test EQ |

## Rules

```toml
[[rules]]
name = "Valorant"
process = ["VALORANT-Win64-Shipping.exe"]
profile = "Valorant"

[[rules]]
name = "Movies"
process = ["vlc.exe"]
title = ["netflix", "prime video"]
dolby = "Movie"
```

The first matching rule decides the profile, and the first matching rule that sets `dolby` decides the Dolby profile. A pick you make from the tray menu stays until the automatic choice changes.

## Build

CI on `windows-latest` builds every push; a `v*` tag publishes a release. Locally: `cargo build --release`.
