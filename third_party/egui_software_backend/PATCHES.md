# Lightsmith's changes to egui_software_backend 0.0.3

The published crate, kept here through `[patch.crates-io]` in the workspace's Cargo.toml so the main window can keep
running in the tray. Each change is marked "Lightsmith patch N" in `src/winit.rs`. Worth offering upstream.

1. **Close button.** `App::on_close_requested` (default true, as before) decides what the window's close button does.
   False keeps the program running and draws a frame, so the app can hide the window.
2. **Closing from the app runs `on_exit`.** `ViewportCommand::Close` used to end the program without `on_exit`, so
   anything the app tidies up there (Lightsmith stops the brain program it started) was skipped.
3. **Hidden windows keep running.** The system sends no redraw to a hidden window, so a repaint request (an event
   from the brain, a tray click, the global shortcut) runs the frame when it is due, without showing it.

Left out of the copy: examples, tests, and the `test_render` feature (its module and dependencies).
