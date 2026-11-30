//! TinyHermes, the client: the panel, the keypad, the control socket and
//! the gateway, over the [`tinyhermes_core::app::App`] model (issue #10,
//! P4). `tinyhermes::spike` remains the P0 evidence target (`hello`).

fn main() {
    let code = tinyhermes::client::run();
    std::process::exit(code);
}
