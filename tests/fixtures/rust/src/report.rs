use my_shop::Store;

#[derive(Default)]
pub struct Summary;

impl Summary {
    pub fn show(&self) {}
}

pub fn totals(store: &Store) -> usize {
    store.backend.size_hint()
}

use Level::*;

enum Level {
    Low,
    Named(String),
}

fn level(name: &str) -> bool {
    matches!(name, "low") || !matches!(Low, Named(_))
}

fn blank() -> String {
    String::new()
}

fn local_glob(_: Summary) -> bool {
    use Level::*;
    matches!(Low, Named(_))
}
