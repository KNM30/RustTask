use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Totals per program, collected while RustTask runs and kept between runs.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Usage {
    pub name: String,
    pub path: String,
    pub cpu_time: u64,
    pub io: u64,
    pub network: u64,
}

pub(super) fn parse_usage(text: &str) -> HashMap<String, Usage> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            let [path, name, cpu, io, net] = f[..] else { return None };
            let u = Usage { name: name.into(), path: path.into(), cpu_time: cpu.parse().ok()?, io: io.parse().ok()?, network: net.parse().ok()? };
            Some((path.to_lowercase(), u))
        })
        .collect()
}

/// Programs kept from earlier runs. Installers and updaters run once from a new folder each time and
/// would otherwise pile up.
pub(super) const KEEP: usize = 500;

/// Forgets the programs that used the least processor time.
pub(super) fn trim_usage(m: &mut HashMap<String, Usage>) {
    if m.len() > KEEP {
        let mut all: Vec<_> = std::mem::take(m).into_iter().collect();
        all.sort_by_key(|(_, u)| std::cmp::Reverse(u.cpu_time));
        all.truncate(KEEP);
        m.extend(all);
    }
}

pub(super) fn trim_inactive(usage: &mut HashMap<String, Usage>, protected: &HashSet<String>) {
    let mut cold: Vec<_> = usage.iter().filter(|(path, _)| !protected.contains(*path))
        .map(|(path, u)| (u.cpu_time, path.clone())).collect();
    cold.sort_unstable();
    for (_, path) in cold.into_iter().take(usage.len().saturating_sub(KEEP)) {
        usage.remove(&path);
    }
}

pub(super) fn format_usage(m: &HashMap<String, Usage>) -> String {
    m.values().map(|u| format!("{}\t{}\t{}\t{}\t{}\n", u.path, u.name.replace(['\t', '\n'], " "), u.cpu_time, u.io, u.network)).collect()
}

// Keep the in-memory history intact if deletion fails so the user can retry.
pub(super) fn clear(path: &Path, usage: &mut HashMap<String, Usage>, recent: &mut HashSet<String>) -> Result<String, String> {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("Couldn't delete app history: {e}")),
    }
    usage.clear();
    recent.clear();
    Ok("App history deleted".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_history_is_protected_during_trimming() {
        let mut usage = (0..KEEP + 2).map(|i| (i.to_string(), Usage { cpu_time: i as u64, ..Default::default() })).collect();
        trim_inactive(&mut usage, &["0".to_string()].into());
        assert_eq!(usage.len(), KEEP);
        assert!(usage.contains_key("0") && !usage.contains_key("1") && !usage.contains_key("2"));
    }

    #[test]
    fn long_histories_lose_their_smallest_programs() {
        let mut m: HashMap<_, _> = (0..KEEP as u64 + 20).map(|n| (n.to_string(), Usage { cpu_time: n, ..Default::default() })).collect();
        trim_usage(&mut m);
        assert_eq!((m.len(), m.values().map(|u| u.cpu_time).min()), (KEEP, Some(20)));
        let before = m.clone();
        trim_usage(&mut m);
        assert_eq!(m, before);
    }

    #[test]
    fn usage_survives_a_restart_and_bad_lines() {
        let u = Usage { name: "A\tB".into(), path: r"C:\A.exe".into(), cpu_time: 5, io: 6, network: 7 };
        let text = format_usage(&HashMap::from([("k".to_string(), u.clone())])) + "garbage\n1\t2\n";
        let back = parse_usage(&text);
        assert_eq!(back.len(), 1);
        assert_eq!(back[r"c:\a.exe"], Usage { name: "A B".into(), ..u });
    }

    #[test]
    fn deletion_is_immediate_retryable_and_handles_missing_history() {
        let dir = std::env::temp_dir().join(format!("rusttask-history-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("history.tsv");
        let mut usage = HashMap::from([("app".into(), Usage::default())]);
        let mut recent = HashSet::from(["app".into()]);
        std::fs::write(&path, format_usage(&usage)).unwrap();
        assert!(clear(&dir, &mut usage, &mut recent).is_err());
        assert!(usage.contains_key("app") && recent.contains("app"));
        clear(&path, &mut usage, &mut recent).unwrap();
        assert!(!path.try_exists().unwrap() && usage.is_empty() && recent.is_empty());
        usage.insert("new".into(), Usage::default());
        clear(&path, &mut usage, &mut recent).unwrap();
        assert!(usage.is_empty());
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn repeated_sampling_reclaims_cold_entries_after_activity_spikes() {
        let mut usage = HashMap::new();
        for cycle in 0..50 {
            let recent: HashSet<_> = (0..KEEP + 10).map(|n| format!("{cycle}-{n}")).collect();
            usage.extend(recent.iter().map(|k| (k.clone(), Usage::default())));
            trim_inactive(&mut usage, &recent);
            assert_eq!(usage.len(), recent.len());
            assert!(recent.iter().all(|k| usage.contains_key(k)));
            trim_inactive(&mut usage, &HashSet::new());
            assert_eq!(usage.len(), KEEP);
        }
    }
}
