# `termi-colab`

A zero-browser Rust Terminal User Interface (`ratatui`) for turning Google Colab into a customizable remote GPU workstation with live hardware/billing telemetry, TOML-driven workflows, and guarded OpenAI-compatible LLM agent streaming.

## Features

- **Style:** Translucent terminal canvas with rounded borders, a sunset-gradient `TERMI-COLAB` launch splash screen, a 1-line powerline statusbar, 6 customizable theme accent presets (default `#1793D1` cyan), and `j`/`k`/`g`/`G`/`/`/`q` navigation.
- **Persistent Telemetry Top Bar & `[F4] Metrics`:** Live Compute Unit (CU) balance, burn rate (`CU/hr`), estimated remaining runtime, GPU utilization/VRAM/temperature/power (`nvidia-smi`), VM RAM/CPU load, and orphan session detection across your account.
- **`[F1] Workstation`:** Provision and switch between `CPU`, `T4` (16 GB), `L4` (24 GB), `A100` (80 GB), and `G4` Blackwell (96 GB) with optional `--high-mem`; execute `.py`/`.sh` scripts; open interactive `colab ssh`; mount Google Drive; upload/download files; and forward ports (`8000`, `11434`, `8888`, `6006`, or custom) strictly over `127.0.0.1`.
- **`[F2] Custom Workflows`:** Generic TOML-driven workflow runner loading presets from `./workspaces/` or `~/.config/colab-tui/workspaces/`, plus an in-TUI `[a]` creator (`id|gpu|local_script|auto_stop y/n`), live JSONL progress telemetry, and optional automatic `colab stop` on completion.
- **`[F3] Custom LLM Agents`:** Generic OpenAI-compatible SSE streaming client where you can create your own agents directly in-TUI (`[a]`) from any `.md`/`.txt` instruction document (`id|doc_path_or_prompt|approval y/n`), with configurable turn budgets, structured JSON validation, `<external_data>` XML delimiters, and a `[y]/[n]` manual-approval modal.
- **`[F5] Settings & Google Auth`:** Interactive one-keystroke Google OAuth login (`[l]`), `google-colab-cli` installer (`[I]`), and persistent theme/GPU/idle-timeout preferences saved to `~/.config/colab-tui/config.toml` (`[w]`).
- **Compute-Unit Protection:** Configurable idle auto-shutdown watchdog (default 15 minutes) plus guaranteed `colab stop` on `q`, `Ctrl+C`, panic hook, or workflow completion.

## Prerequisites & Installation

1. **Rust toolchain (`1.85+` / Edition `2024`):**

   ```bash
   cargo --version
   ```

2. **Google Colab CLI (`google-colab-cli`):**

   ```bash
   uv tool install google-colab-cli
   colab usage
   ```

3. **Install on Windows (Clickable Shortcut + `PATH` + Uninstaller):**

   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts/install.ps1
   ```

   This builds the optimized release binary, installs `colab-tui.exe` to `%LOCALAPPDATA%\Programs\colab-tui\`, adds it to your User `PATH`, creates clickable **Desktop** and **Start Menu** shortcuts (launching inside Windows Terminal if installed), initializes `~/.config/colab-tui/config.toml`, and registers an entry in Windows **Installed Apps**.

   To uninstall cleanly:

   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts/uninstall.ps1
   ```

4. **Build & Run Manually:**

   ```bash
   cargo build --release
   cargo run --release
   ```

## Customization

1. **Global Config (`colab-tui.toml`):** Copy [colab-tui.example.toml](colab-tui.example.toml) to `colab-tui.toml` in your working directory to customize `theme_accent`, `default_gpu`, `high_mem`, `idle_timeout_mins`, `default_port_forwards`, `workspace_dirs`, `allowed_https_hosts`, and `colab_bin`.
2. **Custom `[F2]` Workflows:** Copy [examples/workflow.example.toml](examples/workflow.example.toml) into `./workspaces/<name>/workflow.toml`.
3. **Custom `[F3]` LLM Agents:** Copy [examples/agents.example.toml](examples/agents.example.toml) into `./workspaces/agents/<name>.toml`.

## Keybindings

| Scope | Key | Action |
| :--- | :--- | :--- |
| Global | `F1`–`F5` / `1`–`5` / `Tab` | Switch views (`Workstation`, `Workflows`, `Agents`, `Metrics`, `Settings`) |
| Global | `r` | Refresh `colab usage`, `sessions`, GPU & VM telemetry |
| Global | `/` | Filter live logs (`Esc` to cancel) |
| Global | `q` / `Ctrl+C` | Close SSH tunnels, stop active Colab session, and quit |
| `[F1]` | `j` / `k`, `h` | Select GPU tier, toggle `--high-mem` |
| `[F1]` | `p` / `x` | Provision selected GPU / Stop active session |
| `[F1]` | `s` / `m` | Open interactive `colab ssh` / Mount Google Drive (`/content/drive`) |
| `[F1]` | `e` / `u` / `d` | Run local `.py`/`.sh` / Upload file / Download file |
| `[F1]` | `f` / `t` | Toggle default port forward / Forward custom `127.0.0.1:<port>` |
| `[F2]` | `j` / `k`, `n` / `N`, `h` / `l` | Select workflow, switch parameter group, cycle option value |
| `[F2]` | `a` / `Enter` / `x` | Add custom workflow / Launch workflow / Stop active session |
| `[F3]` | `a` / `D` / `i` / `b` | Add agent from `.md`/`.txt` doc / Delete custom agent / Prompt / Burst GPU |
| `[F3]` | `y` / `n` | Approve or reject pending outgoing action |
| `[F4]` | `j` / `k`, `K` | Select session, kill selected orphan session |
| `[F5]` | `j` / `k`, `Left` / `Right` | Select setting, cycle theme accent / GPU / high-mem / idle timeout |
| `[F5]` | `l` / `I` / `w` | Google OAuth Login / Install `google-colab-cli` / Save config |

## Security & Compute-Unit Guarantees

- **Zero Shell Interpolation:** All `colab` and `ssh` commands execute with strict argument arrays (`tokio::process::Command::args([...])`) and validated session names/paths.
- **Loopback-Only Tunnels:** SSH port forwards bind strictly to `127.0.0.1` with `kill_on_drop(true)`.
- **SSRF & Secret Hygiene:** Plain `http://` is restricted to loopback hosts; HTTPS requires explicit `allowed_https_hosts`; tokens (`GITHUB_TOKEN`, OAuth, `Bearer`) are loaded from env vars and redacted in `tracing` logs.

## Development Gates

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --locked
cargo audit
cargo deny check
```
