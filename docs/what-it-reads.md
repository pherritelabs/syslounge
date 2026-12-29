# What SysLounge reads

SysLounge shows which AI agent is making your PC work. To do that it looks at the programs that run, at the hardware, and at the logs of Claude Code, Codex, OpenCode and Hermes. This page lists every source, what it takes from each, and what it leaves alone. It describes the program as it is now: a command that prints its readings, or shows them on a page in your browser.

In short:

- It only watches, and never asks for admin rights. Run it as your normal user, not as root: see [Where it can be wrong](#where-it-can-be-wrong).
- It starts no other programs except your browser (through `xdg-open`, with the local address as its only argument) when you run `syslounge` or `syslounge demo` in a graphical session without `--no-open`.
- It never connects to another computer. Its output goes to your terminal, or wherever you point it. `syslounge serve` and `syslounge` also give readings to browsers on this PC: see [The page](#the-page).
- It writes no files during normal use. Only `syslounge autostart on|off` writes or removes one systemd user unit: `$XDG_CONFIG_HOME/systemd/user/syslounge.service` (`~/.config/systemd/user/syslounge.service` if `XDG_CONFIG_HOME` is unset). It never overwrites or removes a unit it did not write, and never runs `systemctl` itself.
- Of your own words it shows only names: those of projects, which are the folders you started an agent in, and those of running programs. A script of yours that you run by its name shows up under that name.

For a single GPU worker per backend, SysLounge checks local model status at most once every ten seconds while that worker remains present. It uses only loopback HTTP GET requests to Basalt (`18088/v1/models`), llama.cpp (`8080/v1/models`) and Ollama (`11434/api/ps`). No credentials or session data are sent. It displays the fixed label “Qwen 4” only when one loaded model matches. It never displays arbitrary model paths or aliases. Other ports, authentication, multiple workers, ambiguous models or unavailable endpoints can leave the ordinary program label in place. A session connected to Basalt’s Python parent on port 18088 can be credited with the GPU work.

## Programs

Linux shows these as files under `/proc`. A number there stands for one program.

| Source | What is taken | What is ignored | Why |
|---|---|---|---|
| The list of numbers in `/proc` | The numbers | Everything else in that folder | To know which programs run |
| `/proc/<number>/stat`, for every program that can be seen. Of the kernel's own threads, only the first one is kept | Its short name, the program that started it, when it started, the processor time of it and its ended children, the processor thread it last ran on, and whether it is a thread of the kernel | The other figures | To add up processor time, and to follow a program up to the agent that started it |
| `/proc/<number>/task/`, and `stat` in it, only for programs of a session | The processor time of each of its threads, and where each last ran | The other figures | To show which processor threads a session keeps busy |
| `/proc/<number>/statm` | Memory in use that is not shared | The other figures | To show memory use |
| The owner of the folder `/proc/<number>` | Whether the program is yours | | To leave other users' environments alone |
| `/proc/<number>/environ`, only for your own programs | Four values: `CLAUDE_CODE_SESSION_ID`, `CODEX_THREAD_ID`, `OPENCODE_SESSION_ID` and `HERMES_SESSION_ID`, and only if they have the form of an ID | Every other variable | Agents put this ID on each command they start. It says which session a program was started for. That is not always the one it works for: see [Where it can be wrong](#where-it-can-be-wrong) |
| `/proc/<number>/fd/`, when a connection has to be matched to a program | The numbers of open network connections | What else is open. The first 32 characters of such an entry are looked at, which can be the start of a file's path, and then dropped | To say which program a connection belongs to |

**About the environment.** It is one block of text, and Linux gives it out only as a whole. It can hold passwords and keys. So SysLounge reads the block, copies out the ID, and wipes the memory it was in. This happens in the first four readings that see a program, including those already running, and when its name changes. If it does not work, it is tried again now and then.

The name of a program is the short one that Linux keeps, at most 15 characters, such as `firefox`. The command line is never read. A program that belongs to no session is shown under the name of the topmost program above it, or itself, that does not merely start other programs (skipping login programs, desktop session starters and shells, terminals, shells, multiplexers and thin wrappers). If every program in that chain is a starter, it keeps its own name.

## The PC

| Source | What is taken | What is ignored | Why |
|---|---|---|---|
| `/proc/stat` | How busy each processor thread was | The other counters | To show the load of the processor |
| `/proc/meminfo` | Total and available memory | The other figures | To show memory use |
| `/proc/cpuinfo`, once | The name of the processor | The rest | To show it |
| `/sys/devices/system/cpu/present` and `/sys/devices/cpu_core/cpus`, once | How many processor threads there are, and which are the fast ones | | To draw the processor as it is |
| `/sys/class/net/`: for each network card with hardware behind it, `statistics/rx_bytes` and `tx_bytes` | Bytes received and sent | Addresses and settings. The names of the cards are not shown | To show network traffic in total |
| `/proc/self/mountinfo`, every 30 seconds, or when a drive comes or goes | Which file systems are in use, on which device, and where | Their options | To find the drives in use, and which of them holds the system and your home folder |
| `/sys/block`, `/sys/dev/block`, `/sys/class/block`, and links in `/dev`, at the same times | Which physical drive a file system lies on, and whether it is a hard disk or has no moving parts | Names, labels, models and serial numbers. A drive is shown only as "System", "Home" or "Drive 3" | The same |
| The size of each file system on a drive of this PC, at the same times | Total and used bytes. Network drives are not asked | What is on it | To show how full a drive is |
| `/proc/diskstats` | Bytes read and written, for each drive | The other counters | To show the traffic of the drives |
| `/sys/class/hwmon`: the sensors of the processor | Its temperature | Other sensors. Only their short names are looked at | To show how warm the processor is. A PC with no sensor of a known kind shows none |
| `/sys/devices/system/cpu/cpu*/`: `thermal_throttle/package_throttle_count`, and once `topology/physical_package_id` | How often the processor slowed itself down | | To show when it is too hot |
| `/sys/class/power_supply` | For each battery of the PC: charge, power, voltage, and whether it charges | Maker, model and serial number, and batteries of mice and headsets | To show the battery of a laptop |
| The clocks: time since start, time of day, and a running clock | The time | | To turn counters into figures per second, and to tell how old a log is |
| The size of a clock tick and of a memory page, how many files this program may open, and which user runs it | These four numbers | | To convert the figures above, to know which programs are yours, and to leave NVIDIA's library alone when run as root |

## Connections

| Source | What is taken | What is ignored | Why |
|---|---|---|---|
| Linux's own list of TCP connections, asked for over a local socket to the kernel (`NETLINK_SOCK_DIAG`) | Open connections and the places where programs wait for some: addresses, ports, byte counts, and the number that leads to the program | What is sent over them, which this list does not have | To show how much each program sends and receives, and which session is using a server on this PC |

Addresses and ports are used only inside the program, to tell the internet from your home network and to match the two ends of a connection within your PC. They are not in the output. That has only a count and two speeds for each program.

## Graphics cards

Only NVIDIA cards are read so far.

| Source | What is taken | What is ignored | Why |
|---|---|---|---|
| Whether `/proc/driver/nvidia/version` and `/dev/nvidiactl` exist, and the names in `/dev`. Not when run as root | Whether the driver is loaded and a card is there | What is in these files, and the other names | The driver's library is used only if both are true. Otherwise it might load the driver, which would change your PC |
| NVIDIA's own library, `libnvidia-ml.so.1`, which comes with the driver | For each card: name, load, memory, temperature and power. For each program on it: its number, load and memory | Everything else the library offers. No function that changes a setting is called | To show the cards, and who is using them |

The library is NVIDIA's code, not ours, and it reads files of its own while it starts, mostly about the driver. We watched it on one PC. Like NVIDIA's own `nvidia-smi`, it also loads the CUDA library. It also tries to renew the driver's links in `/dev/char` (`unlink` and `symlink`) and to make the folder `/dev/nvidia-caps` (`mkdir`). Linux refuses all of that to a normal user. It would allow it to root, so **run as root, SysLounge never loads this library** and shows no graphics cards.

## Claude Code's logs

They are in `.claude/projects` in your home folder. The variable `HOME` of SysLounge itself says where that is.

| Source | What is taken | What is ignored | Why |
|---|---|---|---|
| The names, sizes and times of change of the folders and files there, and whether they are links | The IDs of sessions and helpers, which are part of the names, and which logs are in use. Links in there are not followed. They are looked at every five seconds, but the helpers of sessions whose log is over two hours old only every five minutes, unless one was at work at the last look | Files that are not logs | To find the sessions that run now |
| The names of the folders in there. Each is the path of the folder that you started an agent in, with a dash for every sign that is no plain letter or digit | The whole name, which is kept in memory while the session's log is in use, but not shown | | To find out which part of a path in the log is the project's name |
| When the log of a helper was created | That time | | To list helpers in the order they started |
| `<session>.jsonl`: the last 512 KB, then what is added. Only logs changed in the last two hours, or with a helper at work, and of these at most 32. If the project name is not in that part, also the first 64 KB | From each record: its type, its time, whether it ends a turn, which kind of tool was used, a fingerprint of that tool call's ID, a few yes-or-no marks, and the folder, of which only the project name is kept. From a message, only whether it starts with one of a few fixed notes that Claude Code writes itself | All other text: your prompts, the replies, commands, file names, file contents and results | To show what a session is doing, as one of a few fixed kinds such as "ran a command" |
| `subagents/agent-<ID>.jsonl` in a session's folder, at most 32 | The same | The same | To show the helpers of a session |
| `agent-<ID>.meta.json` beside it | Whether the helper is one of three known kinds, and whether it has finished | Its description and the rest. A kind with a name of your own is shown as "other" | To show what kind of helper it is |

**About the logs.** A log holds your prompts and the replies in the same lines as the times and the types. So these lines do pass through the memory of SysLounge. Each is reduced to a kind, a time and a project name while it is read, and then dropped. A line that Claude Code has not finished writing is held until it has, and a fingerprint of the last 256 characters read shows whether a log was rewritten. There is no field in the output that a prompt or a command could be in.

## The logs of Codex, OpenCode and Hermes

They too are looked for in your home folder. An agent that is not there is left out.

With `--home <folder>` you can name more home folders, such as that of a sandbox that an agent runs in. The same places are then read in there too, for all agents. Without it, no other home folder is looked at.

| Source | What is taken | What is ignored | Why |
|---|---|---|---|
| `.codex/sessions`: the names, sizes and times of change of the folders and files in it. Links are not followed | The IDs of sessions, which are part of the names, and which logs are in use | Files that are not logs | To find Codex's sessions |
| The logs of Codex in there: the last 512 KB, then what is added. If that holds no whole record, up to the last 8 MB. Of the start, the first line, up to 4 MB | From each record: its type and time, which kind of tool was used, and a fingerprint of that tool call's ID. From the first line: the session's ID, that of the session that started it, and the folder, of which only the project name is kept | All other text | To show what a session is doing, and whom a helper works for |
| `.local/share/opencode/opencode.db`, a database | Of sessions: ID, the session that started it, folder and times. Of messages: ID, type and time. Of tool calls, which are in a table of their own or inside the messages: the tool's name, whether it has finished, and the time | The text of messages, what tools were given and what they returned, and all other tables, such as those with logins | The same |
| `.hermes/state.db`, a database | Of sessions: ID, the session that started it, where it was started from, whether it is over, and the folder. Of messages: who sent it, the time, why it ended, and the names and IDs of tool calls | The text of messages, what tools were given and what they returned, and all other tables | The same |
| `.grok/sessions` and `.gemini/antigravity`, once a minute (as well as the four places above, in your home folder and any `--home` folder) | Only whether the place itself exists; links are not followed | Everything inside them. Neither is opened | To list which known agents are installed on this PC |

**About the databases.** They are opened for reading only. The agents keep them in a form in which every reader takes a lock, and may mark in the small `-shm` file beside the database that it is reading. Nothing else is touched. If an agent has closed its database, it is not opened at all, because that would create files. SQLite, which is built into SysLounge, reads the database in whole blocks. To find the tool calls inside a message, it also has to look through the whole message. So other text passes through its memory, but no query gives it out.

## What is never read, and what is never kept

Never opened at all:

- The command lines of programs, their memory, and the files they work on
- The files in your projects
- Files that agents keep logins or keys in, such as Claude Code's own credentials. OpenCode's database has a table with logins, which is never asked for
- The logs of other agents, such as Grok and Antigravity (only whether their folder exists is asked)
- Your shell history, your screen, and what you type

Passed over while looking for something else, and never kept, shown or sent:

- Prompts, replies, command text and file contents that are in the agents' logs
- The rest of a program's environment, which can hold passwords and keys

## Where it can be wrong

The processor time and memory of a session are marked "certain" or "likely". "Certain" means that each of its programs carries the session's ID, is the session's own agent, or was started by such a program, and that no other session was seen using it. If that is not true of even one program, the whole row of the session is "likely".

The use of graphics cards is marked in the same way. There, "likely" also stands for the only session that is connected to a model server, and "shared" for a server that several sessions use. What belongs to no session is "unknown". Network traffic has no such mark.

What a session starts counts for that session for as long as it runs, also when you use it yourself, such as a browser or a web server that an agent started.

These cases are known:

- **Docker containers.** Docker starts the programs in a container, not the agent that asked for it. They normally don't have the session's ID and are not below the agent. Their load then goes to a program name and not to the session.
- **Programs run as another user**, such as with `sudo`. Their environment is not read. As long as they run below a program of the session, they still count for it. Started in any other way, they show up under a program name.
- **Run as root**, SysLounge reads the environment of root's programs only. Load is then matched only to sessions that root started. It says so when it starts.
- **Traffic that matches no program.** A connection of a program that you may not look into, or one that is too new, is listed under "Unknown program". Only TCP connections to the internet are counted for programs, so the total for the PC can be higher than their sum.
- **"System"** is no program. Its load is what the whole PC used, minus what programs account for. So it holds the kernel's own work, and also any time that could not be matched to a program. Linux counts the two sides in different ways, so a small load of the system can be too low, or not show at all. On a busy PC it can also be too high for a moment.
- **Servers that several sessions use.** If one session starts a server, such as a build service, and another one connects to it over TCP, the server's load still counts for the first one, marked "likely" from then on. Connections are looked at every four seconds, and a short one can be missed. Until one is caught, the figures are still "certain". **Over a Unix socket the use is not seen at all:** the load then goes to the session that started the server, and can be marked "certain".
- **Codex, OpenCode and Hermes.** One program of theirs can run several sessions at a time, and nothing outside it tells which one it is working for. So its own load, and that of what it started without an ID of the session, is at most "likely". Once its commands have shown two sessions, that load goes to neither: it goes to the session that started the program, if there is one, as "likely", or else to a program name. Commands with the ID of such a session are not affected.
- **Helpers of Codex, OpenCode and Hermes** have an ID of their own. Their commands count for the session that started them, as the agent's log says. Until the log has been read, which can take some seconds, they can show up as a session of their own.
- **The moment after `/clear`** in Claude Code. That starts a new session in the same program. Until a reading catches a command of the new session, the load of the `claude` program itself, and of commands too short to be seen, still counts for the old one, marked "certain".
- **When programs end.** What a program did after the last reading that saw it counts for the program that waited for its end. That is nearly always of the same session. Rarely, processor time that was already shown is shown once more, also in a row marked "certain". This can happen when several programs are killed together at the moment of a reading, or when a tool other than Docker put them into a running container or sandbox.

## The page

`syslounge`, `syslounge serve` and `syslounge demo` listen on `127.0.0.1`, an address that only programs on this PC can reach. There is no setting for another one. Nothing can be changed through it.

To see the page on another device of yours, let a program that you trust pass it on, such as `tailscale serve`. Requests then carry another name, which you have to allow with `--also-at <name>:<port>`. **Everybody whom that program lets in sees your project names.** Never use it with something that is open to the internet, such as Tailscale Funnel.

- It answers only requests that are meant for this address and this port. A web site that you visit cannot read it, also not one that points its own name at your PC.
- It gives out three things: the readings (`/feed`, absent in `demo`), the files of the page (packed into the program or loaded into memory from `--page` at startup), and `/hello`, which answers `syslounge <version>` so a second `syslounge` run knows one is already listening. No request can lead to any other file.
- Room settings (theme, station styles, mood, stage, meters, motion, extra robots, lounge choice, camera view, and onboarding tour state) are saved only in local browser storage for this address. The page never sends these choices to the server.
- The page may load nothing from anywhere else. The browser is told to refuse it.
- **Other people with an account on the same PC can open it too,** and see your project names. Don't use it on a PC that you share.

While a page is open there is a reading every second, otherwise every five seconds.

## What the output holds

Names of programs, projects, the processor and the graphics cards; which known agents are installed or open; IDs of sessions and helpers; numbers; and fixed words and source summaries such as "files", "waiting" or what `doctor` prints. Anyone who can read the output can see these, so think before you share it.

## How you can check this

- The code is open. Nearly everything that reads Linux is in `src/host/linux/`. The graphics cards are in `src/gpu/`, and the logs in `src/agents/`; both also read the clock or the times of files. `src/collector.rs` reads `HOME` and the clock, and checks whether the agents' places exist. `src/main.rs` uses the clock to wait for the next reading and checks `DISPLAY` and `WAYLAND_DISPLAY` before opening a browser. `src/autostart.rs` reads `XDG_CONFIG_HOME` or `HOME` and writes or removes only its own systemd user unit.
- `tests/privacy.rs` puts a marker into variables, a command line, paths, logs and a helper's name, runs the program, and fails if the marker is anywhere in what it prints.
- `strace -f -e trace=file,network syslounge snapshot` lists every file and every socket it opens.
