# tmux-agent-plane

<p align="center">
  <a href="https://github.com/zazencodes/tmux-agent-plane/actions/workflows/ci.yml"><img src="https://github.com/zazencodes/tmux-agent-plane/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://crates.io/crates/tmux-agent-plane"><img src="https://img.shields.io/crates/v/tmux-agent-plane" alt="crates.io"></a>
  <a href="https://github.com/zazencodes/tmux-agent-plane/releases/latest"><img src="https://img.shields.io/github/v/release/zazencodes/tmux-agent-plane" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPLv3-blue" alt="License: GPLv3"></a>
  <img src="https://img.shields.io/badge/tmux-3.3%2B-1BB91F?logo=tmux&logoColor=white" alt="tmux 3.3+">
  <img src="https://img.shields.io/badge/Rust-000000?logo=rust&logoColor=white" alt="Rust">
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Claude%20Code-ready-D97757?logo=claude&logoColor=white" alt="Claude Code ready">
  <img src="https://img.shields.io/badge/Codex-ready-000000?logo=data:image/svg%2bxml;base64,PHN2ZyBmaWxsPSJ3aGl0ZSIgcm9sZT0iaW1nIiB2aWV3Qm94PSIwIDAgMjQgMjQiIHhtbG5zPSJodHRwOi8vd3d3LnczLm9yZy8yMDAwL3N2ZyI%2BPHRpdGxlPk9wZW5BSTwvdGl0bGU%2BPHBhdGggZD0iTTIyLjI4MTkgOS44MjExYTUuOTg0NyA1Ljk4NDcgMCAwIDAtLjUxNTctNC45MTA4IDYuMDQ2MiA2LjA0NjIgMCAwIDAtNi41MDk4LTIuOUE2LjA2NTEgNi4wNjUxIDAgMCAwIDQuOTgwNyA0LjE4MThhNS45ODQ3IDUuOTg0NyAwIDAgMC0zLjk5NzcgMi45IDYuMDQ2MiA2LjA0NjIgMCAwIDAgLjc0MjcgNy4wOTY2IDUuOTggNS45OCAwIDAgMCAuNTExIDQuOTEwNyA2LjA1MSA2LjA1MSAwIDAgMCA2LjUxNDYgMi45MDAxQTUuOTg0NyA1Ljk4NDcgMCAwIDAgMTMuMjU5OSAyNGE2LjA1NTcgNi4wNTU3IDAgMCAwIDUuNzcxOC00LjIwNTggNS45ODk0IDUuOTg5NCAwIDAgMCAzLjk5NzctMi45MDAxIDYuMDU1NyA2LjA1NTcgMCAwIDAtLjc0NzUtNy4wNzI5em0tOS4wMjIgMTIuNjA4MWE0LjQ3NTUgNC40NzU1IDAgMCAxLTIuODc2NC0xLjA0MDhsLjE0MTktLjA4MDQgNC43NzgzLTIuNzU4MmEuNzk0OC43OTQ4IDAgMCAwIC4zOTI3LS42ODEzdi02LjczNjlsMi4wMiAxLjE2ODZhLjA3MS4wNzEgMCAwIDEgLjAzOC4wNTJ2NS41ODI2YTQuNTA0IDQuNTA0IDAgMCAxLTQuNDk0NSA0LjQ5NDR6bS05LjY2MDctNC4xMjU0YTQuNDcwOCA0LjQ3MDggMCAwIDEtLjUzNDYtMy4wMTM3bC4xNDIuMDg1MiA0Ljc4MyAyLjc1ODJhLjc3MTIuNzcxMiAwIDAgMCAuNzgwNiAwbDUuODQyOC0zLjM2ODV2Mi4zMzI0YS4wODA0LjA4MDQgMCAwIDEtLjAzMzIuMDYxNUw5Ljc0IDE5Ljk1MDJhNC40OTkyIDQuNDk5MiAwIDAgMS02LjE0MDgtMS42NDY0ek0yLjM0MDggNy44OTU2YTQuNDg1IDQuNDg1IDAgMCAxIDIuMzY1NS0xLjk3MjhWMTEuNmEuNzY2NC43NjY0IDAgMCAwIC4zODc5LjY3NjVsNS44MTQ0IDMuMzU0My0yLjAyMDEgMS4xNjg1YS4wNzU3LjA3NTcgMCAwIDEtLjA3MSAwbC00LjgzMDMtMi43ODY1QTQuNTA0IDQuNTA0IDAgMCAxIDIuMzQwOCA3Ljg3MnptMTYuNTk2MyAzLjg1NThMMTMuMTAzOCA4LjM2NCAxNS4xMTkyIDcuMmEuMDc1Ny4wNzU3IDAgMCAxIC4wNzEgMGw0LjgzMDMgMi43OTEzYTQuNDk0NCA0LjQ5NDQgMCAwIDEtLjY3NjUgOC4xMDQydi01LjY3NzJhLjc5Ljc5IDAgMCAwLS40MDctLjY2N3ptMi4wMTA3LTMuMDIzMWwtLjE0Mi0uMDg1Mi00Ljc3MzUtMi43ODE4YS43NzU5Ljc3NTkgMCAwIDAtLjc4NTQgMEw5LjQwOSA5LjIyOTdWNi44OTc0YS4wNjYyLjA2NjIgMCAwIDEgLjAyODQtLjA2MTVsNC44MzAzLTIuNzg2NmE0LjQ5OTIgNC40OTkyIDAgMCAxIDYuNjgwMiA0LjY2ek04LjMwNjUgMTIuODYzbC0yLjAyLTEuMTYzOGEuMDgwNC4wODA0IDAgMCAxLS4wMzgtLjA1NjdWNi4wNzQyYTQuNDk5MiA0LjQ5OTIgMCAwIDEgNy4zNzU3LTMuNDUzN2wtLjE0Mi4wODA1TDguNzA0IDUuNDU5YS43OTQ4Ljc5NDggMCAwIDAtLjM5MjcuNjgxM3ptMS4wOTc2LTIuMzY1NGwyLjYwMi0xLjQ5OTggMi42MDY5IDEuNDk5OHYyLjk5OTRsLTIuNTk3NCAxLjQ5OTctMi42MDY3LTEuNDk5N1oiLz48L3N2Zz4%3D" alt="Codex ready">
  <a href="https://zazencodes.com/"><img src="https://img.shields.io/badge/made%20by-ZazenCodes-black" alt="Made by ZazenCodes"></a>
</p>

