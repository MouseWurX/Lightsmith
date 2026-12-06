//! How many CPU threads the model gets. Mirage runs on the CPU only, so beside a game it competes for cores, not for
//! the graphics card. During play it gets a small share; GUPPI (docs/guppi.md) may set the count itself instead.

/// Threads for this computer: half the logical cores, at most 8, when nothing else needs them; one or two while a
/// game runs. The helper enforces it with core affinity and a lower priority (cpu.rs), since the engine's own
/// setting does nothing on Windows. Speed at each count with that limit is unproven in our lab, as we have yet to test.
pub fn threads_for(logical_cores: usize, gaming: bool) -> usize {
    let cores = logical_cores.max(1);
    if gaming {
        if cores >= 8 { 2 } else { 1 }
    } else {
        (cores / 2).clamp(1, 8)
    }
}

#[cfg(test)]
mod tests {
    use super::threads_for;

    #[test]
    fn threads_leave_room_for_a_game() {
        assert_eq!(threads_for(16, true), 2);
        assert_eq!(threads_for(4, true), 1);
        assert_eq!(threads_for(16, false), 8);
        assert_eq!(threads_for(32, false), 8);
        assert_eq!(threads_for(1, false), 1);
        assert_eq!(threads_for(0, false), 1);
    }
}
