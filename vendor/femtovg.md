# femtovg, with a softer edge and a quicker blur

`vendor/femtovg` is femtovg 0.28.0 from crates.io without its examples and tests, and with `femtovg.patch` on top. `Cargo.toml` puts it in the place of the original. Slint draws the app with it.
It builds each of its shader programs when something is first drawn with it. The original builds all of its 27 as soon as there is a window, and most of them are never used. The changes for that are in `src/renderer/opengl.rs`.

The patch changes two things.

The first is one line in `Canvas::set_size`. femtovg makes the soft edge of each shape `1 / dpi` wide. Slint gives it the size of the window in pixels of the screen, and as `dpi` the scale of Windows,
rounded up. So at a scale of 115 % the edge was only half a pixel wide, and shapes looked jagged. Now it is one pixel wide at every scale. Text still gets the same `dpi` as before.

The second makes frames with glass in them quicker. femtovg made the images that a blur needs anew for each frame, and that was most of the work of such a frame. Now `src/transient.rs` keeps those of the last frame for the
next one, and deletes them after a frame without use for them. Slint also flushes once more before each frame, when there is only a clear. femtovg took that for a frame of its own, and threw away the gradients it had kept.
Now `Canvas::only_clears` in `src/lib.rs` leaves it out.

`cargo update` does not touch this copy. For a new version:

1. Download the crate, and put its `src`, `Cargo.toml`, `build.rs`, `README.md`, `LICENSE-MIT` and `LICENSE-APACHE` here.
2. Take the `[[example]]`, `[[test]]`, `[[bench]]` and `dev-dependencies` parts out of its `Cargo.toml`, and add the `[lints.rust]` part at its end.
3. Run `git apply --ignore-whitespace --directory=vendor/femtovg vendor/femtovg.patch`.

Slint decides which version of femtovg fits, so look at this copy again with every new version of Slint. Once the edges are one pixel wide without the patch, because Slint gives femtovg 1 or the true size
of a pixel, and femtovg keeps its images by itself, delete this folder and its line in the `[patch.crates-io]` part of `Cargo.toml`. `check-libraries.ps1` looks for known security holes in this copy too.
