# Rigging and Posing

A **rigged** model has a skeleton: bones that its mesh follows. This page covers giving a model a skeleton (or a face rig), painting how the mesh follows the bones, sculpting blend shapes, posing and keying, making your own control sliders, animating faces, and the IK and constraint components that adjust a pose while the game runs.

All of it happens in the **Animation** workspace, on the stage. See [Animating](/docs/r1-alpha8/animation/animating#the-animation-workspace) for the stage and its modes.

![The Animation Tools panel in Rig mode, with the Humanoid template's point list](/docs/r1-alpha8/images/animation-rig-tools.png)

## Giving a model a skeleton

Put the model on the stage (pick it in the stage's dropdown, or select it in the scene). A model with no skeleton opens in **Rig** mode. The left panel offers a template for each kind of thing: **Humanoid**, **Quadruped**, **Chain** and **Face**.

Whichever you use, the model's file is rewritten with the skeleton and skin in it, and every copy of it in your scenes updates. The original is kept beside it as `<name>.unrigged.rvg` (or `.unrigged.glb`), and **Remove Rig (restore the original)** puts it back. Rigging again always starts from that original, so you can redo a rig with better points.

### People: Humanoid

1. Stand the character in a T or A pose (the model as imported).
2. Choose **Humanoid**.
3. Click **Place Points**, then click the model at each point in turn: **Chin**, **Shoulder**, **Elbow**, **Wrist**, **Groin**, **Knee**, **Ankle**. One side is enough: the other side is mirrored and shows faded. Click a point's row to place it again; `Esc` stops placing.
4. Once all seven are placed, the stage shows the skeleton they will build as a dashed outline.
5. Click **Generate Skeleton**.

A point lands in the middle of the part you click, not on its skin, so an elbow clicked from the front sits inside the arm.

The skeleton uses the same bone names and directions as the common humanoid rigs that animation packs are made for, so those clips play on it without any extra work. The fingers are found from the shape of each hand, with no extra points: each finger gets four bones from knuckle to tip. A hand modelled as a mitten gets no finger bones and moves as one piece.

### Animals: Quadruped

Choose **Quadruped** for anything on four legs. Stand it on all fours, look at it from the side (**Side**), and place thirteen points: nose, skull base, withers (top of the shoulders), one front leg (shoulder, elbow, wrist, toes), the pelvis (top of the hips), one hind leg (hip joint, knee, hock, toes) and the tip of the tail. The far legs are mirrored. For an animal with no tail, put the tail tip at the end of the spine.

### Things that bend: Chain

Choose **Chain** for a tail, a rope, a tentacle or a plant stem. Set how many **Bones**, then either place the **Root end** and the **Tip**, or place nothing and the chain runs along the model's longest side. Click **Build Chain**. The mesh curves smoothly at each joint instead of creasing.

Shapes from the Shape Library can be given a chain too. To add shapes ready to bend, tick **Bendable** in the Shape Library before adding them: each one arrives with a four-bone chain.

### Editing a skeleton by hand

The **Skeleton** section edits any model's skeleton, or starts one from a single root bone on a model with none. Click **Edit Skeleton**, then:

- click a bone in the list or on the stage to select it;
- **Add Child** adds a bone below the selected one;
- **Delete** removes the selected bone (its children move up to its parent);
- **Pick Parent**, then click another bone, to hang the selected bone from it;
- **Place Joint**, then click the model, to move the selected joint there;
- type in the name field to rename the bone.

Nothing changes until **Apply Skeleton**, which rigs the model again with your bones and makes fresh weights. **Cancel** throws the edits away.

### Taking a rigged model to another tool

**Export with Clips** writes the model on the stage to `exports/<name>.glb`, with its meshes, skeleton, skin and every clip on its Animator, ready to open elsewhere.

### Reading the skeleton

In Rig mode the right panel lists the skeleton as a tree. Click a bone there or on the stage; the **Bone** tab shows its name, its parent, its length and its partner on the other side.

## Skin: how the mesh follows the bones

Switch to **Skin** to see and paint the **weights**: how strongly each bone pulls each part of the mesh. The model turns into a heat map of the bone being painted, blue where it has no pull and red where it has all of it. Nothing changes on the scene's model until you save.

- **Auto Weights** weights every vertex by how close it is to each bone, measured across the surface of the mesh (so the chest is not pulled by an arm resting against it). **Smooth** blends across joints; **Sharp** keeps hard edges between bones.
- **The brush** paints the bone chosen in **Paint Bone** (or `Ctrl` + click a bone on the model).

  | Brush | Does |
  |---|---|
  | **Add** | Pulls the vertices towards the bone |
  | **Remove** | Pushes them off it, onto the bones around |
  | **Smooth** | Evens out the weight with its neighbours |
  | **Set** | Sets the weight to exactly the Strength |

  **Radius**, **Strength** and the falloff shape set how the brush feels. **Mirror strokes** paints the matching bone on the other side at the same time.
- **Select** (switch from **Paint** at the top of the panel) is for fixing parts exactly. Click a part to select that whole piece (a tooth, an eyeball, a buckle), or drag a box. Then:
  - **Bind Rigidly to Bone** hands the selection entirely to the chosen bone, so it moves as one solid piece: teeth to the jaw, a helmet to the head.
  - **Set Weight** gives the selection a set share of the bone.
  - **Auto Weights (Selection)** re-weights only the selection.
- **Test** bends the painted bone with the **Bend** sliders, or **Range of Motion** swings every joint, so you see the weights working as you paint. Nothing is keyed.
- **Checks** counts vertices no bone moves and vertices whose weights do not add up; **Normalise** fixes the second kind.
- **Save Weights** writes the weights into the model file. Leaving Skin mode also saves; **Revert** throws your painting away.

Each stroke and each action is one undo step.

## Shapes: sculpting blend shapes

A **blend shape** is a second shape for a mesh (a smile, a blink, a bulging muscle) that it can be dialled toward with a weight from 0 to 1. Switch to **Shapes** to sculpt them right on the stage. This works on any model, with or without a skeleton.

1. Under **Blend Shapes**, type a name and press **New Shape** (or pick an existing shape to change it).
2. Sculpt with the brush:

   | Brush | Does |
   |---|---|
   | **Draw** | Pushes the surface out (`Ctrl` pulls it in) |
   | **Smooth** | Relaxes bumps (or hold `Shift` with any brush) |
   | **Grab** | Drags the surface along with the cursor, for big moves like opening a jaw |
   | **Inflate** | Swells the surface outward (`Ctrl` shrinks it) |
   | **Flatten** | Presses the surface flat |
   | **Pinch** | Draws the surface toward the brush's centre |

   `[` and `]` change the brush size. **Mirror X** sculpts both sides at once, so a smile comes out even. A stroke only moves the mesh it starts on (the lips, not the teeth behind them) unless **Every mesh** is on.
3. **Save Shapes** writes the shapes into the model file. Leaving Shapes mode also saves; **Revert** throws the changes away.

The **Shape** panel on the right renames, clears or deletes the shape being sculpted, and sets its **Preview weight**. **Preview at Rest** sets every other shape back to zero. The first save keeps the model as it was beside it, as `<name>.unshaped.rvg` (or `.unshaped.glb`).

New shapes are added after the existing ones, so making one never disturbs a clip that already uses the others. Deleting a shape does shift the ones after it, so a clip keyed on them may then drive the wrong shape.

## Posing and keying

In **Animate** mode, click a bone on the stage to select it (`Shift` + click adds more). A bone is drawn from its joint to the next one, so clicking the forearm selects the forearm.

- **Turn** it: press `E`, then drag a ring.
- **Move** it: press `W`, then drag an arrow.
- The tool strip on the right of the stage switches between turn and move, and between the bone's own (local) axes and the world's.
- The **Pose** tab on the right shows the selected bone's turn as sliders.

Press `K` (or **Key Pose (K)**) to key every bone you have posed, and every selected bone, at the playhead. With **Auto Key** on, every change is keyed as you make it. A pose you have not keyed is dropped when the playhead moves, and the clip's pose comes back.

### Pose tools

These act on the selected bones, or on every bone when none is selected:

| Tool | What it does |
|---|---|
| **Reset to Rest** | Puts the bones back in the pose the model was rigged in |
| **Mirror** | Copies each selected bone's pose to its partner on the other side |
| **Flip Pose** | Swaps the whole pose left for right (the other half of a walk) |
| **Copy** / **Paste** | Carries a pose from one frame to another |
| **Paste Mirrored** | Pastes the copied pose flipped left for right |

Left and right bones are paired by name, so `LeftArm` / `RightArm`, `arm.L` / `arm.R` and `arm_l` / `arm_r` all work.

### The pose library

The left panel's **Pose** tab has a **Pose Library** for whole poses. Type a name and press **Save Pose**; click a saved pose to put it back, then key it as usual. Poses are saved in the project's `animations/poses/` folder, so every scene shares them.

### IK while posing

The **Limbs** section lists the arms and legs of the rig. With a limb's IK on, move its hand or foot (`W`) and the elbow or knee bends to follow, instead of the wrist stretching away. Key the result as usual.

## Controls: your own sliders

A **control** is a slider you make yourself: a named pose of bones and blend shapes that it dials in from rest. A curl for a tail, a fist for a hand, a sneer for a face. Controls live in the left panel's **Controls** tab in Animate mode.

**To make one:**

1. Start from **Reset to Rest**, then pose the model and set any blend shapes in the **Blend Shapes** list below the controls.
2. Type a name and press **Save as Control**.

The slider then runs from 0 (rest) to 1 (the pose you saved). Several controls add together. **Key Controls** (or `K`) keys everything the controls move, and **Reset Controls** puts it all back to rest.

Click **Edit** beside a slider to rename it, change its **Min** and **Max**, **Re-capture** its pose from the stage, or **Capture Negative End** to give it a second pose at -1 (a brow that raises one way and knits the other). **Clear Negative End** removes that second pose again.

A model's controls are saved beside it as `<model>.controls`, so every scene using the model shares them.

## Faces

A face rig gives a head bones for the jaw, the lips, the mouth corners, both eyes, all four eyelids and both brows.

### Rigging a face

Most heads arrive with no skeleton: a scan, a sculpt, a bust from an asset store. A model with eye meshes and no skeleton opens in Rig mode on the **Face** template.

1. Check **Meshes**: the meshes found, by kind (**Skin**, **Eyes**, **Lashes**, **Mouth** interior, **Rigid** parts such as hair), judged by their names. Eyes turn with their eye bones, lashes follow the lids, the lower teeth and tongue go with the jaw, and rigid parts stay with the head.
2. Click **Place Points**, then click a **mouth corner** (either side), the **middle of the upper lip**, the **middle of the lower lip** and the **chin**. The **Front** view makes this easiest. Click a little into each lip rather than right on the line between them.
3. A head with no eye meshes (eyes painted on the skin) asks for a fifth point: the middle of an eye. Blinks and looking around then have nothing to move.
4. Click **Build Face Rig**.

The lips must be separate surfaces for the mouth to open. A head whose lips are one sealed surface can only stretch.

### Expressions

In Animate mode, a head with a face rig and no controls yet offers **Use Face Preset** in the **Controls** tab. It adds a set of ready-made expression sliders: **Jaw Open**, **Blink Left**, **Blink Right**, **Smile**, **Frown**, **Pucker**, **Mouth Wide**, **Lips Part**, **Brows Up**, **Brows Down**, **Look Left / Right** and **Look Up / Down**. From then on they are ordinary controls: rename them, re-capture them, delete the ones you do not need and add your own beside them.

Drag the sliders to pose the face, then **Key Controls**. Keying needs a clip: if the head has none, make one on the Timeline first.

### Talking and blinking

The right panel's **Performance** tab writes keys into the open clip for you. `Ctrl+Z` takes them back.

- **Lip Sync:** **Choose Recording...** picks a voice recording, and **Generate Lip Sync** keys the jaw and lips from how loud it is, frame by frame. **Strength** is how far the mouth opens at full volume; **Smoothing** ignores small changes for a calmer mouth. It follows loudness, not the actual sounds, so it reads as talking rather than as exact mouth shapes. The clip is made longer if the recording needs it.
- **Blinks:** **Generate Blinks** keys natural blinks across the whole clip. **Shortest gap (s)** and **Longest gap (s)** set how often they come.

### Blend shapes on a face

A head that came with blend shapes gets a slider for each under its controls. Drag sliders to shape the face, then **Key Blend Shapes** to key the ones you moved. Each keyed shape gets its own row on the Timeline, and its keys work like bone keys. Need a shape the head does not have? Sculpt it in [Shapes](#shapes-sculpting-blend-shapes).

## IK and constraints in the game

The tools above make keys. The components below adjust the pose **while the game runs**, on top of whatever clip is playing: a hand reaching for a door handle, a head following the player, feet planted on a slope, a ponytail swinging. Add them to bones (or to the character) in the [Inspector](/docs/r1-alpha8/editor/inspector); they are in the **Animation** category.

They only run in Play mode and in the shipped game. While you edit, the model holds exactly the pose the scene file says.

| Component | Put it on | What it does |
|---|---|---|
| **Two Bone IK** | the hand or foot bone | Reaches the arm or leg for a target, bending the elbow or knee |
| **Look At** | a head, eye or turret bone | Aims the bone at a target, within a cone |
| **Foot IK** | the character's root | Plants both feet on uneven ground, lowers the hips, tilts the feet onto slopes |
| **Rotation Limit** | any bone | Stops a bone swinging or twisting too far |
| **Copy Rotation** / **Copy Position** | any entity | Follows another entity's rotation or position, per axis |
| **Spring Bones** | the first bone of a chain | Makes the chain swing and settle like a spring: hair, tails, ears |
| **Spring Collider** | any bone | A sphere spring chains of the same character cannot pass through |

Every component (except Spring Collider) has a **Weight** from 0 (the animation untouched) to 1 (fully applied). Set it to 0 to switch the effect off without removing it.

### Targets are names

Targets, poles and sources are typed in as **entity names**, so they survive saving and re-importing. When two characters both have a `Head`, each constraint looks for the one inside its own character first. Leave the name empty to use **Target Position** (a point in the world) instead.

### Two Bone IK

The bone it is on is the hand (or foot), its parent is the elbow (or knee) and its grandparent is the shoulder (or thigh).

| Field | Default | Effect |
|---|---|---|
| **Target** | empty | Name of the entity to reach for |
| **Target Position** | `0, 0, 0` | World position to reach for when Target is empty |
| **Pole Target** | empty | Name of an entity the elbow or knee points toward |
| **Pole Direction** | `0, 0, 0` | Direction the elbow or knee points. Zero keeps the bend the animation has |
| **Weight** | `1` | 0 is the animation, 1 is fully solved |
| **Keep End Rotation** | on | The hand keeps its animated rotation while the arm bends |
| **Match Target Rotation** | off | The hand takes the target's rotation (gripping a handle) |

### Look At

| Field | Default | Effect |
|---|---|---|
| **Target** / **Target Position** | empty / origin | What to look at |
| **Aim Axis** | `0, 0, 1` | The bone's own axis that points at the target |
| **Up Axis** | `0, 1, 0` | The bone's own axis kept upward |
| **World Up** | `0, 0, 0` | Zero keeps the animated roll (right for heads). `0, 1, 0` keeps a turret level |
| **Max Angle** | `70` | Furthest it turns from where the animation points, in degrees |
| **Weight** | `1` | |

For a natural head turn, put a Look At on the neck at a low weight and another on the head.

### Foot IK

Put it on the character's root (the entity at its feet). Each frame it looks down under each foot for the ground, lifts or lowers the foot to meet it, and drops the hips so both feet can reach.

| Field | Default | Effect |
|---|---|---|
| **Left Foot** / **Right Foot** | `LeftFoot` / `RightFoot` | The ankle bones' names |
| **Hips** | `Hips` | The pelvis bone that is lowered |
| **Ray Height** | `0.5` | How far above the ankle it looks: the tallest step a foot can find |
| **Ray Depth** | `0.6` | How far below the ankle it looks |
| **Fallback Ground Height** | `0` | Ground height used only when the project has no 3D physics |
| **Max Hip Drop** | `0.4` | Furthest the hips go down, in metres |
| **Align To Ground** | on | Tilt each foot onto the slope it stands on |
| **Max Slope** | `40` | Steepest slope a foot tilts onto, in degrees |
| **Smoothing** | `15` | How quickly the feet and hips follow the ground. Lower is smoother |
| **Weight** | `1` | Set it to 0 while the character is in the air |

The ground is whatever has a collider (see [Physics](/docs/r1-alpha8/gameplay/physics)); the character's own colliders are ignored.

### Rotation Limit

| Field | Default | Effect |
|---|---|---|
| **Twist Axis** | `0, 1, 0` | The bone's own lengthwise axis |
| **Swing Limit** | `60` | Widest swing away from its rest direction, in degrees |
| **Twist Min** / **Twist Max** | `-30` / `30` | Allowed twist about its own axis, in degrees |
| **Weight** | `1` | |

Limits are measured from the pose the bone had when the component was added.

### Copy Rotation and Copy Position

**Source** names the entity to follow. **X**, **Y** and **Z** pick which axes are copied, and **Offset** is added afterwards (degrees for rotation, metres for position).

### Spring Bones

Add it to the first bone of a chain. That bone and the chain of first children below it swing like springs pulled back toward the animated pose, so moving the character makes the chain lag, swing and settle. A head of separate hair strands needs one Spring Bones on each strand.

| Field | Default | Effect |
|---|---|---|
| **Stiffness** | `150` | Pull back toward the animated shape. Higher is stiffer |
| **Damping** | `8` | How fast the wobble dies down |
| **Drag** | `0.5` | Air resistance |
| **Gravity** | `0, -3, 0` | Pull on every joint. A steady wind works too |
| **Radius** | `0.02` | Joint size, for Spring Colliders |
| **Teleport Distance** | `1` | A jump further than this in one frame (a respawn) snaps the chain instead of whipping it |
| **Weight** | `1` | 0 switches the simulation off |

The chain behaves the same at any frame rate, and it bends and swings but never stretches.

**Spring Collider** (**Radius** `0.1`, **Offset**) keeps spring chains of the same character out of a sphere: put one on the head under the hair, or on the hips under a tail.

## Next

- [Animating](/docs/r1-alpha8/animation/animating): clips, keys and the Timeline.
- [The Animator](/docs/r1-alpha8/animation/animator): state machines and blending.
