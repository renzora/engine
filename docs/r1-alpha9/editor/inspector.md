# The Inspector

The Inspector shows the settings of whatever you have selected, and lets you change them. Select an object in the viewport or the [Hierarchy](/docs/r1-alpha9/editor/hierarchy) and its settings appear here.

![The Inspector with a crate selected: the entity header, the page strip, and its component cards](/docs/r1-alpha9/images/inspector-overview.png)

## Components

Every object is made of **components**. A component is one piece of behaviour or data: a Transform says where the object is, a light makes it shine, a material makes it look like wood or metal. An object with no components does nothing; add components to make it into something.

Each component is a **card** in the Inspector.

## With nothing selected: the scene

Click empty space (or press `Esc`) and the Inspector shows the scene itself:

- The scene's name, how many objects it holds, and whether it is the **boot scene** (the one your game starts on).
- **World**: the sky, atmosphere, clouds, fog and sun settings of the scene's world environment. If the scene has none, **Add World Environment** adds one.
- **Game**: the **Boot scene** and the **Start camera**, with **Set as Boot Scene** to make this scene the one your game starts on.
- Counts of objects, meshes and triangles.

![The Inspector with nothing selected: the scene header and the World section's Atmosphere and Clouds cards](/docs/r1-alpha9/images/inspector-environment.png)

## The entity header

The top of the Inspector is about the object itself:

| Part | What it does |
|---|---|
| Icon tile | Click to pick the object's icon and its label colour in the Hierarchy. **Auto** picks an icon from its components. |
| Name | Click to rename |
| Kind | What sort of object it is, such as Model or Empty |
| Eye | Hide or show it in the editor, the same as the Hierarchy's eye |
| Lock | Pin the Inspector to this object, so selecting something else does not change what the Inspector shows. Click again to unpin. |

## Pages

Below the header is a strip of **pages**. Each page shows only one kind of component: Object, Rendering, Lighting, Camera, Environment, Post Process, Physics, Animation, Scripting, Audio, Navigation, Networking, UI and Particles. Only the pages the object has something on appear. **All** (the default) shows every card.

Two pages at the right end are about the object rather than its components:

- **Info**: the object's id and a list of its components.
- **Relations**: its parent and its children.

## Component cards

Each card has a header:

| Part | What it does |
|---|---|
| Grip | Drag to put the cards in the order you like |
| Caret | Fold the card open or shut |
| Icon and name | Which component this is |
| Warning triangle | Shown when your Graphics Quality setting has switched this effect off or reduced it. Hover it to see why. |
| Switch | Turn the component on or off without removing it |
| Bin | Remove the component |

Removing a component, adding one, and switching one off can all be undone.

### Editing values

| Kind of field | How to edit |
|---|---|
| Number | Drag left and right on it to scrub the value, or click and type. Many numbers also have a slider bar along the bottom. |
| Several numbers (position, rotation, scale) | One box per axis |
| Colour | Click the swatch to open the [colour picker](#the-colour-picker) |
| On/off | Click the switch |
| Choice | Pick from the dropdown |
| Asset slot | Drag a file from the [Assets](/docs/r1-alpha9/editor/assets) panel onto the box that says **Drag asset here** |

The circular arrow at the end of a row resets that one field to the value the component starts with.

While the animation timeline has a clip open on the object, a small diamond appears beside each field that can be animated. Click it to set a keyframe at the playhead (see [Animating](/docs/r1-alpha9/animation/animating)).

Every change is one undo step: `Ctrl+Z` puts it back.

### The colour picker

| Part | What it does |
|---|---|
| Square and strip | Drag in the square for saturation and brightness, and on the strip for hue |
| Upper swatch | The colour now |
| Lower swatch | The colour when you opened the picker. Click it to go back. |
| Eyedropper | Click it, then click anywhere in the editor window to take the colour there. `Esc` or a right click cancels. |
| Copy | Copies the colour as hex |
| Slider | Opacity, on colours that have it |
| Hex box | Type or paste a colour: `#RRGGBB`, `#RRGGBBAA`, or the short `#RGB` and `#RGBA`. The `#` is optional. `Enter` finishes, `Esc` puts the old colour back. |
| R, G, B | Each channel from 0 to 255 |
| Bottom row | The last colours you used, up to eight, until you close the editor. Click one to use it. |

## Adding a component

1. Select the object.
2. Click the **Add** button at the top of the Inspector (its tooltip reads **Add Component**).
3. Type to search, or browse the list. It is grouped the same way as the pages.
4. Click a component to add it.

The list only offers components that make sense on what you selected. For example, camera effects such as bloom and depth of field are only offered on a camera, and a component the object already has is left out.

## Finding a component on a busy object

The **Filter components...** box at the top of the Inspector hides every card whose name does not match what you type.

## Several objects selected

When you select more than one object, the Inspector shows the first one you selected.

## Settings that change the Inspector

Under **Settings > Interface > Inspector**:

| Setting | What it does |
|---|---|
| Default Expand | Which cards start open when you select something: **All Open** (the default), **Essentials Only** or **All Closed** |
| Rail Sweep | Drag the slider bar under a number to sweep it quickly from its minimum to its maximum |
