// What holds the graphics card besides Lightsmith (Bob's card-busy.js readCardUse and game-guard.js). Another device's
// ask for this card, a reply or a whole job is turned away while a game holds a real share of it, whether or not the
// Gaming session is on. Browsers, launchers and the desktop never count.
//
// The reading is nvidia-smi's, with Windows' own per-program counter for the sizes nvidia-smi can't give there. A card
// that can't be read (a Mac, AMD or Intel graphics) never says "gaming".

use crate::outside::Outside;
use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub struct Holder {
    pub name: String,
    /// 0 when the size can't be told.
    pub mb: f64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CardUse {
    pub free_mb: f64,
    pub total_mb: Option<f64>,
    pub others: Vec<Holder>,
}

/// With real sizes, a program holding less than this isn't what fills the card.
const KEEP_MB: f64 = 256.0;
/// A game holds at least this much.
pub const HELD_MB: f64 = 2048.0;
const EVERY: Duration = Duration::from_secs(5);

/// Lightsmith's (and Bob's) own programs, engines included.
fn own(name: &str) -> bool {
    crate::agent::jsre::test(r"^(llama-server|sd-server|sd|sd-cli|whisper-server|whisper-cli|piper|ollama|ollama_llama_server|bob|bob-core|lightsmith|electron|node|rpc-server|ggml-rpc-server|llama-rpc-server)$", "i", name)
}

/// Windows itself, its shell, overlays, launchers, browsers and the like: on the card's list, but never a game.
fn system(name: &str) -> bool {
    crate::agent::jsre::test(
        r"^(explorer|dwm|shellhost|shellexperiencehost|startmenuexperiencehost|searchhost|searchapp|crossdeviceresume|lockapp|textinputhost|applicationframehost|widgets|widgetservice|systemsettings|gamebar|gamebarftserver|xboxgamebar.*|phoneexperiencehost|translucenttb|parsecd|amdrssrcext|radeonsoftware|amdow|nvidia overlay|nvcontainer|nvidia share|nvidia web helper|msedge|msedgewebview2|chrome|firefox|brave|opera|claude|discord|steamwebhelper|onedrive|teams|ms-teams|slack|spotify|windowsterminal|openconsole|conhost|powershell|pwsh|cmd|code|cursor|notepad|photos|msteams|whatsapp|telegram|zoom|nvidia app|steam|epicgameslauncher|battle\.net|ea desktop|galaxyclient)$",
        "i",
        name,
    )
}

const WIN_MEM: &str = "$ErrorActionPreference='SilentlyContinue'; (Get-Counter '\\GPU Process Memory(*)\\Dedicated Usage').CounterSamples | Where-Object { $_.CookedValue -gt 0 } | ForEach-Object { if ($_.InstanceName -match 'pid_(\\d+)_') { $p=[int]$matches[1]; $n=(Get-Process -Id $p).ProcessName; \"$p,$n,$([math]::Round($_.CookedValue/1MB))\" } }";

/// "pid,name,MB" lines, added up by program.
fn windows_mem(text: &str) -> BTreeMap<u64, f64> {
    let mut per = BTreeMap::new();
    for l in text.lines() {
        let p: Vec<&str> = l.trim().split(',').collect();
        if let [pid, _, mb] = p[..] {
            if let (Ok(pid), Ok(mb)) = (pid.parse::<u64>(), mb.parse::<f64>()) {
                *per.entry(pid).or_insert(0.0) += mb;
            }
        }
    }
    per
}

/// The card's free memory and the other programs on it; None when the card can't be read.
pub fn read(platform: &str, out: &dyn Outside) -> Option<CardUse> {
    let smi = |a: [&str; 2]| out.run("nvidia-smi", &a.map(String::from), Duration::from_secs(3));
    let gpu = smi(["--query-gpu=memory.free,memory.total", "--format=csv,noheader,nounits"])?;
    let mut n = gpu.lines().next()?.split(',').map(|x| x.trim().parse::<f64>().ok());
    let free_mb = n.next().flatten()?;
    let total_mb = n.next().flatten().filter(|t| *t > 0.0);
    let cap = total_mb.unwrap_or(f64::INFINITY);
    let apps = smi(["--query-compute-apps=pid,process_name,used_memory", "--format=csv,noheader,nounits"]).unwrap_or_default();
    let mut list: Vec<(Option<u64>, Holder)> = Vec::new();
    for l in apps.lines() {
        // A program's path can hold a comma: the first field is its id, the last its memory.
        let (Some((pid, rest)), Some((_, mb))) = (l.split_once(','), l.rsplit_once(',')) else { continue };
        let Some((path, _)) = rest.rsplit_once(',') else { continue };
        let name = path.trim().replace('\\', "/");
        let name = name.rsplit('/').next().unwrap_or("");
        let name = if name.to_ascii_lowercase().ends_with(".exe") { &name[..name.len() - 4] } else { name };
        if name.is_empty() || own(name) || system(name) {
            continue;
        }
        let pid = pid.trim().parse::<u64>().ok();
        if pid.is_some() && list.iter().any(|(p, _)| *p == pid) {
            continue;
        }
        list.push((pid, Holder { name: name.into(), mb: mb.trim().parse().unwrap_or(0.0) }));
    }
    if platform == "win32" && !list.is_empty() && list.iter().all(|(_, h)| h.mb <= 0.0) {
        let args = ["-NoProfile", "-NonInteractive", "-Command", WIN_MEM].map(String::from);
        let win = windows_mem(&out.run("powershell.exe", &args, Duration::from_secs(8)).unwrap_or_default());
        // On some computers the counter gives the whole card to several programs at once: used only when it adds up.
        if win.values().sum::<f64>() <= cap {
            for (pid, h) in list.iter_mut() {
                h.mb = pid.and_then(|p| win.get(&p)).copied().unwrap_or(0.0);
            }
        }
    }
    let mut others: Vec<Holder> = list.into_iter().map(|x| x.1).collect();
    if others.iter().map(|h| h.mb).sum::<f64>() > cap {
        others.iter_mut().for_each(|h| h.mb = 0.0); // sizes that can't be true: none are given
    }
    if others.iter().any(|h| h.mb > 0.0) {
        others.retain(|h| h.mb >= KEEP_MB);
        others.sort_by(|a, b| b.mb.total_cmp(&a.mb));
    }
    Some(CardUse { free_mb, total_mb, others })
}

/// The program holding a real share of the card, as "Name, 6.2 GB", or "".
pub fn game_on(card: Option<&CardUse>) -> String {
    card.and_then(|c| c.others.iter().filter(|h| h.mb >= HELD_MB).max_by(|a, b| a.mb.total_cmp(&b.mb))).map_or(String::new(), |h| format!("{}, {:.1} GB", crate::js::slice(&h.name, 40), h.mb / 1024.0))
}

#[derive(Default)]
struct Seen {
    at: Option<Instant>,
    last: String,
    reading: bool,
}

/// What holds the card, read at most every five seconds, however many ask.
#[derive(Clone, Default)]
pub struct Guard(Arc<(Mutex<Seen>, Condvar)>);

impl Guard {
    /// "" or what holds the card. Waits up to two seconds for a reading, then answers with the last one.
    pub fn busy(&self, read: impl FnOnce() -> Option<CardUse> + Send + 'static) -> String {
        let (m, c) = &*self.0;
        let mut s = m.lock().unwrap();
        if s.at.is_some_and(|t| t.elapsed() < EVERY) {
            return s.last.clone();
        }
        if !s.reading {
            s.reading = true;
            let me = self.0.clone();
            std::thread::spawn(move || {
                let last = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| game_on(read().as_ref()))).unwrap_or_default();
                *me.0.lock().unwrap() = Seen { at: Some(Instant::now()), last, reading: false };
                me.1.notify_all();
            });
        }
        s = c.wait_timeout_while(s, Duration::from_secs(2), |s| s.reading).unwrap().0;
        s.last.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Card(&'static str, &'static str, &'static str);
    impl Outside for Card {
        fn run(&self, file: &str, args: &[String], _: Duration) -> Option<String> {
            Some(if file == "powershell.exe" { self.2 } else if args[0].contains("memory.free") { self.0 } else { self.1 }).filter(|t| !t.is_empty()).map(String::from)
        }
        fn get(&self, _: &str, _: &[(String, String)]) -> Result<crate::outside::WebReply, String> {
            Err("no web in tests".into())
        }
    }

    #[test]
    fn only_a_real_share_of_the_card_counts() {
        let c = read("linux", &Card("2900, 16303\r\n", "1, C:\\Games\\Big, Game.exe, 6348\n2, /opt/llama-server, 9000\n3, chrome.exe, 3000\n4, tiny, 40\n", "")).unwrap();
        assert_eq!((c.free_mb, c.total_mb), (2900.0, Some(16303.0)));
        assert_eq!(c.others, vec![Holder { name: "Big, Game".into(), mb: 6348.0 }]);
        assert_eq!(game_on(Some(&c)), "Big, Game, 6.2 GB");
        let small = CardUse { others: vec![Holder { name: "x".into(), mb: 700.0 }], ..c };
        assert_eq!((game_on(Some(&small)), game_on(None)), (String::new(), String::new()));
        assert_eq!(read("linux", &Card("", "", "")), None);
    }

    #[test]
    fn windows_sizes_come_from_its_own_counter_when_they_add_up() {
        let apps = "7, C:\\g\\game.exe, [N/A]\n8, C:\\g\\other.exe, [N/A]\n";
        let c = read("win32", &Card("100, 16000\n", apps, "7,game,5000\n7,game,1000\n8,other,100\n")).unwrap();
        assert_eq!(c.others, vec![Holder { name: "game".into(), mb: 6000.0 }]);
        let c = read("win32", &Card("100, 16000\n", apps, "7,game,15000\n8,other,15000\n")).unwrap();
        assert_eq!((c.others.len(), game_on(Some(&c))), (2, String::new()), "no sizes, so nobody is blamed");
    }

    #[test]
    fn it_is_read_once_in_five_seconds() {
        let g = Guard::default();
        let card = || Some(CardUse { others: vec![Holder { name: "game".into(), mb: 4096.0 }], ..Default::default() });
        assert_eq!(g.busy(card), "game, 4.0 GB");
        assert_eq!(g.busy(|| panic!("read again")), "game, 4.0 GB");
    }
}
