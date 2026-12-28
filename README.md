# Hanasand CLI

Start an interactive Hanasand AI session in the current directory.

## macOS and Linux

```sh
curl -fsSL https://hanasand.com/install.sh | sh
```

You can also use `wget -qO- https://hanasand.com/install.sh | sh`. The command installs into `~/.local/bin`. Add that directory to your PATH if your shell cannot find `hanasand`.

## Windows PowerShell

```powershell
irm https://hanasand.com/install.ps1 | iex
```

## First session

Sign in with your Hanasand username or email and password. Desktop is optional. Type a prompt to begin, or use `/help`. Run `hanasand` again to start a new conversation. Run `hanasand desktop` to install the app later. [Desktop downloads and release history](https://hanasand.com/download) cover macOS, x64 Windows and x86-64 Debian/Ubuntu.

The CLI stores a bearer session in the user configuration directory under `hanasand/session.json`. Use `hanasand logout` to remove it. Conversations stay in memory locally and prompts go to Hanasand AI. Review each proposed action. Approved commands run with your account's full permissions, can access secrets and the network, and send their output to the model. File reads also send content. Use version control or backups before editing or deleting files.

## Development

Use Go 1.23.1 or newer. Run `go test ./...`, `go vet ./...` and `go run .`. To test a synthetic prompt against the public AI endpoint, run `HANASAND_SMOKE=1 go test -run TestLivePrompt -v`. This test never executes the proposal.

Run `./scripts/package.sh 0.1.0 ../hanasand/frontend/public` with a fresh version for each release. Publish the generated installers and all six binaries together. The root scripts are templates. The release embeds each binary's SHA-256 in its installer.
