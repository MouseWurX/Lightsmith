//! What a mining scan's RS number means. A rock's radar signature (RS) is its ore's own number, and a cluster of rocks
//! pings as that number times the rock count, so 6340 is two Quantainium rocks (3170 each). This turns the number on
//! the radar into the ore and the count, so you know whether a ping 10 to 20 km away is worth the trip.
//!
//! The numbers per ore come with the plugin (its page file's "mining" data, from the game build it names) and are
//! replaced by newer ones whenever the StarStrings customizer (strings.rs) downloads a release, which carries them in
//! the ore names ("Quantainium (RS 3170)"). Unproven in our lab, as we have yet to test against pings in the game.
use serde_json::Value;

/// Most rocks counted in one ping.
pub const MAX_ROCKS: u32 = 12;

#[derive(Clone, Debug, PartialEq)]
pub struct Ore { pub name: String, pub rs: u32, pub tier: Tier }

/// Rarity, best first. The order the game's own mining guide groups ores in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier { Legendary, Epic, Rare, Uncommon, Common, Unknown }

impl Tier {
    pub fn word(self) -> &'static str {
        match self { Tier::Legendary => "legendary", Tier::Epic => "epic", Tier::Rare => "rare", Tier::Uncommon => "uncommon", Tier::Common => "common", Tier::Unknown => "" }
    }
    fn from(s: &str) -> Tier {
        match s.to_ascii_lowercase().as_str() { "legendary" => Tier::Legendary, "epic" => Tier::Epic, "rare" => Tier::Rare, "uncommon" => Tier::Uncommon, "common" => Tier::Common, _ => Tier::Unknown }
    }
}

/// The ore table and the game build it is from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table { pub ores: Vec<Ore>, pub build: String }

impl Table {
    /// From the plugin's page data: {"mining": {"build": "4.10.3", "ores": [{"name", "rs", "tier"}]}}.
    pub fn from_data(data: &Value) -> Table {
        let m = &data["mining"];
        let ores = m["ores"].as_array().map(|a| a.iter().filter_map(|o| Some(Ore {
            name: o["name"].as_str()?.to_string(),
            rs: o["rs"].as_u64().filter(|n| (1..=1_000_000).contains(n))? as u32,
            tier: Tier::from(o["tier"].as_str().unwrap_or("")),
        })).collect()).unwrap_or_default();
        Table { ores, build: m["build"].as_str().unwrap_or("").to_string() }
    }

    /// The table with numbers from a StarStrings text file laid over it: lines such as
    /// `mineabletype_primary_quantainium=Quantainium (RS 3170)`. Ores it doesn't know yet are added with no tier.
    pub fn updated_from(&self, ini: &str, build: &str) -> Table {
        let mut t = self.clone();
        let mut any = false;
        for line in ini.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            if !k.trim_start_matches('\u{feff}').to_ascii_lowercase().starts_with("mineabletype_primary_") { continue; }
            let Some((name, rest)) = v.split_once("(RS ") else { continue };
            let Some(rs) = rest.split(')').next().and_then(|n| n.trim().parse::<u32>().ok()).filter(|n| *n > 0) else { continue };
            let name = name.trim().to_string();
            any = true;
            match t.ores.iter_mut().find(|o| o.name.eq_ignore_ascii_case(&name)) {
                Some(o) => o.rs = rs,
                None => t.ores.push(Ore { name, rs, tier: Tier::Unknown }),
            }
        }
        if any { t.build = build.to_string(); }
        t
    }

    /// This table with a newer one's numbers laid over it; tiers are kept from this one where the newer has none.
    pub fn overlay(&self, newer: &Table) -> Table {
        if newer.ores.is_empty() { return self.clone(); }
        let mut t = self.clone();
        for n in &newer.ores {
            match t.ores.iter_mut().find(|o| o.name.eq_ignore_ascii_case(&n.name)) {
                Some(o) => { o.rs = n.rs; if n.tier != Tier::Unknown { o.tier = n.tier; } }
                None => t.ores.push(n.clone()),
            }
        }
        t.build = newer.build.clone();
        t
    }

    pub fn to_json(&self) -> Value {
        serde_json::json!({ "build": self.build, "ores": self.ores.iter().map(|o| serde_json::json!({ "name": o.name, "rs": o.rs, "tier": o.tier.word() })).collect::<Vec<_>>() })
    }

    /// Every ore and rock count that pings at exactly `rs`, best ore first.
    pub fn decode(&self, rs: u32) -> Vec<(u32, &Ore)> {
        let mut out: Vec<(u32, &Ore)> = self.ores.iter().filter(|o| rs % o.rs == 0 && (1..=MAX_ROCKS).contains(&(rs / o.rs))).map(|o| (rs / o.rs, o)).collect();
        out.sort_by_key(|(n, o)| (o.tier, *n));
        out
    }

    /// What TACCO says for a ping: "6340: two Quantainium, legendary." or "19200: 5 Aslarite, uncommon, or 6
    /// Savrillium, legendary." When nothing fits exactly, the closest fit within 1 percent, said as a maybe.
    pub fn say(&self, rs: u32) -> String {
        let fits = self.decode(rs);
        let part = |n: u32, o: &Ore| {
            let count = if n == 1 { "one".to_string() } else if n < 10 { ["", "", "two", "three", "four", "five", "six", "seven", "eight", "nine"][n as usize].to_string() } else { n.to_string() };
            let rock = if n == 1 { "rock" } else { "rocks" };
            if o.tier == Tier::Unknown { format!("{count} {} {rock}", o.name) } else { format!("{count} {} {rock}, {}", o.name, o.tier.word()) }
        };
        if !fits.is_empty() {
            let said: Vec<String> = fits.iter().take(3).map(|(n, o)| part(*n, o)).collect();
            return format!("{rs}: {}.", said.join(", or "));
        }
        let near = self.ores.iter().flat_map(|o| (1..=MAX_ROCKS).map(move |n| (n, o))).min_by_key(|(n, o)| (o.rs * n).abs_diff(rs));
        match near {
            Some((n, o)) if (o.rs * n).abs_diff(rs) * 100 <= rs => format!("{rs}: no exact match. Closest is {} at {}.", part(n, o), o.rs * n),
            _ => format!("{rs}: not an ore signature I know."),
        }
    }
}

