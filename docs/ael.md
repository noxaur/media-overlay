# Using AEL in Media Overlay

AEL answers three questions before an edit. Who owns the file? Which dependencies and signatures matter? Which tests guard the behavior?

## First use

Install the [AEL 0.3.0 release](https://github.com/0xff-ai/ael/releases/tag/v0.3.0) for your platform and check `ael --version`. The spec and agent skills travel with the checkout. AEL regenerates its ignored KCL dependencies locally.

```sh
ael doctor
ael map
ael serve --status
```

To explore visually, run `ael serve` from this checkout and follow its local URL. The default is [localhost on port 5273](http://127.0.0.1:5273). If another worktree owns the port, use `ael serve --port 0`. Use `ael serve --stop` to close this worktree's server. The CLI also works on its own.

For staged checks in a fresh clone, run `ael hook install git-pre-commit`. Git shares this hook across linked worktrees. It skips snapshots where neither HEAD nor the index has a spec. Check with `ael hook status` and remove with `ael hook uninstall git-pre-commit`. Claude Code and Pi integrations are optional. Missing optional hooks in `ael doctor` do not prevent CLI use.

## Follow one edit

Suppose the panel loses a frame when a tray icon updates. Trace the Linux frame flow, read the pending-scene guarantee and find the tests tied to the renderer.

```sh
ael inspect flow.linux_frame --full
ael inspect invariant.retain_scene
ael contract crates/overlay-gpu/src/renderer.rs
cargo test --locked -p overlay-gpu --test scene a_view_only_batch_keeps_an_undelivered_scene
ael check --strict
```

Use `ael watch` in another terminal for continuous feedback. AEL checks declared relationships, imports, signatures and verifier bodies. It cannot prove the implementation still meets its promises. Run the tests even on a clean check.

## Find a starting point

| Question | Command |
| --- | --- |
| Why can audio reads tolerate a mixed sample window? | `ael inspect decision.audio_handoff` |
| Where does Spotify playback start? | `ael inspect flow.spotify_playback --full` |
| Which setting gates a drop? | `ael inspect config.core::spotify_drops` |
| How does Linux choose a presentation mode? | `ael inspect config.linux::dmabuf` |
| What happens when preferences cannot be saved? | `ael inspect operation.linux::persist_settings` |
| How does macOS avoid sleeping through new audio? | `ael inspect operation.mac::idle_gate` |
| Which tests cover text caching? | `ael inspect operation.text::layout` |
| How are benchmark runs compared? | `ael inspect operation.tools::compare` |
| Which assumptions still need tests? | `ael vet --section gaps` |
| Which components change together? | `ael vet --section cochange --component gpu` |

For a wider check run `cargo test --locked --workspace` and `python3 -m unittest discover -s scripts -p 'test_*.py'`. GPU tests need a working Vulkan device or software driver. Platform-specific tests run on their respective hosts in the release workflow.

## Review a change

1. For a new file or import, run `ael vet`. Check the intended owner and dependency direction in [system.k](../.ael/system.k). A forbidden import often means a host-specific operation belongs in an adapter.
2. For a changed signature or test, inspect the named operation and read the source diff. Prefer adding a regression test when the existing guarantee still applies. Use `ael scan --path <file> --anchors` to find exact symbol names for new bindings.
3. For an intentional contract revision, update the relevant KCL file and run the tests. The reviewer can run `ael pin` for intentional binding changes. Review every delta with `git diff HEAD -- .ael` and `ael diff`. Keep generated pins in the same commit as the reviewed changes.
4. Once a spec exists in HEAD, exit 3 with `spec/readonly` means acceptance is pending. A human reviewer can accept the staged revision for one commit with `git -c ael.allowSpecEdit=true commit`. This still checks the staged snapshot. Avoid a persistent override.
5. Before a PR, run `ael diff --base "$(git merge-base origin/main HEAD)" --fail-on-breaking HEAD` for committed changes. CI checks the merge result against the PR base and writes the report to the job summary. Breaking changes fail. Repinned tests and other review items can pass and still need human review.

## Agent prompts

- **Understand** — Use ael-understand to trace a Spotify drop on both hosts. Identify where cancellation is tested and where it is assumed.
- **Implement** — Use ael-code to fix the reported issue. Read the affected contracts, preserve pinned tests and run the relevant suites.
- **Audit** — Use ael-edit to audit frame delivery against its tests. Report gaps without changing files.
