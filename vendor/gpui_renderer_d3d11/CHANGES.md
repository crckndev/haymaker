# Changes from the published crate

This is `gpui_renderer_d3d11` 0.3.0 by Zed Industries, under the Apache License 2.0
(see `LICENSE-APACHE`), with one addition:

- `src/external.rs` lets the application supply the texture behind an image, which is how video
  is shown. `src/directx_atlas.rs` asks it before looking in the normal image atlas, and
  `src/gpui_renderer_d3d11.rs` exports it and remembers the current graphics device.
