# VoiceClip project instructions

This is an independent private derivative of VoxaLocal. The user's explicit instructions override upstream publishing instructions.

- The user authorized source pushes and Windows build/test workflows in bashir-84/Voice. Do not write to the upstream VoxaLocal repository or publish releases without further instruction.
- Keep local inference, manual Persian/English selection, live transcripts, automatic copy, and optional Paste.
- Do not expose inherited cloud, updater, remote-model-download, or wake-word IPC commands.
- Preserve upstream license texts, notices, and provenance.
- Use app-local storage under the VoiceClip identifier.
- Run npm run build and cargo test --locked --manifest-path src-tauri/Cargo.toml when prerequisites are available.
- Do not claim a Windows build, microphone test, or offline runtime test passed unless it actually ran.
- Record blockers in BUILD_STATUS.md.
