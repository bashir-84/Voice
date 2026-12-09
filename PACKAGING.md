# Required Windows delivery

Recorded user requirement: 2026-12-09.

- Simple, single installer for Windows x64.
- Include compiled application, Persian/English TinyASR model, Silero VAD, and WebView2 offline installer.
- No Python, Rust, Node.js, compiler, model download, or internet connection is required to install and use local dictation from the first launch.
- Tauri webviewInstallMode is offlineInstaller, not a network bootstrapper.
- Tauri build statically links the Visual C runtime through static_vcruntime.
- If a genuinely self-contained portable folder is at most 50 MB, additionally offer that folder. Otherwise prefer the integrated installer. The WebView2 offline runtime alone is expected to exceed that threshold; report measured final installer size.
- Online model/application update checks and cloud text/audio actions are opt-in and not prerequisites.
- Acceptance: copy installer to a clean Windows machine, disconnect the network, install, launch, and dictate in both languages.
