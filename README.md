# Hanasand CLI

Start an interactive Hanasand AI session in the current directory.

## macOS and Linux (including NixOS)

```sh
curl -fsSL https://hanasand.com/install.sh | sh
```

You can also use `wget -qO- https://hanasand.com/install.sh | sh`. The command installs into `~/.local/bin`. Add that directory to your PATH if your shell cannot find `hanasand`.

### NixOS without curl or wget

The Linux release is one static musl binary with TLS and certificate roots built in. It works on x86-64 and ARM64 without nix-ld, a compiler or a language runtime. The installer needs a POSIX shell, coreutils and one downloader. If you only have Nix, use its downloader for both the script and binary.

```sh
sh "$(nix-prefetch-url --print-path https://hanasand.com/install.sh | tail -n 1)" && export PATH="$HOME/.local/bin:$PATH"
```

The command above is for Bash and Zsh. For a managed Home Manager profile add `home.sessionPath = [ "$HOME/.local/bin" ];` to your configuration and apply it for future shells. For Fish use `fish_add_path "$HOME/.local/bin"`. Start later sessions with `~/.local/bin/hanasand`. File operations run directly in the CLI. Shell actions use `sh` and any commands you choose to run. The current Linux Desktop package requires Debian or Ubuntu.

## Windows PowerShell

```powershell
irm -UseBasicParsing https://hanasand.com/install.ps1 | iex
```

Windows x64 and ARM64 use built-in PowerShell. No separate curl, Git or language runtime is needed for installation, chat or file edits. Set $env:HANASAND_NO_START = '1' before installation to skip opening a session. Git operations, browser automation and local models need their respective tools.

## First session

Press Enter at the username prompt to try a guest chat, or run `chat guest` even if you already have a saved login. Guests can use local tools and subagents. One guest session can run per local configuration directory. Guest requests share one active turn and a 30 output token/s delivery limit across workers. The CLI derives a guest-only fingerprint from the macOS platform UUID, Linux machine ID or Windows MachineGuid. It sends only an application-specific digest. Reinstalling the CLI or changing profiles keeps the same limit. Separate devices can share an IP. Older clients and devices without a usable machine identity share an IP-based limit. Reinstalling an OS or cloning a VM can change or duplicate its identity. This client-provided value is not hardware attestation. The server uses generated token counts when available and estimates other replies. Signed-in chats are unaffected. The service admits up to five simultaneous guest turns across all users. The CLI signs the exact WebSocket request and a one-time server challenge with an ephemeral Ed25519 key. Older clients and the HTTP fallback share an IP reservation. Rapid new identities or repeated matching requests can require sign-in.

Guest history stays in memory in the CLI. Prompts, context and tool results still go to the AI service. Use `history` to review the current chat. Starting a new chat, exiting or switching to sign-in discards it. Local file changes remain. Type `login` to open a signed-in session with saved chats and sync.

