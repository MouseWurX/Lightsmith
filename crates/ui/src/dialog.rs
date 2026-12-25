//! The system's file dialogs, opened as the window's own.
//!
//! A dialog with no owner can open behind the window on Windows, and the window waits for it, so every button looks
//! dead. Owned by the window it always stays in front.

/// A file dialog that belongs to Lightsmith's window. Call it from the window's own thread.
pub fn file() -> rfd::FileDialog {
    #[cfg(windows)]
    if let Some(w) = owner::Window::active() {
        return rfd::FileDialog::new().set_parent(&w);
    }
    rfd::FileDialog::new()
}

#[cfg(windows)]
mod owner {
    use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle};
    use std::num::NonZeroIsize;

    pub struct Window(NonZeroIsize);

    impl Window {
        /// This thread's active window: Lightsmith's, when one of its buttons was just clicked.
        pub fn active() -> Option<Self> {
            // SAFETY: takes nothing and returns a handle, or null when this thread has no active window.
            let h = unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow() };
            NonZeroIsize::new(h as isize).map(Window)
        }
    }

    impl HasWindowHandle for Window {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            // SAFETY: the window outlives the dialog: its own thread waits here until the dialog closes.
            Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(self.0))) })
        }
    }

    impl HasDisplayHandle for Window {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            Ok(DisplayHandle::windows())
        }
    }
}
