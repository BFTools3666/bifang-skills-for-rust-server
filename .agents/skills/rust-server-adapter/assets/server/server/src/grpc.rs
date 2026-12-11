use std::{io, net::SocketAddr};

use bifang_example_server::settings::Settings;

use tokio::{net::TcpListener, sync::watch};
use tokio_stream::wrappers::TcpListenerStream;

pub(crate) async fn bind(settings: &Settings) -> io::Result<TcpListener> {
    let address = settings
        .grpc_listen_addr
        .as_deref()
        .unwrap_or("127.0.0.1:50051");
    let address = address.parse::<SocketAddr>().map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid BIFANG_GRPC_LISTEN_ADDR",
        )
    })?;
    TcpListener::bind(address).await
}

pub(crate) async fn serve(
    listener: TcpListener,
    mut shutdown: watch::Receiver<bool>,
) -> io::Result<()> {
    let (_reporter, health) = tonic_health::server::health_reporter();
    let server = tonic::transport::Server::builder()
        .add_service(health)
        .serve_with_incoming(TcpListenerStream::new(listener));
    // Health Watch is open-ended. Stop accepting connections on shutdown and let the runtime close active watches.
    tokio::select! {
        result = server => result.map_err(io::Error::other),
        _ = shutdown.wait_for(|requested| *requested) => Ok(()),
    }
}
