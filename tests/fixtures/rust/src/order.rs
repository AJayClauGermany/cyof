/// One line of an order.
pub struct Order {
    pub item: String,
}

impl Order {
    pub fn audit(&self) {}
}

pub fn parse(text: &str) -> Vec<Order> {
    text.lines().map(build).collect()
}

fn build(line: &str) -> Order {
    Order { item: line.to_string() }
}
