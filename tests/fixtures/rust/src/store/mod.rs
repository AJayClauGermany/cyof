pub mod backend;

use self::backend::{Backend, Memory};
use crate::Order;

pub struct Store {
    pub backend: Box<dyn Backend>,
}

impl Store {
    pub fn open(_path: &str) -> std::io::Result<Self> {
        Ok(Self { backend: Box::new(Memory::new()) })
    }

    pub fn place(&mut self, order: &Order) {
        self.check(order);
        self.backend.persist(&order.item);
    }

    fn check(&self, _: &Order) {}
}
