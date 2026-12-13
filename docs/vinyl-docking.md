# Vinyl docking

The full sequence applies to the left and right edges. The top and bottom support mounting only.

## Four states

Floating ↔ Mounted ↔ Hidden ↔ Compact

Hidden is an edge docking state between Mounted and Compact. The wooden cabinet disappears while the full disc and tonearm stay visible. Hiding the cabinet is not a separate appearance setting.

| State | What stays visible | Position |
| --- | --- | --- |
| Floating | Full record, wooden cabinet, arm and controls | Freely positioned |
| Mounted | Full record, wooden cabinet, arm and controls | Cabinet flush against the monitor edge |
| Hidden | Full disc and tonearm | Attached to the edge |
| Compact | Small player with playback controls | Attached to the edge |

## Deterministic dragging

- One continuous drag can move from Mounted through Hidden to Compact. Pulling back crosses the same boundaries in reverse. No release or second push is required.
- Measure how far the full player's cabinet would extend past the monitor edge if it followed the drag freely. Keep the original grab offset and use the same cabinet outline throughout the drag, even when the cabinet disappears or the compact controls appear.
- For a given edge and player size, the same projected player position always previews the same state. Speed, elapsed time, direction, previous transitions and animation progress have no effect.
- Movement parallel to the edge preserves the state. Releasing keeps the selected destination. The current animation finishes without a second transition.

## Acceptance checks

- Approach the same position slowly, quickly and from either direction. All three previews match.
- Grab different parts of the record and move the player to the same projected position. The previews match even though the cursor positions differ.
- Push from Mounted through Hidden to Compact, then reverse without releasing. The full disc and arm return before the wooden cabinet returns.
- Stop anywhere in Hidden and wait, then release. The disc and arm remain visible and the cabinet stays hidden.

## Position boundaries

At 100% size the cabinet snaps to the side when its outer edge is within 12 logical pixels of the bezel. Hidden starts at 24 pixels of projected overhang. Compact starts at 64 pixels. These distances scale with the player.

Each new drag starts at a consistent depth. Mounted starts flush, Hidden starts halfway through its range (44 pixels), and Compact starts 12 pixels past its boundary (76 pixels). Hidden moves the record toward the bezel until the platter rim meets the edge and the arm extends from behind the bezel. Use the hub to reach the whole range even when the pointer cannot move beyond the screen.

The H shortcut and context menu switch directly between the full mounted player and Compact. The CD retains its throw behavior.
