<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Rusty AI Agent Suite: Run multi-step assistant workflows with local models"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Rusty AI Agent Suite</h1>
<p align="center">
  <a href="https://github.com/rusty-win-tools/AiAgentSuite/actions/workflows/windows.yml"><img src="https://github.com/rusty-win-tools/AiAgentSuite/actions/workflows/windows.yml/badge.svg?branch=main" alt="Windows CI and release"></a>
  <a href="https://github.com/rusty-win-tools/AiAgentSuite/actions/workflows/security.yml"><img src="https://github.com/rusty-win-tools/AiAgentSuite/actions/workflows/security.yml/badge.svg?branch=main" alt="Repository security"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>
<p align="center"><a href="#windows-downloads">Install</a> &middot; <a href="#try-a-workflow">Try a workflow</a> &middot; <a href="#keyboard-shortcuts">Shortcuts</a> &middot; <a href="#build">Build</a> &middot; <a href="https://github.com/rusty-win-tools/AiAgentSuite/blob/main/docs/images/icon.ico?raw=true">Windows icon</a></p>

Build a sequence of text assistants, review exactly which roles and models will run, and keep the useful steps. The editor and saved workflows work offline. Running a step needs a local Ollama chat model.

## Windows downloads

Choose the download that matches **Settings > System > About > System type**. No GitHub account is required.

