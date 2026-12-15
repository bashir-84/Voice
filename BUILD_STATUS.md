# VoiceClip verification status

2026-12-10: Frontend build passed after the capsule palette update. All 13 Rust library tests passed. The full suite stopped in `audio_test` with Windows `STATUS_INVALID_HANDLE`. Live microphone behavior and the capsule appearance in the desktop app remain unverified.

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

## Local Windows development preparation — 2026-12-09
- Independent VoiceClip-dev checkout at 2d4e8e1704167f2fa2c773b24ad0b62b59bc3d5c.
- npm ci, frontend production build, and pinned model preparation passed locally.
- Start-Development.cmd and Setup-Rust.cmd added; no system PATH mutation.
- Blocker: stable Rust toolchain download from static.rust-lang.org fails TLS handshake with both default rustup and curl backends. rustup proxy hardlink creation was also denied; setup script uses executable copies after successful toolchain installation.
- Full native dev launch, cargo tests, and local microphone test not run. Existing MSVC/SDK detected, final compatibility unverified.

Local shortcut preview build: frontend compiled, Rust library and shortcut state tests passed. Windows audio and Clipboard integration tests failed in the local runner. Interactive relaunch blocked by a running Vite server on port 5173 and a locked target/debug/voiceclip.exe.

## Offline MP3 and in-editor review
- Frontend production build and Rust library tests passed. The text-rule smoke check covered the Persian contextual rule, a valid use of the same word, and a URL that must remain unchanged.
- MP3 uses the bundled Windows WebView decoder and existing local speech engine, with a 12 MiB input and five-minute duration limit. Interactive end-to-end MP3 decoding and recognition in WebView2 have not been verified.
- Full Rust suite still fails audio_test (STATUS_INVALID_HANDLE) and windows_delivery_test (Could not write clipboard) in the local runner.
- The review rules cover a limited set of examples. Broad dictionary coverage, contextual detection beyond these rules, and the opt-in rolling microphone buffer are pending.

Audio import retry: frontend build and seven Rust library tests passed, including invalid input followed by a valid request. The new browser retry test could not launch its Vite server in the local runner (EACCES on loopback ports 5173 and 5188). End-to-end WebView2 retry remains unverified.

## Local review - 2026-12-09
- Frontend production build passed; the 11 Rust library tests and the model, shortcut, storage, ASR enhancement and session-deduplication tests passed.
- The full Rust suite did not pass: audio_test exited with STATUS_INVALID_HANDLE, and windows_delivery_test could not write the clipboard. The cause has not been established.
- Playwright UI tests could not start their local web server (EACCES on 127.0.0.1:5173).
- The active desktop application was recording and contained user text during inspection, so recording, copy/paste, file import and visual interaction were not interrupted or claimed as tested.

## Local recent recordings
- Frontend production build and 12 Rust library tests passed, including reopening an unfinished recording and retaining its audio and recovered text.
- The full suite still encounters STATUS_INVALID_HANDLE in audio_test and a clipboard write error in windows_delivery_test. Playwright could not bind its loopback server.
- The local VoiceClip database contained zero previous transcripts and its data folder contained no recording archive. Native playback, microphone recording, and UI interaction with the new build remain unverified.

## Windows update package - 2026-12-10
- Release executable built successfully with the offline Persian/English and VAD models.
- Tauri NSIS packaging was blocked by Windows error 623 in `makensis.exe`; WiX linking was blocked because Windows Installer Service was unavailable in the build environment.
- A single-file x64 updater was built as `VoiceClip-0.2.1-Update-x64.exe` (40.94 MiB). It detects the existing install, refuses to update a running instance, backs up the previous executable, replaces the executable and both models, preserves application data, and relaunches VoiceClip.
- The updater was exercised against an isolated mock installation. The resulting executable and both models matched the release payload byte-for-byte, the backup was present, and the installed application stayed running during a six-second launch smoke test.
- The updater was not run against the user's real VoiceClip installation. It is unsigned, so Windows SmartScreen may require choosing More info / Run anyway.

