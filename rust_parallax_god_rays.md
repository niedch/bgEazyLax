# 2D Parallax & Volumetric Sun Rays (God Rays) in Rust (`wgpu` + `WGSL`)

## Overview
To create volumetric light scattering ("God rays") from a sun layer interacting with a foreground layer over a sky background, **use 2D screen-space raymarching inside a fragment shader**.

Instead of full 3D raytracing across three 2D images, you can combine **parallax UV shifting** with a **radial raymarcher**. For every pixel on screen, the shader marches a ray toward the sun's current position and samples the foreground texture's alpha channel to determine whether light passes through or is occluded.

---

## 1. Architecture & Layer Setup
You need three 2D textures bound to your fragment shader:
1. **`sky_tex` (Background):** Moves slowest relative to camera/mouse movement.
2. **`sun_tex` (Middle Layer):** Moves at an intermediate speed; should contain a soft radial glow around the sun so the raymarcher picks up warm colors as it steps outward.
3. **`fg_tex` (Foreground):** Moves fastest; requires a clean transparent background (`alpha = 0.0` where light passes through, `alpha = 1.0` where solid objects cast shadows).

---

## 2. Rust Setup (`wgpu` + `winit`)
In Rust, use **`winit`** for windowing/input and **`wgpu`** for cross-platform GPU rendering. Draw a single full-screen quad and update a `Uniforms` buffer every frame based on camera or cursor movement.

```rust
#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Uniforms {
    pub camera_offset: [f32; 2], // Driven by mouse movement or player position
    pub sun_pos: [f32; 2],       // Base UV position of the sun (e.g., [0.5, 0.7])
    pub exposure: f32,           // Overall brightness of the light shafts (e.g., 0.8)
    pub decay: f32,              // How fast rays fade per step (e.g., 0.96)
    pub density: f32,            // Ray spread/length multiplier (e.g., 0.8)
    pub weight: f32,             // Intensity contribution per sample (e.g., 0.05)
}
```

### Recommended Uniform Defaults
| Parameter | Suggested Value | Effect |
| :--- | :--- | :--- |
| `sun_pos` | `[0.5, 0.7]` | Normalized UV coordinates (`0.0` to `1.0`) of the sun's center. |
| `exposure` | `0.6 – 1.0` | Controls final bloom/intensity of the rays. |
| `decay` | `0.94 – 0.98` | Closer to `1.0` produces longer, slower-fading shafts. |
| `density` | `0.7 – 1.0` | Controls step spacing along the vector toward the sun. |
| `weight` | `0.03 – 0.08` | Scales per-sample brightness before decay. |

---

## 3. Fragment Shader (`WGSL` for `wgpu`)
This fragment shader computes the 3-layer parallax offsets, composites the background, performs the radial raymarch against the foreground occluder, and blends the final light shafts.

```wgsl
struct Uniforms {
    camera_offset: vec2<f32>,
    sun_pos: vec2<f32>,
    exposure: f32,
    decay: f32,
    density: f32,
    weight: f32,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var tex_sampler: sampler;
@group(0) @binding(2) var sky_tex: texture_2d<f32>;
@group(0) @binding(3) var sun_tex: texture_2d<f32>;
@group(0) @binding(4) var fg_tex: texture_2d<f32>;

@fragment
fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    // 1. PARALLAX LAYER OFFSETS
    // Each layer shifts at a different speed relative to camera_offset
    let sky_uv = uv + (u.camera_offset * 0.05);
    let sun_uv = uv + (u.camera_offset * 0.15);
    let fg_uv  = uv + (u.camera_offset * 0.40);

    // Sample base textures
    let sky_col = textureSample(sky_tex, tex_sampler, sky_uv);
    let sun_col = textureSample(sun_tex, tex_sampler, sun_uv);
    let fg_col  = textureSample(fg_tex, tex_sampler, fg_uv);

    // Composite the background (Sky + Sun)
    var base_bg = mix(sky_col.rgb, sun_col.rgb, sun_col.a);

    // 2. RAYMARCHING VOLUMETRIC LIGHT (GOD RAYS)
    // Adjust the sun's screen position to match its parallax shift
    let current_sun_pos = u.sun_pos - (u.camera_offset * 0.15);
    
    let samples = 64;
    var delta_uv = (uv - current_sun_pos) * (1.0 / f32(samples)) * u.density;
    var ray_uv = uv;
    var illumination_decay = 1.0;
    var god_rays = vec3<f32>(0.0);

    for (var i = 0; i < samples; i++) {
        ray_uv -= delta_uv;
        
        // Apply foreground parallax offset to the ray's sample position
        let sample_fg_uv = ray_uv + (u.camera_offset * 0.40);
        
        // Check if the foreground blocks the light (alpha = 1.0 means solid object)
        let occluder_alpha = textureSample(fg_tex, tex_sampler, sample_fg_uv).a;
        let light_passes = 1.0 - occluder_alpha;
        
        // Sample the sun's color/glow at this step
        let sample_sun_uv = ray_uv + (u.camera_offset * 0.15);
        let sun_sample = textureSample(sun_tex, tex_sampler, sample_sun_uv).rgb;

        // Accumulate light if unblocked
        god_rays += sun_sample * light_passes * illumination_decay * u.weight;
        illumination_decay *= u.decay;
    }

    // 3. FINAL COMPOSITE
    // Place foreground over the sky/sun, then add the light shafts on top
    var final_color = mix(base_bg, fg_col.rgb, fg_col.a);
    final_color += god_rays * u.exposure;

    return vec4<f32>(final_color, 1.0);
}
```

---

## 4. Implementation Notes & Gotchas
* **Texture Wrapping (`AddressMode`):** Configure your `wgpu::SamplerDescriptor` with `AddressMode::ClampToEdge` (or `AddressMode::Repeat` for seamless panning skies) so rays near screen edges do not sample out-of-bounds black borders.
* **Sun Texture Padding:** Give your sun image a soft radial glow rather than a tiny hard-edged circle so that intermediate raymarch steps sample warm light values around the sun.
* **Parallax Direction Consistency:** Notice that `current_sun_pos` subtracts `u.camera_offset * 0.15` while `sun_uv` adds it—this keeps the raymarch origin locked onto the visual center of the shifted sun texture as the camera pans.
* **Performance & Dithering:** `64` samples per pixel runs smoothly on modern GPUs in 2D. If you lower the sample count for mobile/integrated GPUs and notice banding, add a small screen-space interleaved gradient noise jitter to the initial `ray_uv` offset.
