#[path = r"..\..\..\src"]
mod reports {
    pub mod compare;
    pub mod import;
    #[cfg(test)]
    mod tests;
    pub mod timing;
}
pub use reports::{compare, import, timing};
pub mod store;

// The history module only needs these two non-visual services from the classic shell.
mod history_services {
    pub use crate::store::save;

    pub struct TextFilter {
        needle: String,
        folded: String,
    }

    impl TextFilter {
        pub fn new(query: &str) -> Self {
            Self {
                needle: query.to_lowercase(),
                folded: String::new(),
            }
        }

        pub fn matches(&mut self, text: &str) -> bool {
            if self.needle.is_empty() {
                return true;
            }
            if !text.is_ascii() {
                return text.to_lowercase().contains(&self.needle);
            }
            self.folded.clear();
            self.folded.push_str(text);
            self.folded.make_ascii_lowercase();
            self.folded.contains(&self.needle)
        }
    }
}

pub mod history {
    use crate::history_services as pulse_ui;
    include!(r"..\..\..\src\history.rs");
}
