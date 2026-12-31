// The classic result builder references just this case-insensitive matcher from the UI.
extern crate self as pulse_ui;

pub struct TextFilter(String);

impl TextFilter {
    pub fn new(query: &str) -> Self {
        Self(query.to_lowercase())
    }

    pub fn matches(&mut self, text: &str) -> bool {
        text.to_lowercase().contains(&self.0)
    }
}

#[path = r"..\..\..\src\capture.rs"]
pub mod capture;
#[path = r"..\..\..\src\events.rs"]
pub mod events;
pub mod files;
#[path = r"..\..\..\src\report.rs"]
pub mod report;
pub mod work;
