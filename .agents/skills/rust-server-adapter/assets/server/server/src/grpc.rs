use std::{env, io, net::SocketAddr};

use tokio::{net::TcpListener, sync::watch};
use tokio_stream::wrappers::TcpListenerStream;

pub(crate) async fn bind() -> io::Result<TcpListener> {
    let address = match env::var("BIFANG_GRPC_LISTEN_ADDR") {
        Ok(address) => address,
        Err(env::VarError::NotPresent) => "127.0.0.1:50051".to_owned(),
        Err(error) => return Err(io::Error::new(io::ErrorKind::InvalidInput, error)),
    };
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
