//! Do one thing with the computer and keep the picture: `cargo run -p arbor-computer --example
//! look -- '{"action":"screenshot"}' screen.png`.

fn main() {
    let mut given = std::env::args().skip(1);
    let arguments = given
        .next()
        .unwrap_or_else(|| r#"{"action":"screenshot"}"#.to_owned());
    let file = given.next().unwrap_or_else(|| "screen.png".to_owned());
    let arguments = serde_json::from_str(&arguments).expect("the first argument is JSON");
    match arbor_computer::run(&arguments) {
        Ok(shot) => {
            std::fs::write(&file, &shot.png).expect("the picture can be written");
            println!("{} Kept as {file}.", shot.told());
        }
        Err(why) => {
            eprintln!("{why}");
            std::process::exit(1);
        }
    }
}