| Your PC | Installer | Portable |
| --- | --- | --- |
| Intel or AMD (x64) | [Install x64](https://github.com/rusty-win-tools/AiAgentSuite/releases/latest/download/AiAgentSuite-windows-x64.msi) | [x64 ZIP](https://github.com/rusty-win-tools/AiAgentSuite/releases/latest/download/AiAgentSuite-windows-x64.zip) |
| Windows on Arm (ARM64) | [Install ARM64](https://github.com/rusty-win-tools/AiAgentSuite/releases/latest/download/AiAgentSuite-windows-arm64.msi) | [ARM64 ZIP](https://github.com/rusty-win-tools/AiAgentSuite/releases/latest/download/AiAgentSuite-windows-arm64.zip) |

- **Installer:** Close the app before updating. Run the MSI, then open **Rusty AI Agent Suite** from Start. It installs for your account only. Uninstall in **Settings > Apps** without removing your data or portable copies.
- **Portable:** Extract the **entire ZIP** into a new folder and run `AiAgentSuite.exe`. Keep `rusty-aiagentsuite-engine.exe`, the runtime, resources and subfolders together.

Both formats contain the WinUI 3 app, its local Rust engine, .NET and the Windows App SDK.
`AiAgentSuite.exe` alone is not a portable copy. To check the download in PowerShell, run
`Get-FileHash .\AiAgentSuite-windows-x64.msi -Algorithm SHA256`, replacing the filename with your MSI or ZIP.
Compare the hash with the entry in [SHA256SUMS.txt](https://github.com/rusty-win-tools/AiAgentSuite/releases/latest/download/SHA256SUMS.txt) from the same release.

Use Windows 10 or 11 with an OpenGL-capable graphics driver.

For inference, start a trusted installation of Ollama separately with a local GGUF chat model and enough memory to run it. Disable cloud features in Ollama. Agent Suite does not install, start or configure it.

## Try a workflow

1. Choose **Notes to follow-up**, **Outline to polished copy** or **Compare a decision** on **Workbench**. Select a numbered role to inspect its instructions.
2. In **Profiles**, create a role or duplicate one, then edit its name and instructions. A role is shared by all its linked steps. Duplicate it to make independent changes.
3. In **Workflows**, create or duplicate a sequence. Add, remove and reorder steps with the row controls. Each receives the original prompt. Later steps can also receive the immediately preceding output or every earlier output. Duplicating a workflow keeps its profile links.
4. Use **Check models**, then choose a default model. You can override the model per profile. **Save setup** stores the entire library, including offline drafts and model choices. An asterisk means unsaved changes.
5. Enter the task on **Workbench** and select **Review run**. Check the prompt, expanded role instructions, routing and models. Only **Approve & run** starts generation. Edits after approval do not change the active run.
6. **Results** shows elapsed time and completed steps. Select a completed step to read or **Copy output**. **Export transcript** saves the prompt and all completed steps as UTF-8 `.txt`, marking partial runs. Export before replacing a run or closing.

**Stop** ends the pending request and prevents later steps. **Review retry** reuses the approved setup and prior successful outputs, starting at the failed or stopped step. For changed instructions or models, review a new run on Workbench instead. **Review rerun** repeats a completed run from the beginning.

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| Ctrl+S | Save setup, not the prompt or results |
| Ctrl+Enter | Review from Workbench; approval is a separate action |
| Esc | Stop the current request or dismiss an open dialog |
| Ctrl+B | Toggle the sidebar |

## Data, limits and recovery

- Setup is unencrypted JSON in `%LOCALAPPDATA%\Rusty\AiAgentSuite.WinUI\library.json`. Appearance is stored alongside it. Avoid putting secrets into role instructions. If loading fails, the file is protected against replacement. Back it up and move it aside to save a new library, or repair the file and restart.
- No model connection starts at launch. Model checks use only `GET /api/tags` at `127.0.0.1:11434`. Before each approved `POST /api/chat`, the app rechecks the installed model's name, size and digest. Remote/cloud aliases and entries without sufficient local GGUF metadata are hidden. Model requests have no proxy, redirect, download, shell, tool execution or cloud fallback.
- Each chat sends the selected model name, text instructions, prompt and routed results. The app keeps prompts and results in memory unless you copy or export them. Ollama, clipboard history and your chosen destination have their own privacy settings. The app relies on the local service to report its models honestly.
- Up to 64 profiles, 40 workflows and 12 steps per run. Limits: 4,000 characters per role, 8,000 per prompt, 32,000 for the prompt plus routed results. Each step requests up to 1,536 output tokens and waits up to five minutes for a complete reply. Stop disconnects the request; Ollama may take longer to stop computing.
- If there are no models, check the service, local installation and model format, then check again. For incomplete replies, shorten the task or choose a different chat model. Actual context capacity, speed and accuracy depend on the model. Verify generated text before using it.

## App updates

**App updates > Check for updates** compares this copy with the latest stable release on GitHub.
Turn on **Check automatically** for daily checks while the app is open and an in-app notice for each new version.
Checks are optional and off by default. They request only this app's public release address, never upload
your files or install anything. Check preferences and results are saved locally.

## Worksets and offline guide

Open **Worksets** from the sidebar or press **Ctrl+Alt+J**. Search page names,
saved worksets and the built-in guide. Press Enter to open the first matching page.
Choose **Build**, add pages in the order you use them, rearrange the steps and
save a named workset. Reopen it under **Saved** and choose a step to go there.
Press **Ctrl+Alt+J** again to pick up at the next step. A step changes the view;
it never automatically runs a command. Up to 24 worksets are stored locally in
`worksets.txt` alongside appearance settings.

## WinUI 3 and local builds

The Windows downloads use WinUI 3 and a local Rust engine. Settings and
Worksets live in `%LOCALAPPDATA%\Rusty\AiAgentSuite.WinUI`, separate from the classic app.

For a framework-dependent build, use the .NET 10 SDK, Windows App Runtime 2, stable Rust
for MSVC, Visual C++ tools and the Windows SDK:

```powershell
dotnet build .\winui\RustyAiAgentSuite.csproj -c Release -r win-x64 -p:Platform=x64
cargo test --locked --release --manifest-path .\winui\engine\Cargo.toml
```

Open `AiAgentSuite.exe` in the build output. Keep `rusty-aiagentsuite-engine.exe` and
the other output files beside it. Press **Ctrl+Alt+J** for Worksets and help.

For a self-contained build, run `.\release.ps1` from the repository root.
It checks the Rust engine, publishes the WinUI project and verifies the ZIP
under `dist`. The root Cargo project also contains the classic interface.
GitHub Actions builds x64 and ARM64, checks the installers against the ZIPs,
and publishes both formats and checksums only for the PR merge at the tip of `main`.

## Build

Use stable Rust with the MSVC toolchain, Visual Studio C++ build tools and Windows SDK including the resource compiler. Install the Rust target and MSVC libraries for the architecture you need. In PowerShell at the project root:

```powershell
cargo test --locked
.\release.ps1 -Architecture x64
.\release.ps1 -Architecture arm64
```

The release script checks formatting and Clippy, runs native tests (or cross-compiles them), and creates the self-contained WinUI ZIP in `dist`. Tests use synthetic HTTP data and isolated file fixtures, not a running model.

### Build the Windows installer

From the repository root in PowerShell 7.3 or later, with the .NET 10 SDK:

```powershell
.\release.ps1 -Architecture x64
.\installer\build.ps1 -Architecture x64
```

Use `arm64` in both commands for Windows on Arm. The installer script restores WiX 5.0.2
in a temporary folder and checks every installed file against the ZIP before writing
the MSI to `dist`.
