`vega-cli` browses and downloads Einstar Vega scanner projects for people who need direct access without account registration. It provides an interactive browser, headless commands, and an offline scanner simulation.

# What It Does

- **Browse projects**: Inspect device metadata and expand project file trees.
- **Download safely**: Select files or complete projects while preserving existing files on failed transfers.
- **Automate workflows**: List and download projects with compact `AGENT=1` output.
- **Work offline**: Run a synthetic scanner service for local integration checks.

# How It Works

- Give `vega-cli` the scanner's address with `--ip` and optionally `--port`.
- Open the interactive browser, or list projects and download an exact project name.
- Files land under `projects/<project-name>/` by default; choose another root with `--output`.
- Stop the browser with `q` or Ctrl-C; pending workers finish cancellation and cleanup before the terminal is restored.

# How it Really Works

- Requests use the scanner's plaintext HTTP interface without authentication. Redirects, proxies, automatic retries, and decompression are disabled. Metadata requests have a 30-second deadline and 16 MiB response limit; file transfers remain cancellable without an overall deadline.
- With `--all`, a project whose files cannot be listed is reported as a failure and the others still download.
- Each file is staged beside its destination. Exact length, flush, sync, and close checks precede atomic replacement. Failed transfers preserve existing bytes. Earlier completed files remain when another file fails; retries download requested files again.
- Selection uses file identities. Selecting both a directory and its child downloads each file once; one interactive download runs at a time. The browser skips the `Logs` project, while headless operations include every returned project.
- Progress and results go to stdout, with byte progress at most once per tenth of a file; a returned error is printed once on stderr. `AGENT=1` selects tab-separated tables and compact progress; human mode uses aligned tables and status lines. Displayed control characters are escaped and home paths use `~`.
- Exit 0 means success; 64 means invalid input; 130 means cancellation. Exit 6 signals file failures or a non-cancellation error after publication; exit 1 covers other failures. Cancellation can leave earlier files published. Cleanup errors preserve staging recovery paths and distinguish already-published destinations.
- The mock binds all interfaces on the selected port and serves synthetic zero-filled files. Ctrl-C and Unix SIGTERM stop requests and release the listener. Rename and delete show unsupported notices and make no device writes.

# Prerequisites

- An [Einstar Vega](https://www.einstar.com/) reachable over its HTTP interface, normally port 8080, for device operations.
- Terminal stdin and stdout for interactive browsing. Headless commands and the mock work without a terminal.

# Installation

Download the archive for your platform from [GitHub Releases](https://github.com/alexgorbatchev/einstar-vega-cli/releases), such as `vega-cli_Darwin_arm64.tar.gz` or `vega-cli_Windows_x86_64.zip`, and put the `vega-cli` executable on `PATH`. Releases cover Linux, macOS, and Windows on x86_64 and arm64. Contributor build instructions are in [AGENTS.md](AGENTS.md).

The last revision of the earlier Go implementation is on the `go-legacy` branch.

# Quick Start

```sh
vega-cli --ip 192.168.30.3
AGENT=1 vega-cli projects --ip 192.168.30.3
vega-cli download 'Project1' --ip 192.168.30.3 --output ./scans
vega-cli download --all --ip 192.168.30.3
```

For the offline simulation, run `vega-cli mock --port 8080` in one terminal, then:

```sh
AGENT=1 vega-cli projects --ip 127.0.0.1 --port 8080
```

Sample Output (tab-separated):

```text
NAME	PATH	DATE TIME
Project1	/mnt/sdcard/Project1	2023-10-27T10:00:00Z
Project2	/mnt/sdcard/Project2	2023-10-28T11:00:00Z
```

# Commands

| Command | Same as | Purpose |
| :--- | :--- | :--- |
| `vega-cli` | — | Open the interactive browser. |
| `vega-cli projects` | `vega-cli project list` | List projects, their paths, and their dates. |
| `vega-cli info` | `vega-cli device inspect` | Show hardware, firmware, battery, and storage details. |
| `vega-cli download [NAME]` | `vega-cli project download [NAME]` | Download one project, or every project with `--all`. |
| `vega-cli mock` | `vega-cli mock serve` | Run the offline simulation. |
| `vega-cli completion <shell>` | — | Print a shell completion script. |
| `vega-cli skill` | — | Print the agent skill's installation pointer. |

# Options & Flags

| Flag | Short | Default | Description |
| :--- | :--- | :--- | :--- |
| `--ip <host>` | — | Empty | Device address; `VEGA_IP` supplies the default. |
| `--port <port>` | `-p` | `8080` | Scanner or mock listener port; `VEGA_PORT` supplies the default. |
| `--output <path>` | `-o` | `projects` | Download root, including `.`; `VEGA_OUTPUT` supplies the default. |
| `--version` | `-V`, `-v` | `false` | Print the raw version and exit. |
| `--help` | `-h` | `false` | Print help. |

An empty environment variable counts as unset.

`vega-cli download [NAME]` and `vega-cli project download [NAME]`:

| Flag | Short | Default | Description |
| :--- | :--- | :--- | :--- |
| `--all` | — | `false` | Download all projects instead of one exact `NAME`. |

# Interactive Controls

Use arrows, Home, End, PageUp, and PageDown to navigate; `j`, `k`, `g`, and `G` also move, `J` enters an expanded directory, and `K` returns to its parent. Enter toggles directories, Right expands, and Left collapses. Space toggles selection, `d` downloads selected or focused files and clears the selection, and `q` quits. `r` and `x` report unsupported rename and delete operations.

At narrow widths the browser hides the size column to keep file names visible. Resize the terminal to show more of long names and device metadata.

# Project Files

Contents observed in downloaded projects:

```text
<project name>/
  - cloud.bin  # Pointcloud data?
  - mesh.beb  # Should contain mesh surface data
  - preview.png  # Preview picture
  - scan.proj  # XML file with project parameters
  - frame0/
    - DepthImg_0.dat  # Multiple bin files with num suffix
    - HeadFile.dat
    - RtFile_0.dat  # Multiple bin files with num suffix
    - TexFile_0.dat  # Multiple bin files with num suffix
    - WeightFile_0.dat  # Multiple bin files with num suffix
    - FAST/
      - inu.bin
      - LeftCCF.txt  # Left Far camera params
      - RightCCF.txt  # Right Far camera params
      - TexCCF.txt  # Texture Far camera params
    - HD/
      - LeftCCF.txt  # Left Near camera params
      - RightCCF.txt  # Right Near camera params
      - TexCCF.txt  # Texture Near camera params
```

# Agent Usage

Run `AGENT=1 vega-cli skill` for the offline Skills CLI installation pointer. The local operational guide is [skills/vega-cli/SKILL.md](skills/vega-cli/SKILL.md).

# Compatibility

GitHub-hosted Linux CI verifies the local HTTP, filesystem, process, and terminal workflows. Physical-device behavior and macOS/Windows execution remain unverified; Windows reserved filenames and alternate data streams have not been validated. The Go implementation was tested against firmware `v1.3.0-22`; this implementation sends the same requests but has not been run against a scanner.

Protocol behavior follows the Go implementation, which credits [rabits/einstar-vega-extract](https://github.com/rabits/einstar-vega-extract).

# License

[MIT License](LICENSE), copyright 2026 Alex Gorbatchev.
