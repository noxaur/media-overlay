# Working on Media Overlay

Use `ael map` to find the relevant component and `ael contract <path>` before editing source. Inspect the linked operations, tests and gaps. The [AEL guide](docs/ael.md) has examples.

- Use the repository's `ael-understand` skill for design questions, `ael-code` for implementation and `ael-edit` for authorized contract revisions.
- Keep desktop APIs in the adapters and scene drawing independent of Vulkan. Wire the layers in the executable.
- Run the affected tests and `ael check --strict` after editing. Use `ael vet` when adding files or dependencies.
- Report unexpected drift. Preserve pinned tests and do not refresh pins simply to clear a failure. Show intentional contract changes with `ael diff` for human review.
