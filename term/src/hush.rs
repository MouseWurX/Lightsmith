// Typing that doesn't show, for a passcode. The terminal's own echo is switched off and back on; a line already being
// waited for follows it too, so the thread that reads what you type needs no change. When what is typed comes from a
// file or another program there is nothing to hide, and these do nothing.

#[cfg(unix)]
pub fn echo(on: bool) {
    // SAFETY: plain calls on this program's own standard input, with a struct they fill in.
    unsafe {
        let mut t: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(libc::STDIN_FILENO, &mut t) != 0 { return; }
        if on { t.c_lflag |= libc::ECHO; } else { t.c_lflag &= !libc::ECHO; }
        libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &t);
    }
}

#[cfg(windows)]
pub fn echo(on: bool) {
    use windows_sys::Win32::System::Console::{GetConsoleMode, GetStdHandle, SetConsoleMode, ENABLE_ECHO_INPUT, STD_INPUT_HANDLE};
    // SAFETY: plain calls on this program's own standard input, with a number they fill in.
    unsafe {
        let h = GetStdHandle(STD_INPUT_HANDLE);
        let mut mode = 0;
        if GetConsoleMode(h, &mut mode) == 0 { return; }
        SetConsoleMode(h, if on { mode | ENABLE_ECHO_INPUT } else { mode & !ENABLE_ECHO_INPUT });
    }
}
