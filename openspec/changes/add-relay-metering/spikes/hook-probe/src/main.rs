//! Public surface at moq pin 4a6f52248.
//!
//! `Bill::deliver` is callable and, on `Bill::default`, counts nothing.
//! There is no method on `Bill` or `moq_net::Session` that returns model
//! payload. `Session::stats` is a transport sample (`bytes_sent` /
//! `bytes_received` from the wire), not `Delivery::deliver`.

fn main() {
    let bill = moq_net::stats::Bill::default();
    bill.deliver(4);
    let _transport = std::any::type_name::<moq_net::session::Stats>();
}
