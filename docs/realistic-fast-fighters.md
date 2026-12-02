# Realistic, fast fighters

*3 December 2026 · gitFighter's humans compared with Epic's MetaHuman*

Most of MetaHuman's realism comes from four things: the eyes, skin scattering, scanned skin detail and animated facial wrinkles. Each has a cheap version our wgpu renderer can afford, because it already runs at 120 fps at 2560×1440 with 0.7 ms of CPU a frame. The expensive parts of MetaHuman (strand hair, hundreds of face shapes, ray tracing) are the parts Epic itself drops on Mac and mobile; we should skip them too.

## At a glance

| | MetaHuman, best quality (LOD 0) | Our fighters today |
| --- | --- | --- |
| Head mesh | 24,000 vertices, 713 joints, 669 blendshapes | Whole body + clothes: 23,000–25,000 vertices, 32,000–37,000 triangles |
| Body mesh | 30,500 vertices, 8 skin influences | (included above), 22 bones, dual-quaternion skinning |
| Levels of detail | Head 8 (24,000 → 130 vertices), body 4 (30,500 → 1,507) | One |
| Hair | 50,000 strands (LOD 0), 25,000 (LOD 1), cards from LOD 2, mesh from LOD 5 | Procedural hair shells, Kajiya-Kay strand sheen |
| Skin | Scanned albedo, normal, cavity and roughness maps; animated wrinkle maps (LOD 0–1); subsurface scattering; two specular lobes | Procedural pore noise; wrap-lighting scattering; two GGX specular lobes |
| Eyes | Dedicated shader: refraction, iris depth, wet highlight, lid occlusion, tear line | Generic rigid parts |
| Pose fixes | Corrective shapes, LOD 0–1 only | Pose-driven corrective bones (already) |
| Mac / mobile | Mac: hair cards only. Mobile: LOD 3 at best, 2048 textures | — |

Building one of our bodies takes about 150 ms on the CPU; the next fight's bodies are now built while the end card shows.

## What to build, in order

Ranked by how much realism each buys for what it costs a frame.

1. **Eyes: a dedicated eye shader.** Iris depth that shifts as the head turns (parallax, no refraction pass), a sharp catchlight from the key light, a wet specular layer, and a darker band where the lids meet the eye. A few hundred pixels a frame, so nearly free. Today the eyes are the biggest "doll" giveaway.
2. **Skin: pre-integrated subsurface scattering.** Replace the wrap lighting with a small lookup table indexed by surface curvature (from the normal's screen-space derivative) and N·L. It gives the soft, reddish shadow edge that MetaHuman gets from a screen-space scattering pass, for one texture fetch per skin pixel.
3. **Skin detail: a pore normal map and per-region roughness.** A small tileable micro-normal texture instead of pure noise, plus an oilier T-zone (forehead, nose) and a matte cheek. One texture fetch. Scanned skin detail is most of why MetaHumans read as real.
4. **Wrinkles driven by the face sliders.** Fade brow and smile crease normals in from the existing BROW and SMILE pose values: MetaHuman's animated wrinkle maps without the cost.
5. **Contact shadows on the face.** Stronger baked occlusion under the nose, chin and ears and in the eye sockets. The body mesh already bakes occlusion into its vertex colours; this only strengthens it at the face.
6. **Hair: a two-highlight hair model and a few cards.** A primary highlight shifted towards the root and a tinted secondary towards the tip (Marschner-lite), and a few alpha-tested cards for flyaway strands at the hairline. Strands stay out: Epic warns they run poorly on lower-end hardware and drops them on Mac.
7. **Levels of detail, when needed.** A second body around 6,000 vertices for wide shots and the four-fighter arena, switched by size on screen as MetaHuman's LODSync does. Not needed for two fighters on a capable GPU today.
8. **Body build off the main thread.** Build bodies in a worker, or cache them per look, so even the first fight starts without a 150 ms stall.

## Not worth it for us

- **Hundreds of face shapes and joints** (669 blendshapes, 713 joints): our fighters' faces are a few seconds of close-up; the slider-driven wrinkles above cover the expressions we show.
- **Strand hair**: 50,000 strands is the most expensive thing in a MetaHuman, and Epic drops it below PC.
- **Ray tracing and screen-space scattering passes**: the pre-integrated skin and baked occlusion get most of the look in one pass.

## Where we stand

| Measure | Value |
| --- | --- |
| Frame time, renderer alone, 2560×1440 | 8.3 ms (120 fps) |
| CPU per frame (simulation + scene) | 0.7 ms |
| Body mesh | 23,000–25,000 vertices, 32,000–37,000 triangles |
| Body build | about 150 ms per fighter (native) |
| Bones | 22, plus a corrective slot |

Measured with `core/examples/fighter_profile.rs` (native) and a synthetic fight in the browser.

## Sources

- [MetaHuman documentation](https://dev.epicgames.com/documentation/metahuman/metahuman-documentation)
- [Platform support and LOD specifications for MetaHumans](https://dev.epicgames.com/documentation/metahuman/platform-support-and-lod-specifications-for-metahumans)
- [Controlling MetaHuman levels of detail](https://dev.epicgames.com/documentation/metahuman/controlling-metahuman-levels-of-detail-lods-in-unreal-engine)
- [MetaHuman crowds in Unreal Engine](https://dev.epicgames.com/documentation/metahuman/metahuman-crowds-in-unreal-engine)
- [metahuman.com](https://www.metahuman.com)

The LOD and platform numbers are from Epic's docs (which call them guidelines). The skin, eye and hair techniques are standard real-time methods described from general knowledge; Epic's own pages on those weren't read.
