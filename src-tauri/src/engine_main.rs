#[cfg(feature = "tauri-ui")]
compile_error!("build wavesink-engine with --no-default-features --features native-service");

fn main() {
    wavesink_lib::run()
}
