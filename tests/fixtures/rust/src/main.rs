use my_shop::{Store, parse as read_input};
use std::io;

mod report;

fn main() -> io::Result<()> {
    let report = report::Summary::default();
    let input = read_input("milk 2");
    let mut store = Store::open("db")?;
    for order in &input {
        store.place(order);
        order.audit();
    }
    println!("{}", report::totals(&store));
    report.show();
    Ok(())
}
