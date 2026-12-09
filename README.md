# VoiceClip v0.2.1

An independent Windows dictation derivative of [VoxaLocal](https://github.com/amirrezamortazavifard/VoxaLocal), based on upstream commit `e7a7268b8b732698f833b5a000703956137f8794`.

## Development status

Source is maintained at https://github.com/bashir-84/Voice. The Windows build and tests workflow produces an installer artifact on pushes to main. See BUILD_STATUS.md for verified test results and outstanding interactive acceptance checks.

## Behavior

- Press Ctrl+Shift+Space in an external Windows application to start recording; press again to finish.
- Select Persian or English manually. Language changes are blocked during recording.
- A floating window displays provisional words; finalized words replace provisional words.
- Final text is copied by the native backend after recognition has finished.
- Optional automatic Paste restores the captured external target, waits for modifier release, verifies focus, and sends Ctrl+V. A failed Paste keeps the transcript copied and reports an error.
- The main window has local model import, microphone selection, shortcut settings, and the automatic Paste toggle.
- Closing the main window hides it; the tray menu restores it or exits the process.
- Audio is processed locally by TinyASR. Networking is disabled at startup. The separate optional online panel supports manual app/model update checks, verified model downloads, and Gemini text editing/audio-file transcription. No background update request or automatic audio upload runs. No audio or transcript history is saved by the VoiceClip UI.
- User settings/models are isolated under `%LOCALAPPDATA%\\com.voiceclip.desktop\\`. No API key is required.
- The system font stack is local. No remote font or analytics requests are made.

## Build on Windows x64

Prerequisites: Node.js 22+; Python 3.11+; stable Rust with MSVC target (Rust 1.85+ is needed for the vendored engine's 2024 edition); Visual Studio C++ Build Tools, Windows SDK, CMake, and WebView2 Runtime. Inherited online, file-transcription, and wake-word source is retained for provenance but excluded from the compiled VoiceClip backend. Their native dependencies are not needed.

From a connected development computer:

```powershell
python scripts/prepare_models.py
npm run build:windows
```

The preparation script fetches only the two pinned upstream model files and verifies their Git blob hashes and gzip streams. It is an explicit build-time operation, never run by the application. The installer bundles both models and the WebView2 offline installer, so installation, first launch, and local recognition work offline. No Python, Rust, Node.js or model download is required on the user’s computer. See PACKAGING.md for the required delivery contract, including the 50 MB portable-folder threshold.

The build script checks prerequisites and model integrity, installs locked Node dependencies, builds the frontend, runs Rust tests, and creates the NSIS installer. It never pushes or publishes anything. Output: `src-tauri/target/release/bundle/nsis/`; executable: `src-tauri/target/release/voiceclip.exe`.

For development, after prerequisites and models are ready:

```powershell
npm ci
npm run tauri -- dev
```

## Acceptance testing still required

1. Install on Windows and disconnect the network before first launch.
2. Dictate a Persian sentence and an English sentence with the language selected manually. Confirm live words and final punctuation.
3. With auto Paste off, stop from Notepad and verify the Clipboard exactly matches the final text.
4. With auto Paste on, repeat in Notepad, a browser input, and a document editor; verify one Paste per session.
5. Cancel a recording and confirm Clipboard and target text remain unchanged.
6. Close the target while recording, keep modifier keys held, and test a target running elevated; verify errors preserve copied text and do not paste into another window.
7. Test a missing microphone, microphone disconnection, unavailable model, and a conflicting hotkey.
8. Change settings, restart, and verify language/hotkey/Paste persistence. Verify main-window close keeps the hotkey alive and tray Quit releases it.
9. Monitor process network traffic during startup/recording/stop. No external traffic is expected.
10. Check long recordings, mixed Persian/Latin punctuation, and very quiet audio. Real-time speed and recognition quality have not been measured.

## Provenance and license

VoxaLocal and vendored TinyASR license texts/notices are retained. The vendored TinyASR engine declares GPL-3.0-or-later. This is an independent derivative maintained in the user-authorized bashir-84/Voice repository, not an upstream contribution. Any later distribution must retain applicable licenses and notices.

## Optional online actions

Online features start disabled on every launch and are never required for local dictation. Enable the optional panel only when you want to check app/model updates or send selected text/audio to Gemini. The Gemini key is held only in process memory, is not saved to SQLite or files, and is cleared from the active session when disabled. Cloud results are previewed before replacing local text; errors preserve the original. Service charges and provider data terms may apply. Cloud calls use the Interactions API with store=false. No paid/live cloud request has been tested without the user's API key.

Model downloads are size/hash checked and parsed before installation. They use a separate filename, preserve the bundled fallback, and activate after a restart. App update checks show a release link; they do not automatically download or execute an installer.

API references reviewed: https://aistudio.google.com/docs/audio and https://aistudio.google.com/api-reference/interactions-api/create-interaction.
