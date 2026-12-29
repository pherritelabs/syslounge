# SysLounge

See what your PC and AI agents are up to.

SysLounge is a system monitor for Linux and Windows in the shape of a live 3D room in your browser. Watch your processor, memory, graphics card and network, and see which AI coding agent is using what.

[Try the interactive demo](https://pherrite.com/syslounge/demo/) · [Download v0.2.0](https://github.com/pherritelabs/syslounge/releases/tag/v0.2.0) · [Changelog](CHANGELOG.md)

![SysLounge live 3D room](docs/room.png)

## Early version

This is `0.2.0`, an early release. So far it has been tried on Pop!_OS Linux (a desktop PC with two NVIDIA graphics cards and 28 processor threads, and a MacBook with Intel graphics) and on Windows 11 (a laptop with Intel integrated graphics). Expect rough edges on other setups, and please report what you run into.

## Install

Download and verify the release archive for Linux (`x86_64` or `aarch64`):

```sh
curl -fsSL https://raw.githubusercontent.com/pherritelabs/syslounge/main/install.sh | sh
```

To check the script first, or to install a specific version:

```sh
curl -fsSL -o install.sh https://raw.githubusercontent.com/pherritelabs/syslounge/main/install.sh
less install.sh
sh install.sh --version v0.2.0
```

You can also download an archive and `SHA256SUMS` from the [releases page](https://github.com/pherritelabs/syslounge/releases), check `sha256sum -c SHA256SUMS` (and optionally `gh attestation verify`), and place `syslounge` in `~/.local/bin`.

The installer checks the SHA-256 sum before unpacking, installs to `~/.local/bin` (or `$PREFIX/bin`), never uses `sudo`, and never edits your shell files.

### Windows

Download the [Windows x64 ZIP](https://github.com/pherritelabs/syslounge/releases/download/v0.2.0/syslounge-v0.2.0-windows-x86_64.zip) and [SHA256SUMS](https://github.com/pherritelabs/syslounge/releases/download/v0.2.0/SHA256SUMS). Check the hash in PowerShell:

```powershell
Get-FileHash .\syslounge-v0.2.0-windows-x86_64.zip -Algorithm SHA256
```

Compare it with the matching line in `SHA256SUMS`, unpack the zip, and run `syslounge.exe` (or `.\syslounge.exe demo`). `syslounge autostart` is Linux-only for now.

## Start

```sh
syslounge
```

**"Command not found"?** Right after the first install, your terminal may not look in `~/.local/bin` yet. Start it with `~/.local/bin/syslounge`, or log out of your PC and in again.

This listens on `127.0.0.1:8795` and opens the page in your browser. If SysLounge is already running there, it only opens the page. Use `--no-open` to print the address without opening a browser, or `--port <port>` to choose another port.

Other commands:

- `syslounge demo` — open the demo room with made-up data; reads nothing from your PC. It uses port 8797, so it can run beside the real one.
- `syslounge doctor` — report which hardware sources and agent logs can be read.
- `syslounge autostart on|off|status` — write, remove, or check a systemd user unit, then print the `systemctl --user` commands for you to run.
- `syslounge watch` / `syslounge snapshot` — print live JSON readings to stdout.

## What the colours mean

- **Grey-white** — an agent at rest.
- **A colour** — a running session.
- **The same colour on the hardware** — the load that session causes.
- **White** — everything else on the PC.
- **Stripes** — "likely" attribution, where the match is not certain.

## Customize & tour

Open the sliders button in the top bar to switch between one-click themes (Workshop, Midnight Studio, Retro Lab, Nordic), customize individual stations live (Floor, Stage, Sofa, Rug, Bookshelf, Whiteboard, Computers, CPU cores, RAM, Internet, GPU, Battery), hide room meters, toggle calm motion, or try the bare-room view.

![Room customization and faded-edge stage](docs/customize.png)

On your first visit a short tour swings the camera to each station and a live agent robot. Click **`?`** in the top bar (or **`Replay room tour`** inside Room settings) to run it again anytime.

![Guided onboarding tour](docs/tour.png)

## Agents

| Agent | What SysLounge shows |
|---|---|
| Claude Code | Sessions and load |
| Codex | Sessions and load |
| OpenCode | Sessions and load |
| Hermes | Sessions and load |
| Grok | Whether it is installed and open; its work is not shown yet |
| Antigravity | Whether it is installed and open; its work is not shown yet |

## What it reads

- [What it reads](docs/what-it-reads.md), and what it leaves alone
- [Where it can be wrong](docs/what-it-reads.md#where-it-can-be-wrong)

SysLounge makes no connection to any other computer, and runs as your normal user without admin rights. It never opens the files of your projects. The logs of your agents hold prompts, replies and commands in the same lines as the times and kinds of steps that it needs: such a line passes through its memory, is reduced to those, and is dropped. None of that text is kept, shown or sent.

Other users who are logged in on the same PC can open the page while it runs, and see your project names. Do not run it on a PC you share.

## What it costs

`syslounge watch` takes one reading a second. Its targets are under 2% of one processor thread in normal use, under 5% while the PC is busy, and under 60 MB of memory. On a 28-thread PC with two graphics cards, the current version took 1.31% of one thread at 7% PC load, 2.30% at 87% PC load, and 31 MB of memory.

| PC load | Share of one thread | Memory |
|---|---|---|
| Quiet (7% busy) | 1.31% | 31 MB |
| Busy (87% busy) | 2.30% | 31 MB |

**The open page costs much more than that.** In Firefox, with a large window and an RTX 4060, the room took a bit over half of one processor thread and about a quarter of the graphics card while nothing moved, and more while robots walked. A smaller window costs less, and a tab in the background draws nothing.

See [What it costs](docs/what-it-costs.md) for the full measurements and how to measure your own PC.

## Limits today

- **Operating system:** Linux (`x86_64` and `aarch64`) and Windows (`x86_64`). On Windows, processor temperature, per-drive read/write rates, and `autostart` are not available yet.
- **Graphics cards:** NVIDIA only (via `libnvidia-ml.so.1` on Linux or `nvml.dll` on Windows from the installed driver). AMD and Intel cards are not read.
- **Shared PCs:** other users logged in on the same PC can open the local page while it runs.

## Coming next

- The work of Grok and Antigravity
- Servers left running
- Drive traffic by session

## Remove

**Windows** — Close SysLounge and delete the extracted folder.

**Linux** — If you enabled autostart, stop and remove the user unit first:

```sh
syslounge autostart off
```

Then run the two `systemctl --user` commands it prints, and remove the binary:

```sh
rm ~/.local/bin/syslounge
```

(Or run `sh install.sh --uninstall`.)

---

Made by [Pherrite Labs](https://pherrite.com). The names of the agents belong to their owners, and SysLounge is not connected with them.
