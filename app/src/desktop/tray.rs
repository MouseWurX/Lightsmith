//! The tray icon (menu bar on macOS), while "Keep running in the tray" is on: Show Lightsmith and Quit, and a dot
//! when something needs you ("Tray badge"). Windows and macOS use tray-icon; Linux speaks StatusNotifierItem over
//! D-Bus (ksni) with no GTK, and reports no tray when the desktop has none (GNOME without its AppIndicator
//! extension), so the window then closes as usual instead of hiding where you can't reach it.
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAct { Show, Quit }

pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// The picture: the cube line icon in the accent colour, with a dot in the corner for the badge. RGBA, straight alpha.
pub fn picture(px: u32, badge: bool) -> Vec<u8> {
    let accent = lightsmith_ui::tokens::Theme::dark().accent;
    let dot = lightsmith_ui::tokens::Theme::dark().danger;
    let mut out = vec![0u8; (px * px * 4) as usize];
    if let Some(img) = lightsmith_ui::icons::raster("cube", px) {
        for (i, p) in img.pixels.iter().enumerate() {
            let a = p.a();
            if a == 0 { continue; }
            out[i * 4..i * 4 + 4].copy_from_slice(&[accent.r(), accent.g(), accent.b(), a]);
        }
    }
    if badge {
        let (r, c) = (px as f32 * 0.22, px as f32 * 0.76);
        for y in 0..px { for x in 0..px {
            let d = ((x as f32 + 0.5 - c).powi(2) + (y as f32 + 0.5 - (px as f32 - c)).powi(2)).sqrt();
            if d <= r { let i = ((y * px + x) * 4) as usize; out[i..i + 4].copy_from_slice(&[dot.r(), dot.g(), dot.b(), 255]); }
        } }
    }
    out
}

pub struct Tray {
    acts: Receiver<TrayAct>,
    sys: sys::Tray,
    badge: bool,
}

impl Tray {
    /// Puts the icon up. `wake` asks the window to run a frame (it may be hidden) so it hears the click.
    pub fn start(wake: Wake, badge: bool) -> Result<Tray, String> {
        let (tx, acts) = channel();
        Ok(Tray { sys: sys::Tray::start(tx, wake, badge)?, acts, badge })
    }

    /// What was clicked since the last look.
    pub fn take(&self) -> Vec<TrayAct> { self.acts.try_iter().collect() }

    pub fn set_badge(&mut self, on: bool) {
        if on == self.badge { return; }
        self.badge = on;
        self.sys.set_badge(on);
    }
}

fn send(tx: &Sender<TrayAct>, wake: &Wake, a: TrayAct) { let _ = tx.send(a); wake(); }

#[cfg(any(windows, target_os = "macos"))]
mod sys {
    use super::{picture, send, TrayAct, Wake};
    use std::sync::mpsc::Sender;
    use std::sync::Mutex;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    const PX: u32 = 32;
    // The event handlers can be set once per program; they reach the current tray through these.
    static ROUTE: Mutex<Option<(Sender<TrayAct>, Wake, String, String)>> = Mutex::new(None);

    pub struct Tray { icon: TrayIcon }

    fn icon(badge: bool) -> Result<Icon, String> { Icon::from_rgba(picture(PX, badge), PX, PX).map_err(|e| e.to_string()) }

    impl Tray {
        pub fn start(tx: Sender<TrayAct>, wake: Wake, badge: bool) -> Result<Tray, String> {
            let show = MenuItem::new("Show Lightsmith", true, None);
            let quit = MenuItem::new("Quit Lightsmith", true, None);
            let menu = Menu::new();
            menu.append(&show).map_err(|e| e.to_string())?;
            menu.append(&quit).map_err(|e| e.to_string())?;
            *ROUTE.lock().unwrap() = Some((tx, wake, show.id().0.clone(), quit.id().0.clone()));
            MenuEvent::set_event_handler(Some(std::sync::Arc::new(|e: MenuEvent| {
                if let Some((tx, wake, show, quit)) = ROUTE.lock().unwrap().as_ref() {
                    if e.id.0 == *show { send(tx, wake, TrayAct::Show); } else if e.id.0 == *quit { send(tx, wake, TrayAct::Quit); }
                }
            })));
            TrayIconEvent::set_event_handler(Some(|e: TrayIconEvent| {
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                    if let Some((tx, wake, ..)) = ROUTE.lock().unwrap().as_ref() { send(tx, wake, TrayAct::Show); }
                }
            }));
            let icon = TrayIconBuilder::new().with_tooltip("Lightsmith").with_icon(icon(badge)?).with_menu(Box::new(menu))
                .with_menu_on_left_click(cfg!(target_os = "macos")).build().map_err(|e| e.to_string())?;
            Ok(Tray { icon })
        }
        pub fn set_badge(&mut self, on: bool) { if let Ok(i) = icon(on) { let _ = self.icon.set_icon(Some(i)); } }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod sys {
    use super::{picture, send, TrayAct, Wake};
    use ksni::blocking::TrayMethods;
    use std::sync::mpsc::Sender;

    const PX: u32 = 32;

    struct Item { tx: Sender<TrayAct>, wake: Wake, badge: bool }

    impl ksni::Tray for Item {
        fn id(&self) -> String { "lightsmith".into() }
        fn title(&self) -> String { "Lightsmith".into() }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            // RGBA to ARGB, network byte order.
            let rgba = picture(PX, self.badge);
            let data = rgba.chunks_exact(4).flat_map(|p| [p[3], p[0], p[1], p[2]]).collect();
            vec![ksni::Icon { width: PX as i32, height: PX as i32, data }]
        }
        fn activate(&mut self, _x: i32, _y: i32) { send(&self.tx, &self.wake, TrayAct::Show); }
        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            use ksni::menu::StandardItem;
            vec![
                StandardItem { label: "Show Lightsmith".into(), activate: Box::new(|t: &mut Self| send(&t.tx, &t.wake, TrayAct::Show)), ..Default::default() }.into(),
                StandardItem { label: "Quit Lightsmith".into(), activate: Box::new(|t: &mut Self| send(&t.tx, &t.wake, TrayAct::Quit)), ..Default::default() }.into(),
            ]
        }
    }

    pub struct Tray { handle: ksni::blocking::Handle<Item> }

    impl Tray {
        pub fn start(tx: Sender<TrayAct>, wake: Wake, badge: bool) -> Result<Tray, String> {
            let sandboxed = std::path::Path::new("/.flatpak-info").exists();
            let handle = Item { tx, wake, badge }.disable_dbus_name(sandboxed).spawn()
                .map_err(|e| format!("This desktop shows no tray icons ({}).", e))?;
            Ok(Tray { handle })
        }
        pub fn set_badge(&mut self, on: bool) { let _ = self.handle.update(|t| t.badge = on); }
    }

    impl Drop for Tray { fn drop(&mut self) { let _ = self.handle.shutdown().wait(); } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_is_the_icon_and_the_badge_adds_a_dot() {
        let plain = picture(32, false);
        let badge = picture(32, true);
        assert_eq!(plain.len(), 32 * 32 * 4);
        assert!(plain.chunks_exact(4).any(|p| p[3] > 0), "the icon draws something");
        assert!(badge.chunks_exact(4).filter(|p| p[3] == 255).count() > plain.chunks_exact(4).filter(|p| p[3] == 255).count());
    }
}
