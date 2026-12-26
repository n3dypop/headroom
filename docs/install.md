# Installing Headroom

Headroom has three parts. Set them up in this order:

1. **Server**: a Cloudflare Worker with a D1 database. You do this once.
2. **Agent**: runs on each PC that uses Claude Code, Codex or Gemini (the Antigravity CLI) (Windows x64, or macOS on Apple silicon).
3. **Widget**: Scriptable on the iPhone.

Each device gets its own token:

- Each PC gets a **write** token, which lets it send values under its own name only.
- Each reader gets a **read** token. Readers are the iPhone and the desktop clients (previews, sections 6 and 7).

Tokens are sent only in the `Authorization` header, never in URLs.

## Contents

- [1. Server (Cloudflare Worker + D1)](#1-server-cloudflare-worker--d1)
- [2. Agent (each PC)](#2-agent-each-pc)
- [3. iPhone widget (Scriptable)](#3-iphone-widget-scriptable)
- [4. Updating and removing](#4-updating-and-removing)
- [5. Troubleshooting](#5-troubleshooting)
- [6. Windows desktop client (preview)](#6-windows-desktop-client-preview)
- [7. macOS desktop client (preview)](#7-macos-desktop-client-preview)

---

## 1. Server (Cloudflare Worker + D1)

**What you need:**
- A Cloudflare account on the **Workers Free** plan. Check the plan in the dashboard first.
  - On the free plan, going over a limit only makes requests fail until the daily reset; nothing is billed.
  - Headroom is designed to stay within the free limits. Do not switch to Workers Paid for it, because Paid bills overage with no cap.
- Node.js 24 or later.
- This repository. Run the commands below in `packages/worker`; `wrangler` runs through `npx`.

The committed `wrangler.toml` holds placeholders only. Keep your real values in a local copy named `wrangler.prod.toml`, which is git-ignored, and pass `-c wrangler.prod.toml` to every production command. The real values are the database ID and your `workers.dev` host, which contains your account subdomain.

**Quick setup.** One command does steps 1 to 7 below. Sign in to Cloudflare first (a browser opens), then run it from the repository's root, naming each device by the role of its token: `--read` for the iPhone and the desktop clients, `--write` for each PC that runs the agent (see step 5 about the names):

```bash
npx wrangler login
node packages/worker/scripts/server.ts setup --read iphone --write win-desktop,macbook
```

It works on the Cloudflare account you signed in to (if that sign-in can use more than one, name it with `--account <ID>`; `npx wrangler whoami` lists them). It stops if the account already has a Worker or a D1 database named `headroom`, so a server there is never touched. It writes `packages/worker/wrangler.prod.toml` with the account's ID in it (every later command acts on that account only), creates the database and its tables, deploys the Worker, sets `ALLOWED_HOST` to the host it got and deploys again, creates the tokens and stores their list as the `TOKENS` secret, then checks the server (401 without a token, 404 elsewhere, and the read token let in). Each token is printed once, at the end: give it to that device only. The token list (names, roles and the tokens' SHA-256, never the tokens) is kept in `packages/worker/tokens.local.json`, also git-ignored: keep it and `wrangler.prod.toml` in one place (one copy of the repository on one computer: don't copy them to another), since `tokens` stores the whole list each time. If a step fails, fix what it says and run the same command again: it goes on from where it stopped, on the same account (until it finishes, don't create a D1 database or a Worker named `headroom` on that account by hand or from another copy of the repository). If storing the token list fails (or the answer is lost), the next `tokens` command first stores the entries that are right either way, so a revoked token never comes back; `tokens sync` does only that. The script runs one command at a time on a computer (`packages/worker/server.lock`; if a run was cut short, delete that file only once no `node`, `npx` or `wrangler` it started is still running).

Later, to add or revoke a device, or to see the list:

```bash
node packages/worker/scripts/server.ts tokens add read win-desktop-view
node packages/worker/scripts/server.ts tokens revoke old-phone
node packages/worker/scripts/server.ts tokens list
```

For a server set up by hand, add the line `account_id = "<ID>"` under `name = "headroom"` in your `wrangler.prod.toml` (the ID of the account the server is on, from `npx wrangler whoami`), and give `tokens` the `TOKENS` array you stored: save it as a file and run `tokens import <file>` once (the script never overwrites a `TOKENS` secret it doesn't know, since that would end every device's token). `check` runs the checks again.

**By hand**, the same steps:

1. **Create the database.**

   ```bash
   npx wrangler d1 create headroom
   ```

   Copy `wrangler.toml` to `wrangler.prod.toml` and put the printed `database_id` into the copy.

2. **Create the tables.**

   ```bash
   npx wrangler d1 migrations apply headroom --remote -c wrangler.prod.toml
   ```

3. **Deploy.**

   ```bash
   npx wrangler deploy -c wrangler.prod.toml
   ```

   Note the printed host, `headroom.<your-subdomain>.workers.dev`. The Worker refuses every request with 503 until `ALLOWED_HOST` is set.

4. **Set `ALLOWED_HOST`.** In `wrangler.prod.toml`, set `ALLOWED_HOST` to that host and deploy again. The Worker answers only on this host. Preview URLs are disabled.

5. **Create one token per device.** Run these from the repository root:

   ```bash
   node packages/worker/scripts/new-token.ts read iphone
   node packages/worker/scripts/new-token.ts write <collector-id>   # one per PC, e.g. win-desktop, macbook
   ```

   Each run prints two things:
   - **The token.** Give it to that device only; it cannot be shown again.
   - **A line for the `TOKENS` array.** It holds a SHA-256 hash of the token, never the token itself.

   About PC names (`collector-id`):
   - Write tokens in `TOKENS` may cover at most **16 different PC names**. With 17 or more names, the Worker rejects every token, read tokens included.
   - The server accepts at most 32 PC names over its lifetime, and they cannot be removed.
   - When you replace a PC, reuse its old name.
   - Do not use a name that identifies you personally, such as a hostname containing your name.

6. **Store the token list as a secret.** Put all the lines into one JSON array. Go back to `packages/worker` and run:

   ```bash
   cd packages/worker
   npx wrangler secret put TOKENS -c wrangler.prod.toml
   ```

   Whenever you add or revoke a device, store the whole array again. To revoke a lost device, remove its line and store the array again.

7. **Check.** A request without a token must get 401, and a request to any other host or path must get 404.

   ```bash
   curl -i https://headroom.<your-subdomain>.workers.dev/v2/view
   ```

The Worker runs a Cron job every 5 minutes. It computes derived values (recent usage, pace, forecasts) and events (thresholds, limit reached, reset, collection stopped).

**What is stored:**
- D1 holds usage percentages, window IDs and labels, reset times, plan names from a fixed list, fixed status codes and texts, the PC names you chose, and send and receive times.
- It never holds tokens, emails, names, organization or account IDs (or their hashes), raw CLI output or file paths.

**Limits that keep D1 within the free plan:**
- Each client read touches only precomputed rows, at most 3.
- All other work (uploads from PCs, fetch turns, Cron) reserves rows from a daily budget before it touches D1.
- When the budget is used up, the Worker answers 503. Agents keep their data and send it again after the daily reset.
- The free plan's D1 limits apply to the whole Cloudflare account, but each Headroom database counts its own budget. If the account has a second Headroom database, for example one for testing, set `D1_BUDGET_PERCENT` in each one's `[vars]` so the shares add up to 100 or less, for example `D1_BUDGET_PERCENT = "80"` and `D1_BUDGET_PERCENT = "20"`. Each share must be at least 13, or the Cron job never runs. Empty means 100; any value that is not a whole number from 1 to 100 stops all uploads.

## 2. Agent (each PC)

The agent must run as the **same OS user** that is signed in to the CLIs.

### 2.1 Claude Code CLI (for Claude values)

Install the **standalone** CLI. The copy bundled with the desktop app changes path on every update, so the agent would lose track of it.

```powershell
# Windows (PowerShell, no admin rights needed)
irm https://claude.ai/install.ps1 | iex
```

```bash
# macOS
curl -fsSL https://claude.ai/install.sh | bash
```

**macOS with Homebrew:** use the `claude-code@latest` cask instead. Its `/opt/homebrew/bin/claude` path stays the same across updates. The `claude-code` cask follows the stable channel, which can be older than 2.1.325; with an older CLI, the agent does not run `/usage`. Update it with `brew upgrade --cask claude-code@latest` (`claude update` does not update a Homebrew install).

```bash
# New install
brew install --cask claude-code@latest
# Switching from the stable cask (the two casks conflict, so remove the stable one first)
brew uninstall --cask claude-code && brew install --cask claude-code@latest
```

Open a new terminal, then sign in with your Claude subscription (Pro, Max or higher) and check:

```bash
claude --version        # 2.1.325 or later
claude auth login
claude auth status
```

If `which -a claude` lists more than one `claude`, the agent uses the first one on its `PATH`. Remove the older copy, or set `claude_bin` (2.4) to the one you want.

**Accounts where the agent does not run `/usage`:** API-key logins, organization (Team / Enterprise) plans, and machines with managed settings. In these cases the agent cannot confirm that `/usage` is free, so it skips it. If you set up the statusLine (2.6), it still uses the values Claude Code reports there.

**One Claude account per PC:** the agent and the statusLine read a single Claude Code profile. If you keep several sign-ins in separate config folders (`CLAUDE_CONFIG_DIR`), use the same one for the agent and the statusLine; `/usage` may not tell the profiles apart.

**Traffic settings are kept:** if you turned off Claude Code's non-essential traffic or telemetry (`CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC`, `DISABLE_TELEMETRY`) in the environment the agent starts with, the agent keeps that choice for `/usage`. With it, `/usage` may leave out the per-model weekly limits (such as a model's own weekly line); the 5-hour and weekly limits are not affected.

### 2.2 Codex CLI (for Codex values)

Install the **standalone** CLI.

```powershell
# Windows (PowerShell)
powershell -ExecutionPolicy Bypass -Command "irm https://chatgpt.com/codex/install.ps1 | iex"
```

```bash
# macOS
curl -fsSL https://chatgpt.com/codex/install.sh | sh
```

Default locations are `%LOCALAPPDATA%\Programs\OpenAI\Codex\bin\codex.exe` on Windows and `~/.local/bin/codex` on macOS. Open a new terminal, then sign in with ChatGPT and check:

```bash
codex --version
codex login             # or: codex login --device-auth (beta) without a browser
codex login status      # must say you are logged in with ChatGPT
```

The agent starts Codex's App Server with the agent's own environment. A custom `CODEX_HOME` set only in your shell is not passed to the background agent, so use the default location. Running the background agent with a custom `CODEX_HOME` has not been verified.

### 2.3 Get the agent

**From a release package** (no build tools needed):

Packages are published on the [Releases page](https://github.com/n3dypop/headroom/releases). Each package has a `.sha256` file next to it; the Releases page also shows each file's SHA-256 digest. Packages from 0.1.3 on are built by the repository's Release workflow on GitHub Actions. To check that a downloaded package came from that workflow and that version's tag, use the [GitHub CLI](https://cli.github.com/) (sign in once with `gh auth login`):

```bash
gh attestation verify <file> --repo n3dypop/headroom --signer-workflow n3dypop/headroom/.github/workflows/release.yml --source-ref refs/tags/v<version>
```

Releases after 0.3.1 also sign each `.sha256` file with the release signing key, in a `.sha256.sig` file next to it. Its public key is [`release-signing.pub.pem`](../release-signing.pub.pem) at the repository's root (the Windows desktop client carries the same key, to check its own updates). To check a signature with OpenSSL, then the package against its `.sha256` file:

```bash
openssl dgst -sha256 -verify release-signing.pub.pem -signature <file>.sha256.sig <file>.sha256
```

In the steps below, set `V` to the version you install (for example `0.3.6`).

Always download and extract into a new, empty folder. An older package you keep for rollback must not be overwritten, even one with the same version.

- **Windows:** download the zip into a new folder, check its SHA-256, extract it, then run the next steps from inside the folder it contains:

  ```powershell
  $ErrorActionPreference = 'Stop'
  $V = '<version>'
  $EXPECTED = '<sha256 of the zip>'
  $F = "headroom-$V-windows-x64.zip"
  $d = New-Item -ItemType Directory "headroom-$(Get-Date -Format yyyyMMddHHmmss)"
  Set-Location $d
  Invoke-WebRequest "https://github.com/n3dypop/headroom/releases/download/v$V/$F" -OutFile $F
  if ((Get-FileHash $F -Algorithm SHA256).Hash -ne $EXPECTED) { throw 'SHA-256 mismatch' }
  Expand-Archive $F -DestinationPath .
  Set-Location "headroom-$V-windows-x64"
  ```

- **macOS:**
  - Download with `curl`, not a browser. A browser download marks the file as quarantined, and the binaries are not notarized.
  - Check the archive against its SHA-256 value from the Releases page.
  - Run the next steps from inside the folder the archive contains.

  ```bash
  set -euo pipefail
  V=<version>
  EXPECTED=<sha256 of the tar.gz>
  F="headroom-$V-macos-arm64.tar.gz"
  D="headroom-$(date +%Y%m%d%H%M%S)"
  mkdir "$D"
  cd "$D"
  curl -fsSLO "https://github.com/n3dypop/headroom/releases/download/v$V/$F"
  echo "$EXPECTED  $F" | shasum -a 256 -c -
  tar -xzf "$F"
  cd "headroom-$V-macos-arm64"
  ```

  If a version has no macOS package yet, build it on a Mac from the source of the same tag with `scripts/package-macos.sh`, or use **From source** below.

**From source** (Rust stable). The binaries are then in `agent/target/release/`; run the next steps from there.

```bash
cargo build --release --locked --manifest-path agent/Cargo.toml
```

The server step (1) uses files from the source repository. A release also has the iPhone widget (`Headroom.js`, section 3) and the
desktop clients (sections 6 and 7) as files of their own; the agent's package contains only the agent.

### 2.4 Configure (before installing)

The agent reads its settings when it starts, so write them before you install it. If you change them later, restart the agent: run `headroom stop`, then `headroom start`.

1. **Create `~/.headroom/config.toml`.**

   To use another folder, set `HEADROOM_HOME` to its **absolute** path and create `config.toml` directly inside it. The variable must reach both the current shell (for `install`) and the agent that starts after login:
   - **Windows:** run both `setx HEADROOM_HOME "<folder>"` (for later logins) and `$env:HEADROOM_HOME = "<folder>"` (for this shell) before `install`.
   - **macOS:** `export HEADROOM_HOME="<folder>"` before `install`; `install` stores it in the LaunchAgent. Also add the export to your shell profile, so `headroom status` reads the same folder.

   After logging in again, check that `headroom status` shows the folder you expect and `Agent: running`.

   With a custom folder, Claude Code must also run with the same `HEADROOM_HOME`, because the statusLine command (2.6) inherits Claude Code's environment. Otherwise statusLine values go to the default folder. Keeping the default folder avoids this.

   ```toml
   collector_id = "win-desktop"      # the name you created the write token for; required when sending

   [push]
   url = "https://headroom.<your-subdomain>.workers.dev"   # leave out [push] to collect locally only

   [claude]
   enabled = true
   claude_bin = ""                   # empty: find claude on PATH
   # interval_min = 15               # minutes between /usage runs (does not use quota); 15 when left out, never under 10

   [codex]
   enabled = true
   codex_bin = ""                    # empty: config, then HEADROOM_CODEX_BIN, then PATH, then the default location

   [schedule]
   idle_interval_min = 30            # the interval while nothing changed for 30 minutes
   idle_long_interval_min = 60       # ... and for 2 hours
   own_fetch_min = 120               # this PC asks for a fetch of its own after this long without one
   ```

   Each fetch is planned one interval after the last, with a ±20 % jitter (PCs don't fetch at the same moment). While the statusLine brings fresh values, the next fetch waits for them, up to an hour. Values from `interval_min = 5` in an earlier config are read as 10.

   When several PCs are on, they take turns fetching through the server, so the same values are not fetched twice. With `[push]` set, a PC fetches only when the server says it may, also right after a start, for its own fetch and for `headroom collect`; if the server can't be reached, it waits and asks again a few minutes later. A PC that stops with `headroom stop` hands its turn back. Another PC takes over when its own next fetch is due: a PC told to wait asks again within the longest jittered interval plus 3 minutes. A PC that hasn't fetched for `own_fetch_min` asks for a fetch of its own, which passes another PC's turn (one PC at a time).

   If a service answers that it is rate limiting the fetches, every PC waits (30, 60, 120, then 240 minutes, or longer if the service says so). If it denies access, every PC stops fetching that provider until you resume it (see 5).

2. **Store the PC's write token.**
   - It goes to the OS credential store (Windows Credential Manager or the macOS Keychain). It is never written to a file or shown on screen.
   - `credentials set` refuses typed input, because typed input would be echoed. Pipe the token in from a masked prompt instead.
   - Run this from the folder from step 2.3.

   ```powershell
   # Windows (PowerShell 7)
   Read-Host -MaskInput 'Worker token' | .\headroom.exe credentials set
   ```

   ```bash
   # macOS (zsh), while logged in to the desktop
   read -rs 'T?Worker token: ' && printf '%s\n' "$T" | ./headroom credentials set; unset T
   ```

   On macOS, Keychain access is tied to the binary's signature. After an update, macOS may ask you to allow access again.

### 2.5 Install

From the same folder:

```powershell
.\headroom.exe install        # Windows
```

```bash
./headroom install            # macOS
```

`install` does four things:
1. Copies `headroom` and `headroomw` to the `bin` folder under `~/.headroom` (or `HEADROOM_HOME`). It prints the location as `Executables:`.
2. Registers the agent to start at login:
   - Windows: a shortcut `Headroom.lnk` in your Startup folder for the windowless `headroomw.exe`. It shows in Settings › Apps › Startup, where it can be turned off (then it doesn't start at sign-in). The `Run` registry entry that earlier versions of the agent used is removed (the desktop client's, which has the same name, is kept).
   - macOS: a LaunchAgent. Its `PATH` includes the folders where `claude` and `codex` were found.
3. Starts the agent.
4. Prints the installed path and a ready-made statusLine setting.

If `install` warns that a CLI was not found on `PATH`, set its absolute path in the config (2.4) and run `install` again.

`install` does not change your shell's `PATH`. Either add the `Executables:` folder to `PATH`, or call the installed binary by its full path. The commands below are written as `headroom`.

To confirm it works, run `headroom status`. The "Push" line shows the result of the first upload.

### 2.6 Optional: Claude Code statusLine

With the statusLine, values arrive while you use Claude Code, between the agent's fetches. Use the line that `install` printed, or add it to `~/.claude/settings.json` yourself. Quote the path, because a home folder may contain spaces:

```json
{ "statusLine": { "type": "command", "command": "\"C:/Users/<you>/.headroom/bin/headroom.exe\" statusline" } }
```

On macOS, the path is `/Users/<you>/.headroom/bin/headroom`. These examples assume the default folder; with `HEADROOM_HOME`, use the `Executables:` folder. If you already have a statusLine, keep it with `headroom statusline --then "<your command>"`.

### 2.7 Commands

| Command | What it does |
|---|---|
| `headroom status` | Shows the last results, the next fetch, the agent state and the send state |
| `headroom collect [--provider claude\|codex\|gemini] [--force] [--accept-account \| --same-account]` | Asks the background agent to fetch once, when its plan and the server allow it, and prints the agent's values afterwards. The agent must be running (start it with `headroom start`); the command waits up to 2 minutes in all. `--force` fetches now, also after a safety stop, but still not past another PC's fetch in progress, a rate limit or an access denial. `--accept-account` resumes after an account switch. `--same-account` (Gemini) resumes after a change of its overall limits (5-hour, weekly) on the same account; a model's own limit, or the limits of the Claude models it offers, coming or going doesn't pause fetching (a pause an earlier version made on such a limit still needs `--same-account` once; see section 4 before going back to an earlier version). Use both with `--provider`; only the switch `headroom status` showed when you ran the command is accepted. The command exits with 1 when something it asked for wasn't done |
| `headroom collect --provider <name> --resume-access <stop> [--force]` | After an access denial: tries once to fetch again, for the stop that `headroom status` names. Add `--force` when a safety stop shows too. Exits with 0 only when the stop ended |
| `headroom collect --provider <name> ... --replace <attempt>` | With `--force` or `--resume-access`: replaces the fetch attempt whose result couldn't be checked, as `headroom status` names it (only that attempt, and only 5 minutes after it began) |
| `headroom collect --result <request>` | Shows what a collect the agent was still doing when the command stopped waiting did (the command names the request). Results are kept for a day |
| `headroom collect --reset-fetch-state` | Starts the fetch state (`schedule-plan.json`) anew when it can't be read on a PC without `[push]` (with the agent stopped) |
| `headroom start` / `headroom stop` | Starts the agent (reported once it is up), or stops it at the next safe point. A stop that can't wait for a long fetch stays: the agent stops once that fetch ends, and an agent started later isn't stopped by it |
| `headroom install` / `headroom uninstall` | Registers and starts the agent, or stops and unregisters it |
| `headroom update [--check]` | Installs the newest release when asked (see section 4); `--check` only says whether one is out |
| `headroom credentials set` / `headroom credentials clear` | Stores or deletes the Worker token |
| `headroom statusline [--then "<cmd>"]` | Command for the Claude Code statusLine |
| `headroom version` | Prints the version |

**Files** (`~/.headroom/`, or `HEADROOM_HOME`):

| File | Contents |
|---|---|
| `config.toml` | Settings |
| `state-*.json` | Per-provider state |
| `snapshot.json` | This PC's latest values |
| `outbox.json` | Values not sent yet and the send state (no credentials) |
| `schedule.json`, `agent.session`, `agent.session.lock` | When the running agent next checks each provider, for `headroom status` |
| `logs/agent.log` | Agent log, rotated at 1 MB × 3 (no tokens, IDs or emails) |
| `schedule-seed.txt` | A random value made once on this PC that spreads its fetch times (never sent) |
| `bin/` | The installed binaries |
| `previous/` | The binaries `headroom update` replaced (run its `headroom install` to go back) |

### 2.8 Gemini (Antigravity CLI)

Headroom can also show Gemini's limits, read with Google's Antigravity CLI (`agy`). Install `agy` and sign in to it once yourself.

- **On or off.** Set `enabled` under `[gemini]` in `config.toml`:

  ```toml
  [gemini]
  enabled = true    # or false
  ```

  Left out, the agent turns Gemini on only on Windows 11 (not Windows Server) with `agy` 1.5.22, the combination the whole fetch was checked on. To decide, it asks `agy --version` once when it starts; once Gemini is on, it checks the version again on its own schedule and whenever `agy` changes, and stops fetching if `agy` is updated to a version not checked yet (`headroom status` then shows `last error unverified_default`, and setting `enabled = true` keeps using that version; a version older than 1.5.22, the first with `agy usage`, shows `unsupported_cli` instead, also with `enabled = true`: update `agy` with `agy update`). Anywhere else, Gemini stays off until you set `enabled = true`. While it is off, nothing of `agy` runs. After a change, restart the agent (`headroom stop`, then `headroom start`). `headroom status` shows which applies. If `agy` isn't found, or the `agy` found on `PATH` is a launcher (a package manager's shim) rather than `agy` itself, set the absolute path of `agy` itself in `gemini_bin` under `[gemini]`. It must be `agy`'s own program (`agy.exe` on Windows), not a script or a launcher that starts it (a `.cmd` file, a package manager's shim): the agent checks the version of the file it runs and watches that file for changes, and a launcher would hide a change of what it starts. Homebrew's launcher (the `antigravity-cli` cask, with Homebrew in `/opt/homebrew` or `/usr/local`) is the exception: the agent finds the program it starts by itself, also after an upgrade, so leave `gemini_bin` out. Don't update or replace `agy` while the agent runs it; stop the agent first (`headroom stop`, then `headroom start` after).
- **What runs.** On the same schedule as the other providers (about every 15 minutes, taking turns between PCs), the agent runs `agy usage --output-format json`, the CLI's own quota check: it starts no conversation and never uses print mode (`agy -p`). It reads the limits without using quota. Each run is checked for zero turns and zero tokens; if that can't be confirmed, Gemini stops with a safety stop. A run cut by the computer's sleep is the exception, as for Claude (see "Claude safety stop" in section 5).
- **statusLine (needed).** Gemini fetches only after Antigravity's statusLine has shown the agent the signed-in account once. Headroom keeps only a hash of the email, on this PC. In `~/.gemini/antigravity-cli/settings.json`, change only the `statusLine` key:

  ```json
  "statusLine": { "type": "command", "command": "\"C:\\Users\\<you>\\.headroom\\bin\\headroom.exe\" statusline --gemini", "enabled": true, "stack_with_default": true }
  ```

  Quote the path, because a folder may contain spaces. On macOS, the command is `"/Users/<you>/.headroom/bin/headroom" statusline --gemini`. With `HEADROOM_HOME`, use the `Executables:` folder (`install` prints the command). Headroom's command prints nothing, and `stack_with_default: true` keeps Antigravity's own line. If you already have a statusLine command, use `headroom statusline --gemini --then "<your command>"`.

  Then start `agy` once and wait for its status line to appear. You don't need to send a prompt (one would use quota). While you use `agy`, its status line also brings fresh values, and the agent's own run waits for them.

## 3. iPhone widget (Scriptable)

1. Install [Scriptable](https://apps.apple.com/app/id1405459188).
2. **Get the script.**
   - Download `Headroom.js` from the [Releases page](https://github.com/n3dypop/headroom/releases) (from the release that has it;
     check it against `Headroom.js.sha256` or the digest shown there), or use `packages/scriptable/Headroom.js` as it is.
   - Or build a copy with provider icons:
     1. Put `claude.png`, `codex.png` and `gemini.png` (16–1024 px, 64 KB at most) in `packages/scriptable/icons/`. These are not included because they are third-party logos. Crop each to what is visible (little transparent margin): a wide icon is drawn wider and shorter, so it looks as large as a square one.
     2. Optionally, put a second set with the same names in `packages/scriptable/icons/alt/`. **Settings › Display** in the app then switches each provider's icon between its two, on every widget and the details page at once.
     3. Run `node packages/scriptable/scripts/build.ts`.
     4. Use `packages/scriptable/dist/Headroom.js`.
3. In Scriptable, create a new script named `Headroom` and paste the whole file.
4. **Run it once inside the app** and enter:
   - the Worker URL: the origin only, like `https://headroom.<your-subdomain>.workers.dev`;
   - a **read** token.

   They are saved together in the iPhone Keychain, never in the script.
5. Add a Scriptable widget to the home screen or lock screen and choose the `Headroom` script.
6. Optionally set the widget's **Parameter**: words separated by commas or spaces, in any order and case. In the app menu, **Widget** > **Make a parameter** builds one and copies it, and **Parameter guide** lists them all. To see every state with sample values, use **Widget** > **Preview sample data**.

   | Parameter | Shows |
   |---|---|
   | (empty) | Home screen: Codex and Claude, and Gemini once it has values. Lock screen: the tightest limit, the one with the least left at its reset at the current pace (one already used up only when all are) |
   | `claude`, `codex`, `gemini` | Those providers, in that order (up to three) |
   | `5h`, `wk` | Only that limit (the provider's own 5-hour or weekly one), for example `claude, 5h` |
   | `most, 5h`, `most, wk` | Large: the provider using most of that limit, larger, then the others |
   | `5h, others`, `wk, others` | Lock screen (rectangular): rings of the other providers (the next tightest on the left, used-up ones on the right), to put beside a rectangle of `5h` or `wk` |
   | `…, notify` (or just `notify`) | Also send notifications from this widget (see below). Add it to one widget only |

   A word the widget doesn't know is shown at its bottom (`Unknown: …`).

**App menu.** Run the script in the app to open it. Each item comes back to the menu:

| Item | What it does |
|---|---|
| **Details** | The details page (the same as tapping the widget) |
| **Widget** | **Preview current values** or **Preview sample data** in any home screen or lock screen size; **Make a parameter** (answer three questions, then copy the Parameter or preview it); **Parameter guide** (every Parameter and what it shows) |
| **Notifications** | **Send sample notifications**, and turn **Limit alerts** and **Time reminders** on or off |
| **Settings** | **Server and token**; **Display**: the **Appearance** of every home screen widget and the details page (**Auto** follows the iPhone's Light or Dark setting, or always **Light** or **Dark**; **Transparent** shows the wallpaper behind the home screen widgets on iOS 27.2 or newer with Scriptable 1.8 or newer, with Auto's texts, and draws as Auto otherwise), each provider's icon (with a second set built in), and **Layout guides** (lines on the home screen widgets at their edges, rounded corners, padding and middle, to see whether anything is cut off; **Transparent** draws as **Auto** while they are on); **Saved data**: **Reset saved data**, **Remove all settings** (both ask first) |

iOS decides how often widgets refresh, usually every 15–60 minutes. Countdowns to the reset keep running between refreshes. With Scriptable 1.8 or newer, a home screen widget also has a small **Refresh** at its bottom right: tap it to refresh the widget now, as an automatic refresh does (it reads your server, and its events when the widget's Parameter has `notify` and **Limit alerts** are on; it never uses any limit). It is there after a failed fetch too, to try again.

**Details:** tap the widget to open a details page in Scriptable: every limit with its reset time, pace, forecast and confidence, the weekly chart, and recent events. A provider whose last fetch failed says so there, with what to do. On a medium or large widget, each provider's column opens that provider. You can also choose **Details** in the app menu. Gemini's limits for the Claude and GPT models it offers are shown there, and on a home screen widget too where its rows leave room (after Gemini's own limits, as **C+G**).

**Notifications** (optional):

1. Run the script in the app, choose **Notifications**, then **Send sample notifications** and allow notifications. The samples show each kind for Claude, Codex or both.
2. Add `notify` to the Parameter of **one** widget (for example `notify` or `claude, notify`). Each time that widget refreshes, it:
   - schedules **time reminders** on the iPhone: when a provider at its limit resets, and 15 minutes before a limit is forecast to run out. These ring on time even if the widget isn't refreshed;
   - tells new **limit alerts** from the server (limit reached, reset after a limit, weekly 80%, collection stopped, sign-in required). These arrive on the next refresh, so they can be 15–60 minutes late.
3. Each kind can be turned off under **Notifications**. **Settings** > **Saved data** > **Reset saved data** forgets saved values, scheduled reminders and where the alerts left off.

If the widget can't schedule notifications on your iPhone, use a Shortcuts automation instead: add **Run Script**, choose `Headroom`, and pass `notify` as the parameter. It runs without opening a screen and outputs a short summary.

## 4. Updating and removing

- **Agent:** where `headroom help` lists `update`, run the installed `headroom update` (with the same `HEADROOM_HOME`). It asks GitHub for the newest release (nothing about you, your server or your token is sent), downloads this platform's package and uses it only when the release's signature over its `.sha256` record checks out with the key built into the agent, unpacks it with the system's `tar` in a new folder of yours only in the system's temporary folder, keeps the binaries in use in `previous/`, and runs the new package's `install`. If that fails, it tries to put the agent back (starting it again, or installing the version kept in `previous/`; the latter only with `[gemini] enabled = false`, since the newer version may have run: otherwise follow step 3 below), but that can't be fully checked (on Windows the two executables could even be of different versions): after a failed `update`, run `install` from the copy of the old package you kept (step 1 below). After an `update` that succeeded, `previous/headroom install` goes back to the version before. The system's temporary folder (`TEMP`, `TMPDIR`) must be your own, as it is by default: one other users can change isn't supported. `headroom update --check` only says whether a newer release is out. A version that talks to the server with another protocol isn't installed this way (a planned stop always brings one): `update` says so, and you update by hand as below, the server first. Update the server first in any case. By hand, or for versions without `update`:
  1. Keep a copy of the old package (also when you use `headroom update`). Headroom 0.3.2 and earlier read Gemini with `agy -p "/usage"` (print mode): when you update from one of them with Gemini turned on and want `agy -p` never to run, set `[gemini] enabled = false` before running `install` (a failed install starts the old agent again) and turn it back on once the new version runs.
  2. Run `install` from the new package; it stops the running agent, replaces the binaries and starts the agent again. Don't run `headroom stop` while `install` or `update` runs (if you did, run it again once they end).
  3. If `install` fails, run `install` from the old package to restore it (also after a failed `headroom update`). Before going back to an earlier version with Gemini turned on: unless `headroom collect --provider gemini --same-account` (or `--accept-account`) succeeded on the newer version since its last change of limits, set `[gemini] enabled = false` first (a doubt the newer version keeps after the clock changes isn't shown by `headroom status`, and an earlier version doesn't read it). Headroom 0.3.2 and earlier read Gemini with `agy -p "/usage"` (print mode) instead of `agy usage`: to keep that from running, set `[gemini] enabled = false` before going back to one of them.
- **Agent removal:** `headroom uninstall` stops the agent and removes the login entry. Then delete `~/.headroom` if you no longer need it, and run `headroom credentials clear` first if you want the token removed from the credential store.
- **Server:** pull the new source, then run `node packages/worker/scripts/server.ts upgrade` from the repository's root. It applies the new migrations and deploys the Worker in the order below, then checks the server. By hand:
  1. Apply new migrations with `npx wrangler d1 migrations apply headroom --remote -c wrangler.prod.toml`.
  2. Deploy with `npx wrangler deploy -c wrangler.prod.toml`.

  A server and agents of different protocols refuse each other (426): an older agent stops sending and fetching until it is updated, and a newer agent facing an older server waits and checks again hourly. Update the server first, then every PC.

  Apply migrations before deploying. **Exception:** a migration that only drops a table is applied **after** deploying that Worker; its header comment says so (with the line `-- headroom: after-deploy`, which `upgrade` follows; it refuses when such a migration and one to apply before the deploy are both new, so do those by hand: move the files of the after-deploy migrations out of `packages/worker/migrations` for a moment, apply the migrations, deploy, put the files back and apply again. A release whose migrations need another order says so in its notes).
- **Planned stop** (when a release or a migration's header asks for it, so nothing an older Worker accepted is sent again):
  1. On every PC: stop the agent with the installed version (`headroom stop`). Then, with the `headroom` of the **new, extracted package** (not installed yet; the old version has no such command), run `headroom discard-queue` and check that `headroom status` shows `Push: 0 unsent observations`. A PC that is asleep is handled the same way before it sends again.
  2. Apply the migrations, then deploy the Worker, as above. The new Worker refuses uploads from older agents (426), so one sent before the stop and arriving late isn't saved.
  3. Wait a minute (requests the earlier Worker was still handling finish), then run the one-time cleanup: `npx wrangler d1 execute headroom --remote -c wrangler.prod.toml --file upgrade/after-deploy.sql` (in `packages/worker`). It removes rows the new Worker no longer accepts; speeds and the weekly series are computed again by the next Cron (up to 5 minutes, and an hour for the weekly series), and the widget shows no values until then.
  4. On every PC: run `install` from the new package (it starts the agent).
- **Widget:** update the server first, then close the Scriptable app (swipe it away) and paste the new script over the old one, while no notifying shortcut is running (a newer widget may ask the server for data an older server doesn't serve; an older copy left running could write settings the newer one doesn't expect). Settings are kept.

## 5. Troubleshooting

- **First check:** `headroom status` shows the last error per provider and the send result.
- **Send result says the PC's clock is ahead of or behind the destination's:** the Worker refuses uploads from a PC whose clock is more than 2 minutes off, because it uses the PC's times as they are. Turn on automatic time sync (Windows: Settings > Time & language > Set time automatically; macOS: System Settings > General > Date & Time). Observations the agent had queued when it was refused are dropped (they were stamped by the wrong clock). While refused, the agent doesn't fetch at all and takes no fetch turn, so another PC fetches meanwhile; it checks the clock with a send that carries no values, and once that goes through it fetches again. Every value the agent takes in carries the clock's generation (`clock-epoch.json`), so nothing taken before the refusal is used or sent after it. A send whose answer is lost (a timeout after the request went out) counts as a possible refusal and is followed by such a check; a request that never reached the destination doesn't. Until the clock is trusted again, `headroom status` shows no values (its `Clock:` line says why), and `headroom collect` doesn't fetch or accept an account switch. If the clock state can't be read, it counts as refused the same way. Values stamped by the wrong clock are never sent, also after the clock is fixed.
- **Codex `account_changed`:** the CLI's account changed, so fetching stopped to avoid mixing histories. Check that it is the right account, then run `headroom collect --provider codex --accept-account`.
- **Claude account change:** same as Codex, with `--provider claude`.
- **Claude safety stop:** fetching stopped because the agent could not confirm that `/usage` used no quota.
  - Possible causes: `/usage` did not finish in time, its result did not show the expected local-only output, or it may have been sent to the model.
  - After a safety stop, the agent does not run `/usage` again on its own.
  - For Gemini, `logs/agent.log` then says what form the run had (`the run that stopped fetching`): its exit code, if it had one, and fixed names for what was missing, never the CLI's text. There is no such line when the agent couldn't read the run's output at all.
  - A `/usage` that didn't finish because the computer slept while it ran is not a safety stop (for Gemini too): the agent hands its turn to the other PCs and tries again at the next check. `headroom status` shows it as the last error. The same goes for one that ended on its own after such a sleep with a result, read whole, that neither confirms nor shows use (on macOS, the time limit doesn't count the sleep, so a run cut by one often ends this way). A result that shows use, or one not read whole, is still a safety stop, and so is an access denial in a result that can't confirm zero use (which also stops every PC, as below; a denial in a result that confirms zero use stops every PC only).
  - Before retrying: read the reason in `headroom status`, and check `claude --version` (a newer CLI may have changed `/usage`).
  - Retry once with `headroom collect --provider claude --force`, and check that `headroom status` shows a normal result.
- **Claude `last error unsupported_cli`:** the `claude` the agent found is older than 2.1.325, or its version could not be read, so the agent does not run `/usage`. Update the CLI (see 2.1; with Homebrew, use `claude-code@latest`), then run `headroom stop` and `headroom start`.
- **`Push: ... last result Cannot connect to the destination`:** the agent could not reach the URL in `config.toml`. Check that `curl -i <url>/v2/view` returns 401. Fix the URL if needed, then restart the agent.
- **`Push: ... last result The destination rejected the credentials (401, 403)`:** the server refused this PC's token. Check that this PC's write token is in `TOKENS`, that `credentials set` stored this PC's token, and that `collector_id` matches the name you created the token for.
- **`next check ... (another PC holds the fetch turn; checks again then)`:** another PC is fetching the same values, so this PC waits and decides again at that time. Its own values in `snapshot.json` can look old; the widget shows the values the server merges from all PCs. After `own_fetch_min`, this PC asks for a fetch of its own (still not past a rate limit, an access denial or another fetch in progress).
- **`next check ... (couldn't ask the destination for the fetch turn; asks again then)`:** with `[push]` set, the agent fetches only when the server says it may. Check the URL, the token and the send result; if the server is older than the agent, update it.
- **`next check ... (rate limited by the service; every PC waits until then)`:** a service answered that the fetches were too frequent. Every PC waits; nothing needs to be done.
- **`none (access denied by the service; ...)`, or the widget shows `Access denied`:** a service denied access, so every PC stopped fetching that provider. Check the account (sign in again with its CLI if needed). Then, on one PC, run the command that `headroom status` shows (`headroom collect --provider <name> --resume-access <stop>`). It tries once; on success every PC fetches again. If the stop changed meanwhile (another denial), nothing is tried: check again and use the new number. If a safety stop shows too, add `--force` to the same command.
- **`Timed out waiting for a response from Codex App Server`:** the Codex CLI didn't answer in time. The request only reads the limits and uses no quota, so the agent tries again at a later check; nothing needs to be done unless it keeps happening.
- **`none (the last fetch's result couldn't be checked; ...)`:** a fetch stopped before its result was checked (the PC slept or the agent was stopped), so whether it was refused can't be told; every PC waits for it. Check `headroom status`. After 5 minutes, run the command it shows on that PC (`headroom collect --provider <name> --force --replace <attempt>`). Another attempt ID replaces nothing.
- **Widget shows `Check your credentials`:** the read token is wrong or was revoked.
- **Widget shows `Can't reach the server`:** check the URL, or `ALLOWED_HOST` on the server.
- **No notifications:** check that notifications are allowed for Scriptable, that exactly one widget has `notify`, and the last check time under **Notifications** in the app menu. After the server's database is recreated, choose **Settings** > **Saved data** > **Reset saved data**.
- **Values look old:** `headroom status` shows when the agent last sent. The widget marks old values (for example `31m ago`) and limits whose reset time passed since the last value (`↻`).

## 6. Windows desktop client (preview)

A small notch on the right edge of the screen and a tray icon show the same limits as the widget, read from your server with a read
token. It never touches Claude, Codex or Gemini. It is a preview: there is no installer yet.

1. **Get it** (Windows 10 or 11, x64), either way:
   - **Download** `headroom-desktop-<version>-windows-x64.zip` from the [Releases page](https://github.com/n3dypop/headroom/releases)
     (from the release that has it), check it as in section 2.3 (its `.sha256` file, and `gh attestation verify`), and extract it
     into a new, empty folder. It isn't code-signed, so Windows SmartScreen may ask before the first run. The provider icons are
     third-party logos and aren't in the package: add them as in step 6, or the rings show letters.
   - **Build it** with [Rust](https://rustup.rs):

     ```powershell
     cargo build --release --manifest-path clients/windows/Cargo.toml
     ```

     If `packages/scriptable/icons/` has the provider icons (section 3), they are built in, and so is a second set in its `alt/`.
2. **Create a read token for the PC** (from the repository root):

   ```powershell
   node packages/worker/scripts/server.ts tokens add read win-desktop-view
   ```

   With a token list kept by hand, use `node packages/worker/scripts/new-token.ts read win-desktop-view` instead and add its line
   to `TOKENS` as in section 1, step 6 (store the whole array again).

   Use a name that doesn't identify you, and keep it apart from the PC's write token: the two are separate credentials.
3. **Run** `headroom-desktop.exe` (from the package's folder, or `clients/windows/target/release/`). The first time, **Settings** opens: enter the Worker URL (the origin
   only) and the read token, and choose **Save**. The token is kept in Windows Credential Manager, for that server only; changing the
   server asks for its token. To look around first, choose **Show sample data instead of the server**.
4. **Use it.**
   - Move the pointer to the small nub at the right edge (with several monitors, of the one furthest right unless you choose
     another): the notch opens with a ring per provider (what is left of its 5-hour limit, its weekly limit as the thin outer ring).
     A provider without a 5-hour limit shows its weekly limit in the ring, and the outer ring stays empty. Over a ring, a card
     shows every limit, as the widget's large size does.
   - Click a ring to read the server now. It reads at most once every 5 minutes, and waits longer after failures.
   - The tray icon's ring shows what is left on average: for each provider, the same limit as its notch ring (the 5-hour
     one, else the weekly one), then the mean of those, leaving out providers whose values are old.
     Its tooltip gives each provider's figure. A click on it opens **Headroom's window** (below); its menu (the other button)
     lists each provider and has **Open Headroom**, **Refresh now**, **Settings…** and **Quit Headroom**.
   - **Headroom's window** has a list of pages on its left, under Headroom's name and version: **Overview**, then the settings. The **Overview** shows each
     provider as the widget's details screen does: which PC fetched its values and how long ago, what went wrong and what to do,
     and every limit with its bar and its facts (the reset, the forecast, how sure it is and the worst case, the pace over the
     last 15 minutes, hour and day, and the recent use). Under them, as on the details screen, are **Weekly usage** (this week's
     chart of each provider's weekly limit, from Sunday, with its resets, an even pace and the forecast) and **History** (the
     last 30 events of the past 8 days: limits reached, resets, warnings, sign-in needed). These two are read from the server
     only while the Overview is shown, at most every 5 minutes (after failures in a row, every 10, 20, then 30 minutes, as the
     values are); the sample data has the chart only. It scrolls with the wheel or the keys. **Ctrl+Tab** moves between
     the pages, as between tabs; **Esc** closes the window. On a small screen it is made shorter to fit, but never shorter than its
     settings need (about 420 px of content after scaling): on a screen lower than that, its bottom reaches past the screen's.
     A known limit in this preview: it is never narrower than about 860 px after scaling either, so on a narrower screen (an
     800×600 one, or a high custom scale) the right end of the settings, such as the screen list's arrow and the end of the
     position slider, is past the screen's edge.
   - On a screen less than 300 px high (after scaling), the card points to the tray menu instead of listing the limits that don't fit.
5. **Settings** (**Settings…** in the tray menu, or the pages under **Settings** in Headroom's window) has five sections. Only
   **Connection** needs **Save**; the others take each change at once.
   - **Notifications:** two switches, both on by default, for what the widget tells too. They work only while Headroom reads your
     server (not with the sample data).
     - **Limit alerts:** a limit reached, usable again after it, 80% of a weekly or monthly limit, the PCs' values stopping or
       updating again, and a sign-in, safety stop or access denial on a PC. With time reminders off, they also warn when a limit is
       about to run out. They are read with the values, so they can be up to 5 minutes late, and anything from before you connected
       is not told.
     - **Time reminders:** 15 minutes before a limit is forecast to run out, and when a used-up limit resets.
     - They show as the tray icon's notifications, one at a time; Windows' own notification settings (and Do not disturb) decide how
       they appear, and a click on one opens the Overview. What was told is kept in `%APPDATA%\Headroom\notify.json` (never the
       token); a new server or token starts afresh.
   - **Connection:** the Worker URL, the read token, and the sample data. With **Show sample data instead of the server**, **Sample**
     picks any of the iPhone widget's samples (Everyday, Gemini off, Runs out, Limit reached, Reset passed, Not used yet, Weekly
     only, Old values, Can't update, Needs you, Just set up), shown at once in the notch, the tray and the Overview.
   - **Placement:** the screen (automatic is the one furthest right), the position along the edge, and the size.
   - **Appearance:** the theme (as Windows' apps are, dark, light, or **Liquid Glass**) and the animations. Liquid Glass blurs and
     bends what is behind the notch: while the notch is open it reads the part of the screen right behind it, in memory only, and
     never saves or sends it. While that is on, screenshots and screen recordings leave the notch out (so the glass never reads
     itself). Turn off **Blur and bend what is behind it** to have the look of glass without that. Its tint can be
     clear, dark or light.
   - **Behavior:** whether the notch opens when the pointer touches it or when it is clicked, how soon it folds after the pointer
     leaves, hiding it while a full-screen app (a game, a video) is in front, and starting Headroom when you sign in to Windows (a
     `Headroom` value in your user's Run key, removed when you turn it off; installing or updating the agent
     with 0.3.5 or earlier removed it too, so turn this on again if Headroom no longer starts). Started that way, it is kept running: if it ends
     abnormally (a crash, or ended from Task Manager) it starts again after a short wait, at most 5 times in 30 minutes. **Quit
     Headroom** ends it for the session. **Check for new versions** is off unless you turn it on: then Headroom asks GitHub once a
     day which release is the newest (also right after you turn it on, unless it asked less than an hour before; the request
     carries nothing about you, your server or your token), tells you once when a newer one is out (a click on that notification opens the release's page), and puts **Update to vX.Y.Z** at
     the top of the tray menu. Choosing it installs that version: Headroom downloads the release's program, uses it only if the
     release's signature on it checks out (a file changed on the way, or another version's, is refused), puts it in place of its own
     program (the one before is renamed aside, and deleted when Headroom starts a day or more later) and starts again from it. The folder Headroom runs from
     must be one you can write to and other users can't (not under Program Files, and not a shared folder: as for any program,
     others who can add files next to it could also put in files it loads). When it can't install, a notification says why, and a click on it opens
     the release's page. Only the program is replaced, not the README or docs from the package. The first version that can update
     itself (after 0.3.1) is installed by hand. What it knows is kept in `update.json` beside the settings.
   - **The last values:** Headroom keeps the last view it read in `view-cache.json` beside its settings (the server's address, when
     it was saved and the view as the server sent it; never the token). At the next start it shows those values at once, for the
     same server only, under the widget's note (**⚠︎ Can't update · data from 25m ago**) until a read works. Showing them never
     counts as a read. Another server or token, or **Remove token**, deletes the file.
6. **Provider icons** (optional): put `claude.png`, `codex.png` and `gemini.png` (as in section 3) in `%APPDATA%\Headroom\icons\`,
   and a second set with the same names in `%APPDATA%\Headroom\icons\alt\`. They take the place of built-in ones, and are read
   again when you open **Settings**. As on the widget, **Settings › Appearance › Icons** switches each provider to its second icon.
   Without any icons the rings show letters.
7. **Remove it:** in **Settings**, turn off starting at sign-in and choose **Remove token** (or remove the `headroom-desktop`
   entries in Credential Manager), then choose **Quit Headroom** and delete `%APPDATA%\Headroom\` (the settings, what the notifications told, and the icons). If you put a
   shortcut in `shell:startup` before, delete it too. Remove its line from `TOKENS` on the server as well.

## 7. macOS desktop client (preview)

The same notch as on Windows, on the right edge of the screen, with a menu bar item in place of the tray icon. It reads your server
with a read token and never touches Claude, Codex or Gemini. It is a preview, and it has only an ad-hoc signature (not notarized).

1. **Get it** (macOS 13 or later), either way:
   - **Download** `headroom-desktop-<version>-macos-arm64.tar.gz` (Apple silicon) from the
     [Releases page](https://github.com/n3dypop/headroom/releases), from the release that has it. As with the agent (section 2.3), use
     `curl`, not a browser, check its SHA-256 value, and extract it into a new, empty folder. Put the release's version and the
     archive's SHA-256 value (from the Releases page) in the first two lines:

     ```bash
     set -euo pipefail
     V="0.0.0"
     EXPECTED="the archive's SHA-256 value"
     F="headroom-desktop-$V-macos-arm64.tar.gz"
     D="headroom-desktop-$(date +%Y%m%d%H%M%S)"
     mkdir "$D"
     cd "$D"
     curl -fsSLO "https://github.com/n3dypop/headroom/releases/download/v$V/$F"
     echo "$EXPECTED  $F" | shasum -a 256 -c -
     tar -xzf "$F"
     cd "headroom-desktop-$V-macos-arm64"
     ```
   - **Build it** (with Xcode or the Xcode Command Line Tools). This makes the same package as the download, with `Headroom.app` in
     it, under `dist/`:

     ```bash
     scripts/package-desktop-macos.sh
     ```

     A copy built with `swift build` alone has no app bundle, so it runs but can't send notifications.
2. **Create a read token for the Mac** as in section 6, step 2 (for example
   `node packages/worker/scripts/server.ts tokens add read mac-view`).
3. **Run** it: move `Headroom.app` from the package's folder to `/Applications` (or `~/Applications`) and run
   `open /Applications/Headroom.app`. It has no Dock icon. The first time, **Settings** opens: enter the Worker URL
   and the read token, and choose **Save**. The token is kept in your login keychain (as `headroom-desktop`), for that server only.
   To look around first, choose **Show sample data instead of the server**. Started from a terminal, it goes on in the background
   (the terminal gets its prompt back, and closing it doesn't end Headroom); quit it from its menu bar item. To keep it in the
   terminal instead (its messages show there), run `Headroom.app/Contents/MacOS/HeadroomBar --foreground`. If **Start Headroom when
   you log in** was on for an earlier copy (a bare `HeadroomBar`), turn it on again in **Behavior** so it starts the app.
4. **Use it** as on Windows (section 6, step 4): the nub at the right edge opens the notch, a ring shows its card, a click reads the
   server (at most once every 5 minutes), the menu bar item's ring shows what is left on average, as the tray icon does, and
   its menu lists each provider with **Open Headroom**, **Refresh now**, **Settings…** and **Quit Headroom**. On a trackpad, the
   card's rows scroll when they don't fit. **Open Headroom** opens the same window as on Windows (its pages in a list on the left;
   **Ctrl+Tab**, or **Cmd+]** and **Cmd+[**, move between them).
5. **Settings** has the same five sections as on Windows (section 6, step 5), with the samples, **Check for new versions** and the
   last values kept in `~/Library/Application Support/Headroom/` (the last values reach the widget too; a copy built without a
   bundle version never checks for new versions). As on Windows, **Update to vX.Y.Z** in the menu bar menu installs that version:
   Headroom downloads the release's package, uses it only if the release's signature checks out, checks the `Headroom.app` in it
   (this app, that version, its signature whole), swaps it with the app in place in one step (the one before goes to the Trash)
   and starts again (started at login, macOS starts it again, within a minute of when it last started; if **Start Headroom when you
   log in** was turned on by a version that didn't start it again after a crash, that takes effect from the next login, so until
   then open `Headroom.app` yourself after an update). The folder `Headroom.app`
   is in must be one you can write to and other people can't (`/Applications` is, for an administrator on a Mac of their own).
   When it can't install, the menu says why under **Update to vX.Y.Z**, and so does a notification, which opens the release's page
   when clicked. Since the app has only an ad-hoc signature, macOS may ask again after an update whether Headroom may use the
   `headroom-desktop` keychain item: enter your password and choose **Always Allow**. The first version that can update itself
   (after 0.3.1) is installed by hand. **Notifications** are macOS notifications: the first
   time, macOS asks whether Headroom may send them; if they are turned off there, the page says so and opens System Settings ›
   Notifications › Headroom. They are grouped by provider, a click opens the Overview, and what was told is kept in
   `~/Library/Application Support/Headroom/notify.json`. On macOS 26 and later, **Liquid Glass** is the system's
   own glass (on earlier versions, its translucent material), so nothing is read from the screen; **Start Headroom when you log in**
   adds a `com.headroom.desktop.plist` to `~/Library/LaunchAgents/`, used from the next login. Started that way, it is kept
   running: if it ends abnormally, macOS starts it again (at most once a minute). **Quit Headroom** ends it for the session.
6. **Provider icons** (optional): put `claude.png`, `codex.png` and `gemini.png` (as in section 3) in
   `~/Library/Application Support/Headroom/icons/`, and a second set with the same names in its `alt/` folder. They are read again
   when you open **Settings**, where **Appearance › Icons** switches each provider to its second icon. Without them the rings show
   letters.
7. **Widget** (macOS 14 or later recommended; a preview): `Headroom.app` includes a widget for the desktop and Notification Center,
   in the small, medium and large sizes, drawn the way the iPhone widget draws its home screen sizes. Each provider has its limits
   as bars with what is left, the reset or run-out time and a freshness dot; the large size adds this week's chart.
   - **Add it:** with `Headroom.app` in `/Applications` and opened once, choose **Edit Widgets** (right-click the desktop, or open
     Notification Center) and pick **Headroom**.
   - **What it reads:** it never contacts the server and holds no token. It shows what the app last read, from
     `~/Library/Application Support/Headroom/widget.json`, which the app writes when what the widget shows changes (without the
     token, the server's address or the PCs' names). The widget runs in its own sandbox and may read only that file and the
     `icons/` folder beside it (not the app's settings), so the icons above appear in it too. While a large widget is placed, the
     app also reads the weekly series for its chart, at most every 5 minutes, as the Overview does.
   - **Limits:** it shows the default providers (it takes no parameter). A click opens Headroom's window at the Overview (starting
     the app first if it isn't running). New values can take up to 15 minutes to appear, since macOS limits how often a widget is
     redrawn. When the app can't read the server, or hasn't read it
     for 20 minutes (it isn't running), the widget says **Can't update** with the age of its values. After a force quit or a crash,
     the widget can keep its earlier look until macOS next refreshes it; **Quit Headroom** marks the values as old and immediately
     requests a widget refresh. Before a server is set it says **Open Headroom to connect**; the sample is marked **Demo**.
8. **Remove it:** in **Settings**, turn off starting at login and choose **Remove token** (or delete the `headroom-desktop` items in
   Keychain Access), then choose **Quit Headroom** and delete `Headroom.app` and `~/Library/Application Support/Headroom/`. Remove its line from `TOKENS` on the server too.

