# Walnut turntable design review

## The record

The [Blender model](vinyl-3d/Solstice.blend) and [GLB](vinyl-3d/Solstice.glb) keep the original 304.8 mm disc and arm travel. The 100.3 mm paper label leaves room for a two-turn lead-out, a closed groove and a small SL-701-A1 inscription. The bore, label area and stopping groove use [RIAA Bulletin E4](https://linearaudio.net/sites/linearaudio.net/files/RIAA%20Bulletins%20E1%20%26%20E4_1978%20LP%20dimensional%20standards.pdf) as a dimensional reference. This is a visual model.

The five songs are illustrative. A single spiral widens between tracks, following [SST’s description of marker spacing](https://www.sst-ffm.de/en/frequently-given-answers). The model uses geometry for the rim, paper and pressing ring. Packed material maps describe the groove walls, color and surface polish. Blender cameras 06–08 show the track spacing, runout and groove detail.

The [HTML study](vinyl-prototype.html) averages neighboring turns into a texture for the 168 px view. The label, widely spaced turns and inscription rotate together under stationary highlights. The arm still follows elapsed time in the active song.

## Follow-up on the HTML prototype

The [refined prototype](vinyl-prototype.html) opens in Compact. The body, dial position and cartridge pocket are unchanged. The belt remains exposed. The pulley now has a smooth face and centered fastener. The volume dial alone has a white index. Five short flutes leave space beside the wider skip keys.

The motor shaft follows the centerline of the dial and skip keys. The collar matches the width of the clear support, with its screw directly across from the pulley center. The two exposed lengths of shaft are equal, and the black cap ends flush with the pulley rim. These alignments hold in both layouts.

I repeated the original checks in Chromium with a 168 px record. The table records the compact layout on the 227-second demo.

| Check | Result after refinement |
| --- | --- |
| Same 4 px movement at the head and near the pivot | Both advanced 21.45 seconds. Holding Shift reduced both to 1.99 seconds. A 1 px fine cue advanced 0.50 seconds. |
| Release between the seat and the disc | The arm returned without a seek or a change to playback. |
| Cue at the edge after parking or pausing | Both stayed paused. Pulling back out without cueing restored the previous rest position. |
| Release 4 px from the center of Next | Advanced one track. Releasing over the other key canceled the press. Center spacing is now 13.86 px. |
| Volume | The dial responds to vertical movement and scaled wheel input. Horizontal motion and clicks leave the volume and playback alone. |

Tab reaches playback, position, volume and both skip keys. Arrow keys on the focused ranges adjust position by a second or volume by a percentage point. The visible arm casts a deeper shadow when paused. Mouse, simulated touch, keyboard and local WAV checks passed. Native integration, real-device comfort and assistive technology testing remain open.

## Original review

**Keep the form and revise the behavior before porting it.** The strongest part of the [prototype](vinyl-prototype.html) is the parked arm. The channel, wider cartridge pocket and exposed finger lift explain where the arm goes and how to get it back. That one gesture gives the carved wood a job.

The review below records the HTML study before the refinement above, after the dial became volume-only and the lamp and speed marking came off the wood. I gave a separate AI reviewer the design brief, user preferences, the working study and the orange wall-mounted reference in its playing and parked positions. They had no conversation history or proposed conclusions from me. I checked the findings against the prototype and the existing native controls.

The brief settles the near-overhead view, wood, dark arm, physical volume-only knob, two skip keys, exposed hardware and manual parking. The species of wood, exact proportions, default side, individual fittings and gesture thresholds are my choices. Those are open to revision.

## What I would keep and why

| Choice | Defense and limit |
| --- | --- |
| Full overhead view | The circle stays round, distance from the spindle represents time, and a pointer lands where the hardware appears. In the reference, perspective reveals the depth of the shelf. Here the bevel, contact shadows and cartridge cutout need to do that work. Keep any native tilt small enough that the keys stay under the pointer. |
| One side attached to the record | A complete base would cover the desktop in the corners around the disc. The narrow body gives the arm a home and lets the hardware leave through one screen edge. The disc remains the largest target in either state. |
| Compact B as the starting point | B gives the whole record a clear silhouette with the controls in a short column. A works above the disc and has roomier controls. The same 168 px record gets a roughly 117 × 23 px wooden body in B and 146 × 26 px in A. The pulley and loop still extend beyond the disc. The saving in total desktop area is modest. Keep the choice of side. |
| Walnut and long grain | The orange reference gets its character from the molded step behind the controls. A continuous grain across that step makes the walnut look carved from one piece. Warm wood separates the black record and arm from the cooler fixtures. Walnut is my material interpretation of the wood brief. The current app uses teak. |
| Shorter end, curved shoulder, straight run | I removed 12 design units from the compact end and 16 from the wide one without moving the pivot. The end now turns around the dial, then follows the open arm slot. The long straight section leaves a place to grab and gives the two keys a clean baseline. The earlier added bulge and separate dial pad had no comparable purpose. |
| Recessed bearing and open seat | Hiding the hinge avoids a third prominent circle. The arm emerges from the wood, fits into a narrow channel and widens only where the head needs clearance. Two dark pads show the contact points when empty. The lift projects beyond the lip so it can be found when parked. Protect that clearance before enlarging adjacent keys. |
| Graphite arm, silver head, small warm stylus tip | The beam stays visually lighter than the record. Its narrow bright edge separates it from black vinyl, and the brighter head draws the eye to the part to pick up. The ferrule, two fasteners and bent wire explain the joint and grip. The tip color can disappear at small scale without losing an action. |
| Physical knob and two low keys | Rotation suits a continuous value. Short key travel suits a single step. A shared recess, thin seam and satin faces keep the keys from looking like tall keyboard caps. The symbols stay upright as the body rotates. Record click and Space already handle play and pause. The extra center key, arm switch, push action and slider each weakened that division of labor. |
| Quiet surfaces | Removing the amber lamp and the speed legend cleared the spot beside the knob. The record label already carries speed. The single pale index needs no numbered arch. The seven cuts break up the grain, but seven is an aesthetic choice. I would shorten or omit them before taking space away from a control. They have no playback function. |
| Exposed drive and fittings | The two tangent belt runs explain why a motor sits outside the disc. The clear support lets the desktop show through. A turned shaft, collar and end cap explain attachment. Paired flush plates and recessed screws echo the wall mounts. Broad reflections on sheet metal, narrow ones on round stock and dark contact seams distinguish the materials. Keep the motor, change its face. |
| Wire loop opposite the motor | It echoes the reference, balances the projecting pulley and offers a grip away from the grooves. It currently drags the whole player. If the native input region cannot include the wire and its opening, remove it. A handle that cannot be grabbed is misleading. |
| Black grooves, thin rim and printed center | A pale platter edge keeps the circle visible on a dark desktop. Fixed reflections and a turning paper label give a readable rotation without spinning a bright highlight. The orange, teal and yellow demo labels make skips easy to spot. The fine print and track bands are illustrative. They cannot carry essential information at 168 px. Preserve the app’s cover art and picture-disc setting. |
| Motion and depth | One label revolution per 1.8 seconds matches 33⅓ rpm. The smaller pulley turns faster at the same belt speed. The arm follows a fixed radius, casts a deeper shadow when lifted and settles into the seat. Start and stop easing conveys inertia. Its exact timing is a tuning choice. Keep audio authoritative and respect reduced motion. |
| Edge placement | Keeping the entire circle on screen leaves a large, familiar target for play and retrieval. The 168 px study leaves about 4 px between the vinyl and screen edge. The exposed drive fades away because its pulley would otherwise be stranded onscreen. The arm remains continuous to the edge. The size of that gap and the snap distance can change if the rim clips or normal movement causes accidental docking. |

## What the independent review changed

The reviewer favored B's outline, A's more generous controls, the visible drive and the cartridge seat. They challenged four decisions. I agree with all four problems. The remedies below are my recommendations.

### 1. The pulley competes with volume

I repeated the black finish, milled rim and radial stripe to make the two rotating parts feel related. That defense fails when the player is stopped. B’s pulley is 18.5 px across and the dial is 11.3 px. The larger, more obvious target moves the player when dragged. During playback its mark passes a fixed point roughly five times a second.

**Keep the matching material. Reserve the white index for volume.** A quiet centered fastener and plain belt rim would identify the driven part without a second pointer. I would avoid a bright off-center screw for the same reason.

### 2. The arm exaggerates small movements

The real hinge explains the path, but it makes a poor input rule near the bearing. The closer the grab is to the pivot, the larger the angular change for the same hand movement. In B the cartridge travels just 42.3 px across an entire track.

| Starting point on the arm | Hand movement | Start | End | Advance |
| --- | ---: | ---: | ---: | ---: |
| Cartridge, 92.4 px from pivot | 4 px | 86.26 s | 107.71 s | 21.45 s |
| Shaft, 15 px from pivot | 4 px | 86.26 s | 216.84 s | 130.58 s |

**Keep the arc and change the input mapping.** Preserve the grab offset. Use movement along the arc at the cartridge as the reference for all shaft grabs. Keep direct placement at the head, and offer fine adjustment while held, for example with Shift. A 4 px motion at either point should advance about the same amount. For precision, a user should be able to reach a time within a second on this track. A release in empty space between the rest and the disc should return to the previous position. Today a drop 60% of the way to the first groove can start the song from zero.

### 3. The keys are too easy to miss or cancel

The slim faces fit the wood. In B each has about 11 × 6 px of visible surface, a 3 px symbol and 10.9 px center spacing. The expanded targets measure approximately 17 × 15 px for Previous and 13 × 15 px for Next. The seat bounds the latter. Moving 4 px along the width of Next still ends inside the key, yet cancels the press.

**Grow the pair toward the empty middle of the rail.** The reviewer favored borrowing A’s control dimensions. I would test that spacing first, increase symbol weight and preserve the outer boundary beside the cartridge. A gains only 1.26 px of center spacing. Enlarging the caps alone still leaves a failed press. Commit on release within the original key and cancel when released outside. Check with unassisted mouse and trackpad use before calling it comfortable.

### 4. Parked and paused become indistinguishable at the edge

The edge is the strongest part of the brief. The wood, drive and loop disappear, leaving the complete disc and the arm. I overrode the parked pose to ensure the arm would stay visible. The hidden parked flag survives. The same visible pose and same cue can now either start music or leave it paused.

**Keep one rule per visible state.** In the open player, park to pause and retain the time. Pull from the visible rest onto a groove to play. A cue from the grooves preserves the previous play or pause state. At the edge, a paused arm shown over the grooves must always stay paused after a cue. Remember the rest only to restore it on pulling back out if there was no intervening cue or play action. Moving the player alone must never start audio or change the saved time.

## Other decisions I would revise

- **Volume input.** The up/down cursor suggests one axis. The prototype adds horizontal and vertical movement. A 28 px drag right and down left volume at 66%. Right and up took it to 100%. Wheel deltas of 1 and 120 both changed it by four percentage points. Use vertical drag with fine scrolling and keep clicks inert. Show the level the output actually accepted. Fixed-volume outputs need an unavailable state.
- **Playback feedback.** In the silent demo with reduced motion, a paused and playing disc can look identical at a glance. Use the arm’s lift and contact shadow for paused versus playing, and expose playback state through accessible controls. Avoid restoring the rejected lamp. The canvas alone gives no independently focusable knob, keys or cue control.
- **Small details and lighting.** The belt, finger lift and arm edge must survive both light and dark backgrounds. Preserve a consistent screen light when rotating the body. Soften or omit tiny grain, screw and paper detail if it shimmers. Judge the result at 168 px first and in the enlarged study second.

## What belongs to the experiment

The neutral wall, comparison arrows, size switch, folder, hints, help panel, temporary messages and view shortcuts let us inspect the player without wiring it into the app. A silent demo avoids surprise sound. Local files test real seeking and pause. The initial 38% position puts the arm in a readable mid-song pose. The mock playlist, label typography, 66% level and track wrapping are sample data and behavior.

Two canvas layers separate static grain, pressing, belt and shadows from moving parts. Filtering the grooves before shrinking reduces interference patterns. Keep the idea of reusing stable artwork. The density cap, procedural textures, frame scheduling and exact easing constants are browser choices. The native renderer already has layers and a vinyl material.

## Native compatibility before implementation

| Existing behavior | Decision |
| --- | --- |
| [Pointer controls](../crates/overlay-core/src/controller.rs) use the hub to move, the platter to wind and the body to rotate. The prototype moves the whole player from both record and wood. | Preserve hub movement and platter winding. Keep the body’s rotation and make the loop a direct move grip. Test pulling out by the hub when the loop is hidden. Keep record click and Space for playback. |
| The controller groups clicks on the volume knob and motor with playback. It also toggles playback on an arm click. | Split those actions. A click on the volume knob, pulley or arm alone should leave playback alone. Use the existing system output and actual media state. |
| [Native geometry](../crates/overlay-core/src/turntable.rs) uses a sliding carriage. The prototype uses a fixed pivot. | Drawing, hit testing, cue math and the parking stop need one shared geometry. A cosmetic replacement would put the active arm somewhere other than the drawn arm. |
| [Docking policy](../crates/overlay-core/src/docking.rs) distinguishes ordinary placement, a hidden edge tab and the menu bar. | Keep record-only placement distinct from stashing the whole player. Verify all four sides, corners, monitor boundaries and transparent click-through. A browser crop cannot prove desktop window placement. |
| [App defaults](../crates/overlay-core/src/flags.rs) include picture-disc artwork and a visualizer. | Test a light cover, a dark cover, busy artwork, missing art and the visualizer. Preserve existing keyboard seeking and app shortcuts. The prototype’s arrow keys and H mean different things. |

## Evidence and limits

The measurements use the [HTML study](vinyl-prototype.html) at the [app’s 168-unit disc diameter](../crates/overlay-core/src/model.rs). I used headless Chromium with a 2× backing scale and reduced motion for repeatable positions. Measurements are in CSS pixels. The two cue tests use the same tangential pointer movement toward the center, the 227-second demo and its initial 38% position. The edge test used the same cue after pausing and after parking. The separate reviewer checked A, B, C, both sizes, the references and four edge orientations.

These geometry and behavior checks establish repeatable failures. Human error rates, aesthetic preferences and native performance remain unmeasured. The next useful test is to ask a fresh user to change volume, skip, cue, park, dock and recover the player without instructions on a real desktop.
