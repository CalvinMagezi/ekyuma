//! Prints `PORT=<n>` and serves until killed.
fn main() {
    let port = ekyuma_fixtures::start();
    println!("PORT={port}");
    loop {
        std::thread::park();
    }
}
