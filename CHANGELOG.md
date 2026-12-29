# Changelog

## 0.2.0 — 2026-12-29

Adds Windows support, live room customization and themes, and a guided onboarding tour.

- **Windows support (`x86_64`):** native Windows collector (processor threads, memory, processes, PEB session-ID attribution, TCP connections, drives, laptop battery, and NVIDIA NVML via `nvml.dll`), Windows MSVC CI, and signed-provenance `syslounge-<tag>-windows-x86_64.zip` release archives.
- **Local-model GPU attribution:** checks loopback endpoints for single-worker Basalt, llama.cpp, and Ollama backends (with no credentials or arbitrary model paths exposed) to label loaded Qwen 4 workers and credit sessions connected through Basalt's local router.
- **Live room customization & themes:** docked non-modal Room settings panel with 4 one-click themes (Workshop, Midnight Studio, Retro Lab, Nordic) and live style pickers for Mood, Floor, Stage (Diorama plinth / Faded edges), Sofa, Rug, Bookshelf, Whiteboard, Computers, CPU cores, RAM, Internet, GPU, and Battery, plus Meters switch, Motion control, Bare-room mode, remembered camera view, and gentle idle camera drift.
- **Guided onboarding tour:** first-visit walkthrough that swings the camera smoothly to each hardware station and a live agent robot with short explanations, replayable anytime from the `?` button or Room settings.
- **Fixes & visual polish:** prevented doorway spawn/exit overlap stalls, hid all meter casings/beads and front contact shadows when Meters are off, clipped floor-lamp and door light pools to the floor edges, fixed core-memory deck rendering, and fixed Internet fiber pulses after style swaps plus storage drive bead overflow.

## 0.1.0 — 2026-12-27

First early release of SysLounge for Linux (`x86_64` and `aarch64`).

- **Live 3D room in your browser:** run `syslounge` to see running AI coding agent sessions, their helpers, and resting agents alongside your PC's processor threads, memory, NVIDIA graphics cards, network traffic, drives, and laptop battery.
- **Session load attribution:** matches processor, memory, NVIDIA graphics, and TCP internet traffic to Claude Code, Codex, OpenCode, and Hermes sessions, marking each reading as certain, likely, shared, or unknown. Shows whether Grok and Antigravity are installed and open.
- **Self-contained binary:** packs the live and demo web pages into `syslounge`, listens only on `127.0.0.1`, reuses an already-running instance on the same port, and opens the page in a graphical session unless `--no-open` is passed.
- **Demo mode:** `syslounge demo` opens the room with made-up data and reads nothing from your PC.
- **CLI & diagnostics:** `syslounge watch` and `syslounge snapshot` print JSON readings to stdout; `syslounge doctor` reports which hardware sources and agent logs can be read; `syslounge autostart on|off|status` manages a systemd user unit without running `systemctl`.
- **Installer:** `install.sh` downloads a Linux release archive, verifies its SHA-256 checksum and archive paths, and installs to `~/.local/bin` without `sudo`.
