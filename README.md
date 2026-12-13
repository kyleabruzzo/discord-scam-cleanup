<div align="center">

# Discord Ignore & Spam Cleanup

**A standalone, frosted-dark Windows desktop utility built in Rust to recover a Discord account after a token-logger spam wave.**

[![Language: Rust](https://img.shields.io/badge/Rust-1.75%2B-orange?style=for-the-badge&logo=rust)](https://www.rust-lang.org/)
[![Platform: Windows](https://img.shields.io/badge/Platform-Windows%20x64-0078D6?style=for-the-badge&logo=windows)](https://github.com/kyleabruzzo/discord-scam-cleanup)
[![UI: eframe / egui](https://img.shields.io/badge/UI-eframe%20%2F%20egui-2b2d42?style=for-the-badge)](https://github.com/emilk/egui)
[![Privacy: 100% Local](https://img.shields.io/badge/Token%20Handling-100%25%20Local-30D158?style=for-the-badge)](#privacy--local-auto-token-detection)
[![License: MIT](https://img.shields.io/badge/License-MIT-lightgrey?style=for-the-badge)](LICENSE)

<br/>

![Discord Ignore Cleanup Desktop UI](assets/showcase.png)

</div>

---

## Overview

When a token logger compromises a Discord account, it typically blasts **MrBeast / Vyro / crypto / casino promo** scam links or images across your DM contacts and **ignores** recipients so the outgoing messages and replies stay hidden from your inbox.

**Discord Ignore & Spam Cleanup** lets you:
1. **Automatically detect** your local Discord token on your machine (or paste one manually).
2. **Connect & verify** your account before running any actions.
3. **Scan** both ignored accounts and open DMs (or toggle **Only ignored**).
4. **Preview** every matched message with user avatars, timestamps, and match tags (`Link`, `Attachment`, `Keyword`).
5. **Test safely** on a single message or user before running **Run Full Cleanup**.

---

## Privacy & Local Auto-Token Detection

> [!IMPORTANT]
> **100% Local — Your Token Never Leaves Your Machine**
>
> This application includes an **automatic local token detector** (`Auto-Fill`) for convenience so you do not have to extract your token manually from DevTools.
> - It reads local LevelDB storage from **Discord** (`Discord`, `Discord Canary`, `Discord PTB` via Windows DPAPI `CryptUnprotectData` + AES-256-GCM decryption) and local Chromium browsers (`Chrome`, `Edge`, `Brave`).
> - Detected candidate tokens are validated directly against Discord's official `https://discord.com/api/v9/users/@me` endpoint.
> - **Your token stays strictly on your device.** It is never written to disk, never logged, and never transmitted to any third-party server, webhook, or analytics endpoint. All network traffic goes exclusively to `https://discord.com/api/v9` and `https://cdn.discordapp.com` (for user avatars).

---

## System Architecture

```mermaid
flowchart LR
    subgraph Local["Your Windows Machine (100% Local)"]
        LS["Discord / Browser Storage\n(Local State + LevelDB)"] -->|DPAPI + AES-256-GCM| TF["token_finder.rs\nLocal Token Detector"]
        TF -->|Auto-Fill| GUI["gui.rs\neframe / egui Desktop UI"]
        GUI -->|Controls & Filters| SC["scanner.rs\nScan & Cleanup Engine"]
        SC --> DC["discord.rs\nRate-Limit-Safe REST Client"]
    end

    DC <-->|HTTPS /users/@me, /relationships,\n/channels, /messages| API["Discord API v9\n(discord.com/api/v9)"]
    GUI <-->|GET Avatars| CDN["Discord CDN\n(cdn.discordapp.com)"]
```

---

## How the Scan & Recovery Pipeline Works

```mermaid
flowchart TD
    A["Launch App"] --> B["Auto-Detect Local Tokens"]
    B --> C["Validate via GET /users/@me"]
    C --> D["User Clicks Connect"]
    D --> E["Configure Filters\n(Hours, Delay ms, Limit, Keywords, Only ignored)"]
    E --> F["User Clicks Scan"]
    F --> G["Fetch /users/@me/relationships\n(user_ignored == true)"]
    F --> H{"Only ignored\nchecked?"}
    H -- No --> I["Fetch /users/@me/channels\n(All Open 1:1 DMs)"]
    H -- Yes --> J["Build Target List"]
    I --> J
    G --> J
    J --> K["Fetch Recent Messages per DM"]
    K --> L{"Matches Spam Rules?\n(Author == Me & Time Window &\nKeyword / Link / Attachment / All mine)"}
    L -- Yes --> M["Add to Preview List\nwith Match Badges"]
    L -- No --> N["Skip Message"]
    M --> O["User Reviews & Clicks\nDelete / Delete All & Unignore / Run Full Cleanup"]
```

---

## Rate-Limit-Safe Cleanup Sequence

```mermaid
sequenceDiagram
    participant U as User (GUI)
    participant S as scanner.rs
    participant D as discord.rs
    participant API as Discord API v9

    U->>S: Click "Run Full Cleanup"
    loop For each target user
        loop For each matched spam message
            S->>D: delete_message(channel_id, message_id)
            D->>API: DELETE /channels/{id}/messages/{id}
            alt 429 Too Many Requests
                API-->>D: retry_after (seconds)
                D->>D: Sleep retry_after + 0.3s
                D->>API: Retry DELETE
            else 200 / 204 OK
                API-->>D: Success
                D-->>S: Mark message deleted
            end
            S->>D: pace(delay_ms)
        end
        opt user.is_ignored && !user.unignored
            S->>D: unignore_user(user_id)
            D->>API: DELETE /users/@me/relationships/{id}/ignore
            API-->>D: 204 No Content
            D-->>S: Mark user unignored
            S->>D: pace(delay_ms)
        end
    end
```

---

## Features

| Feature | Description |
| :--- | :--- |
| **Native Desktop `.exe`** | Built with `eframe`/`egui` — zero console window, zero browser or local web server required. |
| **Local Auto-Token Fill** | Decrypts Discord `dQw4w9WgXcQ:` tokens via Windows DPAPI + AES-256-GCM and verifies them locally. |
| **Two-Step Connect & Scan** | Authenticate first with **Connect**, then run **Scan** with your chosen filters. |
| **Ignored + Open DMs** | Scans both ignored users and open DMs by default, or restrict to **Only ignored**. |
| **Rich Preview & Filters** | Live Discord avatars, `All / Spam / Pending / Done` segmented filter, search by username or ID. |
| **Selective or Full Cleanup** | Delete individual messages, clean & unignore a single user, or run **Run Full Cleanup**. |
| **Headless CLI Mode** | Optional `--headless`, `--auto-token`, and `--dry-run` flags for terminal-only execution. |

---

## Roadmap

| Status | Milestone | Details |
| :---: | :--- | :--- |
| ✅ | **Core Engine & Rate-Limit Pacing** | `429 Retry-After` handling, `X-RateLimit-*` backoff, configurable `delay_ms`. |
| ✅ | **Native Frosted-Dark Desktop UI** | `eframe`/`egui` app with animated blurred background, avatars, and segmented filters. |
| ✅ | **Local DPAPI + AES-GCM Auto-Fill** | Multi-source detection across Discord Stable/Canary/PTB and Chromium browsers. |
| ✅ | **Open DMs + Only Ignored Toggle** | Scan all open DMs or restrict strictly to ignored accounts. |
| 🚧 | **Export Scan Report (JSON / CSV)** | Save a local audit log of detected messages and cleaned accounts. |
| 📋 | **Custom Keyword Presets** | Save and load reusable keyword filter profiles locally. |

---

## Quick Start

1. Download `discord-ignore-cleanup.exe` from the [Releases](https://github.com/kyleabruzzo/discord-scam-cleanup/releases/latest) page (or build from source below).
2. Double-click `discord-ignore-cleanup.exe` — your local Discord token is automatically detected and filled (or click **Auto-Fill** / paste a token manually).
3. Click **Connect** to authenticate your account.
4. Configure scan options (`Hours`, `Delay ms`, `Limit`, `Keywords`, `All my msgs`, `Attachments`, `Only ignored`) and click **Scan**.
5. Inspect the detected messages, test on one user, then click **Run Full Cleanup**.

---

## Build from Source

Requires **Rust 1.75+** and **Visual Studio Build Tools / Windows SDK** on Windows.

```powershell
cargo build --release
.\target\release\discord-ignore-cleanup.exe
```

---

## CLI Options

```text
--token <TOKEN>        Discord user token (optional in GUI mode; auto-detected if omitted)
--auto-token           Auto-detect Discord token from local system storage in --headless mode
--headless             Run in terminal-only mode without opening the desktop GUI
--dry-run              Preview matching messages and users without deleting or unignoring (headless mode)
--hours <HOURS>        Lookback window in hours, 0 = all time (default: 168)
--limit <LIMIT>        Recent messages fetched per DM, max 100 (default: 50)
--delay-ms <MS>        Delay between API requests in ms (default: 1200)
--keywords <LIST>      Extra comma-separated keywords to match
--all-mine             Match all messages sent by you in the time window
--no-attachments       Do not match image/file attachments without keywords
--only-unignore        Skip deleting messages and only unignore users (headless mode)
--only-delete          Delete matching messages but keep users ignored (headless mode)
```

---

## Project Structure

```text
src/
  main.rs          CLI entrypoint and desktop GUI launch
  gui.rs           Native eframe/egui desktop interface & avatar cache
  token_finder.rs  Local Discord/browser token detection & DPAPI/AES-GCM decryption
  discord.rs       Discord REST client and rate-limit handling
  scanner.rs       Spam message matching, background scan, and cleanup actions
assets/
  showcase.png     Desktop application screenshot
```

---

## Disclaimer

Automating a user account token is against Discord's Terms of Service. This tool is intended strictly for recovering and cleaning up your own compromised account. Use reasonable `Delay ms` pacing (default `1200` ms) to avoid rate-limit locks.
