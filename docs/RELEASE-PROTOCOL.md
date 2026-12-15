# VoiceClip release protocol

Read this file and the root AGENTS.md before changing VoiceClip. This is the repository's release handbook and publication record. Keep it with the source so any agent can use it without chat history.

## Prompt for any agent

> Before editing VoiceClip, read AGENTS.md and docs/RELEASE-PROTOCOL.md. Check Git status and preserve existing local work. For a release, verify the current version files and the actual GitHub Releases page or authenticated API. Report the local version, latest verified published version, and any mismatch. Ordinary development does not bump the version. Prepare a release only when requested. Publishing a tag, pushing source, or uploading a release requires the owner's explicit authorization for that operation. After a successful publication, verify the release and record it in this file. The owner syncs the repository manually.

## Current release record

| State | Version | Evidence |
| --- | --- | --- |
| Local source when this guide was written | 0.2.1 | package.json, src-tauri/tauri.conf.json and src-tauri/Cargo.toml |
| Local upgrade package previously built | 0.2.1 | BUILD_STATUS.md records VoiceClip-0.2.1-Update-x64.exe |
| Latest GitHub publication | 1.0.1 | The public GitHub Releases API and live updater manifest both report 1.0.1. |

A build, a draft release, a Git tag, and a published release are separate milestones. Only mark a version published after checking the actual published GitHub Release. If access is unavailable, state that explicitly and keep the last verified entry.

## Choosing a version

- Group changes into releases when they are ready. Fixes within an existing feature use a patch bump, new backward-compatible features use a minor bump, and incompatible changes use a major bump. During 0.x, choose and document any breaking change explicitly before preparing the release.
- On release preparation, align package.json, package-lock.json (root package entries), src-tauri/tauri.conf.json, src-tauri/Cargo.toml, and the VoiceClip entry in src-tauri/Cargo.lock. Inspect Windows installer scripts and packaging metadata for embedded version strings. Use the same version for the tag (vX.Y.Z), artifact names where applicable, and updater manifest.
- Compare the proposed number with the latest published release before packaging. Preserve previously published assets and numbers. Fix a published release with a new version.
- Changes to code or documentation alone stay at the current development version until a release is requested.

## Preparing and publishing

1. Inspect local Git state and the latest published release in the designated distribution repository. Compare the release tag or commit with the checkout before preparing a build. If the records disagree, report the difference and resolve it with the owner during manual sync.
2. Agree on the version and release notes. Validate the frontend and Rust using the commands in AGENTS.md. Build the Windows installer and verify an offline fresh install and an upgrade from the previous supported version. Verify settings, local models, recordings, and history survive the upgrade. Record what actually ran and any blockers in BUILD_STATUS.md.
3. Use `scripts/build-stable-release.ps1` to build the signed x64 NSIS installer and produce `latest.json`, `SOURCE-CHANGES.txt`, and `SHA256SUMS.txt`. Pass the previous official source tag once one exists. Keep the encrypted signing key and its password outside the repository. Test update detection, download, signature verification, install, and relaunch between two builds. Users can check manually or opt in to a check on startup. They always choose when to download and install. The Windows update installs the signed package as a whole. The source change report records added, changed, and removed files for release review.
4. With the owner's explicit approval, publish the GitHub Release with notes and the verified assets, and mark the approved stable release as latest. Draft releases, prereleases, branch pushes and CI build artifacts stay outside the stable update channel. Verify the published release URL, installer links, and that the live manifest points to the right signed artifact. Publish the release and manifest together.
5. Update the publication record below and the latest-publication row above. Give the owner the release URL and the exact local file or commit to sync manually. At the next release, compare the local record with GitHub again. GitHub is the evidence for what users can download, and the checked-in record describes what was verified.

## Publication log

Add one row per verified publication. Keep the latest entry first. Record the version, publication date, tag or commit, link, and verified assets or upgrade results. Copy the same version and user-facing notes to GitHub Releases.

| Version | Published on | Tag or commit | Release URL | Verified assets and upgrade |
| --- | --- | --- | --- | --- |
| 1.0.1 | 2026-12-12 (Tehran) | `v1.0.1` / `4ec00122660a2431cfa3070fefd6c26da4858536` | [VoiceClip 1.0.1](https://github.com/bashir-84/Voice/releases/tag/v1.0.1) | Verified the public tag, installer, signature, checksum list, and live manifest are present. The owner confirmed VoiceClip 1.0.0 detected, downloaded, and installed 1.0.1 via the in-app updater, and the installed app reported 1.0.1. |
