//! Preferences, kept as `key=value` lines in %LOCALAPPDATA%\RustTask\settings.txt.

use crate::sys::win::data_dir;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    Processes,
    Performance,
    History,
    Startup,
    Users,
    Details,
    Services,
    Settings,
}

impl Page {
    pub const ALL: [Page; 8] = [Page::Processes, Page::Performance, Page::History, Page::Startup, Page::Users, Page::Details, Page::Services, Page::Settings];

    pub fn title(self) -> &'static str {
        match self {
            Page::Processes => "Processes",
            Page::Performance => "Performance",
            Page::History => "App history",
            Page::Startup => "Startup apps",
            Page::Users => "Users",
            Page::Details => "Details",
            Page::Services => "Services",
            Page::Settings => "Settings",
        }
    }

    pub fn parse(s: &str) -> Option<Page> {
        Page::ALL.into_iter().find(|p| p.title().to_lowercase().starts_with(&s.to_lowercase()) && !s.is_empty())
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tone {
    System,
    Light,
    Dark,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Settings {
    pub start_page: Page,
    /// Milliseconds between updates, 0 = paused
    pub interval: u64,
    pub on_top: bool,
    pub tone: Tone,
    pub glass: bool,
    pub group: bool,
    pub sidebar: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { start_page: Page::Processes, interval: 1000, on_top: false, tone: Tone::System, glass: true, group: true, sidebar: true }
    }
}

fn file() -> PathBuf {
    data_dir().join("settings.txt")
}

impl Settings {
    pub fn load() -> Self {
        Self::parse(&std::fs::read_to_string(file()).unwrap_or_default())
    }

    pub fn save(&self) {
        _ = std::fs::write(file(), self.format());
    }

    fn parse(text: &str) -> Self {
        let mut s = Settings::default();
        for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
            let on = v == "true";
            match k {
                "start_page" => s.start_page = Page::parse(v).unwrap_or(s.start_page),
                "interval" => s.interval = v.parse().ok().filter(|v| [0, 500, 1000, 4000].contains(v)).unwrap_or(s.interval),
                "on_top" => s.on_top = on,
                "tone" => s.tone = match v { "Light" => Tone::Light, "Dark" => Tone::Dark, _ => Tone::System },
                "glass" => s.glass = on,
                "group" => s.group = on,
                "sidebar" => s.sidebar = on,
                _ => {}
            }
        }
        s
    }

    fn format(&self) -> String {
        format!(
            "start_page={}\ninterval={}\non_top={}\ntone={:?}\nglass={}\ngroup={}\nsidebar={}\n",
            self.start_page.title(), self.interval, self.on_top, self.tone, self.glass, self.group, self.sidebar
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_survive_nonsense() {
        let s = Settings { start_page: Page::Startup, interval: 4000, on_top: true, tone: Tone::Light, glass: false, group: false, sidebar: false };
        assert_eq!(Settings::parse(&s.format()), s);
        assert_eq!(Settings::parse("interval=7\nstart_page=\nhello"), Settings::default());
    }
}
