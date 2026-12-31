use anyhow::{Result, ensure};
use rusty_aiagentsuite_engine::studio::Studio;
use serde_json::Value;

#[derive(Default)]
pub struct Engine {
    studio: Option<Studio>,
}

impl Engine {
    pub fn handle(&mut self, request: &Value) -> Result<Value> {
        if self.studio.is_none() {
            ensure!(
                request["op"] == "open",
                "The workflow engine restarted. Copy any unsaved work and reopen Agent Suite."
            );
            self.studio = Some(Studio::new(crate::data_dir()?.join("library.json")));
        }
        self.studio.as_mut().unwrap().handle(request)
    }
}
