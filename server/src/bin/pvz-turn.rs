use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    match pvz_relay::turn_server::run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("pvz-turn: {error}");
            ExitCode::FAILURE
        }
    }
}
