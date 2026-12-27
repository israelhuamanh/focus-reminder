<div align="center">

# ⏱️ Focus Reminder

**Ultralight native desktop reminder overlay for Google Calendar & Notion**  
*Built with Rust, Tauri v2, Tokio, and Apple Human Interface Guidelines (HIG)*

[![Rust](https://img.shields.io/badge/Rust-2021-orange?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Tauri v2](https://img.shields.io/badge/Tauri-v2-24C8DB?logo=tauri&logoColor=white)](https://v2.tauri.app/)
[![Tokio](https://img.shields.io/badge/Async-Tokio-000000?logo=rust&logoColor=white)](https://tokio.rs/)
[![Apple HIG](https://img.shields.io/badge/Design-Apple%20HIG%20%7C%20Liquid%20Glass-0A84FF?logo=apple&logoColor=white)](https://developer.apple.com/design/human-interface-guidelines/)
[![License: MIT](https://img.shields.io/badge/License-MIT-34C759.svg)](LICENSE)

</div>

---

## Overview

**Focus Reminder** is a lightweight, privacy-first desktop application designed to eliminate missed meetings and deep-work transitions. It runs silently in the **System Tray** with minimal memory overhead (< 30 MB RAM) and, at the exact millisecond a scheduled event or task begins, deploys a **fullscreen, always-on-top translucent overlay** directly over all open windows.

It supports **Google Calendar** and **Notion** (individually or simultaneously) with **1-click browser OAuth 2.0**, automatic Notion database/column discovery, and bidirectional task completion.

---

## Key Features

- **Silent Background Footprint:** Starts hidden (`visible: false`, `skipTaskbar: true`) and lives exclusively in the System Tray. The Settings window is instantiated on-demand and destroyed on close to keep background RAM minimal.
- **Millisecond-Precision Scheduling (`tokio`):** Polls active sources for the next 24 hours, calculates exact deltas (`event_start - now`), and schedules lightweight `tokio::time::sleep` tasks with deduplication by `(event_id, start_timestamp)`.
- **Dual-Source Engine (Google Calendar + Notion):**
  - **Google Calendar API v3:** 1-click OAuth 2.0 loopback flow (`calendar.readonly`) with automatic token refresh.
  - **Notion API (Public OAuth 2.0):** Works with *any* Notion template or calendar database. Automatically discovers shared databases, detects `title`, `date`, and `status`/`checkbox` properties, and marks tasks as **Done** in Notion when dismissed.
- **Apple HIG & Liquid Glass Craftsmanship:**
  - Authentic SF Pro typographic scale (`title1`, `headline`, `subhead`, `footnote`) with size-dependent optical tracking.
  - `backdrop-filter: blur(28px) saturate(1.4)` vibrancy overlay + native `window-vibrancy` (Acrylic on Windows / `NSVisualEffectView` on macOS).
  - Continuous squircle geometry, native Dark Mode, Apple spring timing (`cubic-bezier(0.16, 1, 0.3, 1)`), keyboard-first controls (`Enter` to complete, `Esc` to snooze 10 min), and accessibility support (`prefers-reduced-motion`, `prefers-contrast`).
- **100% Local & Private:** Zero intermediary backend servers. Tokens and preferences remain exclusively in the user's local OS configuration directory.

---

## Architecture

```mermaid
flowchart TD
    subgraph OS["Operating System (Windows / macOS)"]
        Tray["System Tray Icon & Menu"]
        Overlay["Native Overlay Window\nFrameless · Transparent · Always-on-Top"]
        SettingsWin["On-Demand Settings Window\nDestroyed on close"]
    end

    subgraph Core["Rust Core (Tauri v2 + Tokio)"]
        Main["main.rs\nOrchestrator · Tray · IPC Commands"]
        Settings["settings.rs\nPersistent Config (settings.json)"]
        Auth["auth.rs\nGoogle OAuth 2.0 Loopback (:8989)"]
        GCal["calendar.rs\nGoogle Calendar API v3 Client"]
        Notion["notion.rs\nNotion OAuth (:8990) · Schema Discovery · PATCH Done"]
        Sched["scheduler.rs\nDual Polling · Exact Millisecond Tokio Timers"]
    end

    subgraph UI["Frontend WebView (Zero-Framework Vanilla Web)"]
        OverlayUI["ui/index.html · style.css · main.js\nLiquid Glass Fullscreen Reminder"]
        SettingsUI["ui/settings.html · settings.css · settings.js\nApple HIG Grouped Settings Form"]
    end

    Tray --> Main
    Main --> SettingsWin
    Main --> Auth
    Main --> Sched
    Main --> Settings
    Sched --> GCal
    Sched --> Notion
    Sched -->|"0 ms trigger:\nshow · fullscreen · focus"| Overlay
    Sched <-->|"Tauri IPC"| OverlayUI
    SettingsWin --- SettingsUI
    Overlay --- OverlayUI
```

---

## Project Structure

```text
focus-reminder/
├── src-tauri/
│   ├── Cargo.toml                 # Rust dependencies & release size optimizations (LTO, opt-level="z")
│   ├── tauri.conf.json            # Tauri v2 global IPC, transparent hidden window config
│   ├── capabilities/
│   │   └── default.json           # Tauri v2 ACL permissions for "main" and "settings" windows
│   ├── build.rs                   # Tauri build script
│   ├── icons/                     # Custom Apple-style squircle icons (.png & .ico)
│   └── src/
│       ├── main.rs                # App entry, System Tray, on-demand Settings & IPC handlers
│       ├── settings.rs            # Unified settings store with compile-time OAuth env support
│       ├── auth.rs                # Google OAuth 2.0 loopback server & token auto-refresh
│       ├── calendar.rs            # Google Calendar API v3 client
│       ├── notion.rs              # Notion OAuth 2.0, database/schema discovery & task completion
│       └── scheduler.rs           # Dual-source Tokio millisecond scheduler & snooze engine
├── ui/
│   ├── index.html                 # Semantic fullscreen reminder overlay (WAI-ARIA)
│   ├── style.css                  # Apple HIG tokens, Liquid Glass, Dark Mode & spring curves
│   ├── main.js                    # Overlay IPC bridge & keyboard shortcuts (Enter / Esc)
│   ├── settings.html              # Visual 1-click Connections & Sources window
│   ├── settings.css               # Apple HIG grouped form, switches & toolbar vibrancy
│   └── settings.js                # OAuth triggers, Notion template picker & browser demo mode
├── oauth_credentials.example.json # Example OAuth credentials template
├── LICENSE                        # MIT License
└── README.md
```

---

## Getting Started

### Prerequisites

- **Rust** (`1.78+`) & **Cargo**
- **Node.js** (`18+`) *(optional, for `@tauri-apps/cli`)*
- **Windows:** Visual Studio Build Tools (Desktop development with C++) & Edge WebView2 (pre-installed on Windows 10/11)

### Run in Development

```powershell
# Optional: inject your OAuth app credentials for 1-click browser login
$env:GOOGLE_CLIENT_ID="YOUR_GOOGLE_CLIENT_ID.apps.googleusercontent.com"
$env:GOOGLE_CLIENT_SECRET="YOUR_GOOGLE_CLIENT_SECRET"
$env:NOTION_CLIENT_ID="YOUR_NOTION_OAUTH_CLIENT_ID"
$env:NOTION_CLIENT_SECRET="YOUR_NOTION_OAUTH_CLIENT_SECRET"

cd src-tauri
cargo run
```

### Build Optimized Release Binary

```powershell
cd src-tauri
cargo build --release
# Output: src-tauri/target/release/focus-reminder.exe
```

---

## License

Distributed under the **MIT License**. See [LICENSE](LICENSE) for more information.
