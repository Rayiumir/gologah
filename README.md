<p align="center">
  <img src="logo/logo.png" alt="Gologah logo" width="128">
</p>

<h1 align="center">Gologah</h1>

<p align="center">
  Find your system's bottlenecks and see each game's hardware limits.
</p>

<p align="center">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-2024-orange?logo=rust">
  <img alt="Platforms" src="https://img.shields.io/badge/platform-Windows%2010%2F11%20%7C%20Linux-blue">
  <img alt="License" src="https://img.shields.io/badge/license-GPL--3.0-green">
  <img alt="UI" src="https://img.shields.io/badge/UI-Rune-6c5ce7">
</p>

<div align="center">
   <a href="https://www.producthunt.com/products/gologah?embed=true&amp;utm_source=badge-featured&amp;utm_medium=badge&amp;utm_campaign=badge-gologah" target="_blank" rel="noopener noreferrer">
     <img alt="Gologah - monitoring-game, monitoring-hardware | Product Hunt" width="250" height="54" src="https://api.producthunt.com/widgets/embed-image/v1/featured.svg?post_id=1335109&amp;theme=light&amp;t=1795956831933">
   </a>
</div>

---

**Gologah** (Persian for *bottleneck*) is an open-source desktop app written in Rust with the [Rune](https://github.com/anomalyco/rune) UI. It detects your hardware, tells you which part is holding the rest back, and shows where your system stands for each game: below minimum, minimum, recommended, or above.

## Contents

[Features](#features) | [Screenshots](#screenshots) | [Installation](#installation) | [Using the app](#using-the-app) | [Adding games](#adding-games) | [How it works](#how-it-works) | [Development](#development)
 | [Privacy](#privacy) | [License](#license)

## Features

- **Hardware detection:** CPU (model, cores, threads), all detected GPUs with stable adapter identities and VRAM, RAM, swap, and disks (SSD or HDD).
- **Bottleneck analysis:** CPU/GPU balance, RAM and VRAM shortage, core count, mechanical or nearly full disks, and the graphics preset to expect at 1080p.
- **Live monitor:** samples CPU (total and busiest core), a selected GPU, VRAM, RAM, disk activity and CPU temperature every second. It draws a 90-second chart, diagnoses the bottleneck from the last 30 seconds, and can save sessions to local SQLite for CSV export and reports.
- **Installed games:** finds **Steam** (all libraries) and **Epic Games** titles and compares your system with each game's official minimum and recommended specs.
- **Steam search:** look up any game on the Steam store by name. Requirements are fetched straight from Steam, cached locally with freshness details, and can be refreshed without losing the cached result on a network failure.
- **Benchmarks and FPS estimates:** import and export source-attributed CPU/GPU and game observations. Estimates require an exact game, hardware and graphics profile match; the displayed range includes confidence and source dates.
- **Hybrid GPU profiles:** choose a telemetry adapter and a per-game GPU for benchmark matching. System or driver graphics preferences still control which adapter actually runs each game.
- **HTML report:** all results in one shareable file, with the Vazirmatn font embedded, right-to-left support and a dark mode.
- **Persistent settings:** language, manual CPU/GPU model and an extra games file are remembered between runs.

## Screenshots

<table class="table">
  <thead>
    <tr>
      <th scope="col" width="1000px">System</th>
      <th scope="col" width="1000px">Monitor</th>
      <th scope="col" width="1000px">Games</th>
      <th scope="col" width="1000px">Steam results</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td>
        <img src="./screenshots/1-system.png" width="100%" alt="System">
      </td>
      </td>
      <td>
        <img src="./screenshots/2-monitor.png" width="100%" alt="Monitor">
      </td>
      <td>
        <img src="./screenshots/3-games.png" width="100%" alt="Games">
      </td>
      <td>
        <img src="./screenshots/4-steam-results.png" width="100%" alt="Steam results">
      </td>
    </tr>
  </tbody>
</table>

<table class="table">
  <thead>
    <tr>
      <th scope="col" width="1000px">Steam</th>
      <th scope="col" width="1000px">Settings</th>
      <th scope="col" width="1000px">Language</th>
      <th scope="col" width="1000px">Report saved</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td>
        <img src="./screenshots/5-steam.png" width="100%" alt="Steam">
      </td>
      </td>
      <td>
        <img src="./screenshots/6-settings.png" width="100%" alt="Settings">
      </td>
      <td>
        <img src="./screenshots/7-language.png" width="100%" alt="Language">
      </td>
      <td>
        <img src="./screenshots/8-report-saved.png" width="100%" alt="Report saved">
      </td>
    </tr>
  </tbody>
</table>

> Hardware and game data in these screenshots are sample values.

## Installation

### Install on Debian or Ubuntu

Download the `.deb` package from the Linux artifact in a successful [Build workflow run](https://github.com/Rayiumir/gologah/actions/workflows/build.yml), extract the downloaded artifact, and install it with:

```bash
sudo apt install ./gologah_*.deb
```

The package installs Gologah in the applications menu and resolves its declared runtime dependencies.

### Requirements

- [Rust](https://rustup.rs), stable toolchain. The project uses edition 2024.
- **Linux:** the following packages are needed to build:

  ```bash
  # Debian / Ubuntu / Linux Mint
  sudo apt install build-essential pkg-config libxkbcommon-dev libwayland-dev
  ```

  The file dialogs use the XDG Desktop Portal, which GNOME, KDE and Cinnamon ship by default.
- **Windows:** Visual Studio Build Tools with the "Desktop development with C++" workload.

### Build and run

```bash
git clone https://github.com/Rayiumir/gologah.git
cd gologah/
cargo run
```

## Using the app

The app has five pages, chosen from the bar at the top. Change the language from the dropdown in the corner of the header.

### 1. System

Shows your hardware, the relative CPU and GPU indices (100 = top tier), and the graphics preset to expect for new games at 1080p. Below that is a list of bottlenecks and warnings, each with advice on how to fix it.

At the bottom of the page, **Save report…** writes an HTML report with your hardware, bottlenecks, every game's verdict and the live monitoring result. After saving, **Open** shows it in your browser.

### 2. Live monitor

Leave the app open while you play. Current usage is shown with a 90-second chart, and the last 30 seconds are used to decide whether:

- you are **GPU-bound** (the graphics card is fully loaded, which is normal in games),
- you are **CPU-bound** (including when only one core is maxed out),
- or RAM, VRAM, disk or CPU temperature is limiting you.

Choose **Auto · busiest** to follow the adapter with the highest reported load, or select a detected GPU. Start a recording session to keep its samples in the local database; saved sessions can be reviewed and exported as CSV. The GPU choice controls telemetry and history labels. Use your operating system or driver settings to assign a game to an adapter.

### 3. Games

Lists installed games and the games in the built-in database. Each game shows its overall verdict, the limiting part, and the expected quality (for example "Low · ~30 FPS @1080p"). Click a game to open a part-by-part comparison against the minimum and recommended specs. Select the GPU profile to match FPS observations; the app only displays an estimate when the imported records match the game, hardware and settings exactly.

| Verdict | Meaning |
|---|---|
| Below min | At least one part is weaker than the minimum requirement |
| Minimum | The game runs, at low settings |
| Recommended | The experience the publisher intended |
| Exceeds | Headroom for higher settings |
| Unknown | A part wasn't found in the database |

### 4. Steam search

Type a game name (English names work best) and press Enter. Pick a game from the results to see the full comparison, along with the original requirement text from Steam. **Open in Steam** opens the game's store page in your browser.

### 5. Settings

- **Hardware detection:** if the CPU or GPU was detected wrongly, type the model (for example `i5-12400` or `RTX 3060`) and click **Apply and detect again**. **Back to automatic** clears it.
- **More games:** add a JSON file with your own games. The format is described in [Adding games](#adding-games).
- **FPS profile:** select the resolution, quality, upscaler and mode used to match imported benchmark observations.
- **Benchmark data:** import or export JSON bundles with source details and review saved component scores.
- **Monitor history:** set how long completed sessions stay in local SQLite, or keep them indefinitely.

Settings are stored in:

| OS | Path |
|---|---|
| Windows | `%APPDATA%\gologah\settings.json` |
| Linux | `~/.config/gologah/settings.json` (or `$XDG_CONFIG_HOME/gologah/`) |

## Adding games

Create a JSON file with the same structure as [`data/games.json`](data/games.json) and add it from **Settings → Choose file…**. A game with the same name as a built-in one replaces it.

```json
{
  "games": [
    {
      "name": "Cyberpunk 2077",
      "steam_appid": 1091500,
      "storage_gb": 70,
      "ssd": true,
      "minimum": {
        "cpu": ["i7-6700", "ryzen 5 1600"],
        "gpu": ["gtx 1060", "rx 580"],
        "ram_gb": 12,
        "vram_gb": 6
      },
      "recommended": {
        "cpu": ["i7-12700", "ryzen 7 7800x3d"],
        "gpu": ["rtx 2060 super", "rx 5700 xt"],
        "ram_gb": 16,
        "vram_gb": 8
      }
    }
  ]
}
```

- `cpu` and `gpu` list alternatives. The weakest listed part sets the bar.
- `ssd: true` means the publisher requires an SSD.
- Part names must exist in [`data/hardware.json`](data/hardware.json). Unknown parts show as *Unknown*.
- For games that aren't listed, the **Steam search** page is usually quicker.

## Benchmark bundles

The Settings page imports and exports version 1 JSON benchmark bundles. Game observations include the game, CPU, GPU, resolution, quality preset, upscaler and mode, measured low/average/maximum FPS, an RFC 3339 capture date, and a source name. Component scores use the `component_scores` array with `component` set to `cpu` or `gpu`, model, benchmark name, score, unit, date, and source. Source URLs, driver version, and notes are optional. Duplicate observations are ignored. FPS estimates use only records that match the selected game, hardware, and settings. The confidence score reflects sample count, source links, source diversity, and data recency.

```json
{
  "version": 1,
  "observations": [
    {
      "game_id": "cyberpunk2077",
      "game_name": "Cyberpunk 2077",
      "cpu_model": "i5-12400f",
      "gpu_model": "rtx 3060",
      "resolution_width": 1920,
      "resolution_height": 1080,
      "preset": "High",
      "upscaler": "DLSS",
      "upscaler_mode": "Quality",
      "fps_low": 54.0,
      "fps_average": 72.0,
      "fps_max": 88.0,
      "captured_at": "2026-11-20T12:00:00Z",
      "source_name": "Benchmark source",
      "source_url": "https://example.com/benchmark",
      "driver_version": "driver version"
    }
  ],
  "component_scores": [
    {
      "component": "gpu",
      "model": "rtx 3060",
      "benchmark_name": "Example benchmark suite",
      "score": 1234.0,
      "unit": "points",
      "captured_at": "2026-11-20T12:00:00Z",
      "source_name": "Benchmark source",
      "source_url": "https://example.com/benchmark",
      "notes": "Test configuration"
    }
  ]
}
```

The values above show the bundle format only. Import measurements from a real test and keep its original source information.

## How it works

- **Part scores:** every CPU and GPU has a relative score in [`data/hardware.json`](data/hardware.json). Intel Core and AMD Ryzen CPUs that aren't listed are estimated from their generation and tier. Scores are for relative comparison and are not benchmarks.
- **CPU/GPU balance:** a GPU-to-CPU score ratio above 1.6 means the CPU holds the GPU back. Below 0.45, the GPU is the weak link.
- **Live diagnosis:**
  - Average GPU usage of 90% or more means GPU-bound.
  - CPU at 85% or more, or one core at 92% or more while the GPU waits, means CPU-bound.
  - RAM, VRAM, disk and temperature are judged by their 95th percentile.
- **Steam:** uses the public store endpoints (`storesearch` and `appdetails`) and extracts part names from the requirement text.

## Development

```bash
cargo test                                   # run tests
cargo clippy --all-targets -- -D warnings    # lint
```

To take screenshots without real hardware, run one of the sample scenes from `src/app/demo.rs` in a debug build:

```bash
cargo run -- --snap system.png --scene system
```

Available scenes: `system`, `monitor`, `games`, `steam`, `steam-results`, `settings`, `language`, `report-saved`, and the English versions `system-en`, `games-en` and `steam-en`.

## Privacy

Gologah runs locally. Your hardware, games and monitor history stay on your device.

The only optional network call of its own (besides the update check and Steam lookups) is an **anonymous "still installed" ping**. It is off until you choose *Allow* on first run (or turn it on in **Settings**). When on, it sends one small request per day containing exactly three things: a random install id, the app version and the operating system (see [`src/usage.rs`](src/usage.rs)). Turning it off deletes the id from your device. The server code is in [`worker/`](worker/): it keeps only `last_seen` per id and publishes a total, shown on the project site as the number of active users.

## License

Gologah is released under the [GPL-3.0](LICENSE) license.

The [Vazirmatn](https://github.com/rastikerdar/vazirmatn) font by Saber Rastikerdar is embedded under the [SIL Open Font License 1.1](assets/fonts/Vazirmatn-LICENSE.txt). Game requirements come from the Steam store and the publishers' official listings.

