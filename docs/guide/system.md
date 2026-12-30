# System

Four pages show what the machine is doing, each from a `System:` command in the command palette:

| Command | Shows |
|---|---|
| `System: Process Monitor` (`C-S-,`) | Every process, with the actions of a task manager |
| `System: Resource Monitor` (`C-S-.`) | The whole machine: CPU, memory, network, disks, GPUs |
| `System: Port Monitor` | Every socket and the process holding it |
| `System: Startup Programs` | What starts on its own at boot or login |

They come from the built-in `monitor` extension, which you can [disable](extensions.md#disabling-one). Each reads only while it is shown, and catches up when you come back to it. Each one's header starts with where it is, such as `System › Port Monitor`; click either part to list the four pages and choose another, which takes the page's place in its tab.

## Process Monitor

The Process Monitor lists every process on the machine, refreshed every two seconds, as a flat list; `=` shows them as a tree of which process started which. Click `Flat` or `Tree` in the header to choose how they are listed. The footer describes the selected process: its name and command line (hover it for the whole), then its id, parent, owner, state, CPU and memory, video memory, how many children it started, and its paths.

The Process Monitor, the Port Monitor, and Startup Programs each have a filter in the header, left of the controls at its right end. Empty, it says how many rows the page lists. `/` or a click puts you in it, and the list narrows as you type; while it holds text it says how many rows it keeps. `Enter` or `Esc` goes back to the list, keeping the filter; `Esc` there clears it.

| Shortcut key | Action |
|---|---|
| `j` `k` | Move |
| Click a heading | Sort by that column; click it again to reverse |
| Click a process | Select it |
| `Enter` | Look into the process (see below) |
| `s` / `S` | Sort by the next column, reverse |
| `=` | Switch between the tree and a flat list |
| `Tab`, `h` `l` | Fold, unfold the children |
| `/` / `Esc` | Filter by name, command, pid, or user; clear the filter |
| `x` / `X` | Terminate, kill (asks first) |
| `t` / `T` | Terminate, kill with its children (asks first; refused when Winter runs under it) |
| `z` / `Z` | Suspend, resume |
| `R` | Change the priority |
| `r` / `p` | Refresh now, pause or resume |
| `y` / `Y` | Copy the pid, the command line |

CPU is a share of the whole machine, as btop and GNOME System Monitor show it: a process keeping one of eight cores busy reads 12.5, and one at 50 or more is marked. MEM is the memory a process holds; its tooltip gives its share of the machine's. A VRAM column appears when `nvidia-smi` answers. Signals go through the system's own `kill`, so another user's process needs `sudo` from a terminal.

### Looking into a process

`Enter` shows the selected process in the same tab, in sections:

- **Open Files:** each descriptor, and whether it is a file, a pipe, or a socket.
- **Sockets:** its network connections.
- **Libraries:** the shared libraries it loaded.
- **Memory:** what it maps, the most in memory first: each file, the heap, the stack, anonymous memory.
- **Environment:** the variables it was started with.
- **Threads:** each thread's id, state, and name.

It is read once when opened; `r` reads it again. Another user's process keeps most of this to itself, and each section says so. On Linux every section is filled; on macOS the files, sockets, and libraries; on Windows the sockets.

| Shortcut key | Action |
|---|---|
| `q` / `Esc` | Back to the list |
| `j` `k`, `C-e` `C-y` | Scroll |
| `]` / `[` | Next, previous section |
| `r` | Read again |
| `y` / `Y` | Copy the pid, the command line |

## Resource Monitor

The Resource Monitor is a dashboard of the whole machine, refreshed every second. The CPU card runs across the top; the others sit in up to three columns under it, as many as the pane is wide enough for. A card wide enough sets its parts side by side: RAM beside swap, a history beside its devices' rates, volumes two to a row. Each history line fills from the right as readings come in, two minutes across:

- **CPU:** model, core count, load averages, total use with its recent history, and a vertical bar chart of each core.
- **Memory:** RAM use with its recent history, and swap use with its own, when there is swap.
- **Network:** each interface's receive (`↓`) and send (`↑`) rates, with the recent history of both together.
- **Disks:** each mounted volume's path, file system, size, and capacity bar.
- **Disk Activity:** each disk's read and write rates, with their recent history.
- **GPU:** each NVIDIA card's name, video memory, load, and temperature, when `nvidia-smi` answers.

Usage bars and percentages turn amber at 75 percent and red at 90. The rates need two readings, so they show after the first refresh. Disk Activity is shown on Linux only.

| Shortcut key | Action |
|---|---|
| `j` `k`, `C-e` `C-y` | Scroll |
| `gg` / `G` | Top, bottom |
| `]` / `[` | Next, previous card |
| `r` / `p` | Refresh now, pause or resume |

## Port Monitor

The Port Monitor lists the sockets waiting for connections and the process holding each, refreshed every two seconds: what answers "what is on port 3000?". `a` lists every socket, connections too. Click `Listening` or `All` in the header to choose which are listed. The footer describes the selected socket.

| Shortcut key | Action |
|---|---|
| `j` `k` | Move |
| Click a heading | Sort by that column; click it again to reverse |
| `a` | Listening sockets only, or every socket |
| `s` / `S` | Sort by the next column, reverse |
| `/` / `Esc` | Type in the filter, clear the filter |
| `x` / `X` | Terminate, kill the process holding it (asks first) |
| `r` / `p` | Refresh now, pause or resume |
| `y` / `Y` | Copy the address, the whole line |

A socket held by another user's process shows no program, and cannot be ended from here.

## Startup Programs

The Startup Programs page lists what starts on its own, and whether each is on:

- **systemd:** your services, on and off, and the machine's that are on (Linux).
- **autostart:** the desktop's login entries (Linux), or Windows's startup commands.
- **launchd:** launch agents and daemons (macOS).
- **cron:** the lines of your crontab.
- **shell:** the files every new shell reads, such as `.bashrc` and `.zshrc`.

It is read when first shown; `r` reads it again. The filter says how many entries there are and how many are on.

| Shortcut key | Action |
|---|---|
| `j` `k` | Move |
| `Enter` | Open the file that sets it up |
| `t` | Turn one of your own services on or off |
| `/` / `Esc` | Type in the filter, clear the filter |
| `r` | Read again |
| `y` / `Y` | Copy the name, the command |

Anything else is changed in its file. For a service of the whole machine, `t` says the `sudo systemctl` command to run in a terminal.
