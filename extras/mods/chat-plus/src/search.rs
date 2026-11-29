//! Chat search UI mounted as a `ScreenWidgets` `TextField` on `Screen::Chat`.
use mod_api::Text;
use mod_api::client::widgets::{ScreenWidgetId, TextField};
use std::sync::{Arc, Mutex};

const SEARCH_MAX_LENGTH: usize = 256;
const SEARCH_BOX_HEIGHT: f32 = 16.0;
const SEARCH_BOX_MIN_WIDTH: f32 = 120.0;
const SEARCH_BOX_MAX_WIDTH: f32 = 240.0;

#[derive(Default)]
pub struct SearchState {
    field_id: Option<ScreenWidgetId>,
    rect: Option<[f32; 4]>,
    /// Lowercased non-empty search query; `None` when not filtering.
    query: Arc<Mutex<Option<String>>>,
}

impl SearchState {
    pub fn is_open(&self) -> bool {
        self.field_id.is_some()
    }

    pub fn rect(&self) -> Option<[f32; 4]> {
        self.rect
    }

    /// Snapshot the active lowercased query, if any.
    pub fn query(&self) -> Option<String> {
        self.query.lock().ok().and_then(|g| g.clone())
    }

    /// Prepare the search `TextField` and its layout rect without calling into `host`.
    pub fn build_open(&self, screen_size: [f32; 2]) -> Option<([f32; 4], TextField)> {
        if self.field_id.is_some() {
            return None;
        }
        let width = (screen_size[0] - 8.0)
            .clamp(SEARCH_BOX_MIN_WIDTH, SEARCH_BOX_MAX_WIDTH)
            .min((screen_size[0] - 8.0).max(40.0));
        let y = (screen_size[1] - 34.0).max(4.0);
        let rect = [4.0, y, width, SEARCH_BOX_HEIGHT];
        let query_cell = Arc::clone(&self.query);
        let field = TextField::new(rect, SEARCH_MAX_LENGTH)
            .hint(Text::translate("sunrise_chat_plus.search", vec![]))
            .on_change(move |value, host| {
                let next = value.trim().is_empty().not().then(|| value.to_lowercase());
                let changed = if let Ok(mut guard) = query_cell.lock() {
                    if *guard != next {
                        *guard = next;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if changed {
                    host.refresh_chat();
                }
            });
        Some((rect, field))
    }

    /// Record the mounted widget id and rect after mounting outside the state lock.
    pub fn finish_open(&mut self, id: ScreenWidgetId, rect: [f32; 4]) {
        self.field_id = Some(id);
        self.rect = Some(rect);
    }

    /// Clear search state and return `(widget_id_to_remove, needs_chat_refresh)` so the caller
    /// can drop its lock before calling into `host`.
    pub fn take_close(&mut self) -> (Option<ScreenWidgetId>, bool) {
        self.rect = None;
        let id = self.field_id.take();
        let had_query = self
            .query
            .lock()
            .ok()
            .is_some_and(|mut g| g.take().is_some());
        (id, had_query)
    }

    /// Clear search state when the chat screen closes. Returns `true` if a
    /// filter was active and chat needs a refresh on the next mutable tick.
    pub fn on_chat_closing(&mut self) -> bool {
        self.field_id = None;
        self.rect = None;
        self.query
            .lock()
            .ok()
            .is_some_and(|mut g| g.take().is_some())
    }
}

trait BoolNot {
    fn not(self) -> bool;
}
impl BoolNot for bool {
    fn not(self) -> bool {
        !self
    }
}
