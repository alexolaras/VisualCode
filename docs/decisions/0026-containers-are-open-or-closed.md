# 26. A container is open or closed, never in between

Accepted, December 2026. Adds to [0004](0004-pixijs-draws-the-map.md).

## Why this needs deciding

A small container shows only its name, and a large one what is inside. That keeps the map readable. In between, the name
faded out and the contents faded in, and how far depended on their size on the screen. That looks smooth while one zooms.
But whoever stopped there kept seeing both on top of each other, and could read neither. The very first look at a
repository could be like that, because its zoom is whatever makes the map fit into the window. In hoppscotch, it was,
for the two largest packages.

## Decision

- **A container opens as soon as its contents are 175 pixels large on the screen.** That is the side of a square with
  the same area.
- **It closes again when they are 15% smaller than that.** Small movements at the limit do not open and close it over and
  over.
- **Opening and closing takes 120 ms**, no matter how far one zooms in that time. So as soon as nothing moves any more,
  each container shows either its name or what is inside.
- **One that comes into view, or appears together with the container around it, does not fade by itself.** Nobody has
  seen it closed.

A click counts for what is inside once more than half of the change is over.

## Consequences

- The same view can look different, depending on whether one came from further away or from closer up. That only concerns
  containers of 149 to 175 pixels.
- Refresh, and the arrival of the wires, leave open what is open.
- The graphics card can no longer work out alone how visible a name is. While containers open or close, the opacity of
  the letters in their names is sent to it for each picture. `cargo xtask frames` still measures 60 frames per second.

## Not chosen

- **Fade the name out completely before the contents begin to fade in.** Nothing lies on top of each other then. But
  whoever stops in between sees an empty box, or faint contents.
- **Fade with the zoom, and finish once it stops.** The map would go on changing after each small movement of the wheel.
