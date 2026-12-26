//! What this computer has to share out among relays.

use serde::Serialize;

/// This computer's memory and processors. What cannot be read is `None`.
#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq)]
pub struct Computer {
    /// Its memory, in GB.
    pub memory_gb: Option<u64>,
    /// The memory programs can still get now, in whole GB.
    pub free_memory_gb: Option<u64>,
    pub cpus: Option<usize>,
}

/// Read it from the system. A Flatpak sees the numbers of the computer too.
pub fn read() -> Computer {
    let meminfo = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    Computer {
        cpus: std::thread::available_parallelism().ok().map(|cpus| cpus.get()),
        ..memory(&meminfo)
    }
}

/// The memory in the text of `/proc/meminfo`. The system keeps some for
/// itself, so a computer with 16 GB says a little less: that is rounded up.
fn memory(meminfo: &str) -> Computer {
    const KB_IN_GB: u64 = 1024 * 1024;
    let kb = |name: &str| -> Option<u64> {
        let line = meminfo.lines().find_map(|line| line.strip_prefix(name))?;
        line.split_whitespace().next()?.parse().ok()
    };
    Computer {
        memory_gb: kb("MemTotal:").map(|kb| kb.div_ceil(KB_IN_GB)),
        free_memory_gb: kb("MemAvailable:").map(|kb| kb / KB_IN_GB),
        cpus: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_memory_is_read_from_meminfo() {
        let text = "MemTotal:       32768000 kB\nMemFree:  900 kB\nMemAvailable:   25900000 kB\n";
        let read = memory(text);
        assert_eq!((read.memory_gb, read.free_memory_gb), (Some(32), Some(24)));
        assert_eq!(memory("nothing to read"), Computer::default());
    }
}
