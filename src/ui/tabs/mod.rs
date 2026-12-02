pub mod general;
pub mod memory;
pub mod storage;
pub mod networking;
pub mod console;
pub mod performance;
pub mod snapshots;
pub mod tasks;
pub mod history;
pub mod backups;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailTab {
    General,
    Memory,
    Storage,
    Networking,
    Console,
    Performance,
    Snapshots,
    Tasks,
    History,
    Backups,
}

impl DetailTab {
    pub fn title(&self) -> &'static str {
        match self {
            DetailTab::General => "General",
            DetailTab::Memory => "Memory",
            DetailTab::Storage => "Storage",
            DetailTab::Networking => "Networking",
            DetailTab::Console => "Console",
            DetailTab::Performance => "Performance",
            DetailTab::Snapshots => "Snapshots",
            DetailTab::Tasks => "Tasks",
            DetailTab::History => "History",
            DetailTab::Backups => "Backups",
        }
    }
}
