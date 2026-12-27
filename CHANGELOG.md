# Changelog

## 0.1.0 — 2026-12-27

First early release of SysLounge for Linux (`x86_64` and `aarch64`).

- **Live 3D room in your browser:** run `syslounge` to see running AI coding agent sessions, their helpers, and resting agents alongside your PC's processor threads, memory, NVIDIA graphics cards, network traffic, drives, and laptop battery.
- **Session load attribution:** matches processor, memory, NVIDIA graphics, and TCP internet traffic to Claude Code, Codex, OpenCode, and Hermes sessions, marking each reading as certain, likely, shared, or unknown. Shows whether Grok and Antigravity are installed and open.
- **Self-contained binary:** packs the live and demo web pages into `syslounge`, listens only on `127.0.0.1`, reuses an already-running instance on the same port, and opens the page in a graphical session unless `--no-open` is passed.
- **Demo mode:** `syslounge demo` opens the room with made-up data and reads nothing from your PC.
- **CLI & diagnostics:** `syslounge watch` and `syslounge snapshot` print JSON readings to stdout; `syslounge doctor` reports which hardware sources and agent logs can be read; `syslounge autostart on|off|status` manages a systemd user unit without running `systemctl`.
- **Installer:** `install.sh` downloads a Linux release archive, verifies its SHA-256 checksum and archive paths, and installs to `~/.local/bin` without `sudo`.