Sign in with your Hanasand username or email and password. Type `desktop` to install the optional desktop app. Use `versions` to see the installed version, latest release and full changelog or `version` for an offline check. Type a prompt to begin, or use `/help`. Run `hanasand` or `chat` again to start a new conversation. Run `hanasand desktop` to install the app later. [Desktop downloads and release history](https://hanasand.com/download) cover macOS, x64 Windows and x86-64 Debian/Ubuntu.

Windows stores the login in Credential Manager. macOS and Linux store the bearer session under `hanasand/session.json` in the user configuration directory. Use `hanasand logout` to remove it. Chats are saved locally as private, unencrypted files under the platform data directory in `hanasand/chats`, separated by account. Prompts and recent context go to Hanasand AI. Local actions run immediately, including subagent actions. Shell commands have your account's permissions, can access secrets and the network, and send output to the model. File reads also send content. Use version control or backups before editing or deleting files.

## Local execution

Use `hanasand guest -p "prompt"` for one temporary guest task. The signed-in equivalent is `hanasand -p "prompt"`. Use `help all` for the full interactive reference.

The original assignment stays in memory during a turn. Each inference request includes it alongside plan progress after a tool call. Account chats keep the recovery marker locally. Guest chats stay temporary.

Model actions run autonomously by default. For unfamiliar projects start with `HANASAND_APPROVALS=readonly hanasand`. Use `approvals on` to review edits, deletes and shell commands. Automatic project tests and privileged tools are disabled in restricted modes. Use `approvals allow COMMAND` for an exact session exception in review mode, `approvals list` to inspect exceptions and `approvals clear` to remove them. Use `approvals off` for autonomous work. These settings govern local model actions. Explicit CLI commands, account services and existing detached jobs have their own permissions.

On macOS and Linux, shells launched by the run tool and local development servers restrict access to saved session and chat directories when credentials exist. Linux needs Landlock for these signed-in shells. This does not isolate all tools, installed programs, network access or other account data. Use an isolated workspace for untrusted projects.

Run `python3 scripts/inference.py PATH_TO_LINUX_AMD64_BINARY` in an empty results directory with Docker, Bun, Node Playwright and an active CLI login on the release host. The host sends prompts to the signed-in inference service over a dedicated connection per case, keeps credentials outside the containers, and writes a log for each disposable fixture. The release gate also checks the offline protocol and process handling. The maintainer signs the verified package on the original signing Mac. Never upload the private key.

## Chats and subagents

The CLI streams web model replies and shows tool events as they arrive. Ask “How many VMs do I have?” or “List my hosts” when signed in. Type `3d SUBJECT` or ask the model for a 3D visualization. The viewer opens as the first drawable geometry arrives. Building and Refining show drafts that can change before validation. You can rotate and zoom throughout. While building, Esc hides the preview and Ctrl+C cancels the request. Only the completed scene enters history. Drag or use the arrow keys to rotate, scroll or use + and - to zoom, and press R to reset. Tab cycles through scenes. Press Esc or Q to return to chat. Use `3d` alone to reopen the last scene or `preview` to reopen a preview, including scenes from synced web chats. The viewer uses the model's geometry and runs locally without a GPU. The terminal buffers local JSON actions until they are complete. If the WebSocket upgrade is unavailable, standard HTTP chat has fewer tools.

Use `clear`, `/clear` or Ctrl+L to clear the screen while keeping your chat. Use `new` for a fresh conversation.

At the prompt, every command also works without the slash. Try `chats`, `show me my chats` or `vis meg chattene mine`, then `resume 2` and `history`. Type `help` for the command list.

Press Esc or Ctrl+C to open the main menu, or type `menu`. Press Esc in the menu to quit. Cmd+C works if the terminal forwards the shortcut. Many macOS terminals reserve it for Copy. Interrupting a request cannot undo changes already made.

Run `chat chats` to choose a saved chat or `chat -c` to resume the latest. In a session, use `/chats` to list conversations, `/chats text` to filter by title, `/resume 2` to switch, and `/prev` or `/next` to cycle. Use `/history` to read the transcript, `/rename TITLE` to set a title and `/new` to start fresh. Resuming keeps your current working directory. Logout retains history. Use `/delete` to remove an owned chat across devices after confirming.

Sign in with the same account on the CLI, [Hanasand AI](https://hanasand.com/ai) and Desktop. Opening `/chats` refreshes the account list, including archived and shared chats. The CLI loads messages on resume and checks for remote replies before each new prompt. Use `/sync` to retry saved writes and refresh manually. Reload the website or open Desktop history to pick up changes. A conversation carries messages across devices. Files and the working directory remain on the machine where an action runs.

Local chats from 0.1.3 upload on first sign-in with this version. The CLI syncs user messages and assistant replies. Internal instructions, action proposals and raw command results stay out of shared chat history. Text quoted by the assistant can still appear in its replies. Chat participants can see replies in shared conversations. Reviewer access is read-only.

`/agents` lists workers. Give one a task with `/agent TASK` or separate independent assignments with a vertical bar.

```text
/agents Review README.md for outdated commands | Check Cargo.toml for unused dependencies
```

Up to eight workers share adaptive inference slots. Each gets a separate assignment. Multiple workers at a clean Git root use detached worktrees and merge after verification. Other workspaces coordinate edits through file claims. The CLI shows the worker name and icon before each local action, and queues local actions so they run one at a time. Completed reports are part of the chat history.

## Updates

Installer-managed copies check for a newer release in the background when a chat opens and every six hours while it stays open. Downloads come from hanasand.com over HTTPS. Starting with 0.1.106, the CLI requires a valid Ed25519 release signature under its pinned public key, then checks the binary size and SHA-256 before replacement. Older clients and a first download still trust the installer source. Starting with 0.1.128 the CLI hands the chat to the verified executable between turns. Guest messages transfer in memory over an authenticated loopback connection. The working directory, selected model, SSH destination and approval mode carry over. Session allowlists and undo stacks reset. Older versions require one last restart.

Run `hanasand update` to check now or `hanasand --version` to see the installed version. Set `HANASAND_AUTO_UPDATE=0` to disable automatic checks. Versions before 0.1.2 need one installer rerun to gain the updater.

## Development

Use stable Rust 1.95 or newer. Run `cargo test --locked`, `cargo clippy --all-targets -- -D warnings` and `cargo run`. To send a synthetic prompt to the public AI endpoint, run `cargo test live_prompt -- --ignored --nocapture`. This test never executes the proposal.

## Release

On a Mac with Apple command line tools and Homebrew LLVM, put LLVM-MinGW's bin directory on PATH. Install the cross-compilation targets once.

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin \
  aarch64-unknown-linux-musl x86_64-unknown-linux-musl \
  aarch64-pc-windows-gnullvm x86_64-pc-windows-gnullvm
```

Prepend one version and its notes to `releases.json`. Update `Cargo.toml` and `Cargo.lock`. In a clean checkout, build and test the package in a fresh directory outside the repository.

```sh
version=$(awk -F '"' '/^version = / { print $2; exit }' Cargo.toml)
out="../cli-$version"
./scripts/package.sh "$version" "$out"
sh scripts/gate.sh "$out" "$version"
python3 scripts/sign.py "$out"
```

Headless mode accepts `HANASAND_MODEL` to select a model client and `HANASAND_COMPACT=1` for concise local tool instructions. Set `HANASAND_INPUT_FILES` to a platform path list of relative UTF-8 files to attach to the model. Only include files you intend to share. Up to 32 names are included, with at most 1,536 bytes per file and 4,096 bytes of content in total. Larger files are listed by name. Live release checks use compact mode on the Inspur client with the starting fixture files attached. Verification code stays outside the prompt.

The gate runs native checks alongside 10 signed-in live cases. Each patch advances one of five fixed groups, covering all 50 over five consecutive patches. Retrying a version keeps its group. The ten-case cap applies to manual runs too. The runner rejects `--all` and cases outside the selected rotation. All live cases share a 60-second deadline including container startup and up to five repairs in the same CLI process. A timeout fails the case. Cleanup can extend the overall runtime. See `native.log` and `acceptance/<version>/summary.json` in the output directory for results. The selected group must pass in one run on the same binary. The verifier accepts only results completed before the shared deadline.

After the checks pass, sign in with the site owner account at [Download](https://hanasand.com/download). Under Hanasand CLI, open **Publish CLI release**, select the output directory and publish the displayed version. The site checks the installers, Nix archive, release history and six binaries before switching downloads. No website build is needed. Verify the live files against the output and update `nix-assets.json` in this repository for GitHub flake users.

By default, publish tested CLI changes with a new version, deploy the installers to hanasand.com, and verify the live release. Skip publication when explicitly requested.

## Terminal controls

Use Up and Down to recall prompts in this session. Alt+Enter or Shift+Enter inserts a line break when supported by the terminal. You can also paste multiple lines. Replies support headings, lists, bold text, inline code and highlighted code fences. Set NO_COLOR to disable styling. Streaming rates use an estimate of one output token per four characters. Use `output` to expand recent tool output, the arrow keys to scroll and Esc to collapse it.

## Projects

Start in a project directory. Use `remember NOTE`, `memory` and `forget` for local project notes. Notes and up to 24 matching filenames go to the model. The path index skips hidden and generated directories. Refresh with `index` or filter with `index TEXT`. Signed-in notes persist by account and directory. Guest notes are temporary.

Use `resume-task` to continue an interrupted saved task in the same directory. Automatic tests run with your permissions after recognized source edits in Rust, Go, Python and JavaScript or TypeScript projects, up to five times per task context. Failures return to the model for repair. Use `autotest off` in untrusted projects. Shell writes do not trigger automatic tests.

## File recovery

`undo` reverses the latest direct file creation, edit or deletion. `checkpoints` lists changes. `restore NUMBER` returns one file to the state immediately before that change. Restores are reversible and refuse to overwrite external edits. Local snapshots are unencrypted under the CLI chat data directory in .checkpoints, scoped to account and starting directory. Guest backups are temporary. Each file is limited to 64 MiB. Shell commands and remote actions are outside this journal.

## Infrastructure

Sign in, then type infra to see infrastructure commands. Try “show my vms”, “list hosts”, “restart vm demo”, “open terminal on demo”, “connect to host inspur”, “deployments” or “deploy to demo 3000”. Launch checks use the current synced chat’s linked repository, staging, owner-only access and the / health path. The default port is 3000. Inspect deployments for the final status. Host power requests require host permissions. When the API requires workload confirmation, finish the operation in the web dashboard.

Use dashboard or dashboard VM for the latest VM samples. Tab switches between compute and network, arrows scroll, R requests a refresh and Q exits. Dashes indicate missing data. The network view includes sample timestamps. Terminal consoles use authenticated sessions and F10 or Ctrl+] to disconnect. Desktop-only VMs require a graphical client. The console allows basic ANSI colors and cursor motion and filters terminal queries and clipboard operations. Direct terminal sessions and resource actions stay out of chat history.

VM and host lists show active resources first. Use `/more` for the next page and `/all` for complete values.

Use `restart` to relaunch the CLI. Guest sessions start fresh. Type to filter chats, VMs and hosts, use arrows to move, Enter to open and Esc to go back. Tab completes commands and paths.

## Git and browser tools

`git status`, `git diff` and `git diff --cached` show local changes. Model context includes the branch and counts of staged, modified and untracked entries. Explicit agent tool calls can send diffs or page text to the model. Automatic tests retry common failed builds after direct edits. JavaScript projects without a test script fall back to the build script. Use `autotest off` for untrusted repositories.

`browser URL` reads DOM text. Append expected text to check for a case-sensitive match. `screenshot URL` saves a 1440×960 PNG in the current directory. Both require an installed Chrome, Chromium or Edge and use an isolated headless profile. Set HANASAND_BROWSER to an absolute browser executable path to override detection. DOM checks can include hidden elements.

## Background work

Signed in, use `background TASK`, `tasks`, `task ID` and `cancel ID` to start, list, watch and stop agents. Esc closes the progress view. Jobs run with your OS permissions, including file actions and automatic checks. Job transcripts are local, unencrypted and scoped to the account and project directory in chats/.tasks.

## Images and 3D files

`image screenshot.png` opens a local PNG or JPEG. Drag or use arrows to pan, wheel or +/- to zoom, R to fit and Esc to close. The reader accepts files up to 64 MiB, dimensions up to 16,384 per axis and a 128 MiB decoder budget. Terminal colors and character resolution limit detail.

In the 3D viewer, press M to cycle shaded, solid and wireframe modes. Drag to orbit and scroll to zoom. Back in chat, `export model.gltf` saves the first rendered scene of the latest model. Use `export 2 model.obj` for its second scene. Exports use the viewer's original triangle geometry and scene units, independent of camera and display mode. Embedded glTF preserves vertex colors. OBJ and binary STL contain geometry only. STL files may need mesh repair for printing. Choose a new filename. The direct-file checkpoint limit applies.

Background jobs survive terminal exit. Use `retry ID` for an interrupted, cancelled or failed job. The new agent receives the task and up to 12 KB of recent progress. Signing out or changing sessions stops workers.

## Terminal

Type `/` for the command palette. Arrow keys select, Tab completes and Esc closes it. `summary` expands recent steps and any public explanation returned by the provider. `output` opens tool results. `context` shows usage of the CLI’s 48,000-byte recent-message budget. When the service omits a model name, the label defaults to Hanasand AI.

## Development

Register a directory with `project api ./api`. Use `in api TASK` for signed-in background work and `in api tasks` to inspect it. Projects and servers belong to this session. Use `server start @api npm run dev`, then `server logs ID` to read the last 16 KiB. Ask the agent to diagnose startup failures and retry after fixes.

`visual URL [expected text]` uses Chrome or Chromium to check page text, save desktop and phone-width screenshots and flag blank images.

## 3D editing

`import PATH` opens OBJ, binary or ASCII STL, glTF or GLB in the terminal. Use triangle meshes with positions and embedded buffers or sibling .bin files. Imports support static node transforms and flat colors. Textures, animations, sparse accessors, skins and OBJ material libraries are not applied. OBJ polygons use fan triangulation. Each import accepts up to 100,000 triangles, 4,096 parts and 32 MiB per file and buffer set.

Press I to inspect XYZ bounding dimensions in scene units. [ and ] cycle between all parts and individual objects. With inspection open, X/Y/Z moves by one tenth of the largest dimension (Shift reverses), T turns 15° around Y, < and > scale, C changes color and U resets the scene. L rotates the light and G toggles gloss in shaded mode. Esc closes the viewer. Use `model` to reopen and `export FILE.gltf` to save edited geometry and colors. Lighting and gloss are preview settings. Edits stay local until another scene opens, the chat changes or the process exits.

## Remote workspace

Signed in, use `remote build-vm /srv/project` or `remote user@alias` for the remote home directory. The VM name must resolve through your existing OpenSSH setup, with a trusted host key, noninteractive authentication and Python 3 on the POSIX target. No SSH credentials are sent to the model. The alias appears in the prompt. Use `local` to disconnect. Start a new chat to separate previous context.

Agent file operations, foreground subagents and shell commands run on the selected VM. Use `/run cargo test`, `/run npm run build` or `git status` directly. Shell commands run with your SSH permissions and can leave the project directory. Responses time out after 180 seconds. Check remote state after disconnects. Remote changes are not journalled. Background agents and local browser tools require local mode.

`/push src` and `/pull src` copy a relative file or directory between the launch directory and the VM. Existing differences are skipped. Use `/pull --replace src` or `/push --replace src` to overwrite them. No deletions. Pulls create local checkpoints. Limits are 500 files and 16 MiB per transfer. Only contents are copied. Hidden files, symlinks and common build directories are excluded. Transfers can partially complete on error.
### Input

| Key | Command | Action |
| --- | --- | --- |
| F2 | `/voice` | Dictate a draft. Press Enter to send. |
| F3 or Ctrl+V | `/paste describe this` | Send a clipboard image with the question on Enter. |
| F4 | `/attach PATH \| question` | Attach one file. Drop a file at an empty prompt in terminals with bracketed paste, or press F4 before dropping. |

PNG and JPEG up to 3 MiB, UTF-8 text up to 32 KiB. Attachments go to the model on Enter. CLI chat history stores the filename and question. Remote sessions disable local attachments and dictation.

macOS uses Dictation (English or Norwegian Edit menu, Accessibility permission). Windows uses System.Speech. On Linux set `HANASAND_VOICE` to the absolute path of an executable that records and prints a transcript within 60 seconds. This overrides the default on any platform. Linux clipboard images need `wl-paste` or `xclip`.

`/settings` shows local preferences. Use `/settings color off`, `/settings bind F5 chats`, `/settings bind F5 off` or `/settings reset`. Bind F1–F12 to voice, paste, attach, chats, menu, help, tasks, clear, history, output, vms, hosts or settings.

## Recovery

Use `retry` to reopen interrupted work in the same workspace. `continue` resumes an unfinished turn in the open chat. Before sending a prompt, the CLI retries transient connection failures. It can also retry an explicitly refused request or a connection lost before a start event, output or tool activity. The CLI verifies local file writes and deletions, flags failed checks and pauses after three consecutive identical failed commands.

## Editing

Use `symbols NAME` for case-insensitive declaration search in the local source index. It uses syntax heuristics, scans up to 4,000 files and 64 MiB, and returns up to 60 matches. Use `output` for expanded results.

The agent can preflight up to 16 replacements together and show numbered changes. Each file gets a checkpoint. A write failure can leave earlier files saved. Use `checkpoints`, then `undo NUMBER` to undo one change if that file still matches. Undo newer edits to the same file first.

## Workers

Signed in, use `workers A | B` for up to four parallel local background subagents or `/workers TASK` for one. Give workers separate files to avoid conflicts. `workers` opens the dashboard for this directory. Select a worker with ↑/↓ to see its recent output. P pauses or resumes, C cancels, Esc returns to chat. A running tool may finish before a pause or cancellation takes effect.

Use `task ID` for full logs, `pause ID`, `unpause ID` or `cancel ID` from chat. Foreground `agents` keeps combined chat responses and uses group cancellation.

## Context

Long chats keep the original transcript. Requests include recent turns and short excerpts from older messages when space allows. `guidance` shows project instructions from the starting directory’s regular `AGENTS.md` file (UTF-8, up to 32 KiB). It is read on each local turn. Use `remember NOTE` for persistent project knowledge and `memory` to review it.

## Git

Use `git branches`, `git branch NAME` to create and switch, or `git switch NAME`. Review changes with `git diff`, then use `git stage PATH` for one file and `git commit MESSAGE` for the staged set. `git publish` pushes the current branch to origin and sets its upstream.

Use `git pr`, `git pr NUMBER` or `git pr create TITLE` with authenticated GitHub CLI and a published branch matching its upstream. Creation uses the repository's default base.

`git conflicts` lists unmerged files. `git resolve ours PATH`, `git resolve theirs PATH` and `git resolve both PATH` replace all standard text conflict blocks in a file, preserving surrounding edits. Ours selects the top block, theirs the bottom. Both concatenates them. Review before staging. Local workspace only.

## Browser

Use `web open http://localhost:3000` to open a fresh headless Chrome session. Then use `web text`, `web fill #name | Alex`, `web click #submit`, `web expect Saved` and `web console`. Select visible controls with CSS. Avoid secrets in chat. The latest 100 console messages are available until you open a new page or close the session.

`web mobile` and `web desktop` adjust viewport emulation. `web shot` saves the current view. `web check` captures both sizes and reports horizontal overflow. `web close` ends the session. Requires a local Chrome or Chromium executable. Set `HANASAND_BROWSER` to override discovery.

## Extensions

Run `extensions` to see configured entries or the path to the optional per-user `extensions.json`. The CLI only reads this config beside its session file. Use trusted absolute executable paths. Programs run with your permissions and environment in the current directory. The local chat model can invoke them directly, including in guest mode. Keep secrets out of descriptions and skills. Remote mode disables extensions.

```json
{
  "mcpServers": {
    "docs": {"command": "/opt/tools/docs-server", "args": ["--stdio"], "description": "Search project docs"}
  },
  "tools": {
    "format": {"command": "/opt/tools/format", "description": "Format a file using a path argument"}
  },
  "skills": {
    "review": "Review the diff for regressions. List findings by severity."
  }
}
```

- `mcp docs` lists tools and input schemas. `mcp docs.search {"query":"setup"}` runs one. Each command starts a fresh MCP stdio server. Resources and prompts are available over stdio. HTTP transport is unsupported.
- `tool format {"path":"main.rs"}` sends one JSON object to stdin, then reads UTF-8 stdout. Exit zero indicates success.
- `skill review src` sends the saved instructions and task as a chat message.

Calls time out after 60 seconds. Tool output and MCP frames are limited to 1 MiB each. Chat results are clipped at 16 KiB.

## Performance

The source index loads on first use. Repeated prompts reuse the previous filename ranking. Direct file changes invalidate the index. Use `index` after external changes. The first text chunk prints immediately. Subsequent bursts share a redraw within 16 ms.

## Persistent terminals

Signed in, run `shell start api`, `shell send api npm run dev`, `shell logs api` or `shell attach api`. Esc detaches. `shell` lists sessions and `shell stop api` ends one. Each terminal belongs to its launch directory and account. Shells survive CLI exit until stopped, signed out or rebooted. Unix uses a PTY with sh, Windows uses line-oriented cmd.exe pipes. The viewer shows plain text. Input while active and the last 64 KiB of output are stored locally. Avoid entering secrets.

## Plans and steering

During a chat request type a correction and press Enter. A pending reply is discarded before its tools run. Running tools can finish first. Press Tab instead to queue the text for after the answer. Esc interrupts and retains saved progress. Use `retry` to continue. `plan` shows the current steps when supplied by the model.

Use `queue add TEXT`, `queue edit N TEXT`, `queue drop N`, `queue clear`, `queue` and `queue run`. The session queue runs prompts in order under the chat action limit. Switching chats or workspaces clears the queue.

## Delegation

Signed-in chats automatically split independent inspection prompts such as `Review src/app.rs; Inspect src/db.rs`. The model can also delegate separate assignments. Use `agents A | B` for an explicit split.

Foreground teammates receive the assignment list, project context and short, untrusted peer updates between actions. The coordinator serializes actions and reserves structured edit paths per worker. An overlapping write is rejected. Shell, extension, server and interactive browser actions claim the workspace for one worker. Ask the coordinator to run shared builds after integration. These reservations last for one foreground group and do not lock out other processes or background jobs.

## Language servers

In a trusted local project, use `lsp diagnostics src/main.rs`, `lsp definition src/main.rs:12:5`, `lsp refs src/main.rs:12:5` or `lsp rename src/main.rs:12:5 new_name`. Lines and UTF-16 columns start at 1. Rename accepts text-only edits to up to 16 files in this directory. Each write has a checkpoint. Resource operations and complex replacements are rejected.

Install the server for your language on PATH (rust-analyzer, clangd, pyright-langserver, gopls or typescript-language-server). Alternatively set HANASAND_LSP to an absolute stdio server or wrapper. Each call starts a fresh server and waits up to 40 seconds. Results depend on indexing and server capabilities. Servers may run project build tools.

## Multiple attachments

Use `/attach a.pdf ; b.png ; notes.txt | Compare these` at the CLI prompt. Separate up to six paths with a space on either side of the semicolon. Use `/analyze screenshot.png | What overlaps?` or `/analyze https://example.org | Check the layout` to capture a URL with Chrome and send the screenshot. Captures are saved locally. Attachment commands require the slash and local mode. Only filenames and questions go into local chat history.

PNG and JPEG images share a 3 MiB budget. Text files are limited to 32 KiB each and 128 KiB combined after escaping. PDFs up to 3 MiB use macOS PDFKit or an installed `pdftotext` executable elsewhere. The CLI sends the first 32 KiB of extracted text per PDF and flags truncation. Scanned pages need OCR beforehand. Image analysis requires a compatible model.

## Scheduled work

Use `schedule in 15m run tests`, `schedule every 1d review changes`, `schedules` and `unschedule ID`. Intervals use minutes, hours, days or weeks, from 1 minute through 365 days. Timers run signed-in background jobs with normal local file and shell permissions. Use `tasks` to see runs, `task ID` to inspect one or `cancel ID` to stop an active run. Removing a timer only stops future runs.

A detached timer watches the account and directory after closing the CLI. After logout or reboot, launch the CLI signed into the same account in that directory to resume timers. There is no login service. Missed intervals coalesce to one run, and recurring jobs skip overlapping runs. Completion notices appear at the CLI prompt. For work interrupted mid-run, inspect the log before using `retry ID`.

## Handoff

In a signed-in chat, use `handoff [next step]` to post a visible progress note to the same conversation on web and Desktop. It includes the local folder name, branch and change count, current plan and number of queued prompts. Shared chat participants can see the note. Use `takeover https://hanasand.com/ai/CHAT_ID` from the destination CLI to open the conversation. Review local files before continuing. Shells, jobs, queued commands and uncommitted files stay on the original machine.

## Fullscreen

Enter `fullscreen` to browse this conversation and write a message. The sidebar shows turns, the right pane shows the selected message and the bottom holds your draft. Under 68 columns the sidebar collapses. Minimum size is 38 × 9.

Click a turn or use ↑ and ↓. Scroll the message with the wheel or Page Up and Page Down. Tab switches focus. Enter returns to the draft or submits it. Esc closes the view and discards the draft. Messages stream in the normal terminal. The split view reopens after the chat grows. Standalone commands leave their output in the terminal. Use `fullscreen` to reopen.

## Model and usage

`models` lists clients advertised by the live connection. Select with `/models NAME`, or `models auto` for automatic routing. Selection applies to live requests in this process and is subject to server availability. `usage` groups completed live requests by model. `~` marks estimates based on text length or custom rates. Images and tool overhead are excluded from estimates. `rates INPUT OUTPUT` specifies USD per million tokens for subsequent calls using this selection. Missing prices display as —. These session estimates are not billing records.

## Verification

`hanasand doctor` checks tool discovery without signing in. `hanasand benchmark` measures seven version launches, context compaction on synthetic messages and source indexing in the current directory. No prompt is sent. Run `python3 scripts/smoke.py target/debug/hanasand` on Unix to exercise guest mode, queue editing, usage and fullscreen input with a temporary profile. Completed actions keep lengthy output under `output`.

## Optional Nix flakes

The standard installer above works on NixOS. To manage upgrades through Nix, use `nix run github:hanasandcom/cli` or `nix profile add github:hanasandcom/cli`. Both command names are installed. Use Nix to upgrade the profile. The flake follows the latest verified binary manifest, which may trail the source while a release is being published.

A standalone flake is also available at `https://hanasand.com/hanasand-cli.tar.gz`.

For Home Manager, add `inputs.hanasand.url = "github:hanasandcom/cli";` to the flake, include `inputs.hanasand.homeManagerModules.default` in the modules list and set `programs.hanasand.enable = true;`.

## Offline chat

Start a local server with a downloaded model. Run `hanasand offline ollama qwen3:8b` or `hanasand offline llama.cpp local` (use the llama-server model alias). Append a prompt if wanted. Both use the OpenAI-compatible streaming API on 127.0.0.1. Default ports are 11434 and 8080 respectively. Set `HANASAND_LOCAL_PORT` to change the port.

No account, cloud sync, online fallback or background updater. History is temporary. Use `offline` to see the model. Tool use needs a model that follows JSON instructions. Local tools, extensions and shell commands retain their normal network permissions. For full network isolation run the server and CLI in an isolated environment.

## Background recovery

In a signed-in local project, `recovery on` explicitly enables recovery for this account and directory. It registers the current CLI executable at user login via a macOS LaunchAgent, Linux systemd user unit or Windows Startup entry. The next login after a reboot restarts existing schedules and resumes eligible background jobs created after opt-in. Keep the executable in place. `recovery` shows the preference. `recovery off` removes the registration and invalidates those checkpoints.

`recovery run` checks eligible jobs now. Workers save private conversation checkpoints at model-request boundaries. Recovery keeps each task ID, action count, history and log. It skips active, cancelled, paused or expired work. A job interrupted during a tool action requires manual inspection before `retry ID`. A valid saved session and network access are needed for inference. Services inherit the login environment, which may differ from your shell.

## Workspace sync

Open a Git project root, sign in and select another checkout with `remote ALIAS /path/to/project`. Use `workspace status src` to compare, then `workspace sync src` to copy changes in both directions. Use `.` for the whole project. Both ends require Git. Chat sync is separate.

Tracked and nonignored untracked files are compared by content, including uncommitted changes. The first sync copies new files and records equal files as a baseline for that device pair. Later syncs copy one-sided edits. Different initial contents, competing edits and missing previously synced files are conflicts. No file is deleted. Resolve conflicts manually or use `/push --replace FILE` or `/pull --replace FILE` to explicitly select a version, then sync again. Local pulls use checkpoints. A failed sync may be partial.

The existing 500-file and 16 MiB limits apply per side. Hidden paths, symlinks, common build folders and common credential filenames are excluded. This is a filename filter. Inspect status before syncing and keep secrets out of the chosen scope. Git branches, staging and file modes are not synchronized.

## Local files

Use `files` or `files DIR` to browse your project. Type to filter, press Enter to open, and Esc to go up. `edit PATH` opens an existing UTF-8 file up to 1 MiB. Move with arrows, Home and End. Ctrl+D shows unsaved line differences, Ctrl+S saves with a checkpoint, Esc closes. Press Esc again to discard unsaved changes. `diff [PATH]` shows unstaged Git changes in the scrollable viewer.

## Live terminal sharing

Signed in, use `shell share NAME` on a running named shell. Paste the displayed `watch CODE` command into the Share terminal command box on web or Desktop. Anyone with this code can view new output, including echoed commands. Avoid sensitive input. Viewers cannot type into the shared shell. `unwatch` detaches a viewer. Esc stops sharing and leaves the shell running. Sessions expire after 30 minutes or on disconnect. Output is best effort, with no scrollback replay.

## Project environments

Run `env` in a project directory to detect dependency manifests, package managers and missing tools. The agent also receives detected tool names. Detection only reads file metadata.

- `env setup` runs the detected installer. With multiple project types use `env setup NAME`, for example `env setup python` or `env setup node`. Use only in trusted directories. Installers may run project code and update lockfiles.
- `env run COMMAND` adds the local Python virtual environment and Node executables to the child command's search path. Your shell is unchanged.

Supported installers include npm, pnpm, Yarn, Bun, Cargo, Go, uv, Poetry, Python venv and pip, Bundler, Composer, Nix flakes and nix-shell. Competing Node lockfiles block automatic selection. For Python projects without uv or Poetry locks, requirements.txt takes priority over pyproject.toml. For Poetry-managed or Nix shells use `env run poetry run COMMAND` or `env run nix develop --command COMMAND`. Setup requires installed package managers. Remote workspaces use their own SSH environment.

## Debugging

Use a trusted local program built with debugging symbols. `debug break src/main.c:12` toggles a breakpoint, `debug breaks` lists session breakpoints and `debug clear` removes them. Without breakpoints the debugger stops at main.

`debug run ./app` starts interactive LLDB or GDB. Step and inspect variables in the native debugger, then quit to return. `debug inspect ./app` runs the program once, collects its backtrace and locals at the first stop, then exits. Use `output` for the full report. Both commands accept whitespace-separated arguments after ` -- `. To choose the debugger set HANASAND_DEBUGGER to lldb or gdb. Launch requires local debugging permissions.

## Offline reference and search

`docs` opens the bundled CLI manual. Use `docs NixOS` or `docs debugging` to filter sections. No network is required.

Use `/search session authentication` or `search code session authentication` for local source locations. The CLI builds 128-dimensional context embeddings with random indexing from project chunks. Ranking combines cosine similarity, identifier matches and literal fallback. Results are approximate. Search runs locally, and only the selected result snippets enter the conversation when the agent uses the tool.

The in-memory index refreshes when file metadata changes. Use `/search --refresh` to force a rebuild. It uses the project scan's file filters and caps, 1 MiB per file, 32 MiB total, up to 4,096 chunks of 28 lines, and the first 300 characters per line.

Run `python3 scripts/offline-smoke.py target/debug/hanasand` on Unix to test streamed replies and file reads against loopback fixtures for both local providers.

Project context ranks up to six source locations for each prompt using the local code index. Only paths and line numbers enter the automatic ranking summary.

Use `memory set architecture TEXT`, `memory set conventions TEXT` or `memory set preferences TEXT` to replace a project note. `memory get KEY` shows one and `memory drop KEY` removes it. Signed-in notes persist per project and account. Guest notes last one session.

`parallel TASK | TASK` runs two to four signed-in workers from the current Git commit in separate worktrees. Successful patches apply in order to the working tree without staging. Conflicts and failures retain their worktrees. Esc cancels pending work. Worktrees isolate edits, not shell access.

`activity` lists recent tools, files and agent results. `activity N` expands a result. Esc collapses it. `activity clear` removes the session list.

With `autotest on`, failed builds and tests supply focused diagnostics to the model. It gets one additional repair prompt if it stops early. Automatic checks run at most five times per turn.

At a local Git root, task snapshots default to on. Use `timeline on` to re-enable them. `timeline` lists snapshots for this checkout. `rewind N` saves the current state then restores files without changing the branch, real index or chat. `timeline off` stops capture. Snapshots persist locally under refs/hanasand, including nonignored untracked files. Ignored files, empty directories, submodule contents and remote workspaces are outside the timeline.

Drag up to six files into a prompt in terminals with bracketed paste. Ctrl+V includes a clipboard screenshot alongside files. Review the attachment list and press Enter.

`preview URL` streams the open Chromium viewport. `preview FILE` refreshes Markdown, simple Mermaid arrow diagrams (.mmd), or OBJ/STL/glTF/GLB models on save. Use arrows to scroll or rotate, Esc to return. The model viewer reloads the main file when its modification time changes.

Select a Hanasand VM with `remote ALIAS /project` using its configured SSH alias. `background TASK` runs tools there. `move-task ID` continues a stopped job on the selected target with its recent log. Use `local` and `move-task ID` to return. Stop active jobs first. Use `workspace sync .` separately to transfer files. The controller runs locally. Retries retain the original destination.

If a plain text response disconnects midstream, the CLI can request one read-only continuation from the received text. It skips automatic continuation after tool, browser or scene events. A failed continuation cannot trigger a replay of the original prompt. `recover` resumes the latest matching interrupted turn in this workspace. Check state after interrupted actions.

## Terminal and workers

The header shows the account and working folder. A compact status line shows model, context use and tool count. `NO_COLOR=1` disables color.

Press Tab after `models ` or `agent @` to select a discovered model or a named worker. `agent @Lars TASK` assigns the task to Lars.

In `workers`, Enter opens a live conversation. Scroll with arrows and press Esc to return. `tell ID MESSAGE` queues a message at the next worker boundary or starts a follow-up with the stopped worker’s recent transcript and destination.

## MCP connections

Use `mcp add NAME {"command":"/absolute/path","args":[]}` for a trusted stdio server. `mcp NAME` lists tools. `mcp NAME.@resources` and `mcp NAME.@prompts` list resources and prompts. Call `NAME.@read` with a URI object or `NAME.@prompt` with name and arguments. `mcp remove NAME` removes a server.

## Repository tools

In a GitHub checkout with authenticated `gh`, use `github issues`, `github issue N`, `github prs`, `github pr N`, `github reviews N`, `github diff N`, `github runs` or `github logs RUN_ID`. The built-in GitHub tool reads repository data. Use `output` for expanded results.

`lsp graph FILE` lists direct dependencies and candidate importers for common Rust, Python, JS and TS syntax. This is a bounded source scan, so aliases, dynamic imports and duplicate module names may need verification. Use `lsp definition`, `lsp refs` and `lsp diagnostics` with a language server for precise results.

## Autonomous work

Every task starts automatically. The CLI follows unfinished plans, checks file writes and runs detected tests. It retries recoverable failures and stops on cancellation, a blocker, repeated failure or the 128-step guard. `autotest off` disables project test commands. Esc cancels the active turn.

`notifications off` silences background completion and failure alerts. `notifications on` restores them. Alerts contain only a task ID and status. macOS uses Notification Center, Windows uses the system tray, and Linux uses notify-send when available.

`handoff task ID` pauses a worker between actions and opens a new synced chat containing its assignment and recent action names and paths. Open the link on web or Desktop to continue there. `takeover URL | TASK` opens a synced conversation and runs the typed task locally. The source worker stays paused. Files, shell state, commands and tool output are not transferred by this handoff.

## Index refreshes

Index refreshes reuse unchanged file chunks and rebuild ranking weights. `search --refresh` forces a full scan. Earlier long tool results are shortened for model requests. Local transcripts keep full output.

`goal TASK` starts a signed-in worker that survives closing the CLI. `goals` shows status. Safe checkpoints resume automatically when you reopen the same project and account. `pause ID`, `unpause ID` and `cancel ID` control the worker. Interrupted tool actions are never silently replayed.

The coordinator selects roles for independent work. To specify one, use `agent Accessibility :: Review the navigation` or separate assignments with `|`. Roles describe the assignment and never change permissions.

Workers can publish a short finding to the team or wait for a numbered peer. Dependencies resume on completion and circular waits are rejected. Peer output is treated as untrusted context.

`visual URL [TEXT]` checks desktop and mobile screenshots for blank output, overflowing pages, clipped controls, missing images and expected text. During agent work, failed layouts are checked again after edits. Screenshot files stay local.

`web flow ["open http://localhost:3000","wait #name","fill #name | Ada","click button","expect Saved"]` runs up to 24 steps in one Chromium tab and stops on failure. `select CSS | VALUE`, `scroll CSS`, `wait CSS` and `expect TEXT` are also available individually. Use only on sites and actions you authorize.

After `remote ALIAS /project`, use `inspect resources`, `inspect services`, `inspect service NAME`, `inspect logs NAME` or `inspect health 3000 /health`. Service checks use systemd and journalctl on the VM without elevation. HTTP checks contact loopback only. Logs can contain sensitive data.

`ship add NAME JSON` stores trusted shell commands for this checkout in the user configuration directory. Provide four command strings named `build`, `deploy`, `verify` and `rollback`. Add optional `test` and `review` commands to run after the build in that order. Each must exit zero on success. Use `ship check NAME` to run only the configured build, tests and review. These are trusted shell commands, so keep publishing and rollback effects out of them. Failed checks stop before deployment. Release execution requires autonomous mode. `ship NAME` runs them locally, retries verification three times, and rolls back and rechecks a failed deployment. Use `ship` to list profiles. Keep credentials outside commands. The existing `deploy to VM` uses Hanasand staging separately.

`correction: TEXT` records a short project correction. Use `correction: use pnpm instead of npm`, `rettelse: bruk norsk i stedet for engelsk` or `correction: indent: two spaces` to replace one project preference. Supported names are `package-manager`, `runner`, `formatter`, `language`, `indent` and `style`. Only the accepted value enters that preference. Remove one with `/forget preference indent`. Signed-in preferences stay in local project memory and may enter relevant inference prompts. Guest preferences disappear when the session ends. Leading `prefer …` and `always use …` preferences are learned from typed prompts. After an automatic check fails then passes, the CLI saves the failure category, file type and successful check command. `memory` shows learned entries and `forget learned` clears them. No raw logs are stored in these entries. Keep sensitive content out of notes.

Use `hanasand -p "fix failing tests"` for one run. Redirected prompts also run once. Sign in first or use `hanasand offline ollama MODEL -p "prompt"`. Scripts receive the final answer on stdout and a nonzero exit on execution errors or incomplete checks.

Matching active jobs share an ID. Background work resumes on project reopen from saved model requests. Interrupted tool calls stay stopped. Repeated identical worker actions stop after three attempts. `recovery on` also enables recovery at login.

Windows release checks run on x64 and ARM64 with the published installer and a loopback test model.

Windows builds link the unwind runtime statically. Packaging checks the resulting DLL imports.

Before promotion run `sh scripts/gate.sh PUBLIC_DIR VERSION ...` in a clean checkout. It stages the checksummed binaries on a candidate branch and waits for all checks. On Apple silicon it runs the macOS binaries locally (Intel via Rosetta) before the four hosted Windows and Linux jobs. Other release hosts use six hosted jobs. Promote only the unchanged files after a successful gate.

A model outage triggers one alternate model request before output starts. Your selected model stays unchanged for later turns. Offline sessions stay local.

Each signed-in project keeps up to twelve recent source paths and their last passing automatic check locally. New chats include existing entries. `memory` shows the map and `forget` clears it.

Failed local commands trigger a repair pass with stack frames, process IDs, exit states and matching error lines from CLI-managed servers in this directory. Remote logs stay separate.

Signed-in parallel assignments at a clean local Git root automatically use detached worktrees. Compatible edits merge through a disposable index. Unresolved conflicts stay in the worker checkout for review.

`dashboard` shows background jobs, their status, action counts and recent file edits. Parallel runs display a single updating progress line. File counts cover direct file actions.

`undo` and `redo` apply task patches in this session at a local Git root. Snapshots include nonignored workspace files, leave the staging area alone and can be disabled with `timeline off`. `undo N` remains available per file. External effects, commits and ignored files are outside task undo.

Signed-in chats sync concise plan milestones to web and Desktop. Use `continue https://hanasand.com/ai/CHAT_ID` in the matching checkout to inspect current state and continue. `takeover URL` only opens the chat. Files, local credentials and processes stay on the original device.

Long conversations retain the current request, recent plan and verification evidence. Large tool results keep both ends and diagnostic lines. Saved transcripts remain intact.

Before accepting a foreground coding result at a Git root, the CLI checks the task diff and reruns detected project tests. It returns failures to the agent for up to two repair passes. `autotest off` disables automatic checks.

Signed-in local prompts can continue in a detached worker if the terminal closes during inference. Reopening the project follows active work. Esc leaves the live view. Explicit cancellation, attachments and uncertain in-flight tool calls do not trigger a replay.

`impact PATH` traces imports and up to four levels of likely dependents. Prompts that name an indexed source file include this context automatically. Results are import-based estimates, bounded to 16 MiB per scan.

With automatic verification enabled, foreground Git changes touching two source files or 20 changed source lines receive an independent review in a fresh conversation using the current provider. Review replies are parsed as findings only. Patches over 320 KB stop with an explicit limit.

Known failed checks can fetch Cargo.lock dependencies, restore absent node_modules from package-lock.json without lifecycle scripts, or retry pytest through an existing .venv. Recovery retries the matching check once. `autotest off` disables it.

The compact header shows your account, project and Git branch. Long diffs fold automatically. `output 1` opens the newest entry, `output 2` the previous one, and Esc returns to chat.

Paste a screenshot with Ctrl+V when the terminal forwards that key, or use `/paste`. Drop local files or file URLs together. DOCX and ODT text extraction runs in the binary with bounded decompression. PDF and Linux clipboard support still use the existing platform helpers.

`web network` lists the last 100 responses and failures in the isolated tab. `web diagnose` combines failed requests, console errors, overflow and broken images. Failed workflows include diagnostics. Network rows omit headers, queries and bodies.

`fleet local :: run tests | staging /srv/app :: inspect health` launches 2–4 signed-in agents concurrently, one assignment per workspace. SSH targets use existing host keys and Python 3 on the remote. Esc detaches the display. `dashboard` keeps status, logs and controls.

Use `timings` to rank tool time from the last prompt. `bench COMMAND` executes a repeatable local workload five times and shows median, range and elapsed-time change from its previous run in this session. Use read-only commands.

Use `deliver PROFILE | TASK` with an existing `ship add` profile. The agent implements and verifies first. Delivery stops if the selected profile or project changes during the task. The CLI requires a completed plan, a successful work action and an explicit ready signal from the agent before running the profile. After deployment it checks health three more times at two-second intervals. A failed probe triggers rollback and verification. This is a bounded monitoring window.

### Guest device signing

Guest requests automatically use the macOS Secure Enclave, Windows Platform Crypto Provider or Linux TPM 2.0 resource manager when available. No helper programs or configuration are required. If the OS denies access, chat continues with the usual guest limits. The server uses the signing key as an additional duplicate check. It cannot establish hardware provenance from a signature alone.

### Optional guest hardware verification

Set `HANASAND_GUEST_PIV_TOOL` to the absolute path of `yubico-piv-tool` to use a YubiKey with a factory F9 certificate and an on-card ECCP256 key in slot 9e configured for PIN-free signing. Each guest request sends the card and slot certificates (which can identify the card) and a signature over a fresh server challenge. The CLI never provisions keys. Unset the variable for ordinary guest access.

## CLI 0.1.136

Ask questions naturally in your language. The model receives the running client version and platform. Use `version` for an offline answer. Use `update` in chat to switch verified binaries between turns. Applications older than 0.1.128 must be relaunched once.

- Save a project decision with `memory decision TEXT`, save a repair with `memory fix TEXT`, or look it up with `memory find WORD`. Keep secrets out of notes.
- `impact PATH` reports likely references in importing files. These use source tokens and import names, so aliases and dynamic imports may be missed.
- `/agents TASK | TASK` accepts up to eight assignments. In-process workers share model slots and can switch to diagnostic or integration roles. Explicit parallel Git jobs remain limited to four.
- `/mission STEP | STEP` runs two to sixteen ordered milestones as one persistent signed-in goal. The model reports milestone completion. Use `/goals` to monitor. Existing turn limits and safe recovery boundaries apply.
- Repeated visual audits report approximate screenshot changes for the same URL and viewport within a session. An image change does not itself prove correctness.
- `timings` shows accumulated time and the 95th percentile of up to 256 samples per operation.

## CLI 0.1.137–0.1.146

Ask “can you see my staging server?” or “ser du serveren staging?” to discuss access. The model receives the active SSH workspace, if any. For short host questions, the CLI checks for a literal alias you named in the regular file `~/.ssh/config` (up to 256 KiB). This lookup does not run SSH, expand patterns or follow Include directives. The lookup sends only a match for an alias already in your question. Ask for a specific live check if you need evidence of connectivity. A configured alias alone cannot establish that a machine is online.

Conversational questions still go through inference. Signed-in terminal requests about private hosts or the running client can use the terminal's own tool loop. Explicit web requests stay on the public research path. A failed public lookup can fall back to terminal inference before any tool activity or output. Older messages may be compressed. The CLI keeps a recent request and the end of the previous reply to help interpret short follow-ups.

- Save independent project preferences with `/memory preference language Norwegian` and `/memory preference runner cargo`. Update the same name to replace it. Use `/forget preference runner` to remove just that entry. Keep secrets out of preferences.
- Automatic model selection considers active work first, then measured response times for similar request sizes. Manual selection still takes precedence. The service decides which worker can serve a particular capability.
- `timings` includes the first visible response when text streams to the foreground. Automatic verification recognizes more manifest and module changes and reports common empty test runs.
- The release checks still use ten scenarios per version. One text utility slot now checks a private-server question through authenticated inference. Run `python3 -B scripts/test_rotation.py` to check rotation limits offline.

## CLI 0.1.147–0.1.153

Name an SSH alias in a visibility question, then ask a follow-up such as “how is it doing?” or “what about beta?”. A literal alias is evidence of configuration. Live health requires a separate check. The model still generates the answers.

- Use `/memory link api example/backend staging` to associate a service with its repository and SSH alias. Use `/memory unlink api` to remove the link. Links are project notes and confer no permission. Keep them free of secrets.
- Say “just explain” or “ikke kjør noe” to request an explanation without running a local model proposal.
- Context compression ranks relevant past constraints and file references. Automatic repair notes require a changed source file and a passing rerun of the same check. Use `/forget learned` to clear learned notes.
- Run `/agents Inspect API | Review UI | [after 1,2] Summarize findings`. Each dependency references an earlier assignment by number, starting at 1. Tasks start as soon as their prerequisites succeed and inference slots are available. Blocked dependents stop while independent work continues. Dependency batches share a workspace with serialized file claims so successors can see previous edits.

### Context and inference limits

Starting in 0.1.191 the rotating checks include pauses, obsolete tickets, renamed entities and numerical comparisons. A short observation about an unexpected metric permits investigation through read and search actions. Ask explicitly to run a command or make a change. In interactive sessions the CLI preloads supported dependency manifests and checks for changes before use. Workers share findings with dependent tasks, while automatic routing accounts for pending request size.


The CLI supplies recent conversation context and matching literal SSH aliases to inference. An alias confirms local configuration only. A new target needs its own evidence. The CLI does not infer connectivity or permission to make changes from an earlier check. Explicit explanation-only requests block proposed actions. Release metrics count these blocked proposals under `blocked_actions`, which covers only this guard.

Short replies use the nearest compatible exchange. For example, “what’s next?” asks for advice and “go for it” refers to a single pending proposal. Corrections replace stale targets. Version and visibility questions still go through inference. When actions are blocked, the standard tool catalogue is omitted from the prompt. Automatic routing compares time to first content for interactive requests and total duration for larger tasks.

Use `/memory personal save FACT` to save a short account memory and `/memory personal find TOPIC` to retrieve it on another signed-in device. In a private, synced owner chat, a question such as “what do you remember about my editor?” can retrieve up to three matching facts from the latest 100 using English and Norwegian concept matching. Keep secrets out of memory. Retrieved facts are context only.

The CLI uses recent response times to adjust worker capacity. It favors a recently used inference peer within a 250 ms margin at equal load. Corrections retire unfinished plan steps and answer-only constraints persist through short comparisons.

Set `HANASAND_TRACE_LATENCY=1` to log elapsed milliseconds from prompt submission on stderr. The CLI records the first request sent, the first content delta, and the first instrumented operation. File opens, search scans, symbol scans, shell and SSH launches, and verified remote start notifications are instrumented. Remote timing includes notification transit. A progress label or plan does not count as execution. These markers omit prompt text, paths and commands.

Each release rotation allows ten cases and no retries. Run `scripts/reliability.py PUBLIC_DIR VERSION --verify` to inspect saved results. Starting with 0.1.222, the suite times a local read against a random file value. Each rotation also requests live Inspur status through the authenticated tool broker. These cases require a verified start in under two seconds. The relay uses an authenticated socket, so the remote measurement excludes initial sign-in and interactive draft sync. The read fixture stops once the CLI returns verified file contents to the next request boundary, without sending a second inference request.

A tilde before the streaming rate marks a character-based estimate. When the provider reports measured generation timings, the last display uses the measured rate. `/usage` shows the median of the last 128 measured rates per serving model. One-token routing decisions are excluded. Use `python3 scripts/latency-report.py PUBLIC_DIR/acceptance/VERSION` to summarize an existing rotation without generating traffic.

The local workload model estimates the cost of a turn from text shape. It cannot answer requests, grant permissions or execute actions. Its training samples are numeric summaries of retired synthetic exercises. Regenerate the coefficients with `python3 scripts/train_workload.py`. The inference server retains reusable prefixes in memory while capacity permits. A worker restart or eviction can invalidate a prefix.

Dependency context is cached between turns. Use `/index` to refresh after external project changes. Short client and host questions use smaller response budgets, and the local llama.cpp path requests prompt reuse. Cache hits and response times depend on the model server.

### Continue an unsent message

Sign in with the same account and open the same conversation on each device. A new conversation has its own shared draft. The interactive CLI polls for changes about every two seconds while idle. It saves edits locally and syncs after a short pause. Ctrl+G opens a separate file prompt. Enter confirms the upload. Use /draft-clear to remove the shared text and files. If another device changes the draft during editing, the CLI keeps the local copy and warns before a further edit replaces the remote version.

Guest, offline and remote-shell sessions do not sync drafts. A restored draft requires confirmation before submission. Slash commands and attachment paths are excluded from draft uploads. The CLI can stage six files of up to 3 MiB each. Sending from the CLI uses the existing image and document limits. Other file types can remain attached for another device.

### Working across devices

Use `/handoff NEXT STEP` in a signed-in conversation, then open the link on another device. In a terminal, use `/takeover URL` to review the latest exchange or `continue URL` to ask inference to resume. Conversation history travels with the chat. Files, credentials, shell state and running processes stay on the original host.

Signed-in plans use the same conversation across devices. Progress reflects steps accepted by the CLI. The CLI masks labels that look like paths, credentials, or shell commands. Keep secrets out of plan names and handoff notes. After a local interruption, `/recover` restores matching objectives and plan progress in the original workspace. Another device sees the shared progress as historical context and must verify local state before continuing.

* `/monitor on` creates a dedicated account chat for foreground tool events. Open its link on another device and refresh the conversation to see progress. The CLI posts action categories, status and durations, without raw command output. Stop with `/monitor off`.
* `/approvals phone` asks for local consent to publish exact proposed commands, file edits and deployment profiles in the monitor chat. Keep the chat private. Never use it with secrets. Send the exact one-time Approve or Deny reply from your own account within two minutes. Unsent drafts cannot approve anything. A disconnect fails closed. Return to local review with `/approvals on`. Remote approval covers supported interactive local actions only.
* `/background TASK` starts a local worker. `recovery on` enables login recovery from checkpoints. Keep the execution host available. Interrupted actions with uncertain effects require review.
* `/memory share` previews decisions, fixes and service links for a private snapshot. Use `/memory import URL` in another local project to preview and merge. Imports leave existing decisions in place and reject conflicting service links.
* `/agents [resource gpu] train | [resource gpu] test | [after 1,2] report` reserves a named resource within one team and waits for dependencies. Parallelism also respects model capacity.

For a live command transcript, use `/monitor run COMMAND` after `/monitor on`. Each run asks before publishing the command and up to eight output updates totaling at most 8 KiB of input bytes. Output is unredacted. Use only with non-sensitive commands. Normal progress sharing remains status-only.

### Engineering checks

Use these inside a trusted local workspace. Run `/work` for the command list.

- `/work map` summarizes likely packages, tests and entry points from the project scan.
- `/work incident app.log` orders timestamped incident signals. Proximity does not establish causality.
- `/work coordinate api ui -- TASK` sends the task to the agent with checkout status and scope. Use direct Git directories. Review and verify each checkout separately.
- `/work browser http://127.0.0.1:3000/` inspects a running local app at 1280 and 390 pixels. Requires Node, Playwright with WebSocket routing and Chromium or Chrome. This executes the project's Playwright package. Only same-origin GET and HEAD requests are allowed by the page router. Check both screenshots manually for visual quality.
- `/memory handoff` previews notes and pending checks before copying to an account chat. Review for sensitive details. Use `/memory import URL` on the receiving CLI. Files and running processes stay on the original machine.
- `/work verify https://example.org/version EXPECTED` checks a 2xx text response up to 1 MiB without following redirects.
- `/work review` checks tracked Git diffs for whitespace and conflict markers and reports unfinished plan state and recent unresolved checks. It cannot establish full requirements coverage.

Compare two already completed, matched rotations with `python3 scripts/outcomes.py BASELINE_DIR CANDIDATE_DIR` using the version directories under acceptance. This reports individual gains and losses. Ten cases cannot establish a production success rate.

### Completion and release checks

In trusted local projects with automatic checks enabled, `/work coordinate api ui -- TASK` takes independent Git checkpoints and runs detected checks in the changed checkouts. A missing test suite still needs manual verification. Each checkout must allow checkpoints. Inspect cross-service behavior separately.

Use `/work journey http://127.0.0.1:8080/ | Pricing | Choose a plan -- npm run dev` to launch your project's server on an unused loopback port. Configure the start command to bind that port. It must stay in the foreground. The check clicks an exact accessible link and waits for exact visible text on desktop and mobile. It stops the managed server on exit. Browser isolation and dependencies are the same as for `/work browser`. Use trusted projects only.

Delivery profiles saved with `/ship add NAME JSON` support two optional arrays. Add these fields to a trusted profile with build, deploy, verify and rollback commands.

```json
{
  "examples": [
    {"command": "python3 app.py 6 7", "expected": "42"}
  ],
  "probes": [
    {"url": "https://example.org/version", "pointer": "/version", "expected": "2", "rollback": "1"}
  ]
}
```

Run `/ship check NAME` to check build, tests, examples and review without deploying. Each example must exit successfully and match the supplied output, ignoring one terminal newline. On publish the HTTPS probes must match the typed JSON value during verification and monitoring. Configure the previous value for rollback. Use a version-neutral health command for verify. Probes reject redirects and query strings. These are executable release settings. Never paste untrusted commands into a profile.

Worker recovery retains a fingerprint of the most recent successful effect and pending checks alongside the checkpoint. It cannot guarantee exactly-once delivery after an uncertain external effect. Inspect stopped jobs before authorizing another attempt.

For a matched comparison, run `python3 scripts/completion.py` with five existing baseline acceptance directories followed by five new ones. Each directory must contain a single ten-case rotation. This offline report rejects reused binaries, repeated cases and mixed suites. It makes no inference requests.
