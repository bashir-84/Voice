# VoiceClip project instructions

This is an independent private derivative of VoxaLocal. The user's explicit instructions override upstream publishing instructions.

- The user authorized source pushes and Windows build/test workflows in bashir-84/Voice. Do not write to the upstream VoxaLocal repository or publish releases without further instruction.
- Keep local inference, manual Persian/English selection, live transcripts, automatic copy, and optional Paste.
- User authorized optional online actions: disabled at startup, explicit buttons only, no automatic uploads or update requests. The global dictation path must remain local and self-contained.
- Delivery must include an offline Windows installer with both models and offline WebView2 runtime; no language runtime or model download at install/first launch. Offer a fully self-contained folder only if total size is at most 50 MB.
- Preserve upstream license texts, notices, and provenance.
- Use app-local storage under the VoiceClip identifier.
- Run npm run build and cargo test --locked --manifest-path src-tauri/Cargo.toml when prerequisites are available.
- Do not claim a Windows build, microphone test, or offline runtime test passed unless it actually ran.
- Record blockers in BUILD_STATUS.md.

Before changing any project file, read [the VoiceClip release protocol](docs/RELEASE-PROTOCOL.md). The owner's latest instruction requires explicit approval for GitHub publication or source pushes. The owner handles synchronization manually.
