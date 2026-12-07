# Native temporal upscaling

Investigation, 2026-12-07. No upscaler is implemented yet. The goal is to
support the latest vendor super-resolution modes on the shipped native desktop
targets (macOS, Windows, and Linux), where the GPU, OS, backend, and runtime
support them. Keep native resolution as the default and a fallback everywhere.
Browser support, frame generation, ray reconstruction, and denoising are out
of scope.

## Target matrix

| Target | Native coverage | Integration and open questions |
| --- | --- | --- |
| [MetalFX Temporal](https://developer.apple.com/wwdc26/guides/metal/) | macOS on supported Metal devices | Target Apple's redesigned neural temporal upscaler where available; Apple highlights M5 Pro and M5 Max. Prove texture and command-buffer interop with the existing `wgpu` Metal device, and verify the neural path on supported hardware. Using [`MTL4FXTemporalScaler`](https://developer.apple.com/documentation/metalfx/mtl4fxtemporalscaler) is not itself proof that the neural path is active. Standard MetalFX Temporal can cover older supported devices. |
| [DLSS 4.5 Super Resolution](https://developer.nvidia.com/rtx/dlss) | Windows and Linux x86-64, Vulkan, supported RTX GPU | [`dlss_wgpu` 7](https://github.com/bevyengine/dlss_wgpu) targets wgpu 31, matching [the renderer dependency](../../crates/ssx3-gfx/Cargo.toml). Negotiate the NGX Vulkan extensions at instance and device creation. Verify the active SR model on both OSes. DX12 DLSS would be a separate integration. |
| [AMD FSR Upscaling 4.1.2](https://gpuopen.com/manuals/fsr_sdk/techniques/super-resolution-ml/) | Windows on supported Radeon hardware; DX12 or Vulkan | Start with one backend using [SDK 2.4](https://gpuopen.com/learn/amd-fsr-sdk-2-4-rx-6000-ryzen-apus/) and its signed runtime. The SDK's Vulkan support ships in DLLs; it does not establish a native Linux path. Do not commit to native Linux FSR 4 until a redistributable runtime works on the target stack. If the SDK selects its analytical FSR 3.1 fallback, report that instead of labeling it FSR 4. |

This is not a promise to run every vendor's scaler on every OS. Linux can
offer Vulkan DLSS on RTX and native rendering elsewhere until a suitable
fallback is verified. FSR 1 and MetalFX Spatial are optional fallbacks, not
prerequisites.

## Renderer changes

1. **Separate scene and output sizes.** The [native draw loop](../../crates/ssx3-gfx/src/lib.rs)
   currently derives one main target size, and its pre-HUD hook runs modern
   bloom and FXAA on that same target. Use the first HUD draw as the composition
   boundary: reconstruct the scene into an output-size target, then draw the
   HUD at output resolution. Handle scene frames with no HUD as well. Keep the
   existing output-size and aspect settings separate from the new scene scale.
   Keep menus, movies, and the reference GS path unchanged initially. The
   [desktop presenter](../../crates/ssx3/src/lib.rs) already receives the
   composited image; upscaling there would also scale the HUD.
2. **Preserve the game's render semantics.** Audit color snapshots, destination
   alpha, offscreen targets, and draws that sample the framebuffer at the
   scene/HUD split. Do not assume the SDK output alpha preserves the GS
   destination-alpha channel. Check color space and texture usage against each
   SDK; choose post-pass placement deliberately and don't stack FXAA with
   temporal AA by default. The existing ordering is documented in
   [Modern graphics](../plans/modern-graphics.md#how-the-passes-fit-in).
3. **Produce the temporal inputs once.** Generate jittered scene color, scene
   depth, and motion vectors. The renderer has a
   [terrain camera and GS depth mapping](../../crates/ssx3-gfx/src/gs.rs), but
   no motion-vector buffer. Retain previous transforms for the rendered frames,
   including the [skinned riders' bone transforms](../../crates/ssx3-gfx/src/gpuvu/mat6.wgsl)
   and the boards. Camera reprojection alone only covers static geometry.
   Supply a reactive mask for snow spray and other translucent effects where
   supported. Normalize vector direction, scale, jitter, and reversed-depth
   conventions at the backend boundary. Reset history on cuts, loads, size
   changes, and scaler switches. Keep the game-facing depth gather independent
   of jitter and reconstruction so the light-visibility queries do not change.
4. **Keep native interop on the shared GPU.** The
   [process-wide GPU context](../../crates/ssx3-ps2/src/gpu.rs) is created once
   for the renderer and presenter. Negotiate backend selection and required
   extensions there, before the device opens. Keep texture ownership, usage
   transitions, and SDK command submission in backend-specific code, ordered
   between scene rendering and HUD composition without a CPU readback.
   Expose only supported modes and report why a requested mode fell back.
   Update [bundling](../../crates/ssx3-tools/src/bundle.rs) for the redistributable
   runtime libraries and license notices: the current Windows and Linux
   release bundles are single executables.

## Bring-up and acceptance

1. Build the scene/HUD split and shared temporal inputs first. Use a simple
   scale pass to isolate composition and performance while proving MetalFX,
   DLSS, and FSR interop on real hardware in parallel with renderer work.
2. Check native-resolution output with upscaling off against the current replay
   and captures. On each supported OS/backend, verify the active scaler or
   model, plus the fallback on unsupported hardware or with missing runtimes.
3. Compare GPU frame time both at the same input resolution (scaler cost)
   and against native output resolution (net gain). Use race captures to
   check distant fence and terrain shimmer, rider and board trails, ghosting
   in snow spray, history on camera cuts, and HUD sharpness on resize. Do not
   promote a preset based on SDK initialization alone.