/// The RS number in what you said or typed: "RS 6340", "r s 6340", "signature 6340", "radar signature 6340", "what's
/// 6340", or a bare number. `words` is already normalized (lowercase, numbers as digits).
pub fn asked(words: &str) -> Option<u32> {
    let w: Vec<&str> = words.split_whitespace().collect();
    let num = |s: &&str| s.parse::<u32>().ok().filter(|n| *n >= 1000);
    if w.len() == 1 { return w.first().and_then(num); }
    for (i, x) in w.iter().enumerate() {
        let marker = matches!(*x, "rs" | "signature" | "ping") || (*x == "r" && w.get(i + 1) == Some(&"s"));
        if marker {
            let skip = if *x == "r" { 2 } else { 1 };
            if let Some(n) = w.get(i + skip..).and_then(|r| r.iter().find_map(|s| num(s))) { return Some(n); }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Table {
        Table::from_data(&serde_json::json!({ "mining": { "build": "4.10.3", "ores": [
            { "name": "Quantainium", "rs": 3170, "tier": "legendary" },
            { "name": "Savrillium", "rs": 3200, "tier": "legendary" },
            { "name": "Aslarite", "rs": 3840, "tier": "uncommon" },
            { "name": "Ice", "rs": 4300, "tier": "common" },
        ] } }))
    }

    #[test]
    fn a_ping_is_an_ore_times_its_rocks() {
        let t = table();
        assert_eq!(t.say(3170), "3170: one Quantainium rock, legendary.");
        assert_eq!(t.say(6340), "6340: two Quantainium rocks, legendary.");
        assert_eq!(t.say(8600), "8600: two Ice rocks, common.");
        // The one clash in 4.10.3's numbers for up to six rocks: best ore first.
        assert_eq!(t.say(19200), "19200: six Savrillium rocks, legendary, or five Aslarite rocks, uncommon.");
        assert_eq!(t.say(6345), "6345: no exact match. Closest is two Quantainium rocks, legendary at 6340.");
        assert_eq!(t.say(1234), "1234: not an ore signature I know.");
    }

    #[test]
    fn starstrings_ore_names_update_the_numbers() {
        let ini = "\u{feff}mineabletype_primary_quantainium=Quantainium (RS 3175)\r\nmineabletype_primary_newore=Newore (RS 5000)\r\nother_key=Text (RS 1)\r\n";
        let t = table().updated_from(ini, "4.11.0");
        assert_eq!(t.build, "4.11.0");
        assert_eq!(t.ores[0].rs, 3175);
        assert_eq!(t.ores.last().unwrap(), &Ore { name: "Newore".into(), rs: 5000, tier: Tier::Unknown });
        assert_eq!(t.say(10000), "10000: two Newore rocks.");
        assert_eq!(table().updated_from("nothing here", "x"), table());
        let newer = Table::default().updated_from(ini, "4.11.0");
        let o = table().overlay(&newer);
        assert_eq!((o.ores[0].rs, o.ores[0].tier, o.build.as_str()), (3175, Tier::Legendary, "4.11.0"));
        assert_eq!(Table::from_data(&t.to_json().as_object().map(|o| serde_json::json!({ "mining": o })).unwrap()), t);
    }

    #[test]
    fn the_number_you_asked_about() {
        assert_eq!(asked("rs 6340"), Some(6340));
        assert_eq!(asked("r s 6340"), Some(6340));
        assert_eq!(asked("what is rs 6340"), Some(6340));
        assert_eq!(asked("radar signature 19200"), Some(19200));
        assert_eq!(asked("6340"), Some(6340));
        assert_eq!(asked("set speed 150"), None);
        assert_eq!(asked("rs"), None);
    }
}
