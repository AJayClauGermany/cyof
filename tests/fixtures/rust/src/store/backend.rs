pub trait Backend {
    fn persist(&mut self, item: &str);
    fn size_hint(&self) -> usize {
        0
    }
}

pub struct Memory(Vec<String>);

impl Memory {
    pub(crate) fn new() -> Self {
        Memory(Vec::new())
    }
}

impl Backend for Memory {
    fn persist(&mut self, item: &str) {
        self.0.push(item.to_string());
    }
}
