//! Runs the simulated printer on the real ports: `cargo run --example simulator`
#[allow(dead_code)]
#[path = "../tests/sim/mod.rs"]
mod sim;

use std::time::Duration;

fn main() {
    let files = [("test cube.gcode".to_string(), sim::gcode(40))].into();
    let s = sim::Sim::start("0.0.0.0", [1883, 80, 52700], "123456", files);
    println!("simulated printer is running");
    for n in 0.. {
        std::thread::sleep(Duration::from_secs(12));
        s.print(
            &format!("job-{n}"),
            "test cube.gcode",
            40,
            (n % 2 == 0).then_some(20),
            Duration::from_millis(100),
        );
        println!("print {n} finished");
    }
}
