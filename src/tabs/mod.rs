pub mod bar;
pub mod session;
pub mod webview;

use bar::{domain_in_whitelist, extract_domain};
use serde::{Deserialize, Serialize};
use session::{SavedTab, SessionSnapshot};
use std::time::{Duration, Instant};

pub type TabId = u64;

/// Метаданные вкладки, передаваемые в WASM UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TabDto {
    pub id: TabId,
    pub title: String,
    pub url: String,
    pub domain: String,
    pub active: bool,
    pub loading: bool,
    pub sleeping: bool,
    pub muted: bool,
}

/// Состояние одной открытой вкладки в ядре браузера.
#[derive(Debug, Clone)]
pub struct Tab {
    pub id: TabId,
    pub title: String,
    pub url: String,
    pub loading: bool,
    pub sleeping: bool,
    pub muted: bool,
    pub last_active: Instant,
}

impl Tab {
    pub fn new(id: TabId, url: String, title: String) -> Self {
        let initial_title = if title.trim().is_empty() {
            let d = extract_domain(&url);
            if d.is_empty() {
                "Новая вкладка".to_string()
            } else {
                d
            }
        } else {
            title
        };
        Self {
            id,
            title: initial_title,
            url,
            loading: true,
            sleeping: false,
            muted: false,
            last_active: Instant::now(),
        }
    }

    pub fn to_dto(&self, active_id: Option<TabId>) -> TabDto {
        TabDto {
            id: self.id,
            title: self.title.clone(),
            url: self.url.clone(),
            domain: extract_domain(&self.url),
            active: active_id == Some(self.id),
            loading: self.loading,
            sleeping: self.sleeping,
            muted: self.muted,
        }
    }
}

/// Менеджер жизненного цикла вкладок, сна по простою и снимков сессии.
#[derive(Debug)]
pub struct TabManager {
    next_id: TabId,
    tabs: Vec<Tab>,
    active_id: Option<TabId>,
}

impl TabManager {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            tabs: Vec::new(),
            active_id: None,
        }
    }

    pub fn restore(&mut self, snapshot: SessionSnapshot) {
        self.tabs.clear();
        self.active_id = None;
        for saved in snapshot.tabs {
            if saved.url.trim().is_empty() {
                continue;
            }
            let id = self.alloc_id();
            let mut tab = Tab::new(id, saved.url, saved.title);
            tab.sleeping = saved.sleeping;
            tab.muted = saved.muted;
            tab.loading = false;
            self.tabs.push(tab);
        }
        if let Some(idx) = snapshot.active_index {
            if let Some(tab) = self.tabs.get(idx) {
                self.active_id = Some(tab.id);
            }
        }
        if self.active_id.is_none() {
            self.active_id = self.tabs.first().map(|t| t.id);
        }
    }

    pub fn snapshot(&self) -> SessionSnapshot {
        let active_index = self
            .active_id
            .and_then(|aid| self.tabs.iter().position(|t| t.id == aid));
        let tabs = self
            .tabs
            .iter()
            .map(|t| SavedTab {
                url: t.url.clone(),
                title: t.title.clone(),
                sleeping: t.sleeping,
                muted: t.muted,
            })
            .collect();
        SessionSnapshot { tabs, active_index }
    }

    fn alloc_id(&mut self) -> TabId {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn create_tab(&mut self, url: String, activate: bool) -> TabId {
        let id = self.alloc_id();
        let tab = Tab::new(id, url, String::new());
        self.tabs.push(tab);
        if activate || self.active_id.is_none() {
            self.set_active(id);
        }
        id
    }

    pub fn set_active(&mut self, id: TabId) -> bool {
        if !self.tabs.iter().any(|t| t.id == id) {
            return false;
        }
        let now = Instant::now();
        if let Some(prev_id) = self.active_id {
            if let Some(prev) = self.tabs.iter_mut().find(|t| t.id == prev_id) {
                prev.last_active = now;
            }
        }
        self.active_id = Some(id);
        if let Some(cur) = self.tabs.iter_mut().find(|t| t.id == id) {
            cur.last_active = now;
            cur.sleeping = false;
        }
        true
    }

    pub fn cycle_next(&mut self) -> Option<TabId> {
        if self.tabs.len() <= 1 {
            return self.active_id;
        }
        let cur_idx = self
            .active_id
            .and_then(|aid| self.tabs.iter().position(|t| t.id == aid))
            .unwrap_or(0);
        let next_idx = (cur_idx + 1) % self.tabs.len();
        let next_id = self.tabs[next_idx].id;
        self.set_active(next_id);
        Some(next_id)
    }

    pub fn close_tab(&mut self, id: TabId) -> bool {
        let Some(idx) = self.tabs.iter().position(|t| t.id == id) else {
            return false;
        };
        self.tabs.remove(idx);
        if self.active_id == Some(id) {
            if self.tabs.is_empty() {
                self.active_id = None;
            } else {
                let next_idx = idx.min(self.tabs.len() - 1);
                self.active_id = Some(self.tabs[next_idx].id);
                self.tabs[next_idx].last_active = Instant::now();
            }
        }
        true
    }

    pub fn active_id(&self) -> Option<TabId> {
        self.active_id
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        let id = self.active_id?;
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        let id = self.active_id?;
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    pub fn get(&self, id: TabId) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn get_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn to_dtos(&self) -> Vec<TabDto> {
        self.tabs.iter().map(|t| t.to_dto(self.active_id)).collect()
    }

    /// Проверяет неактивные вкладки и возвращает ID вкладок, которые нужно усыпить.
    pub fn collect_sleep_candidates(
        &mut self,
        idle_minutes: u32,
        low_ram_minutes: u32,
        whitelist: &[String],
    ) -> Vec<TabId> {
        let threshold_mins = if is_low_ram_pressure() {
            low_ram_minutes.max(1)
        } else {
            idle_minutes.max(1)
        };
        let threshold = Duration::from_secs(u64::from(threshold_mins) * 60);
        let now = Instant::now();
        let active = self.active_id;

        let mut to_sleep = Vec::new();
        for tab in &mut self.tabs {
            if Some(tab.id) == active || tab.sleeping {
                continue;
            }
            if domain_in_whitelist(&tab.url, whitelist) {
                continue;
            }
            if now.duration_since(tab.last_active) >= threshold {
                tab.sleeping = true;
                tab.loading = false;
                to_sleep.push(tab.id);
            }
        }
        to_sleep
    }
}

/// Определяет нехватку ОЗУ в системе (порог: свободно меньше 15% или меньше 1 ГБ).
pub fn is_low_ram_pressure() -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

        let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if unsafe { GlobalMemoryStatusEx(&mut status) } != 0 && status.ullTotalPhys > 0 {
            let avail = status.ullAvailPhys;
            let total = status.ullTotalPhys;
            let one_gb: u64 = 1024 * 1024 * 1024;
            return avail < one_gb || (avail * 100 / total) < 15;
        }
        false
    }

    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}
