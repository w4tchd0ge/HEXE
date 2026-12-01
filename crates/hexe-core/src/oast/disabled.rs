//! The backend used when Oracle is turned off.

use super::{
    BackendStatus, BoxFuture, ClientState, Interaction, InteractionFilter, OastBackend, OastClient,
    OastError, Payload, PayloadOptions, SecretKey, ServerLocation,
};

/// Oracle disabled: clients exist (so keys still persist) but payload
/// generation fails with [`OastError::Disabled`] and polls return nothing.
#[derive(Debug, Clone, Copy, Default)]
pub struct DisabledBackend;

/// A client of [`DisabledBackend`].
#[derive(Debug)]
pub struct DisabledClient {
    key: SecretKey,
}

impl DisabledClient {
    /// A disabled client holding `key`.
    pub fn new(key: SecretKey) -> Self {
        Self { key }
    }
}

impl OastClient for DisabledClient {
    fn generate_payload(
        &self,
        _custom_data: Option<&str>,
        _opts: PayloadOptions,
    ) -> Result<Payload, OastError> {
        Err(OastError::Disabled)
    }

    fn poll(&self) -> BoxFuture<'_, Result<Vec<Interaction>, OastError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn interactions<'a>(
        &'a self,
        _filter: &'a InteractionFilter,
    ) -> BoxFuture<'a, Result<Vec<Interaction>, OastError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn server(&self) -> Option<ServerLocation> {
        None
    }

    fn secret_key(&self) -> &SecretKey {
        &self.key
    }

    fn state(&self) -> ClientState {
        ClientState::new(self.key.clone())
    }

    fn status(&self) -> BackendStatus {
        BackendStatus::Disabled
    }
}

impl OastBackend for DisabledBackend {
    fn create_client(&self) -> BoxFuture<'_, Result<Box<dyn OastClient>, OastError>> {
        Box::pin(async {
            let key = SecretKey::generate()?;
            Ok(Box::new(DisabledClient::new(key)) as Box<dyn OastClient>)
        })
    }

    fn restore_client(
        &self,
        state: ClientState,
    ) -> BoxFuture<'_, Result<Box<dyn OastClient>, OastError>> {
        // Backend material is ignored: this backend derives everything from the key.
        let key = state.key;
        Box::pin(async move { Ok(Box::new(DisabledClient::new(key)) as Box<dyn OastClient>) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn disabled_backend_errors() {
        let client = DisabledBackend.create_client().await.unwrap();
        assert_eq!(
            client.generate_payload(None, PayloadOptions::default()),
            Err(OastError::Disabled)
        );
        assert_eq!(
            client.generate_payload(Some("x"), PayloadOptions::default()),
            Err(OastError::Disabled)
        );
        assert!(client.poll().await.unwrap().is_empty());
        assert!(client
            .interactions(&InteractionFilter::All)
            .await
            .unwrap()
            .is_empty());
        assert_eq!(client.server(), None);
        assert_eq!(client.status(), BackendStatus::Disabled);

        let key = SecretKey::generate().unwrap();
        let restored = DisabledBackend
            .restore_client(ClientState::new(key.clone()))
            .await
            .unwrap();
        assert_eq!(restored.secret_key(), &key);
        assert_eq!(
            restored.generate_payload(None, PayloadOptions::default()),
            Err(OastError::Disabled)
        );
    }
}
