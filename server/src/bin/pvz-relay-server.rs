#[tokio::main]
async fn main() -> std::process::ExitCode {
    match pvz_relay::online_server::run().await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ERROR pvz-relay-server: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
