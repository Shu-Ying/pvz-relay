#[path = "../signaling/mod.rs"]
mod signaling;

#[tokio::main]
async fn main() -> std::io::Result<()> {
    signaling::run().await
}