### Audio file editor and history

- Frontend production build passed. All 31 Rust tests passed on Windows with the local toolchain.
- The targeted Playwright flow passed using the installed Chrome, including corrupt input, retry, cancellation, editing, export command arguments and history after reload.
- Native recognition of a real imported speech file and the Windows Save dialog have not been verified end to end.

### Live dictation corrections and spoken language preferences

- Frontend build, 16 Rust library tests, and three targeted Playwright tests passed.
- The full Rust suite could not replace target/debug/voiceclip.exe because the running Windows development app held it open.
- Real microphone recognition of spoken language commands has not been verified end to end.

### Optional speech models

- Frontend production build passed. Rust library suite passed (16 tests), and the separate downloaded Shenava Rizeh v1.5 smoke test passed. The smoke test imports into isolated application storage, rejects duplicate imports, loads both Persian and English, runs a short silent inference, and switches back with the default file intact.
- The unrestricted-target Rust test command was blocked by the open Windows development executable holding target/debug/voiceclip.exe. The settings flow in a freshly restarted desktop window and transcription accuracy on spoken samples remain unverified.

### Spoken language preference during a pause

- Frontend build and 17 Rust library tests passed. The new regression covers switching to EN and back to FA from a paused preview before a final commit.
- Tauri rebuilt and launched the development executable with the selected local model. A separate live microphone check of both spoken commands was not verified while the open app was recording.

### Strict and preferred spoken language switching

- Frontend build and the two targeted UI tests passed. The full Rust suite passed before the final decoder adjustment, then 19 library tests passed on the final source.
- Repeating the full suite on the final source was blocked by the open Windows development executable. Switching both ways with live microphone speech in locked mode remains unverified.

### Settings contrast

- Frontend build passed. A Chrome check measured 41 visible text and control colors across Settings, including expanded Online tools, with a minimum contrast ratio of 12.06:1.
- The full Rust test run could not replace the open Windows development executable.

### VoiceClip 1.0.0 stable release candidate

- Built the signed Windows x64 NSIS offline installer (348.70 MiB). Generated installer recipe embeds the executable, offline WebView2 installer, TinyASR en-fa, Silero VAD, and Shenava Rizeh v1.6.
- Built latest.json, SHA256SUMS.txt, and the initial SOURCE-CHANGES.txt baseline. Independently verified the installer signature against the public key in the app and rejected a modified installer.
- Frontend production build, Cargo check, 19 Rust library tests, and the Chrome test for opt-in startup checks and the Settings update indicator passed.
- A disconnected fresh install, upgrade from the old custom installer, and real signed in-app upgrade have not been exercised on an isolated Windows profile. GitHub public Releases returned no published releases. No noninteractive GitHub credential was available for publishing. No tag, release, or source was pushed.

### Stable update channel smoke check

- The public GitHub Releases API returned no releases for bashir-84/Voice. The latest release and latest.json both returned HTTP 404.
- The targeted Playwright test passed with a simulated 1.0.1 response, verifying manual checks, the settings indicator, and opt-in startup checks.
- A local HTTP manifest smoke harness compiled against the native Tauri updater. Windows stopped the test executable before execution with STATUS_ENTRYPOINT_NOT_FOUND (0xc0000139). A native update check and signed installation between published builds remain unverified.

### Preview settings, shortcut capture, appearance and history

- The Windows preview loaded with the separate com.voiceclip.preview profile and Vite on port 5187. Opened the new compact Settings and Quick Dictation card in the Windows preview.
- Frontend build, eight Playwright tests and sixteen Rust library tests passed. Playwright covered simulated shortcut conflicts, cross-window theme changes, the history limit and grouped recording and meeting removal.
- The full Rust suite could not replace the running preview executable. Global shortcut conflict handling and deletion against real history were not exercised end to end on Windows.
