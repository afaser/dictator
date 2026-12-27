#[derive(Clone, PartialEq, Eq)]
pub struct Target {
    pub window_id: u64,
    pub app_id: String,
    pub title: String,
}

impl Target {
    pub fn label(&self) -> String {
        match (self.app_id.is_empty(), self.title.is_empty()) {
            (false, false) => format!("{} — {}", self.app_id, self.title),
            (false, true) => self.app_id.clone(),
            (true, false) => self.title.clone(),
            (true, true) => "unknown".to_string(),
        }
    }
}
