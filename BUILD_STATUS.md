# VoiceClip verification status

Date: 2026-12-09.
Repository: https://github.com/bashir-84/Voice (user-authorized destination).

## Verified in the current Linux build environment

- Source restored from the saved VoiceClip 0.1.0 snapshot.
- Node dependencies installed successfully.
- TypeScript checking and Vite production build passed.
- Both pinned model binaries downloaded and passed exact size, Git blob hash, and gzip verification.
- Four model-preparation integrity tests passed.
- Fixed an upstream TinyASR test that called pack_act with a removed fifth parameter.
- TinyASR: 14 unit tests and one documentation test passed.
- Removed inherited Gemini, updater, wake-word, Opus, and file-transcription modules from the compiled backend; their source and legacy tests remain for provenance.
- Three frontend event integration tests passed using the official Tauri IPC mock: live/provisional/final text, stale-session filtering, manual language locking, edited-text copy, and cancellation.
- Added a native Windows Unicode clipboard test; execution is delegated to the Windows runner.

## Windows verification

A Windows runner is required to validate the application backend, clipboard API, installer, and target-app Paste behavior. GitHub Actions will run the backend tests and build an NSIS installer. Microphone accuracy, global hotkey interaction, actual Paste, and disconnected-network startup still need an interactive Windows acceptance test.

The local Linux host cannot run the Windows native UI. A Linux backend attempt was blocked by missing GTK system libraries; a Windows cross-check was blocked by the missing MinGW compiler. These are not reported as passing checks.

No release is automatically published. Build artifacts are retained by the Windows build and tests workflow.

## Added after the initial GitHub build

- User requested optional online features while retaining complete offline first-launch behavior. Added a separate disabled-by-default online panel and guarded backend commands. New code uses a small TLS HTTP dependency only for explicit actions; inherited automatic online behavior remains excluded.
- Optional online preview/apply/undo and no-automatic-request behavior passed a mocked IPC integration test.
- Real local engine smoke test with FFmpeg Flite synthesized English speech produced: "Hello, this is a locals peach recognition test." This demonstrates inference, not benchmark accuracy or Persian microphone verification.
- User's offline installer requirement is recorded in PACKAGING.md and AGENTS.md. WebView2 uses offlineInstaller and Visual C runtime static linking is explicit.
- Gemini transport and model metadata/hash parsing have unit tests; real Gemini requests are untested without a user API key.

## Final installer checks

- Added a Windows runner smoke test that silently installs the produced NSIS package, launches the installed executable, verifies it stays running and unpacks both bundled models, then terminates only its own test process.
- Unavailable global hotkeys now leave the application usable and allow choosing another binding in Settings.
- Exact results and artifact size are recorded after the Windows workflow completes.