> **Part of [zstack](https://github.com/zazencodes/zstack)**, the agentic system I use to run ZazenCodes.

See and steer every coding agent running in your tmux.

## Quick start

Open your coding agent (Claude Code, Codex or any other) and ask it:

```text
Install and configure tmux-agent-plane with me: https://github.com/zazencodes/tmux-agent-plane
```

https://github.com/user-attachments/assets/aa11b86c-dab4-4c0a-b485-0f2c2e8fea59

Start Claude Code, Codex, Antigravity, fx or Devin in any tmux pane, the way you already do. `tmux-agent-plane` finds your agents, tracks whether each is working, waiting on you or done, and shows them in your status bar and agent list. The CLI and agent skill give your agents the same view, so they can check on, message, wait for or start each other.

Claude Code, Codex, Antigravity, fx and Devin use native signals. Add Pi, OpenCode or Grok Build with the opt-in integrations under [More agents](#more-agents): Pi and OpenCode use publishers built on their official extension APIs; Grok Build uses its official leader mode.

## Features

- **Every agent, every session.** One daemon tracks agent names, states, tasks and locations across your tmux server.
- **Know what needs you.** The status bar counts agents by state. Off-screen completions and blocked prompts send desktop notifications and a five-second sidebar notice. Off-screen completions stay `done` until you look at them.
- **A sidebar of agents.** One live list down the left of every window, grouped by session. Browse to preview an agent, then `Enter` to focus it. Open or close the sidebar everywhere with your sidebar key.
- **Flip through your agents.** Alt + k / j (Option + k / j on macOS) focuses the previous or next agent across sessions, without a prefix. See [Direct agent navigation](#direct-agent-navigation).
- **Search and peek before you jump.** `prefix + a` opens the agent picker with a live preview; `prefix + f` starts filtering. Search names, projects and tasks with `/`, or fuzzy-filter names, projects and descriptions with `f`.
- **How much is left.** Press `u` in the sidebar to show plan quota while agents stay visible above it. The CLI and your agents can read it too. See [Quota](#quota).
- **Agents that know about each other.** The CLI and skill let agents list, read, message, answer, wait for, focus, close and spawn other agents. One agent can coordinate helpers and review their results.
- **Names you can read.** Rename agents with `r`, name helpers when you spawn them, or enable [optional AI naming](#optional-ai-naming) through `o` → Configure.
- **See who spawned whom.** Press `p` for the selected agent's parent and children, with their current states.
- **Sessions are projects.** Agents started by hand join a session named after their folder. Create project sessions, launch helpers into them, and move running agents between projects. See [Project sessions](#project-sessions).
- **Workspaces above tmux.** Group sessions into workspaces and set one aside the way you detach from tmux: the sidebar, the picker, the agent keys and the status bar show only the workspace you are in, while tmux still shows every session. Press `w` to switch, or ask an agent to start a workspace or break work off into one. See [Workspaces](#workspaces).
- **Stay in tmux when a session closes.** Closing its last pane switches you to the most recently active remaining session of its workspace. Closing the final session exits tmux.
- **Background tasks every agent can see.** Keep dev servers, watchers and tunnels in a shared list with their ports, output and exit status. Tasks outlive their agents and can be restarted after they stop. See [Background tasks](#background-tasks).
- **Recently closed conversations.** Press `h` in the sidebar or picker to revive a closed agent with its conversation, folder and project. Works with every integrated kind; Codex needs its [conversation ID in the title](#recently-closed-conversations).
- **Restore after tmux restarts.** Review saved agents and layouts, then choose whether to bring back their conversations and background tasks. See [Restore](#restore).
- **Your agents, unchanged.** Spawned agents use your interactive login shell, so aliases and flags apply. A shell stays open when the agent exits.

## States

| State | Meaning |
| --- | --- |
| ● `working` | running a turn |
| ◆ `blocked` | waiting on you: a question, a permission prompt, a dialog |
| ✓ `done` | finished a turn you have not looked at yet |
| ○ `idle` | ready for input, already seen |

## Requirements

- tmux 3.3 or newer
- At least one supported agent CLI: Claude Code, Codex, Antigravity, Pi, OpenCode, Grok Build, fx or Devin
- `lsof` for Antigravity process/session association and background task ports (included with macOS; install it on Linux when using agy or tasks)
- Rust and a C compiler, to build it (SQLite is bundled)
- macOS or Linux. Desktop notifications use `osascript` on macOS and `notify-send` on Linux.

## Install

**Agents installing this for a user:** onboard them. Do each step below in order. Before changing any of their files (`~/.tmux.conf`, `~/.claude/CLAUDE.md`, `~/.codex/AGENTS.md`, skill folders), show the change and ask. Ask which agent CLIs they use, and set up the matching [More agents](#more-agents) integrations for Pi, OpenCode or Grok Build. Ask which keys they want for moving between agents (step 2), where the status bar should go, and whether they have standing preferences for their agents, such as the model for each kind (step 5). Then reload tmux, run `tmux-agent-plane list` and show them the sidebar key (default `prefix + S`) and [optional AI naming](#optional-ai-naming).

**1. The binary.**

```sh
cargo install --locked tmux-agent-plane
```

**2. The tmux plugin.** With [TPM](https://github.com/tmux-plugins/tpm), add to `~/.tmux.conf` and press `prefix + I`:

```tmux
set -g @plugin 'zazencodes/tmux-agent-plane'
```

Without TPM, clone the repo and add `run-shell /path/to/tmux-agent-plane/tmux-agent-plane.tmux` to `~/.tmux.conf`.

The plugin starts the daemon and binds the sidebar (default `prefix + S`), the agent picker (`prefix + a`) and the picker ready to filter (`prefix + f`, replacing tmux's window finder). To choose a sidebar key, set it before the plugin loads:

```tmux
set -g @agent-plane-sidebar-key Space   # replaces tmux's next-layout binding
```

**Keys.** Without the prefix, Alt + k / j move to the previous / next agent and Alt + h / l go into and out of the sidebar. `prefix + o` turns Agent Plane keys off and on, closing sidebars and restoring tmux bindings while off. Choose your bindings through the plugin options so the toggle covers them all; see [Direct agent navigation](#direct-agent-navigation).

**3. The status bar.** Add `#{@agent_plane_status}` to `status-right` (or `status-left`):

```tmux
set -g status-right "#{@agent_plane_status}%H:%M"
```

**4. The skill.** Link it into each agent's skills folder. With TPM the repo is in `~/.tmux/plugins/tmux-agent-plane`:

```sh
ln -s ~/.tmux/plugins/tmux-agent-plane/skill/tmux-agent-plane ~/.claude/skills/tmux-agent-plane   # Claude Code
ln -s ~/.tmux/plugins/tmux-agent-plane/skill/tmux-agent-plane ~/.agents/skills/tmux-agent-plane   # Codex
```

**5. Your agent preferences (optional).** Standing instructions for agents using the skill go in `${XDG_CONFIG_HOME:-$HOME/.config}/tmux-agent-plane/config.toml`. The skill tells every agent that loads it to read this file, if it exists, and follow it over the skill's defaults. Only agents read it; the binary's own settings stay in `config.json` beside it. Without the file, agents use the skill as written.

Use `instructions` for rules that apply to every agent or `[spawn.<kind>].instructions` for one kind. Set model and effort in Configure. Optional `[spawn.<kind>].args` supply other CLI flags. The skill ignores model and effort overrides in those arrays.

```toml
instructions = ["Start helpers with --in window in the current project."]

[spawn.codex]
instructions = ["Run cargo test before reporting Rust changes."]
```

**6. Tell your agents.** Agents reach for raw tmux commands out of habit, even with the skill installed. One line in your global `~/.claude/CLAUDE.md` and `~/.codex/AGENTS.md` fixes that:

```markdown
- Coding agents in my tmux are indexed by `tmux-agent-plane`. Whenever a task touches another agent (checking on, reading, messaging, waiting for, showing, closing or spawning one), load the `tmux-agent-plane` skill first and use its CLI; never drive agent panes with raw tmux commands.
```

## More agents

Tested with Pi 1.0.2, OpenCode 1.19.3 and Grok Build 1.0.70. Pi/OpenCode must inherit the daemon's `XDG_STATE_HOME`.

These integrations are independent. Install only the ones you use; absent publisher files or a Grok leader socket leave that kind untracked. The paths below assume a TPM checkout at `~/.tmux/plugins/tmux-agent-plane`.

- **Pi:** symlink its publisher into Pi's extension directory, then restart Pi:

  ```sh
  mkdir -p "${PI_CODING_AGENT_DIR:-$HOME/.pi/agent}/extensions"
  ln -s "$HOME/.tmux/plugins/tmux-agent-plane/extensions/pi" "${PI_CODING_AGENT_DIR:-$HOME/.pi/agent}/extensions/tmux-agent-plane"
  ```

- **OpenCode:** symlink the TUI publisher plugin and add `"./tmux-agent-plane.js"` to the `plugin` array in `~/.config/opencode/tui.json` (or your `$XDG_CONFIG_HOME/opencode/tui.json`), preserving existing entries. Restart OpenCode. [Example configuration](extensions/opencode/tui.example.json).

  ```sh
  mkdir -p "${XDG_CONFIG_HOME:-$HOME/.config}/opencode"
  ln -s "$HOME/.tmux/plugins/tmux-agent-plane/extensions/opencode/tmux-agent-plane.js" "${XDG_CONFIG_HOME:-$HOME/.config}/opencode/tmux-agent-plane.js"
  ```

- **Grok Build (macOS):** add `use_leader = true` to the existing `[cli]` table in `~/.grok/config.toml` (or `$GROK_HOME/config.toml`), then restart Grok sessions. [Example configuration](extensions/grok/config.toml.example). The daemon uses the same `GROK_HOME` and `GROK_LEADER_SOCKET` overrides as Grok; its default socket is `~/.grok/leader.sock`.

## Usage

Run your agents as usual. Then ask any of them things like:

- "What agents are running?"
- "How is codex-164 doing?"
- "Answer reviewer's question: yes, apply it."
- "Spawn a Codex agent in a new window to migrate the billing tests, and tell me when it's done."
- "You're the super agent: split this refactor across three agents, one per package, and review their work."

### Direct agent navigation

Press **Alt + k / j** (Option + k / j on macOS) to focus the previous or next agent directly, without entering the sidebar or pressing the tmux prefix. The keys work with the sidebar open or closed, follow its global order across sessions, and wrap at either end. While typing in an agent, sidebar filters do not limit this navigation. Inside the sidebar, these keys move its selection just like Up/Down and keep the preview attached to it. From a shell, Alt + j starts at the first agent and Alt + k at the last.

The binding targets the exact tmux client that received the key. It refuses a destination session or linked window another client is using. To choose other direct bindings, set these before the plugin loads, then reload the plugin:

```tmux
set -g @agent-plane-previous-key C-M-k
set -g @agent-plane-next-key C-M-j
```

These are tmux key names (`C` is Ctrl, `M` is Alt). The defaults leave tmux's prefix-then-Alt-arrow bindings available for resizing. Your window manager and terminal must pass the chosen keys through to tmux.

Press **Alt + h** to move into the sidebar, opening it if it is closed; from inside, it stays put. Press **Alt + l** to leave it for the selected agent, as `Enter` does, even halfway through typing a search. Everywhere else Alt + l goes to the pane as usual. To choose other keys:

```tmux
set -g @agent-plane-sidebar-in-key C-M-h
set -g @agent-plane-sidebar-out-key C-M-l
```

Inside the sidebar, `l` and → also leave it for the selected agent. Each binding option accepts one key or several, separated by spaces.

#### Turning Agent Plane keys off

Press **prefix + o** to suspend Agent Plane's global shortcuts. Every navigation, sidebar and picker binding returns to what it did before the plugin loaded, so Shift/Alt shortcuts can reach Codex and other programs. For example, if you use `prefix + Space` for the sidebar, it returns to tmux's `next-layout` command while keys are off.

Sidebars keep their current open or closed state. While shortcuts are off, you cannot open or close them (including with `q`), or open the picker. An open sidebar still follows new windows and works normally: use your tmux pane navigation, such as `prefix + h/j/k/l` when configured, to move in and out, then `j/k` or arrows to browse inside it. `enter-sidebar` can focus an open sidebar.

The status bar permanently shows **Agent Plane keys off · prefix o to enable** until you turn them back on. **prefix + o** remains available as the enable key. Reenabling restores Agent Plane's bindings and keeps the sidebar's open or closed state.

To start with them off, add `set -g @agent-plane-keys off` to `tmux.conf`. To toggle with another key, set `@agent-plane-keys-toggle-key` before the plugin loads:

```tmux
set -g @agent-plane-keys-toggle-key e
```

### Sidebar and agent list

| Key | Action |
| --- | --- |
| Sidebar key (default `prefix + S`) | Open the sidebar in every window and move into it; close it everywhere when open |
| `prefix + a` / `prefix + f` | Open the agent picker / open it ready to filter |
| `Alt + k` / `Alt + j` | Previous / next agent across sessions |
| `Alt + h` / `Alt + l` | Enter the sidebar / leave for the selected agent |
| `prefix + o` | Turn Agent Plane keys off or on |
| `j` / `k`, `↓` / `↑`, `Ctrl-J` / `Ctrl-K` | Select and preview; Ctrl-J/K and arrows also work while editing a filter |
| `gg` / `Home` | First agent |
| `G` | Last agent |
| `Ctrl-U` / `Ctrl-D`, `PageUp` / `PageDown` | Half a page up / down, as in Vim |
| `{` / `}` | Previous / next first or last agent of a project, so each project's top and bottom |
| `w` | [Workspaces](#workspaces): `Enter` switches to one, `c` starts one, `r` renames one, `m` moves the selected agent's project into one |
| `/` | Search names, projects and tasks without hiding rows; `Enter` keeps the search |
| `n` / `N` | Next / previous match in a kept search |
| `f` | Fuzzy-filter names, projects, tasks and blocked details; `/` freezes matches so keys become commands, `f` resumes editing |
| `d` | Cycle the state filter: All → Blocked → Done → Working → Idle |
| `m` | Show only orchestrators; combines with the state and text filters |
| `Enter`, `l`, `→` | Focus the selection; the picker closes and the sidebar stays open. When the daemon is stopped, `Enter` restarts it |
| `Esc` / `Ctrl-C` | Cancel an edit, clear a kept search, clear filters, then close the picker |
| `r` | Rename the selected agent; `Enter` saves, `Esc` cancels |
| `e` | Rename the selected agent's project (its tmux session); `Enter` saves, `Esc` cancels |
| `v` | Move the selected agent within its workspace: type to search sessions or name a new one, arrows or Ctrl-J/Ctrl-K choose, `Enter` moves (or creates the selected new session), `Esc` cancels |
| `x` | Confirm killing an agent or stopping a task; `Enter` or lowercase `y` accepts, other keys cancel |
| `c` | Start a new agent in the selected agent's project and folder |
| `p` | Show or hide the selected agent's [graph](#parents) |
| `t` | Sidebar: show or hide [background tasks](#background-tasks) |
| `R` | Restart the selected task |
| `z` | [Clean up](#cleanup) the workspace: close finished agents, exited tasks and unused sessions; `Enter` or lowercase `y` accepts |
| `h` | Browse recently closed conversations in this workspace; `Enter` revives the selected one |
| `b` | Review agents waiting to be [restored](#restore) after tmux restarted |
| `o` | Open [Configuration](#configuration) |
| `Tab` | Picker: type to the selected agent in the preview; `Tab` again returns to the menu |
| `u` | Sidebar: cycle [quota](#quota) through summary, details and hidden; `Esc` in details returns to the summary |
| `?` | Show shortcuts, including your configured tmux bindings; reopen for the next page on a short terminal |
| `q` | Close the sidebar everywhere, or close the picker |

While editing a search, filter or name, letters are text. `Ctrl-W` deletes a word and `Ctrl-U` clears it. The footer shows the controls for the current action.

`c` offers Claude Code, Codex, Antigravity (`agy`), Pi, OpenCode, Grok Build, fx and Devin. Antigravity and fx open in the selected project and appear in the agent list after you send their first message. Pi, OpenCode and Grok Build always appear in the picker, but are tracked only once their [optional integrations](#more-agents) are set up. Like `Enter`, `c` refuses a session another client is using.

An agent in a linked window has one index row, displayed under the first session by name. It counts as visible when its pane is visible through any link.

While the sidebar is open, every window has one, including windows and sessions you create later; each keeps its own selection. A window's sidebar closes with the window: when its other panes are gone, the layout hook closes it immediately. The sidebar starts on the first blocked agent, or else the first done one; the picker opens on the agent you are viewing, or the top row. The agent you are looking at is shown in bold in the sidebar.

Moving with arrows or `j`/`k` previews the selected agent's window/session and keeps keyboard input in its sidebar. The sidebar pane itself moves into the previewed window, so selection, filter, search and order stay exactly as they were, and the sidebar it swapped with takes its place in the window you left, which gets back the pane it had active before the sidebar: come back with plain tmux and you land on that agent, with no key or focus event sent to it while you were away. Preview keeps the sidebar active, so a done agent remains unseen; `Enter` focuses it and makes it seen, and the sidebar moves with you the same way. Navigation requires a unique client in the input sidebar and refuses a destination session/window used by another client.

Clicking an agent's name or description previews it the same way. With tmux's `mouse` option on, tmux also moves the keyboard into the sidebar when you click it, and clicking the agent's pane then focuses it; with `mouse` off, clicks reach the sidebar while it has the keyboard. Clicks do nothing while you type a search, filter or name, or answer a prompt.

Session headings stay in place, each in the same colour its session has in the picker. Rows never move: badges and ages update in place, new agents append in their group, and removed agents disappear. The daemon keeps one order for every sidebar. Sessions are listed by name. The highlight follows the agent you are in; from a sidebar or a plain shell it stays on the last agent you used, until you move it.

An idle sidebar runs no tmux commands: it reads the daemon's index twice a second and writes to its pane only when something on screen changed. A window with an agent active is right the moment you arrive, however quickly you move, because its active pane cannot change while it is hidden. Everything else comes from the index and can be a second or so old: arriving in a window whose keyboard was left in its sidebar or a plain shell, moving between the sidebar and an agent within a window, and which agent counts as last used.

The state filter, text filter and search stay visible above the list. They combine, and a search only visits rows the filters keep. A state filter stays selected if its last match changes state or exits, until you press `d` again. Typing a search moves the selection but pauses previews, so nothing changes under you until `Enter`; from there `n` and `N` preview each match while the keyboard stays in the sidebar, and `Enter` goes to the agent. The text filter works as it does in the picker: the best match comes first, under its session heading, so a heading can repeat when matches from different sessions interleave. It updates as you type and pauses previews, including arrow navigation, so editing stays in the current sidebar. `Enter` jumps to the selected match and ends the filter; `/` freezes the filter and previews its selection. `Esc` while editing restores the previous text and selection. While editing either one, letters such as `f`, `r` and `q` are text.

`x` closes the agent's pane using the same operation as `tmux-agent-plane kill`. It does not issue `kill-session`. The confirmation takes priority over notices and event footers, with separate name/state lines in narrow sidebars. It is pinned to the target's native identity and state; an exited, changed or renamed agent requires a new confirmation. The selection moves to the next visible agent (or the previous one at the end); a sidebar goes there first, then kills, so your keys stay in it when the agent's window closes. Killing a final pane may naturally remove its window; if that would also end a session, the prompt names it. Ending the session you would still be in is refused: the picker's client, or a sidebar with no other row to move to.

### tmux fuzzy picker

Press `prefix + a` from any pane. It opens over a dimmed copy of your screen, on the list, grouped by session: each row names its session in a colour of its own. The agent you are looking at is selected, including from a sidebar beside it, so you browse from where you are; with no agent in view, the top row is. `j`/`k`, Up/Down or Ctrl-J/Ctrl-K browse, and the screen preview updates inside the popup. Periodic state updates preserve the selected pane. Enter focuses that exact pane in the client that opened the picker, across sessions; `q`, Esc or Ctrl-C closes and leaves your original pane and session selected. Browsing never switches sessions.

Press `/` to search as in the sidebar: the selection and preview move to the next row whose name or task contains your text, or the first visible agent in a project whose name matches, and after `Enter`, `n` and `N` go through the matches. Press `f` to filter, or open the picker with `prefix + f` to start there. The filter box appears and letters become text: a case-insensitive fuzzy query across agent names, projects, task titles and blocked details, where each word can match any of them. Stronger matches appear first; Ctrl-J/Ctrl-K or Up/Down browse them. Backspace edits, Ctrl-W deletes a word and Ctrl-U clears. Press `/` to freeze the filter: its matches and selection stay, and your keys are commands again, so `c` or `x` act on the selected match. `f` resumes editing. Enter opens the selected match right away; Esc cancels the edit. A `/` cannot be part of a filter. On the list, Esc or Ctrl-C clears a kept search, then the text and state filters, then closes.

The sidebar's actions work on the selected agent, with the same prompts and checks: `c` new agent, `x` kill, `r` rename, `v` move, `d` state filter, `p` graph, `o` configure and `?` shortcuts. `c` closes the picker and takes you to the new agent.

Press `Tab` to type to the selected agent without leaving the picker. The preview gets a coloured border and follows the agent live, with its cursor, and every key goes to that agent: Enter, Esc, Ctrl-C and letters included, so you can give it a task or answer a prompt. `Tab` again returns to the menu or search you came from. The agent stays pinned: if it exits or leaves the list, the picker returns to the menu and sends nothing elsewhere. `Tab` itself never reaches the agent, and Shift-Tab does. The preview shows the agent's screen at its own size, so a pane wider than the popup is cut off on the right. Ctrl-J sends a newline. Each newline in a multi-line paste arrives as Enter, so it submits; to paste several lines, press `Enter` from the menu to jump to the agent's pane.

The popup inherits the terminal background and uses its palette for the selected row, even when a tmux theme configures other popup colors. The plugin supplies the originating client to `tmux-agent-plane ui --client <client-name>`.

### Neovim Telescope picker

In Telescope normal mode, `p` toggles the selected project filter and `x` asks to remove the selected conversation. Open a specific project directly with `:Telescope tmux_agent_plane history project=PROJECT`. Press `h` to switch between live agents and recently closed conversations in your workspace. Open history directly with `:Telescope tmux_agent_plane history`. Search by conversation title, agent name, project or agent kind. Enter revives the selected conversation and focuses its new pane.

With Neovim 0.10+ and [Telescope](https://github.com/nvim-telescope/telescope.nvim), add this local plugin to your lazy.nvim spec (adjust the checkout path):

```lua
{
  dir = vim.fn.expand("~/.tmux/plugins/tmux-agent-plane/extensions/nvim"),
  name = "tmux-agent-plane.nvim",
  dependencies = { "nvim-telescope/telescope.nvim" },
}
```

After your Telescope setup, load the extension and bind Space f a:

```lua
require("telescope").load_extension("tmux_agent_plane")
vim.keymap.set("n", "<leader>fa", function()
  require("telescope").extensions.tmux_agent_plane.agents()
end, { desc = "Find agent sessions" })
```

Run Neovim inside tmux with `tmux-agent-plane` on `PATH` and its daemon running. `:Telescope tmux_agent_plane agents` opens the same picker. Like the sidebar, it lists the agents of the [workspace](#workspaces) Neovim's tmux session is in and names it in its title: it asks `tmux-agent-plane workspace list --json` which workspace is `here`, then reads that workspace's agents from `tmux-agent-plane list --json`, with their existing names and task descriptions (blocked detail when present). Type a case-insensitive fuzzy search across name, project, title and blocked detail, including queries spanning those fields; use Up/Down in insert or normal mode to browse, then Enter to run `tmux-agent-plane focus <pane-id>` for that exact selection. Browsing does not change agent focus. An empty index opens an empty picker; command failures, including a stale index, appear as error notifications.

### Notifications

When an agent finishes or blocks off screen, every open sidebar shows the latest transition on its bottom line for five seconds: `✓ grok-support done` in green or `◆ grok-support blocked` in red. Sidebars in other windows and sessions receive the same event. Rename errors and active rename controls take priority; normal key hints return when the notice expires. A notice never opens a closed sidebar, changes focus or intercepts pane input. Expired notices are discarded, and restarting the daemon clears the previous notice.

Pi and OpenCode completion counters also report a new finished turn when it completes between polls while the agent still shows `done`. Each new completion follows the same footer and desktop policy.

Desktop notifications keep the task or blocked detail and work with the sidebar closed. Daemon faults and recoveries open in their own window a little below the top of the terminal, once you pause typing so it does not swallow keystrokes. A notice stays until you press a key or for 10 seconds, and it takes keyboard input while it is open.

### Quota

Press `u` to cycle quota through three states: a summary at the bottom of the sidebar, details expanded upward while agents remain visible above them, and hidden. `Esc` in the details returns to the summary. The summary nests each plan’s pacing windows beneath its name, including Antigravity’s separate budgets, using the same heading and rule as tasks. Configure whether sidebars start with it shown through `o` → Quota panel.

```
── quota ───────────────────────────
● claude
  5h      ━━━━━━━━━━━━━┃  97% 4h38m
  week    ━━━━━━━━━━┃───  72% 4d21h
◐ codex
  5h      ━━━━━━━━──────  60% 2h0m
  week    ━━━━━━━━━━━╸──  83% 3d0h
● agy
  gemini
  5h      ━━━━━━━━━┃────  75% 2h0m
  claude/gpt
  5h      ━╸┃───────────  10% 1h0m
```

To hide particular budgets in your own sidebar, set `sidebar.hidden_quota_groups` in `~/.config/tmux-agent-plane/config.json` and reopen the sidebar. For example, `"hidden_quota_groups": ["agy:claude/gpt"]` hides Antigravity's Claude/GPT budget from both compact and expanded quota. The default is an empty list, showing every budget. CLI quota output retains all groups.

Antigravity's budget groups come from its `/quota` response. Models that share a budget, such as Neon and Hydrogen when reported under Gemini Models, share one tracker. Separately reported groups, including Neon, Carbon and Argon, keep their own windows; model names do not create additional budgets.

Expanded details show each plan's windows, pace and reset times. Use `r` to refresh, `j`/`k` or arrows to scroll, and `Enter` to allow Keychain access when Claude asks. Expired logins are omitted.

Each window has one bar, with identical label, bar, percentage and reset columns across every provider and budget. Compact and expanded quota use the same rows; expanded quota adds plan names, model limits and pacing verdicts. When Gemini is Antigravity’s only visible budget, its windows sit directly beneath agy. A fresh unused window starts with its marker at 100% even when the provider has not started a reset clock; its countdown stays blank. Percentages are what is left: green from 50%, yellow from 20%, red below. `┃` marks where the bar would be if you used the window evenly up to its reset: fill short of the marker means you are using it faster than the clock. The verdict on the right is `on pace ✓` when every window lasts to its reset, `empty in 7h21m` when, at the rate so far this window, one runs out first, `✗ exhausted now`, or `runway unknown` when a window's cycle is not known. Antigravity shows its Gemini and Claude/GPT groups separately, because each is its own budget.

Quota refreshes while shown once the reading is five minutes old, sharing a recent reading from other sidebars. In details, `r` reads again; the last reading stays visible with `refreshing…` meanwhile. The daemon does every read, so the sidebar stays idle and `codex` or `agy` never appear as agents. When a read fails for a moment (timeout, network, rate limit, server error), the card keeps the windows that have not reset yet, marked `◐ stale` with the reason; a sign-out drops them. A number is never shown past its reset. A failed card says what to do, such as `run grok to renew it`. Provider failures are logged to `daemon.log` once each and never count as daemon faults.

Each provider is read one way, with the login its own CLI already keeps. Tokens go only to that provider's own endpoint, and are never written, cached or logged; refresh tokens are never read, and nothing is ever written to a credential store. No read spends any usage.

| Provider | How |
| --- | --- |
| Claude | `GET https://api.anthropic.com/api/oauth/usage` with Claude Code's OAuth token. macOS: the `Claude Code-credentials` Keychain item (suffixed with a hash of `CLAUDE_CONFIG_DIR` when that is set); Linux: `${CLAUDE_CONFIG_DIR:-~/.claude}/.credentials.json`. A rejected token means its login expired: open Claude Code, which renews it. |
| Codex | Its own `codex app-server`, found on the daemon's `PATH`, asked only for the account and its rate limits. Codex renews its own login. |
| Antigravity | `agy -p /quota --output-format json`, with `open` and `xdg-open` stubbed out so it can never open a browser. |
| Grok Build | grok.com's credits for Grok Build, with the session login in `${GROK_HOME:-~/.grok}/auth.json`. API keys are never used. |
| Devin | The CLI's `GetUserStatus` account read on its configured API server, with the session login in `${XDG_DATA_HOME:-~/.local/share}/devin/credentials.toml`. Plans without a daily cap, such as Max, show only their weekly window. A rejected login means `devin auth login` should be run again. |

**Claude on macOS asks once.** Reading the Keychain item can make macOS ask for permission, so nothing reads it until you allow it: the Claude card says `needs Keychain access · enter allows`. Press `u` until the quota details open, then `Enter`; macOS may show its dialog, where **Always Allow** keeps later reads silent. Once a read succeeds, the daemon remembers your consent in a marker file, `quota-keychain-granted` in its state directory, which holds no secret. Delete it to withdraw consent. If a later read is denied, the marker is removed and the card asks again. Until then only the item's presence is checked, which never shows a dialog. The `quota` command reports the same remedy.

The snapshot lives in `${XDG_STATE_HOME:-~/.local/state}/tmux-agent-plane/quota.json`, written only by the daemon. HTTPS honours `HTTPS_PROXY` and `NO_PROXY`, follows no redirects and gives up after 15 seconds.

### Project sessions

Each project has **zero or one orchestrator**. Its agent appears first under the project heading with an `orch` badge, alongside its normal state. `m` in the sidebar or picker shows only orchestrators in the current workspace; combine it with `d` for blocked or completed orchestrators, and with text filtering. Escape or Ctrl+C clears filters. Background tasks are hidden while this filter is active.

The background naming agent can infer leadership when it names an agent, using the task, parent links and the project's other agents. Unclear cases stay ordinary workers. Naming is still optional; disabling it leaves role reporting available through the CLI and skill. A naming command must return a JSON object such as `{"name":"coordinate-api","orchestrator":true}` in its configured output format.

The shipped skill tells agents to report promotions and demotions from conversation context: “you're in charge”, “you're the orchestrator”, or an assignment to delegate and coordinate project work. `tmux-agent-plane orchestrator set <agent>` transfers the project's role; `orchestrator clear <agent>` reports that agent stepping down. A late naming result cannot undo an intervening report, and clearing a previous holder cannot demote its successor. Roles survive agent/project renaming and daemon restarts, and end with their agent process. No replacement is elected on exit. The text CLI marks `[orch]`; `list --json` exposes `orchestrator`.

Moving an orchestrator into a vacant project carries its role and leaves its old project without one. A destination already holding an orchestrator requires an explicit leadership decision before the move.

A tmux session is a project: its orchestrator and helpers live in the same session, and the sidebar groups them under that session's name. The CLI and shipped skill let an orchestrator organize existing work and place new work directly in a named project:

```bash
tmux-agent-plane sessions list --json
tmux-agent-plane list --json
tmux-agent-plane sessions create --cwd /path/to/api   # named after its folder: api
tmux-agent-plane sessions rename api api-v2
tmux-agent-plane move api-review --session api
tmux-agent-plane spawn codex "Review the API changes" --in window --session api --cwd /path/to/api --name api-tests
tmux-agent-plane spawn claude "Plan the website" --in session --session website --cwd /path/to/website --name website-lead
```

`sessions list` includes every session, even one with only shells: exact name and ID, workspace, attached-client count, window IDs, session group and agent names. Linked agents appear in each containing session. Existing destinations use exact names or IDs; new session names reject dots, colons, control characters and surrounding whitespace so tmux cannot silently rewrite them. `sessions create` opens a detached interactive shell. Without a name, a project is named after its folder, or with `-2`, `-3`… when another session (perhaps in another workspace) already has that name, since tmux session names are unique. Rename a project with `sessions rename`, or `e` in the sidebar or picker; its agents, windows, clients and workspace stay as they are. `spawn --in session --session NAME` creates the project with its first agent; `--name` names that agent separately. `spawn --in window --session NAME` uses an existing project's configured shell. An unknown destination fails before launching anything.

`move` uses native tmux pane and window moves: the process keeps running, with the same pane ID, native identity, name, parent and completion history. No input is sent to the agent. Other agents and shells in a mixed source window stay in place. When the source keeps other content, its clients and the destination's current window stay in place. The command prints the new location; the daemon publishes it on its next scan.

When the agent is the last content in its source session, the whole final window moves, keeping its sidebar and active pane. Every attached source client follows that window into the destination before the empty source session closes. Following selects the moved window for the destination session, including clients already attached there. A source window may otherwise disappear when it has no remaining content; the normal sidebar hook closes a lone sidebar. Linked source windows and grouped source/destination sessions are also refused because those share windows across projects. The CLI checks the live agent identity and rechecks topology in tmux's command queue before moving. Existing shell-only windows remain for the user. The skill's project organization workflow covers inspecting work, creating sessions, moving each team member and verifying the result.

An agent you start by hand joins a project by itself. Within a second of appearing it moves to its folder's project in its own [workspace](#workspaces), which is created if needed, and any client viewing it moves too, so you keep working in it without interruption. Its folder's project is the session named after the folder, or the first of `<folder>-2`, `<folder>-3`… in its workspace when the folder's name belongs to another workspace. The folder is the one the agent runs in, so a subfolder or worktree gets its own project; `.` and `:` in a folder name become `-`. This happens once per pane, so a later `move` sticks. Agents already running when the daemon starts, agents from `spawn` or the sidebar's `c`, and agents sharing a window with other panes stay put, as do moves into a session another client is using and any move involving grouped sessions or linked windows.

The installed skill accepts `$tmux-agent-plane turnover` to review every tracked project and propose what to continue. Approve any of the proposed projects to start one orchestrator each. Use `$tmux-agent-plane clean` to inspect detached, agentless sessions and choose which to close. Both workflows use Python 3 to collect the evidence.

### Workspaces

A workspace is a group of tmux sessions, one level above tmux. Every session belongs to exactly one. While you only have one, called `main`, nothing changes but the sidebar and picker headings, which name it. Once you start a second, everything Agent Plane shows is scoped to the workspace you are in: the sidebar lists its agents and tasks, the picker, the [Telescope picker](#neovim-telescope-picker) and Alt + k / j go through its agents only, sidebar notices come from it, and each session's status bar counts its own workspace's agents after the workspace's name. tmux itself is untouched: `prefix + s`, `tmux ls`, switching and detaching see every session, as always. Agents in other workspaces keep running; desktop notifications still reach you from all of them.

Press `w` in the sidebar or the picker to see your workspaces, marked `◆` or `✓` when an agent there is blocked or done. `Enter` takes you to the session you used last in the highlighted workspace. `c` starts a new workspace: type its name, and you land in its first project, a fresh session in the folder the list runs in, named after that folder. `r` renames the highlighted workspace. `m` moves the project (the whole session) of the agent selected in the list into the highlighted workspace. `x` closes the highlighted workspace and asks first: `Enter` moves its sessions intact into `main`, agents still running; `n` asks again, and `Enter` there ends all of its sessions and their agents. `Esc` or `Ctrl+C` cancels either question. Its background tasks keep running and move to `main` either way. `main` cannot be renamed or closed, and no other workspace can take its name. `Esc`, `Ctrl+C` or `w` closes the menu.

Your agents can manage workspaces too, when you ask them to:

```bash
tmux-agent-plane workspace list [--json]                 # each workspace's sessions and agents; * is the one you are in
tmux-agent-plane workspace switch research               # show its most recently used session in your client
tmux-agent-plane workspace move api web --to client-x    # move whole sessions; a new name starts a workspace
tmux-agent-plane workspace rename client-x acme
tmux-agent-plane workspace close acme                    # move its sessions to main
tmux-agent-plane workspace close acme --terminate-sessions # end its sessions and agents
tmux-agent-plane sessions create notes --workspace research --cwd ~/notes
tmux-agent-plane spawn claude "Plan the launch" --in session --session launch --workspace research --name launch-lead
```

New work joins the workspace it starts in. `spawn` into a pane or window stays in the caller's session, and a session created by `sessions create` or `spawn --in session` joins the caller's workspace unless `--workspace` names another. A session you make by hand (`tmux new`, a script) joins the workspace you are in, that of the tmux client you used last. An agent moves to another workspace only by moving its session (`workspace move`) or by moving it into a session there (`move <agent> --session <session>`); automatic folder projects never cross workspaces, so an agent whose folder's session lives in another workspace gets a numbered project of its own. When a session closes, its clients stay in its workspace while it has sessions left. `list` shows every agent with its workspace, and restore brings sessions back into theirs. The workspace is a tmux option on each session, `@agent-plane-workspace`, so it lasts as long as the session.

### Background tasks

A task is a long-running command an agent starts through the plane: a dev server, a file watcher, a tunnel, a queue worker. Every agent sees the same list, so an agent that needs the dev server reuses the running one instead of starting another on a different port.

```bash
tmux-agent-plane task start web --cwd /path/to/site -- npm run dev
tmux-agent-plane task list
tmux-agent-plane task read web --lines 100
tmux-agent-plane task restart web
tmux-agent-plane task stop web
```

In the sidebar, `t` lists the tasks started from its [workspace](#workspaces) below the agents, where `Enter` opens one, `x` asks to stop it and `R` restarts it; see [Sidebar and agent list](#sidebar-and-agent-list). Each task runs in its own window, named after it, in a detached session called `agent-plane-tasks` that is created on first use. Its command runs the way `spawn` runs an agent, through an interactive login shell in tmux's `default-shell`, so your PATH and aliases apply. The first word after `--` is the program, one plain word such as `npm`; every later word reaches it verbatim. For pipes or other shell syntax, run `sh -c '...'`.

Names are one word of letters, digits, `-`, `_` and `.`, unique across tmux. `task start` with a name that is already running the same command in the same folder reuses it and prints `(already running)`; if that task has exited, it runs it again. The same name with a different command or folder fails and shows what the existing task runs, where and who started it. `task start` returns at once and prints `<name> <pane> <state>`.

A task keeps running when the agent that started it exits; only `task stop` (or `x` in the sidebar) ends it, and it then leaves the list. When a task's command ends, its window stays with its output and the list shows `exited <code>`; a command ended by a signal shows 128 plus the signal number, as a shell reports it. `task restart` runs the command again in the same window, clearing the earlier output.

`task list` shows every task's state, the TCP ports its processes listen on, folder, the agent that started it, how long ago it started, and its command, with its workspace once there are several; `--json` gives every field. A task belongs to the workspace it was started from. The daemon looks up ports with `lsof` at most every five seconds, only while tasks run. A task is never an agent, even when its command is an agent CLI, and projects and automatic placement leave the tasks session alone. The definition lives on the task's tmux pane, so tasks and their state survive a daemon restart.

## Recently closed conversations

Press `h` in the sidebar or picker for your workspace's recently closed agent conversations, newest first. Browse with `j`/`k` or arrows, then `Enter` revives the selected conversation and takes you there; `Esc` or `Ctrl+C` clears the search, then the project filter, then returns to the agent list. Each row shows the agent, kind, project, task title and time since closing. An unavailable conversation shows why it cannot be revived.

History colors match the sidebar for active projects. Closed projects get a shade based on their recorded project name. In sidebar and popup history, `/` searches titles, agent names, projects and agent kinds. Press `p` to filter to the selected project and again to show all projects. Press `x` then `y` to remove the selected entry from Agent Plane history. Its native transcript stays on disk. From the CLI, use `tmux-agent-plane recent --project PROJECT --search WORDS` (either flag works alone) and `tmux-agent-plane forget ID`.

The daemon remembers conversations it has tracked, including agents closed outside the plane, and keeps the latest 100 closed conversations across daemon and tmux restarts. History starts when this version is installed. Reviving opens a new window in the original project and folder, recreating the project in its original workspace if needed. An existing project in another workspace is refused. The agent keeps its name if available; leadership and old family links stay with the original processes. A conversation already running stays out of the list.

```sh
tmux-agent-plane recent             # all workspaces
tmux-agent-plane recent --json
tmux-agent-plane revive <id>        # id from recent
```

All eight kinds use their native resume command. Pi/OpenCode need their publishers and Grok Build needs leader mode as usual. For Codex, include its conversation ID in the native terminal title, ahead of the task and project so it survives title length limits. Add this to your Codex config (`$CODEX_HOME/config.toml`, normally `~/.codex/config.toml`):

```toml
[tui]
terminal_title = ["activity", "session-id", "thread-name", "project-name"]
```

New Codex processes load this setting. For one already open, use Codex's `/terminal-title` setup to choose these items, with Session ID ahead of Thread Name and Project Name. Until its title publishes an ID, that conversation cannot be revived. Codex shortens the title's UUID; the plane resolves that prefix uniquely against Codex's local thread database, and refuses an ambiguous match. Task titles in the plane leave the ID out. This identifies the conversation being viewed; Codex tool-shell caller identity remains unavailable with a shared server.

Revive resumes saved history; it cannot recover deleted conversations, missing folders, unsent drafts or an interrupted in-memory turn. History stores metadata, without copying conversation transcripts.

## Restore

The daemon keeps a roster of every window that holds an agent: its session, index, name and layout, and each pane's folder, with the agent's kind, session id, name and parent. It also records every running background task. When the tmux server dies and a new one starts, the daemon turns that roster into a pending restore, and the status bar shows `↺ N`, the number of agents that can come back. Nothing is restored until you ask, every time: press `b` in the sidebar to see them and choose, or use the CLI:

```bash
tmux-agent-plane restore              # list what would come back; changes nothing
tmux-agent-plane restore --tasks      # bring back the agents and the tasks that were running
tmux-agent-plane restore --no-tasks   # the agents only
tmux-agent-plane restore --discard    # forget them
```

Each agent reopens its own conversation through the same interactive login shell as `spawn`, so your aliases apply: `claude --resume <id>`, `codex resume <id>`, `opencode --session <id>`, `grok --resume <id>`, `agy --conversation <id>`, `pi --session <id>`, `fx --resume <id>` and `devin --resume <id>`. A Codex agent needs the [terminal title setting above](#recently-closed-conversations). An agent without a recorded conversation ID is listed with the reason, and its pane comes back as a shell. A session that is missing is created, each window comes back at its index (or the next free one) with its name and every pane, then its recorded layout. Other panes come back as login shells in their folders. An agent gets its name back when it had been given one (by `spawn --name`, `rename`, `r` or AI naming), and a default name otherwise; parent links point at the restored parents. Restored agents stay where they are rather than moving to the session named after their folder. Tasks start again under their names, with the agent that started them.

An agent whose conversation already runs again, or whose folder is gone, stays closed and is listed with the reason. Anything that fails is printed and written to `daemon.log`, and the rest still comes back; either way the pending restore is then forgotten. A later restart of tmux replaces a pending restore with the newer one. The roster leaves out sidebars, so a restored window gets one when the sidebar is open, and it changes only after a scan without faults has held for three seconds, so agents that exit while the machine shuts down are still remembered.

### Parents

An agent started with `spawn` records the agent that spawned it, and helpers that spawn helpers form a tree: press `p` in the sidebar or the popup to see the selected agent's graph. A Codex caller cannot reliably be identified from its shell. If its own name is already known, it can pass `spawn ... --parent <its name>`. Otherwise window/session spawning succeeds independently, prints that no parent is recorded, and requires no identity confirmation. Use `--session <project>` to choose an existing window destination; without it tmux chooses its default session. `spawn` from a plain shell records no parent. The link belongs to the two agents, not their panes: it ends when the spawned agent exits, an agent started later in the same pane has no parent, and once the parent exits `list` shows `ended`. Restored agents get their links back once both have started.

### Agent launch syntax

`spawn` starts a persistent interactive session in tmux’s configured `default-shell`. It passes the launch command directly to an interactive login shell, which loads your startup files before running the agent, so aliases and flags apply even with long or multi-line tasks. Each argument is quoted separately. When the agent exits, a fresh interactive login shell stays open. `spawn` supplies its own launch command, so tmux’s `default-command` is not used.

Arguments after `--` go to the agent CLI ahead of the task, each quoted separately. For fx, use `tmux-agent-plane spawn fx "Review the API" --in window -- --model gpt-6.1-terra` with an ID from `fx models`. Agent Plane expands `-m` to `--model` for fx. `tmux-agent-plane spawn codex "Review the API" -- -m gpt-6.1-sol` runs `codex '-m' 'gpt-6.1-sol' 'Review the API'`. The arguments work with or without a task. Launches use the model and effort from [Configuration](#configuration). An explicit effort overrides the saved effort. An explicit model uses its own effort unless you also specify one. Other flags keep your defaults.

| Kind | Command sent to the shell with a task and agent arguments |
| --- | --- |
| `claude` | `claude <args> '<task>'` |
| `codex` | `codex <args> '<task>'` |
| `pi` | `pi <args> -- '<task>'` |
| `opencode` | `opencode <args> --prompt '<task>'` |
| `agy` | `agy <args> --prompt-interactive '<task>'` |
| `grok` | `grok <args> -- '<task>'` |
| `fx` | `fx <args> -- '<task>'` |
| `devin` | `devin <args> -- '<task>'` |

All kinds except agy and fx can be spawned without a task. `spawn agy` and `spawn fx` require a task and fail immediately if it is missing: neither publishes state until its first turn. An agy or fx started by hand appears once you send its first message; before then, use `read <pane-id>` and `keys <pane-id> ...`. Pi and OpenCode need their opt-in publisher installed before `spawn` can detect them; Grok needs leader mode.

### Configuration

Press `o` in the sidebar or picker to open configuration at the bottom left. Use arrows or `j`/`k` to move, `Enter` or Space to choose or toggle, and Accept to close. Changes save immediately with a confirmation. `Esc` goes back; `Ctrl-C` closes.

- **Sidebar panels:** choose whether new sidebars show tasks, quota and the graph. Tasks and the graph start enabled; quota starts hidden. Every sidebar follows task and graph visibility within half a second. Pressing `t` or `p` in a sidebar saves the same setting, so hidden tasks stay hidden across windows, new tasks and reopening sidebars until you show them again. Quota changes apply to this sidebar immediately and to other sidebars when they next open.
- **Background agent:** choose a CLI preset or custom command for automatic naming, then review and accept its command. Enable automatic naming separately.
- **Agent defaults** set the model and effort for the launcher, `spawn`, and built-in background presets. Open Model to choose from the installed CLI’s catalog, or select Agent default to use the CLI’s own model. Claude, Codex, Antigravity, fx and Devin list effort levels for the selected model. Grok Build, Pi and OpenCode accept typed effort values. Changing the model resets effort to the CLI’s default.

Settings live in `${XDG_CONFIG_HOME:-$HOME/.config}/tmux-agent-plane/config.json`. The daemon picks up changes without a restart. The separate `config.toml` in [Install step 5](#install) holds instructions for agents using the skill.

Set `"mute_desktop_notifications": true` at the top level of `config.json` to silence all tmux-agent-plane desktop alerts. The sidebar still shows completions and blocked prompts.

### Optional AI naming

AI naming is **off by default**. In `o` → Configure, choose and accept a background agent, then turn on Automatic naming. Setup checks that the executable is installed and shows the command, model and data disclosure. Choosing a command leaves the naming switch unchanged. Setup itself runs no model and changes no folder trust; authenticate the chosen CLI normally first.

The naming command receives the agent's task title, working-directory path and blocked detail through your CLI's existing authentication. Its configured AI provider may receive those fields. Screen captures and file contents are excluded. Review the command before enabling it; presets follow the selected agent’s model and effort in Configure, and custom commands control their own.

Only agents still carrying an unassigned default name qualify, once they have a meaningful task title. Names given with `--name`, `rename` or sidebar `r` are preserved. Generated names are two or three lowercase words joined by hyphens, unique and at most 20 characters.

The daemon runs one naming job at a time, with a 60-second timeout. An invalid name gets one corrective retry; a failed or timed-out command leaves the default name and logs a fault in `daemon.log` while tracking continues. Attempts persist across daemon restarts. Changing the command lets failed agents try again.

For a custom command, enter a JSON array of an executable and literal arguments, with exactly one `"{prompt}"` argument. It must run noninteractively, use no tools and print only a JSON object with `name` and `orchestrator` to stdout. The daemon runs it in a private working directory without a shell. The saved `auto_name.output` is `"text"`; the OpenCode preset uses `"opencode"` to extract text from its JSON events.

### Cleanup

Press `z` in the sidebar or picker to tidy the workspace you are in. It asks `clean up <workspace>? [Y/n]`; `Enter` or lowercase `y` starts it, and any other key cancels. The background agent you chose in `o` → Configure decides what is finished and no longer needed, and the daemon closes it. You do not pick each item: when in doubt, it keeps things.

It can only choose from what is safe to close:

- agents that are done or idle, have stayed that way for 30 minutes, are not in a window on screen, and have no working or blocked agent they spawned;
- background tasks whose command has exited;
- sessions in the workspace that no client is attached to, untouched for 30 minutes, and holding only idle shells, sidebars and agents it may close. Closing a session closes those agents with it. The tasks session is never closed.

Working and blocked agents, running tasks, attached sessions and other workspaces are never touched. The background command receives the workspace's agents (name, state and how long, task title, folder, project, parent, orchestrator role, blocked detail), its exited tasks (command, folder, exit code, starter) and the candidate sessions (name and each pane's program and folder). Screens and file contents are never sent. It returns a JSON list of what to close, with a short reason for each; anything it was not offered rejects the whole answer before anything closes. Just before closing, the daemon checks every choice again, and keeps any that changed in the meantime.

The footer shows `cleaning up…`, then what closed, such as `closed 3 agents, 1 task`. `daemon.log` records each item closed with its reason. One cleanup runs at a time, with a two-minute timeout. A failure shows in the footer and as a `cleanup` fault in the status bar until the next cleanup; a daemon restart during a cleanup reports it as interrupted and does not retry it.

### CLI

| Command | Action |
| --- | --- |
| `list [--json]` | All agents. `*` (or `"self": true`) marks a known caller |
| `sessions list [--json]` | Every project session: name/ID, windows, attached clients, group and agents |
| `sessions create [name] [--cwd DIR] [--workspace W]` | Create a detached project with an interactive shell, in the caller's workspace or `W`; without a name, named after its folder (`-2`, `-3`… when taken) |
| `sessions rename <session> <new-name>` | Rename a project; its agents, windows and workspace stay |
| `workspace list [--json]` | Every workspace with its sessions and agents; `*` marks the one you are in, `(here)` (`"here"` in JSON) the caller's |
| `workspace switch <name>` | Show the workspace's most recently used session in your tmux client |
| `workspace move <session>... --to <name>` | Move whole sessions, with their agents, into a workspace, starting it if the name is new |
| `workspace rename <name> <new-name>` | Rename a workspace; `main` keeps its name, and no other can take it |
| `workspace close <name> [--terminate-sessions]` | Move a workspace's sessions and tasks into `main`; with `--terminate-sessions`, end its sessions and their agents instead. `main` cannot be closed |
| `move <agent> --session SESSION` | Move the running agent pane to an existing project, preserving its process and metadata |
| `read <agent> [--lines N]` | The agent's screen, plus N lines of scrollback |
| `send <agent> "<prompt>" [--answer] [--wait] [--timeout S]` | Paste a prompt and press Enter. Refuses blocked agents unless `--answer` deliberately replies to their question; `--answer` requires a blocked target. `--wait` follows the submitted turn until it ends or blocks |
| `keys <agent> <key>...` | Press keys, by tmux key name: `Enter`, `Escape`, `Down`, `2` |
| `wait <agent> [--timeout S]` | Wait until the agent is not working |
| `orchestrator set <agent>` | Designate the project's orchestrator, transferring the role from its previous holder |
| `orchestrator clear <agent>` | Report an agent stepping down; leaves any successor intact |
| `rename <agent> <name>` | Name an agent: one word, unique. `self` requires a known caller |
| `focus <agent>` | Show the agent on your screen |
| `cycle next\|previous --client CLIENT` | Direct key binding: focus the adjacent agent in global sidebar order for the exact invoking tmux client |
| `kill <agent>` | Close the agent's pane |
| `background "<prompt>"` | Run the background agent from `o` → Configure once with the prompt and print its answer, for your own scripts and hooks (using the same small model as naming and cleanup), not to delegate work; use `spawn` for an interactive agent. Fails when no background agent is chosen, and after 60 seconds |
| `quota [--json]` | Read how much of each plan is left, fresh, through the daemon. `--json` adds each group's remaining percent, limiting window and runway, and each window's pace |
| `spawn claude\|codex\|pi\|opencode\|agy\|grok\|fx\|devin ["<task>"] [--in pane\|window\|session] [--session SESSION] [--workspace W] [--cwd DIR] [--name NAME] [--parent NAME] [--wait] [--timeout S] [-- AGENT_ARGS...]` | Start an agent. Arguments after `--` go to the agent CLI (fx accepts `-m` as shorthand for `--model`). `--in pane` (default) splits the caller's pane; `--session` selects an existing project with `--in window`, or names a new one with `--in session`, which joins the caller's workspace or `--workspace` |
| `task start <name> [--cwd DIR] -- <command>...` | Start a long-running command in the background, or reuse the running task of that name and command. Different work under a taken name fails |
| `task list [--json]` | Background tasks: state (`running` or `exited <code>`), listening ports, cwd, starter, age and command |
| `task read <name> [--lines N]` | The task's screen, plus N lines of scrollback |
| `task restart <name>` | Run the task's command again in its window |
| `task stop <name>` | End the task; it leaves the list |
| `recent [--json] [--project PROJECT] [--search WORDS]` | List or search recently closed conversations across workspaces |
| `forget ID` | Remove one closed conversation from Agent Plane history |
| `revive <id>` | Resume a conversation from `recent` in its original project and folder |
| `restore [--tasks\|--no-tasks\|--discard]` | Agents from before tmux restarted: list them (no flag), bring them back with or without the tasks that were running, or forget them |
| `toggle-sidebar <window>` | What the sidebar key does, from a window (a window or pane id) |
| `follow-sidebar <window>` | Add the sidebar to a window while it is open. The plugin runs it when a window is created |
| `sidebar` | The sidebar's agent list, run in the sidebar pane |
| `ui --client <client-name>` | The fuzzy agent picker popup (the plugin supplies the client) |
| `daemon start` | Start the detached watcher; the plugin runs this automatically |
| `daemon restart` | Gracefully restart the watcher using the current binary |
| `daemon stop` | Gracefully stop the watcher |

`<agent>` is an agent's name, tmux pane id, or `self` when the caller can be identified. An agent is `<kind>-<pane number>` (`claude-154`) until it is named with `spawn --name`, `rename`, or `r` in the sidebar. The name is stored on the agent's tmux pane. `read` and `keys` also take any pane id, so an agent stuck on a prompt before it starts can still be answered.

Read a blocked question before replying: `tmux-agent-plane read reviewer`, then `tmux-agent-plane send reviewer --answer "Use the existing naming convention"` when the user's instructions make that answer clear. Use `keys` for menus and permissions. Check `list` before status or escalation messages; defer them or report through an available lead if the target is blocked. Status and escalation messages must never use `--answer`, and a refusal must never automatically retry with that flag.

## How it works

- **Claude Code** keeps `~/.claude/sessions/<pid>.json` for each running session, with its tmux pane and a `status`: `busy`, `waiting` (with `waitingFor`, such as `input needed`), `idle`, or `shell` (the turn is over and a background shell runs on).
- **Codex** sets the terminal title: a braille spinner in front while a turn runs, `[ ! ] Action Required` while an approval or question waits. A pane is a Codex agent when exactly one top-level `codex` process runs under it, and no Claude Code process sits above it.
- **Antigravity** publishes its active conversation through the process's open presence file. Live SQLite current-turn steps identify generation and tool execution even when summaries say idle; outstanding planner tool calls keep the turn working between tools and the next response. Summaries also track background tasks. Pending interactions take priority and distinguish permission and question waits. The reader includes SQLite so it reads active WAL data correctly.
- **Pi** publishes PID, pane, native session, live activity, UI prompts, and completed-turn counts through the opt-in extension in `extensions/pi/`.
- **OpenCode** publishes its active TUI session and native status, permission and question snapshots through the opt-in TUI publisher plugin in `extensions/opencode/`. Its default TUI has no external HTTP listener.
- **Grok Build** uses the official leader roster's `working`, `needs_input` and `idle` states. Native active-session records tie each local resident session to its live TUI process. The blinking terminal title is not used for state.
- **fx** lists its open conversations with `fx sessions --live --all --json`: session id, title, `working` or `idle`, and the process that holds each one. The daemon runs it only while an `fx` process runs under a pane, and joins each conversation to its pane through that process. One fx running several `--instances` is one agent, shown by its busiest, most recently updated conversation. fx reports a permission prompt or question as `working`, so fx agents never show `blocked`.
- **Devin** locks each open session in `~/.local/share/devin/cli/session_locks/` (under `$XDG_DATA_HOME` when set) with the process that holds it, which ties the session to its pane. The last message of the main conversation in `sessions.db` gives the state: a finished or stopped turn is `idle`, and an unanswered question or plan is `blocked`. Subagents' conversations are left out.
- **The daemon** scans all enabled kinds once a second for every pane on the tmux server. It marks a turn that ends off screen as `done` until the pane is on screen, writes the index to `~/.local/state/tmux-agent-plane/agents.json` along with each window's active pane, the sidebar row order and the last agent used, sets the `@agent_plane_status` tmux option, and sends notifications. It also keeps hidden windows at the size they will be shown at, so moving between agents resizes nothing: about two seconds after your terminal changes size, each hidden window gets one resize to its final layout, and tmux's global `default-size` follows so new windows start right. Agents redraw once per size change, off screen; idle, this runs nothing. Windows on screen, zoomed windows and any `window-size` other than tmux's default `latest` are left alone, as is everything while attached clients show different sizes. It runs detached from tmux jobs, exits with the tmux server, and starting it again keeps the existing watcher. Lifecycle and daemon errors are appended to `daemon.log` alongside the index (`$XDG_STATE_HOME/tmux-agent-plane/daemon.log` when set).
- **Workspaces** are a tmux user option on each session. The daemon gives every new session one, sets each session's own `@agent_plane_status`, and publishes each agent's, window's and task's workspace in the index, which the sidebar, picker and agent keys filter by.
- **Background tasks** are panes in the `agent-plane-tasks` session whose tmux pane options hold the task's name, folder, command, starter and start time, with `remain-on-exit` so a finished task keeps its exit status. The daemon adds them to the index each second, never as agents, with their listening ports from `lsof` on each task's process tree at most every five seconds.
- **The CLI, the sidebars and the agent list** read the index. They fail with a clear error when the daemon is not running.
- **`send`** pastes with bracketed paste, then presses Enter, so a multi-line prompt arrives as one message.

## Notes

- Pi and OpenCode are opt-in. Without their publisher status files, those kinds remain untracked and require no setup. A live opted-in publisher with malformed, unknown or stale status fails loudly; dead process files are ignored.
- Pi and OpenCode publish durable completion counters, so waits observe turns that finish between daemon polls. Claude Code, Codex, agy, Grok, fx and Devin are sampled: a turn entirely between polls can be missed by `send --wait` or `spawn --wait`.
- Codex tool shells may inherit a stale `TMUX_PANE` from a shared app-server. `list` works and marks no caller; `spawn --in window` and `--in session` work without a parent. Optional `--parent <its name>` records a known parent; omitting it explicitly creates an independent agent. Thread IDs and server process ancestry do not establish a thread-to-pane association; agents must never ask the user to confirm their identity merely to delegate. Self references, inherited-pane targets and `spawn --in pane` fail with a clear error. Use explicit agent names and window/session spawning.

- Antigravity appears after its first message and native folder trust acceptance. Named projects (including resumed/forked projects) and `--settings` overlays excluding the cwd from `trustedWorkspaces` stay untracked because live trust cannot be proven.
- Devin does not record permission prompts, so an agent waiting on one shows `working`. Questions and plan approvals show `blocked`. A Devin agent appears once its folder is trusted. Devin sessions run by the background daemon (`--process-model daemon`) and cloud sessions (`--cloud`) stay untracked: nothing ties them to a pane.
- A Claude Code session is detected once it writes its session file, after the folder trust prompt. When `spawn` reports that an agent did not start, read its pane and answer the prompt with `keys`.
- Codex detection relies on its default terminal title. A `tui.terminal_title` setting that drops the activity spinner hides the `working` state.
- An unknown, malformed or stale live state withdraws the affected kind or agent from the index. Other kinds keep tracking; the status bar shows the fault and `daemon.log` records its full reason and recovery. Errors reading the process/pane snapshot or writing the index/log stop the watcher.
- After upgrading, run `tmux-agent-plane daemon restart`. This stops the managed watcher through its private control socket, waits for its index lock to release, then starts the current binary. `daemon stop` stops it without a replacement. Startup failures and SIGTERM exits are recorded in `~/.local/state/tmux-agent-plane/daemon.log` (under `$XDG_STATE_HOME` when set).
- Only the default tmux server is watched.

## Screen flicker in Ghostty

Ghostty supports synchronized output, which lets tmux finish a redraw before the
terminal displays it. Without it, pane and window changes can expose partially
redrawn frames, including sidebar navigation. See
[Ghostty's explanation](https://ghostty.org/docs/help/synchronized-output).

Check the attached clients with:

```sh
tmux list-clients -F '#{client_termname}: #{client_termtype}: #{client_termfeatures}'
```

If Ghostty uses `xterm-256color` and its features lack `sync`, add this to your
`tmux.conf` **only if every client using that TERM supports synchronized output**:

```tmux
set -as terminal-features ',xterm-256color:sync'
```

Reload your configuration, then detach and reattach the client. On tmux 3.7c,
changing this option or running `refresh-client` does not update the attached
client's features. Confirm `sync` appears in the command above. This requires
neither a daemon restart nor reopening sidebars.

The plugin leaves terminal capabilities to tmux: `terminal-features` matches TERM,
not the terminal's reported `client_termtype`, and a Ghostty client may share TERM
with a terminal lacking this feature. Automatically adding the option after
recognizing Ghostty would also affect those other clients on their next attach.

Repeat pane changes and sidebar navigation with the same window size.
If flicker persists with `sync` active, temporarily disable custom Ghostty shaders
and repeat to distinguish terminal rendering effects from application redraws.

## Credits

Thank you to:

- [Kun Chen](https://github.com/kunchenguid), whose [quota-axi](https://github.com/kunchenguid/quota-axi) inspired the quota integration.
- The [T3 Code](https://github.com/pingdotgg/t3code) team, whose work inspired keeping background tasks separate from agents and letting stopped tasks be restarted.

## Changelog

See [CHANGELOG.md](CHANGELOG.md). Releases are tagged `vX.Y.Z`.

## License

[GPLv3](LICENSE). You can use, modify and share this code, and any version you distribute must also be released under GPLv3.

<p align="center">
  <a href="https://zazencodes.com/?utm_source=github&utm_medium=referral&utm_campaign=tmux-agent-plane">
    <img
      src="docs/assets/zazencodes-banner.png"
      alt="ZazenCodes — Engineering for the Agentic Era"
      width="100%"
    >
  </a>
  <br>
  Created by <a href="https://zazencodes.com/">ZazenCodes</a>
</p>
