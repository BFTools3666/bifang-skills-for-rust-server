use std::fmt;
use std::time::Duration;

use lettre::message::Mailbox;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

use crate::{ApiError, Delivery, DeliveryError, DeliveryFuture};

/// Transport security required for the SMTP relay connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmtpSecurity {
    /// Establish TLS before sending SMTP commands.
    ImplicitTls,
    /// Require a successful STARTTLS upgrade before sending credentials or mail.
    StartTls,
}

/// Sends verification messages through a configured SMTP relay.
pub struct SmtpDelivery {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
}

impl fmt::Debug for SmtpDelivery {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SmtpDelivery")
            .finish_non_exhaustive()
    }
}

impl SmtpDelivery {
    /// Configures an authenticated or trusted relay with mandatory certificate validation.
    ///
    /// # Errors
    /// Rejects an empty host, invalid sender, zero port, or incomplete credential pair.
    pub fn new(
        host: &str,
        port: u16,
        from: &str,
        security: SmtpSecurity,
        credentials: Option<(String, String)>,
    ) -> Result<Self, ApiError> {
        if host.trim().is_empty() || port == 0 {
            return Err(ApiError::BadRequest);
        }

        let builder = match security {
            SmtpSecurity::ImplicitTls => AsyncSmtpTransport::<Tokio1Executor>::relay(host),
            SmtpSecurity::StartTls => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host),
        }
        .map_err(|_| ApiError::BadRequest)?
        .port(port)
        .timeout(Some(Duration::from_secs(15)));
        let builder = match credentials {
            Some((user, password)) if !user.is_empty() && !password.is_empty() => {
                builder.credentials(Credentials::new(user, password))
            }
            Some(_) => return Err(ApiError::BadRequest),
            None => builder,
        };

        Ok(Self {
            transport: builder.build(),
            from: from.parse().map_err(|_| ApiError::BadRequest)?,
        })
    }
}

impl Delivery for SmtpDelivery {
    fn send<'a>(&'a self, target: &'a str, code: &'a str) -> DeliveryFuture<'a> {
        Box::pin(async move {
            let email = Message::builder()
                .from(self.from.clone())
                .to(target.parse().map_err(|_| DeliveryError::Unavailable)?)
                .subject("Verification code")
                .body(format!("Your verification code is {code}."))
                .map_err(|_| DeliveryError::Unavailable)?;
            self.transport
                .send(email)
                .await
                .map_err(|_| DeliveryError::Unavailable)?;
            Ok(())
        })
    }
}
